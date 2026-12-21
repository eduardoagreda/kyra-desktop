//! A remote connector: an MCP server reached over streamable HTTP, with no
//! credentials, a header whose value the person pasted, or OAuth.
//!
//! OAuth uses rmcp's `AuthorizationManager` with its credentials kept behind
//! the host's `Secrets`. Only `sign_in`, asked for by the person in the host
//! app, opens a browser; a call never does.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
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

use crate::host::{secret_key, Browser, Host, SecretError, Secrets};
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

/// Problems a connector has until it is signed in or out again, by name.
pub(crate) type Faults = Arc<Mutex<HashMap<String, String>>>;

/// Held while stored OAuth credentials are compared and then changed, so a
/// check and the change it allows are one step for this process.
static CREDENTIALS: Mutex<()> = Mutex::new(());

fn credentials_lock() -> std::sync::MutexGuard<'static, ()> {
    CREDENTIALS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Stands for stored credentials without holding them.
type Fingerprint = [u8; 32];

fn fingerprint(json: &str) -> Fingerprint {
    use sha2::{Digest, Sha256};
    Sha256::digest(json.as_bytes()).into()
}

/// The credentials one session started from, or last saved itself.
type Known = Arc<Mutex<Option<Fingerprint>>>;

fn known_now(known: &Known) -> Option<Fingerprint> {
    *known.lock().unwrap_or_else(|e| e.into_inner())
}

fn set_known(known: &Known, value: Fingerprint) {
    *known.lock().unwrap_or_else(|e| e.into_inner()) = Some(value);
}

/// rmcp's credentials, as JSON under the connector's `oauth` secret.
///
/// A sign-in writes whatever it gets. A session (`known` set) only changes
/// the stored credentials while they are still the ones it knows, so a
/// session older than a sign-in or a sign-out never undoes it.
struct SecretStore {
    secrets: Arc<dyn Secrets>,
    key: String,
    known: Option<Known>,
}

fn store_error(e: SecretError) -> AuthError {
    AuthError::CredentialStoreError(e.0)
}

impl SecretStore {
    /// Whether the stored credentials are still the ones this session knows.
    fn still_known(&self, known: &Known) -> Result<bool, AuthError> {
        let current = self.secrets.get(&self.key).map_err(store_error)?;
        Ok(current.is_some() && current.as_deref().map(fingerprint) == known_now(known))
    }
}

#[async_trait::async_trait]
impl CredentialStore for SecretStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let stored = self.secrets.get(&self.key).map_err(store_error)?;
        if let (Some(known), Some(json)) = (&self.known, &stored) {
            let mut known = known.lock().unwrap_or_else(|e| e.into_inner());
            known.get_or_insert_with(|| fingerprint(json));
        }
        // Credentials that cannot be read are none: the person signs in again.
        Ok(stored.and_then(|json| serde_json::from_str(&json).ok()))
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let json = serde_json::to_string(&credentials).map_err(|_| {
            AuthError::CredentialStoreError("the credentials could not be encoded".into())
        })?;
        let _lock = credentials_lock();
        if let Some(known) = &self.known {
            if !self.still_known(known)? {
                return Err(AuthError::CredentialStoreError(
                    "the connector was signed out or signed in again meanwhile".into(),
                ));
            }
            set_known(known, fingerprint(&json));
        }
        self.secrets.put(&self.key, &json).map_err(store_error)
    }

    async fn clear(&self) -> Result<(), AuthError> {
        let _lock = credentials_lock();
        if let Some(known) = &self.known {
            if !self.still_known(known)? {
                return Ok(());
            }
        }
        self.secrets.delete(&self.key).map_err(store_error)
    }
}

/// An authorization manager for `url` whose credentials live in `store`.
async fn oauth_manager(url: &Url, store: SecretStore) -> Result<AuthorizationManager, AuthError> {
    let mut manager = AuthorizationManager::new(url.as_str()).await?;
    manager.set_credential_store(store);
    Ok(manager)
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
        RemoteAuth::OAuth { .. } => {
            let _lock = credentials_lock();
            secrets.delete(&oauth_key(connector))
        }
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
    faults: Faults,
}

/// The shared connection to a remote connector's server.
pub(crate) fn upstream(
    name: &str,
    url: Url,
    auth: RemoteAuth,
    host: &Host,
    options: ProxyOptions,
    faults: Faults,
) -> Upstream {
    let remote = Remote {
        name: name.to_string(),
        url,
        auth,
        secrets: Arc::clone(&host.secrets),
        app_name: host.app_name.clone(),
        options,
        faults,
    };
    Upstream::new(name, Box::new(remote), host.dir.clone(), options)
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

    /// An authorization manager restored from the stored credentials;
    /// none stored is "sign in first", answered without sending anything.
    async fn manager(&self, known: &Known) -> Result<AuthorizationManager, ErrorData> {
        match signed_in(self.secrets.as_ref(), &self.name) {
            Ok(true) => {}
            Ok(false) => return Err(self.sign_in_first()),
            Err(e) => return Err(self.error(format!("the secret store failed: {e}"))),
        }
        let store = SecretStore {
            secrets: Arc::clone(&self.secrets),
            key: oauth_key(&self.name),
            known: Some(Arc::clone(known)),
        };
        let mut manager = oauth_manager(&self.url, store)
            .await
            .map_err(|e| self.error(describe(&e)))?;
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
        credentials: Sent,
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
            Ok(Err(e)) if e.is_authorization_required() => Err(credentials.forget_refused()),
            Ok(Err(e)) => Err(self.error(format!("the server did not speak MCP: {e}"))),
            Ok(Ok(service)) => Ok(Session {
                service,
                credentials: Some(Box::new(credentials)),
            }),
        }
    }

    async fn connect(&self) -> Result<Session, ErrorData> {
        let http = reqwest::Client::new();
        let sent = Sent {
            remote: self.clone(),
            known: Arc::default(),
        };
        match &self.auth {
            RemoteAuth::None => self.serve(http, self.config(), sent).await,
            RemoteAuth::Header { name } => {
                let config = self.config().custom_headers(self.header(name)?);
                self.serve(http, config, sent).await
            }
            RemoteAuth::OAuth { .. } => {
                let client = AuthClient::new(http, self.manager(&sent.known).await?);
                self.serve(client, self.config(), sent).await
            }
        }
    }
}

impl Connect for Remote {
    fn open(&self) -> BoxFuture<'_, Result<Session, ErrorData>> {
        Box::pin(self.connect())
    }
}

/// The credentials one session sent.
struct Sent {
    remote: Remote,
    /// For OAuth: the stored credentials the session started from.
    known: Known,
}

impl Sent {
    /// rmcp has already refreshed a refused OAuth token once: the stored
    /// credentials are of no more use and are removed, unless they are no
    /// longer the ones this session used (a newer sign-in, or a sign-out).
    fn forget_refused_oauth(&self) -> ErrorData {
        let remote = &self.remote;
        let key = oauth_key(&remote.name);
        let _lock = credentials_lock();
        let current = match remote.secrets.get(&key) {
            Ok(current) => current,
            Err(e) => return remote.error(format!("the secret store failed: {e}")),
        };
        let Some(current) = current else {
            return remote.sign_in_first();
        };
        if Some(fingerprint(&current)) != known_now(&self.known) {
            return remote.error("the server refused the credentials this call used; the connector was signed in again since, so try again");
        }
        match remote.secrets.delete(&key) {
            Ok(()) => remote.sign_in_first(),
            Err(e) => {
                let why = format!("the refused credentials could not be removed: {e}");
                remote
                    .faults
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(remote.name.clone(), why.clone());
                remote.error(why)
            }
        }
    }
}

impl Credentials for Sent {
    fn forget_refused(&self) -> ErrorData {
        let remote = &self.remote;
        match &remote.auth {
            RemoteAuth::OAuth { .. } => self.forget_refused_oauth(),
            RemoteAuth::Header { name } => {
                remote.error(format!("the server refused the value of the header {name}"))
            }
            RemoteAuth::None => {
                remote.error("the server asks for credentials this connector has none of")
            }
        }
    }
}

/// Where an address points, without its path or query: a host and port
/// say where a failure happened but can never hold a token or a code.
fn place(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!(" ({host}:{port})"),
        (Some(host), None) => format!(" ({host})"),
        _ => String::new(),
    }
}

/// An rmcp authorization error in words that cannot hold a token: answers
/// from the token and registration endpoints are never repeated, only an
/// HTTP status and the host they came from.
fn describe(e: &AuthError) -> String {
    match e {
        AuthError::CredentialStoreError(m) => format!("the secret store failed: {m}"),
        AuthError::NoAuthorizationSupport => "the server does not say how to sign in".into(),
        AuthError::PkceUnsupported => {
            "the server does not offer a secure sign-in (PKCE with S256)".into()
        }
        AuthError::RegistrationFailed(_) => "the server did not register this app".into(),
        AuthError::TokenExchangeFailed(_) => "the server did not accept the sign-in".into(),
        AuthError::DiscoveryRequestFailed { url, .. }
        | AuthError::ProtectedResourceMetadataInvalid { url, .. } => {
            format!(
                "the server's sign-in details could not be read{}",
                place(url)
            )
        }
        AuthError::AuthorizationServersUnavailable {
            resource_metadata_url,
            ..
        } => format!(
            "the server's sign-in details could not be read{}",
            place(resource_metadata_url)
        ),
        AuthError::MetadataError(_) => "the server's sign-in details could not be read".into(),
        AuthError::HttpError(e) => {
            let at = e.url().map(place).unwrap_or_default();
            match e.status() {
                Some(status) => format!("the server answered HTTP {}{at}", status.as_u16()),
                None if e.is_timeout() => format!("the server did not answer in time{at}"),
                None => format!("the server could not be reached{at}"),
            }
        }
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

    let store = SecretStore {
        secrets,
        key: oauth_key(connector),
        known: None,
    };
    let mut manager = oauth_manager(url, store).await.map_err(|e| describe(&e))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::MemorySecrets;

    fn credentials(client: &str) -> StoredCredentials {
        serde_json::from_value(serde_json::json!({
            "client_id": client,
            "token_response": null,
            "granted_scopes": [],
        }))
        .unwrap()
    }

    fn session_store(secrets: &Arc<MemorySecrets>) -> SecretStore {
        SecretStore {
            secrets: Arc::clone(secrets) as Arc<dyn Secrets>,
            key: "k".into(),
            known: Some(Known::default()),
        }
    }

    #[tokio::test]
    async fn a_session_never_saves_over_a_sign_out() {
        let secrets = Arc::new(MemorySecrets::new());
        secrets
            .put("k", &serde_json::to_string(&credentials("a")).unwrap())
            .unwrap();
        let store = session_store(&secrets);
        store.load().await.unwrap();
        // Signed out while the session refreshes.
        secrets.delete("k").unwrap();
        assert!(store.save(credentials("refreshed")).await.is_err());
        assert_eq!(secrets.get("k").unwrap(), None);
    }

    #[tokio::test]
    async fn a_session_never_touches_credentials_from_a_newer_sign_in() {
        let secrets = Arc::new(MemorySecrets::new());
        secrets
            .put("k", &serde_json::to_string(&credentials("a")).unwrap())
            .unwrap();
        let store = session_store(&secrets);
        store.load().await.unwrap();
        let newer = serde_json::to_string(&credentials("b")).unwrap();
        secrets.put("k", &newer).unwrap();
        // A later load does not make the newer credentials this session's.
        store.load().await.unwrap();
        assert!(store.save(credentials("refreshed")).await.is_err());
        store.clear().await.unwrap();
        assert_eq!(secrets.get("k").unwrap().as_deref(), Some(newer.as_str()));
    }

    #[tokio::test]
    async fn a_session_keeps_saving_its_own_refreshes() {
        let secrets = Arc::new(MemorySecrets::new());
        secrets
            .put("k", &serde_json::to_string(&credentials("a")).unwrap())
            .unwrap();
        let store = session_store(&secrets);
        store.load().await.unwrap();
        store.save(credentials("one")).await.unwrap();
        store.save(credentials("two")).await.unwrap();
        assert!(secrets.get("k").unwrap().unwrap().contains("two"));
        store.clear().await.unwrap();
        assert_eq!(secrets.get("k").unwrap(), None);
    }

    /// A loopback server that answers every request with `status`.
    async fn answering(status: u16) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf).await;
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn descriptions_keep_the_status_and_host_but_never_the_query() {
        let base = answering(503).await;
        let e = reqwest::get(format!("{base}/token?code=sekret-code"))
            .await
            .unwrap()
            .error_for_status()
            .unwrap_err();
        let text = describe(&AuthError::HttpError(e));
        assert!(text.contains("HTTP 503"), "{text}");
        assert!(text.contains("127.0.0.1"), "{text}");
        assert!(!text.contains("sekret-code"), "{text}");

        let e = AuthError::AuthorizationServersUnavailable {
            resource_metadata_url: Url::parse("https://mcp.example.com/.well-known/x?t=sekret")
                .unwrap(),
            authorization_servers: vec!["https://auth.example.com".into()],
        };
        let text = describe(&e);
        assert!(text.contains("mcp.example.com"), "{text}");
        assert!(!text.contains("sekret"), "{text}");
    }
}
