//! A remote connector: an MCP server reached over streamable HTTP, with no
//! credentials, a header whose value the person pasted, or OAuth.
//!
//! OAuth uses rmcp's `AuthorizationManager` with its credentials kept behind
//! the host's `Secrets`. Only `sign_in`, asked for by the person in the host
//! app, opens a browser; a call never does.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::ErrorData;
use rmcp::transport::auth::{
    AuthClient, AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
    CredentialStore, StoredCredentials,
};
use rmcp::transport::streamable_http_client::{
    StreamableHttpClient, StreamableHttpClientTransportConfig,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use url::Url;

use crate::host::{secret_key, Browser, SecretError, Secrets};
use crate::proxy::{ConnectorState, ProxyOptions};
use crate::settings::RemoteAuth;
use crate::upstream::{Connect, Credentials, Session, Upstream};

/// How long `sign_in` waits for the browser to come back.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long one connection to the callback listener may take to send its request.
const CALLBACK_READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_REQUEST_HEAD: usize = 8 * 1024;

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

/// rmcp's credentials, as JSON under the connector's `oauth` secret.
struct SecretStore {
    secrets: Arc<dyn Secrets>,
    key: String,
}

fn store_error(e: SecretError) -> AuthError {
    AuthError::CredentialStoreError(e.0)
}

#[async_trait::async_trait]
impl CredentialStore for SecretStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let stored = self.secrets.get(&self.key).map_err(store_error)?;
        // Credentials that cannot be read are none: the person signs in again.
        Ok(stored.and_then(|json| serde_json::from_str(&json).ok()))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let json = serde_json::to_string(&credentials).map_err(|_| {
            AuthError::CredentialStoreError("the credentials could not be encoded".into())
        })?;
        self.secrets.put(&self.key, &json).map_err(store_error)
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.secrets.delete(&self.key).map_err(store_error)
    }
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

#[derive(Clone)]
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

    /// An authorization manager restored from the stored credentials; none
    /// stored is "sign in first", answered without sending anything.
    async fn manager(&self) -> Result<AuthorizationManager, ErrorData> {
        match signed_in(self.secrets.as_ref(), &self.name) {
            Ok(true) => {}
            Ok(false) => return Err(self.sign_in_first()),
            Err(e) => return Err(self.error(format!("the secret store failed: {e}"))),
        }
        let mut manager = AuthorizationManager::new(self.url.as_str())
            .await
            .map_err(|e| self.error(describe(&e)))?;
        manager.set_credential_store(SecretStore {
            secrets: Arc::clone(&self.secrets),
            key: oauth_key(&self.name),
        });
        match manager.initialize_from_store().await {
            Ok(true) => Ok(manager),
            Ok(false) => Err(self.sign_in_first()),
            Err(e) => Err(self.error(describe(&e))),
        }
    }

    async fn serve<C>(
        &self,
        client: C,
        config: StreamableHttpClientTransportConfig,
    ) -> Result<Session, ErrorData>
    where
        C: StreamableHttpClient + Send + Sync + 'static,
    {
        let transport = StreamableHttpClientTransport::with_client(client, config);
        match tokio::time::timeout(self.options.start_timeout, ().serve(transport)).await {
            Err(_) => Err(self.error(format!(
                "the server did not answer within {:?} of connecting",
                self.options.start_timeout
            ))),
            Ok(Err(e)) if e.is_authorization_required() => Err(self.forget_refused()),
            Ok(Err(e)) => Err(self.error(format!("the server did not speak MCP: {e}"))),
            Ok(Ok(service)) => Ok(Session {
                service,
                credentials: Some(Box::new(self.clone())),
            }),
        }
    }

    async fn connect(&self) -> Result<Session, ErrorData> {
        let http = reqwest::Client::new();
        match &self.auth {
            RemoteAuth::None => self.serve(http, self.config()).await,
            RemoteAuth::Header { name } => {
                let config = self.config().custom_headers(self.header(name)?);
                self.serve(http, config).await
            }
            RemoteAuth::OAuth { .. } => {
                let client = AuthClient::new(http, self.manager().await?);
                self.serve(client, self.config()).await
            }
        }
    }
}

impl Connect for Remote {
    fn open(&self) -> BoxFuture<'_, Result<Session, ErrorData>> {
        Box::pin(self.connect())
    }
}

impl Credentials for Remote {
    /// rmcp has already refreshed a refused OAuth token once: the stored
    /// credentials are of no more use, and the person signs in again.
    fn forget_refused(&self) -> ErrorData {
        match &self.auth {
            RemoteAuth::OAuth { .. } => {
                let _ = self.secrets.delete(&oauth_key(&self.name));
                self.sign_in_first()
            }
            RemoteAuth::Header { name } => {
                self.error(format!("the server refused the value of the header {name}"))
            }
            RemoteAuth::None => {
                self.error("the server asks for credentials this connector has none of")
            }
        }
    }
}

/// An rmcp authorization error in words that cannot hold a token: answers
/// from the token and registration endpoints are never repeated.
fn describe(e: &AuthError) -> String {
    match e {
        AuthError::CredentialStoreError(m) => format!("the secret store failed: {m}"),
        AuthError::NoAuthorizationSupport => "the server does not say how to sign in".into(),
        AuthError::PkceUnsupported => {
            "the server does not offer a secure sign-in (PKCE with S256)".into()
        }
        AuthError::RegistrationFailed(_) => "the server did not register this app".into(),
        AuthError::TokenExchangeFailed(_) => "the server did not accept the sign-in".into(),
        AuthError::MetadataError(_)
        | AuthError::DiscoveryRequestFailed { .. }
        | AuthError::ProtectedResourceMetadataInvalid { .. }
        | AuthError::AuthorizationServersUnavailable { .. } => {
            "the server's sign-in details could not be read".into()
        }
        AuthError::HttpError(_) => "the server could not be reached".into(),
        _ => "the sign-in failed".into(),
    }
}

/// Signs a connector in: discovers the server's authorization server,
/// registers this app unless a client id is given, opens the person's
/// browser and waits up to 5 minutes for it to come back to a loopback
/// address. The credentials end up in the secrets; the error never holds them.
pub(crate) async fn sign_in(
    connector: &str,
    url: &Url,
    client_id: Option<&str>,
    secrets: Arc<dyn Secrets>,
    browser: &Browser,
    app_name: &str,
) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("the sign-in could not listen on this computer: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("the sign-in could not listen on this computer: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let mut manager = AuthorizationManager::new(url.as_str())
        .await
        .map_err(|e| describe(&e))?;
    manager.set_credential_store(SecretStore {
        secrets,
        key: oauth_key(connector),
    });
    let resolution = manager.resolve_metadata().await.map_err(|e| describe(&e))?;
    manager.set_metadata(resolution.metadata);
    let request = AuthorizationRequest::new(redirect_uri);
    let request = match client_id {
        Some(id) => request.with_preregistered_client(id),
        None => request.with_client_name(app_name),
    };
    let session = AuthorizationSession::new(manager, request)
        .await
        .map_err(|(_, e)| describe(&e))?;

    let authorize = Url::parse(session.get_authorization_url())
        .map_err(|_| "the server's sign-in address is not valid".to_string())?;
    let state = authorize
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .ok_or_else(|| "the sign-in address carries no state".to_string())?;
    browser(&authorize).map_err(|e| format!("the browser could not be opened: {e}"))?;

    let callback = tokio::time::timeout(
        SIGN_IN_TIMEOUT,
        wait_for_code(listener, state.clone(), app_name.to_string()),
    )
    .await
    .map_err(|_| "the sign-in did not finish within 5 minutes".to_string())??;
    session
        .handle_callback_with_issuer(&callback.code, &state, callback.issuer.as_deref())
        .await
        .map(|_| ())
        .map_err(|e| describe(&e))
}

struct Callback {
    code: String,
    issuer: Option<String>,
}

/// Serves the callback listener until one request to `/callback` arrives.
/// Each connection is served on its own task, so an idle one (a browser
/// preconnect) cannot hold up the real callback.
async fn wait_for_code(
    listener: TcpListener,
    state: String,
    app_name: String,
) -> Result<Callback, String> {
    let shared = Arc::new((state, app_name));
    let (tx, mut rx) = mpsc::channel::<Result<Callback, String>>(1);
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted
                    .map_err(|e| format!("the sign-in callback could not be accepted: {e}"))?;
                let tx = tx.clone();
                let shared = Arc::clone(&shared);
                tokio::spawn(async move {
                    if let Some(result) = serve_callback(stream, &shared.0, &shared.1).await {
                        let _ = tx.send(result).await;
                    }
                });
            }
            Some(result) = rx.recv() => return result,
        }
    }
}

/// An OAuth error code is a short ASCII word; anything else is not repeated.
fn safe_error_code(code: &str) -> Option<String> {
    let ok = !code.is_empty()
        && code.len() <= 64
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.');
    ok.then(|| code.to_string())
}

/// `None` when the request was not the callback (or could not be read).
async fn serve_callback(
    mut stream: TcpStream,
    state: &str,
    app_name: &str,
) -> Option<Result<Callback, String>> {
    let target = tokio::time::timeout(CALLBACK_READ_TIMEOUT, read_target(&mut stream))
        .await
        .ok()
        .flatten()?;
    let url = Url::parse("http://127.0.0.1/").ok()?.join(&target).ok()?;
    if url.path() != "/callback" {
        respond(&mut stream, "404 Not Found", app_name, "Not found.").await;
        return None;
    }
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let (status, message, result) = if param("state").as_deref() != Some(state) {
        (
            "400 Bad Request",
            format!(
                "This sign-in is not the one {app_name} is waiting for. Start it again from the app."
            ),
            Err("the sign-in came back for another request".to_string()),
        )
    } else if let Some(error) = param("error") {
        let code = safe_error_code(&error).unwrap_or_else(|| "unknown_error".into());
        (
            "403 Forbidden",
            format!("The server refused the sign-in ({code}). You can close this tab."),
            Err(format!("the server refused the sign-in ({code})")),
        )
    } else if let Some(code) = param("code").filter(|code| !code.is_empty()) {
        (
            "200 OK",
            format!("Signed in. You can close this tab and go back to {app_name}."),
            Ok(Callback {
                code,
                issuer: param("iss"),
            }),
        )
    } else {
        (
            "400 Bad Request",
            "The sign-in came back without a code. Start it again from the app.".to_string(),
            Err("the sign-in came back without a code".to_string()),
        )
    };
    respond(&mut stream, status, app_name, &message).await;
    Some(result)
}

/// The request target of a `GET`, read from the request head.
async fn read_target(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || head.len() + n > MAX_REQUEST_HEAD {
            return None;
        }
        head.extend_from_slice(&chunk[..n]);
    }
    let line = std::str::from_utf8(&head).ok()?.lines().next()?;
    let mut parts = line.split(' ');
    match (parts.next(), parts.next()) {
        (Some("GET"), Some(target)) if target.starts_with('/') => Some(target.to_string()),
        _ => None,
    }
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn respond(stream: &mut TcpStream, status: &str, app_name: &str, message: &str) {
    let body = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{}</title></head>\
         <body><p>{}</p></body></html>\n",
        escape_html(app_name),
        escape_html(message)
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}
