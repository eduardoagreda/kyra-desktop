//! A remote connector: an MCP server reached over streamable HTTP, with no
//! credentials, a header whose value the person pasted, or OAuth.
//!
//! An OAuth connector answers "sign in first" until it holds credentials; a
//! call never opens a browser.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use futures::future::BoxFuture;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::ErrorData;
use rmcp::service::RunningService;
use rmcp::transport::auth::StoredCredentials;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClient, StreamableHttpClientTransportConfig,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::{RoleClient, ServiceExt};
use url::Url;

use crate::host::{secret_key, SecretError, Secrets};
use crate::proxy::{ConnectorState, ProxyOptions};
use crate::settings::RemoteAuth;
use crate::upstream::{Connect, Upstream};

/// Where a connector's OAuth credentials live.
fn oauth_key(connector: &str) -> String {
    secret_key(connector, "oauth")
}

/// Where the value of a connector's header lives.
fn header_key(connector: &str) -> String {
    secret_key(connector, "header")
}

/// What a call to a connector that is not signed in answers.
pub(crate) fn sign_in_first(connector: &str, app_name: &str) -> String {
    format!("{connector}: sign in first, in {app_name}'s connectors")
}

/// Whether stored credentials hold a token, reading nothing but the secret.
fn signed_in(secrets: &dyn Secrets, connector: &str) -> Result<bool, SecretError> {
    let stored = secrets.get(&oauth_key(connector))?;
    Ok(stored
        .and_then(|json| serde_json::from_str::<StoredCredentials>(&json).ok())
        .is_some_and(|c| c.token_response.is_some()))
}

/// A remote connector's state, from what the secrets hold. Nothing is sent.
pub(crate) fn state(secrets: &dyn Secrets, connector: &str, auth: &RemoteAuth) -> ConnectorState {
    let store_failed =
        |e: SecretError| ConnectorState::Problem(format!("the secret store failed: {e}"));
    match auth {
        RemoteAuth::None => ConnectorState::Ready,
        RemoteAuth::Header { name } => match secrets.get(&header_key(connector)) {
            Ok(Some(_)) => ConnectorState::Ready,
            Ok(None) => {
                ConnectorState::Problem(format!("the value of the header {name} is not set"))
            }
            Err(e) => store_failed(e),
        },
        RemoteAuth::OAuth { .. } => match signed_in(secrets, connector) {
            Ok(true) => ConnectorState::Ready,
            Ok(false) => ConnectorState::NeedsSignIn,
            Err(e) => store_failed(e),
        },
    }
}

/// Forgets a remote connector's credentials.
pub(crate) fn sign_out(
    secrets: &dyn Secrets,
    connector: &str,
    auth: &RemoteAuth,
) -> Result<(), SecretError> {
    match auth {
        RemoteAuth::None => Ok(()),
        RemoteAuth::Header { .. } => secrets.delete(&header_key(connector)),
        RemoteAuth::OAuth { .. } => secrets.delete(&oauth_key(connector)),
    }
}

struct Remote {
    name: String,
    url: Url,
    auth: RemoteAuth,
    secrets: Arc<dyn Secrets>,
    app_name: String,
    options: ProxyOptions,
}

/// The shared connection to a remote connector's server.
pub(crate) fn upstream(
    name: &str,
    url: Url,
    auth: RemoteAuth,
    secrets: Arc<dyn Secrets>,
    app_name: String,
    dir: PathBuf,
    options: ProxyOptions,
) -> Upstream {
    let remote = Remote {
        name: name.to_string(),
        url,
        auth,
        secrets,
        app_name,
        options,
    };
    Upstream::new(name, Box::new(remote), dir, options)
}

impl Remote {
    fn error(&self, what: impl std::fmt::Display) -> ErrorData {
        ErrorData::internal_error(format!("{}: {what}", self.name), None)
    }

    fn sign_in_first(&self) -> ErrorData {
        ErrorData::invalid_request(sign_in_first(&self.name, &self.app_name), None)
    }

    fn config(&self) -> StreamableHttpClientTransportConfig {
        StreamableHttpClientTransportConfig::with_uri(self.url.as_str())
    }

    /// The header holding the pasted value, marked sensitive.
    fn header(&self, name: &str) -> Result<HashMap<HeaderName, HeaderValue>, ErrorData> {
        let header = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| self.error(format!("{name} is not a valid header name")))?;
        let value = match self.secrets.get(&header_key(&self.name)) {
            Ok(Some(v)) => v,
            Ok(None) => {
                return Err(self.error(format!("the value of the header {name} is not set")))
            }
            Err(e) => return Err(self.error(format!("the secret store failed: {e}"))),
        };
        let mut value = HeaderValue::from_str(&value)
            .map_err(|_| self.error(format!("the value of the header {name} is not valid")))?;
        value.set_sensitive(true);
        Ok(HashMap::from([(header, value)]))
    }

    async fn serve<C>(
        &self,
        client: C,
        config: StreamableHttpClientTransportConfig,
    ) -> Result<RunningService<RoleClient, ()>, ErrorData>
    where
        C: StreamableHttpClient + Send + Sync + 'static,
    {
        let transport = StreamableHttpClientTransport::with_client(client, config);
        match tokio::time::timeout(self.options.start_timeout, ().serve(transport)).await {
            Err(_) => Err(self.error(format!(
                "the server did not answer within {:?} of connecting",
                self.options.start_timeout
            ))),
            Ok(Err(e)) if e.is_authorization_required() => Err(self.refused()),
            Ok(Err(e)) => Err(self.error(format!("the server did not speak MCP: {e}"))),
            Ok(Ok(service)) => Ok(service),
        }
    }

    async fn connect(&self) -> Result<RunningService<RoleClient, ()>, ErrorData> {
        let http = reqwest::Client::new();
        match &self.auth {
            RemoteAuth::None => self.serve(http, self.config()).await,
            RemoteAuth::Header { name } => {
                let config = self.config().custom_headers(self.header(name)?);
                self.serve(http, config).await
            }
            // Signing in comes with OAuth support; until then none has credentials.
            RemoteAuth::OAuth { .. } => Err(self.sign_in_first()),
        }
    }
}

impl Connect for Remote {
    fn open(&self) -> BoxFuture<'_, Result<RunningService<RoleClient, ()>, ErrorData>> {
        Box::pin(self.connect())
    }

    fn refused(&self) -> ErrorData {
        match &self.auth {
            RemoteAuth::OAuth { .. } => self.sign_in_first(),
            RemoteAuth::Header { name } => {
                self.error(format!("the server refused the value of the header {name}"))
            }
            RemoteAuth::None => {
                self.error("the server asks for credentials this connector has none of")
            }
        }
    }
}
