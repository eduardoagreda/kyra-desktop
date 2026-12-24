//! A remote connector: an MCP server reached over streamable HTTP, with no
//! credentials, a header whose value the person pasted, or OAuth.
//!
//! OAuth uses rmcp's `AuthorizationManager` with its credentials kept behind
//! the host's `Secrets`. Only `sign_in`, asked for by the person in the host
//! app, opens a browser; a call never does.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::future::BoxFuture;
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::model::ClientJsonRpcMessage;
use rmcp::model::ErrorData;
use rmcp::service::{ClientInitializeError, ServiceError};
use rmcp::transport::auth::{
    AuthClient, AuthError, AuthorizationManager, AuthorizationRequest, AuthorizationSession,
    CredentialStore, StoredCredentials,
};
use rmcp::transport::common::client_side_sse::BoxedSseResponse;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClient, StreamableHttpClientTransportConfig, StreamableHttpError,
    StreamableHttpPostResponse, StreamableHttpResponseLimits,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::ServiceExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use url::Url;

use crate::catalog::Catalog;
use crate::host::{secret_key, Host, SecretError, Secrets};
use crate::kind::{Kinded, ProblemKind};
use crate::preview::{Masker, MIN_CHARS};
use crate::proxy::{ConnectorState, ProxyOptions};
use crate::settings::{query_of, RemoteAuth};
use crate::upstream::{Connect, Credentials, Life, Listener, Refusal, Session, Upstream, REPLACED};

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

/// Where the query of a connector's address lives.
fn query_key(connector: &str) -> String {
    secret_key(connector, "query")
}

/// Why a connector whose address had a query cannot be used without it.
const NO_QUERY: &str = "the query of its address is not set";

/// The query to connect to `url` with: the stored one of a connector marked
/// as having one, else the address's own, if a conversion left it there.
fn query(
    secrets: &dyn Secrets,
    connector: &str,
    url: &Url,
    query_secret: bool,
) -> Result<Option<String>, Kinded<String>> {
    if !query_secret {
        return Ok(query_of(url).map(str::to_string));
    }
    match secrets.get(&query_key(connector)) {
        Ok(Some(query)) => Ok(Some(query)),
        Ok(None) => Err(Kinded::new(NO_QUERY.into(), ProblemKind::SecretMissing)),
        Err(e) => Err(Kinded::new(
            format!("the secret store failed: {e}"),
            ProblemKind::SecretStore,
        )),
    }
}

/// The address to connect to: `url` with its query put back.
pub(crate) fn full_address(
    secrets: &dyn Secrets,
    connector: &str,
    url: &Url,
    query_secret: bool,
) -> Result<Url, Kinded<String>> {
    let mut full = url.clone();
    if let Some(query) = query(secrets, connector, url, query_secret)? {
        full.set_query(Some(&query));
    }
    Ok(full)
}

/// What of a query is secret: all of it, and each parameter's value of
/// [`MIN_CHARS`] or more, as written and as a server reads it.
pub(crate) fn query_values(query: &str) -> Vec<String> {
    let mut values = Vec::new();
    for pair in query.split('&') {
        let (name, value) = match pair.split_once('=') {
            Some((_, value)) => (false, value),
            None => (true, pair),
        };
        values.push(value.to_string());
        values.extend(
            url::form_urlencoded::parse(pair.as_bytes())
                .map(|(k, v)| if name { k } else { v }.into_owned()),
        );
    }
    values.retain(|v| v.chars().count() >= MIN_CHARS);
    values.push(query.to_string());
    values
}

/// What a call to a connector that is not signed in answers.
pub(crate) fn sign_in_first(connector: &str, app_name: &str) -> String {
    format!("{connector}: sign in first, in {app_name}'s connectors")
}

/// Problems a connector has until it is signed in or out again, by name.
pub(crate) type Faults = Arc<Mutex<HashMap<String, String>>>;

/// One lock per stored credentials key, held while they are compared and
/// then changed, so a check and the change it allows are one step for this
/// process. Each connector has its own: a slow secret store for one never
/// holds up another. Taken only on a blocking thread or in the host's own
/// synchronous calls, never across an `.await`.
fn credentials_lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: std::sync::LazyLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> =
        std::sync::LazyLock::new(Mutex::default);
    let mut locks = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    Arc::clone(locks.entry(key.to_string()).or_default())
}

/// Runs `work` with `key`'s credentials lock held.
fn locked<T>(key: &str, work: impl FnOnce() -> T) -> T {
    let lock = credentials_lock(key);
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    work()
}

/// Runs secret-store work on a blocking thread: a store such as a keychain
/// may take its time, and the async threads keep serving meanwhile.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, AuthError> + Send + 'static,
) -> Result<T, AuthError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| AuthError::CredentialStoreError("the secret store stopped".into()))?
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
    /// Of the connector the credentials are for.
    life: Life,
}

fn store_error(e: SecretError) -> AuthError {
    AuthError::CredentialStoreError(e.0)
}

/// Whether the stored credentials under `key` are still the ones `known`.
fn still_known(secrets: &dyn Secrets, key: &str, known: &Known) -> Result<bool, AuthError> {
    let current = secrets.get(key).map_err(store_error)?;
    Ok(current.is_some() && current.as_deref().map(fingerprint) == known_now(known))
}

#[async_trait::async_trait]
impl CredentialStore for SecretStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let (secrets, key) = (Arc::clone(&self.secrets), self.key.clone());
        let life = self.life.clone();
        let stored = blocking(move || {
            let stored = secrets.get(&key).map_err(store_error)?;
            // Looked at after reading: see `Life`.
            Ok(stored.filter(|_| !life.over()))
        })
        .await?;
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
        let (secrets, key, known) = (
            Arc::clone(&self.secrets),
            self.key.clone(),
            self.known.clone(),
        );
        let life = self.life.clone();
        blocking(move || {
            locked(&key, || {
                // Under the lock a removal takes to delete: what is put here
                // for a connector still there, the removal deletes.
                if life.over() {
                    return Err(AuthError::CredentialStoreError(REPLACED.into()));
                }
                if let Some(known) = &known {
                    if !still_known(secrets.as_ref(), &key, known)? {
                        return Err(AuthError::CredentialStoreError(
                            "the connector was signed out or signed in again meanwhile".into(),
                        ));
                    }
                    set_known(known, fingerprint(&json));
                }
                secrets.put(&key, &json).map_err(store_error)
            })
        })
        .await
    }

    async fn clear(&self) -> Result<(), AuthError> {
        let (secrets, key, known) = (
            Arc::clone(&self.secrets),
            self.key.clone(),
            self.known.clone(),
        );
        let life = self.life.clone();
        blocking(move || {
            locked(&key, || {
                if life.over() {
                    return Ok(());
                }
                if let Some(known) = &known {
                    if !still_known(secrets.as_ref(), &key, known)? {
                        return Ok(());
                    }
                }
                secrets.delete(&key).map_err(store_error)
            })
        })
        .await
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

/// The values of a remote connector's secrets that are stored, for masking:
/// its header's value, or its OAuth access and refresh tokens.
pub(crate) fn secret_values(
    secrets: &dyn Secrets,
    connector: &str,
    auth: &RemoteAuth,
) -> Result<Vec<String>, SecretError> {
    Ok(match auth {
        RemoteAuth::None => Vec::new(),
        RemoteAuth::Header { .. } => secrets.get(&header_key(connector))?.into_iter().collect(),
        RemoteAuth::OAuth { .. } => {
            let stored = secrets.get(&oauth_key(connector))?;
            let json: Option<serde_json::Value> =
                stored.and_then(|s| serde_json::from_str(&s).ok());
            let token = json.as_ref().map(|j| &j["token_response"]);
            ["access_token", "refresh_token"]
                .iter()
                .filter_map(|k| token?.get(k)?.as_str().map(str::to_string))
                .collect()
        }
    })
}

/// What of a header's value is secret on its own: the credential after its
/// scheme, as in `Bearer <token>`, and for `Basic` the `user:password` it
/// encodes and the password. A server may repeat any of them alone.
pub(crate) fn header_credentials(value: &str) -> Vec<String> {
    let Some((scheme, credential)) = value.trim().split_once(' ') else {
        return Vec::new();
    };
    let credential = credential.trim_start();
    let mut values = vec![credential.to_string()];
    if scheme.eq_ignore_ascii_case("basic") {
        let decoded = STANDARD.decode(credential).ok();
        if let Some(pair) = decoded.and_then(|bytes| String::from_utf8(bytes).ok()) {
            values.extend(pair.split_once(':').map(|(_, password)| password.into()));
            values.push(pair);
        }
    }
    values
}

/// The values of the query of a connector's address, for masking: the stored
/// one, or the one a conversion left in the address.
pub(crate) fn query_secret_values(
    secrets: &dyn Secrets,
    connector: &str,
    url: &Url,
    query_secret: bool,
) -> Result<Vec<String>, SecretError> {
    let query = if query_secret {
        secrets.get(&query_key(connector))?
    } else {
        query_of(url).map(str::to_string)
    };
    Ok(query.iter().flat_map(|q| query_values(q)).collect())
}

/// The header a connector sends, marked sensitive, or why it cannot be
/// sent. The reason names the header, never its value.
fn header_pair(name: &str, value: &str) -> Result<(HeaderName, HeaderValue), String> {
    let header = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| format!("{name} is not a valid header name"))?;
    let mut value = HeaderValue::from_str(value)
        .map_err(|_| format!("the value of the header {name} is not valid"))?;
    value.set_sensitive(true);
    Ok((header, value))
}

/// As many redirects as reqwest's own default policy follows.
const MAX_REDIRECTS: usize = 10;

/// What a redirect to another origin fails with.
const ELSEWHERE: &str = "the server redirected to another origin";

/// Every remote connector follows a redirect only within the origin it
/// started from: what it sends (a pasted header, an OAuth token, the call
/// itself) never reaches another server, whatever reqwest would strip on
/// its own. A redirect elsewhere fails the request and sets `elsewhere`,
/// since the transport's error does not carry the reason.
fn redirects_within_origin(elsewhere: Arc<AtomicBool>) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        let first = attempt.previous().first().map(Url::origin);
        if attempt.previous().len() > MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else if first == Some(attempt.url().origin()) {
            attempt.follow()
        } else {
            elsewhere.store(true, Ordering::SeqCst);
            attempt.error(ELSEWHERE)
        }
    })
}

/// A remote connector's state, from what the secrets hold, and the kind of
/// what keeps it from being used. Nothing is sent.
pub(crate) fn state(
    secrets: &dyn Secrets,
    connector: &str,
    auth: &RemoteAuth,
    query_secret: bool,
) -> (ConnectorState, Option<ProblemKind>) {
    let problem = |why: String, kind| (ConnectorState::Problem(why), Some(kind));
    let store_failed = |e: SecretError| {
        problem(
            format!("the secret store failed: {e}"),
            ProblemKind::SecretStore,
        )
    };
    let missing = |why: String| problem(why, ProblemKind::SecretMissing);
    let ready = (ConnectorState::Ready, None);
    if query_secret {
        match secrets.get(&query_key(connector)) {
            Ok(Some(_)) => {}
            Ok(None) => return missing(NO_QUERY.into()),
            Err(e) => return store_failed(e),
        }
    }
    match auth {
        RemoteAuth::None => ready,
        RemoteAuth::Header { name } => match secrets.get(&header_key(connector)) {
            Ok(Some(value)) => match header_pair(name, &value) {
                Ok(_) => ready,
                Err(why) => missing(why),
            },
            Ok(None) => missing(format!("the value of the header {name} is not set")),
            Err(e) => store_failed(e),
        },
        RemoteAuth::OAuth { .. } => match signed_in(secrets, connector) {
            Ok(true) => ready,
            Ok(false) => (ConnectorState::NeedsSignIn, Some(ProblemKind::NeedsSignIn)),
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
            let key = oauth_key(connector);
            locked(&key, || secrets.delete(&key))
        }
    }
}

/// Forgets every secret a remote connector may hold, whichever way it
/// signs in now: its header's value, its OAuth credentials and the query of
/// its address.
pub(crate) fn forget_all(secrets: &dyn Secrets, connector: &str) -> Result<(), SecretError> {
    let header = secrets.delete(&header_key(connector));
    let key = oauth_key(connector);
    let oauth = locked(&key, || secrets.delete(&key));
    let query = secrets.delete(&query_key(connector));
    header.and(oauth).and(query)
}

/// reqwest as rmcp uses it, adding the connector's query to each request and
/// taking the address out of its errors. rmcp is given the address without the
/// query, so nothing it says or logs can hold it.
#[derive(Clone)]
struct Http {
    client: reqwest::Client,
    query: Option<Arc<str>>,
}

type HttpError = StreamableHttpError<reqwest::Error>;

/// An error of the transport without the address, and without what a server
/// wrote in it: rmcp logs these errors, and a server may repeat what it was
/// sent.
fn scrubbed(e: HttpError) -> HttpError {
    match e {
        StreamableHttpError::Client(e) => StreamableHttpError::Client(e.without_url()),
        StreamableHttpError::UnexpectedServerResponse(said) => {
            let kept = status_named(&said)
                .map_or_else(|| "not an MCP answer".into(), |s| format!("HTTP {s}"));
            StreamableHttpError::UnexpectedServerResponse(kept.into())
        }
        StreamableHttpError::UnexpectedContentType(_) => {
            StreamableHttpError::UnexpectedContentType(None)
        }
        other => other,
    }
}

/// The HTTP status a request on an open session failed with.
pub(crate) fn http_status(e: &ServiceError) -> Option<u16> {
    let ServiceError::TransportSend(e) = e else {
        return None;
    };
    match e.error.downcast_ref::<HttpError>()? {
        StreamableHttpError::HttpStatus(e) => Some(e.status),
        StreamableHttpError::InsufficientScope(_) => Some(403),
        StreamableHttpError::UnexpectedServerResponse(said) => status_named(said),
        _ => None,
    }
}

/// What a failure with an HTTP status is: 401 and 403 refuse the credentials.
pub(crate) fn status_kind(status: u16) -> ProblemKind {
    match status {
        401 | 403 => ProblemKind::CredentialsRefused,
        _ => ProblemKind::ServerUnreachable,
    }
}

impl Http {
    fn address(&self, uri: Arc<str>) -> Arc<str> {
        let Some(query) = &self.query else {
            return uri;
        };
        match Url::parse(&uri) {
            Ok(mut url) => {
                url.set_query(Some(query));
                url.as_str().into()
            }
            Err(_) => uri,
        }
    }
}

impl StreamableHttpClient for Http {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, HttpError> {
        let uri = self.address(uri);
        self.client
            .post_message(uri, message, session_id, auth_header, custom_headers)
            .await
            .map_err(scrubbed)
    }

    async fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<StreamableHttpPostResponse, HttpError> {
        let uri = self.address(uri);
        self.client
            .post_message_with_max_sse_event_size(
                uri,
                message,
                session_id,
                auth_header,
                custom_headers,
                max_sse_event_size,
            )
            .await
            .map_err(scrubbed)
    }

    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        limits: StreamableHttpResponseLimits,
    ) -> Result<StreamableHttpPostResponse, HttpError> {
        let uri = self.address(uri);
        self.client
            .post_message_with_response_limits(
                uri,
                message,
                session_id,
                auth_header,
                custom_headers,
                limits,
            )
            .await
            .map_err(scrubbed)
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), HttpError> {
        let uri = self.address(uri);
        self.client
            .delete_session(uri, session_id, auth_header, custom_headers)
            .await
            .map_err(scrubbed)
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxedSseResponse, HttpError> {
        let uri = self.address(uri);
        self.client
            .get_stream(uri, session_id, last_event_id, auth_header, custom_headers)
            .await
            .map_err(scrubbed)
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<BoxedSseResponse, HttpError> {
        let uri = self.address(uri);
        self.client
            .get_stream_with_max_sse_event_size(
                uri,
                session_id,
                last_event_id,
                auth_header,
                custom_headers,
                max_sse_event_size,
            )
            .await
            .map_err(scrubbed)
    }
}

#[derive(Clone)]
struct Remote {
    name: String,
    /// The stored address: without the query, when that is a secret.
    url: Url,
    query_secret: bool,
    auth: RemoteAuth,
    secrets: Arc<dyn Secrets>,
    app_name: String,
    options: ProxyOptions,
    faults: Faults,
    /// Set once the connector is forgotten: work still running then
    /// records no fault.
    retired: Arc<AtomicBool>,
    life: Life,
}

/// The shared connection to a remote connector's server. Once `retired`
/// is set, it no longer records in `faults`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn upstream(
    name: &str,
    url: Url,
    auth: RemoteAuth,
    query_secret: bool,
    host: &Host,
    catalog: Catalog,
    options: ProxyOptions,
    faults: Faults,
    retired: Arc<AtomicBool>,
    life: Life,
) -> Upstream {
    let remote = Remote {
        name: name.to_string(),
        url,
        query_secret,
        auth,
        secrets: Arc::clone(&host.secrets),
        app_name: host.app_name.clone(),
        options,
        faults,
        retired,
        life,
    };
    Upstream::new(name, Box::new(remote), catalog, options)
}

impl Remote {
    fn error(&self, what: impl std::fmt::Display, kind: ProblemKind) -> Refusal {
        let error = ErrorData::internal_error(format!("{}: {what}", self.name), None);
        Kinded::new(error, kind)
    }

    fn store_failed(&self, e: impl std::fmt::Display) -> Refusal {
        let why = format!("the secret store failed: {e}");
        self.error(why, ProblemKind::SecretStore)
    }

    /// An rmcp error of the sign-in a session is opened with.
    fn auth_failed(&self, e: &AuthError) -> Refusal {
        let kind = match e {
            AuthError::CredentialStoreError(_) => ProblemKind::SecretStore,
            _ => ProblemKind::ServerUnreachable,
        };
        self.error(describe(e), kind)
    }

    /// Called after reading a secret: one read for a connector that is over
    /// may be the next one's, and is not sent.
    fn still_there(&self) -> Result<(), Refusal> {
        if self.life.over() {
            return Err(self.error(REPLACED, ProblemKind::ConnectorChanged));
        }
        Ok(())
    }

    fn sign_in_first(&self) -> Refusal {
        let why = sign_in_first(&self.name, &self.app_name);
        Kinded::new(
            ErrorData::invalid_request(why, None),
            ProblemKind::NeedsSignIn,
        )
    }

    /// What the transport is given: the address without its query.
    fn config(&self) -> StreamableHttpClientTransportConfig {
        let mut url = self.url.clone();
        if query_of(&url).is_some() {
            url.set_query(None);
        }
        StreamableHttpClientTransportConfig::with_uri(url.as_str())
    }

    /// The header holding the pasted value, marked sensitive.
    fn header(&self, name: &str) -> Result<HashMap<HeaderName, HeaderValue>, Refusal> {
        let value = match self.secrets.get(&header_key(&self.name)) {
            Ok(Some(v)) => v,
            Ok(None) => {
                let why = format!("the value of the header {name} is not set");
                return Err(self.error(why, ProblemKind::SecretMissing));
            }
            Err(e) => return Err(self.store_failed(e)),
        };
        self.still_there()?;
        let (header, value) =
            header_pair(name, &value).map_err(|why| self.error(why, ProblemKind::SecretMissing))?;
        Ok(HashMap::from([(header, value)]))
    }

    /// An authorization manager restored from the stored credentials;
    /// none stored is "sign in first", answered without sending anything.
    async fn manager(&self, address: &Url, known: &Known) -> Result<AuthorizationManager, Refusal> {
        match signed_in(self.secrets.as_ref(), &self.name) {
            Ok(true) => {}
            Ok(false) => return Err(self.sign_in_first()),
            Err(e) => return Err(self.store_failed(e)),
        }
        let store = SecretStore {
            secrets: Arc::clone(&self.secrets),
            key: oauth_key(&self.name),
            known: Some(Arc::clone(known)),
            life: self.life.clone(),
        };
        let mut manager = oauth_manager(address, store)
            .await
            .map_err(|e| self.auth_failed(&e))?;
        match manager.initialize_from_store().await {
            Ok(true) => Ok(manager),
            Ok(false) => Err(self.sign_in_first()),
            Err(e) => Err(self.auth_failed(&e)),
        }
    }

    async fn serve<C>(
        &self,
        client: C,
        config: StreamableHttpClientTransportConfig,
        credentials: Sent,
        elsewhere: &AtomicBool,
        listener: Listener,
    ) -> Result<Session, Refusal>
    where
        C: StreamableHttpClient + Send + Sync + 'static,
    {
        let transport = StreamableHttpClientTransport::with_client(client, config);
        match tokio::time::timeout(self.options.start_timeout, listener.serve(transport)).await {
            Err(_) => Err(self.error(
                format!(
                    "the server did not answer within {:?} of connecting",
                    self.options.start_timeout
                ),
                ProblemKind::ServerDidNotAnswer,
            )),
            Ok(Err(e)) if e.is_authorization_required() => Err(credentials.forget_refused().await),
            Ok(Err(_)) if elsewhere.load(Ordering::SeqCst) => {
                Err(self.error(ELSEWHERE, ProblemKind::ServerUnreachable))
            }
            Ok(Err(e)) => Err(self.not_connected(&e, &credentials)),
            Ok(Ok(service)) => Ok(Session {
                service,
                credentials: Some(Box::new(credentials)),
            }),
        }
    }

    /// Why no session opened, in words of this crate: the library's error may
    /// repeat the address or what the server answered, so it is never passed
    /// on. Only the server's own MCP error is, masked like any other.
    fn not_connected(&self, e: &ClientInitializeError, sent: &Sent) -> Refusal {
        let at = place(&self.url);
        let not_mcp = || format!("the server answered something that is not MCP{at}");
        let status = |status: u16| format!("the server answered HTTP {status}{at}");
        let refused = |code: u16| (status(code), status_kind(code));
        let unreachable = ProblemKind::ServerUnreachable;
        let (why, kind) = match e {
            ClientInitializeError::LegacyFallbackFailed { fallback, .. } => {
                return self.not_connected(fallback, sent)
            }
            ClientInitializeError::JsonRpcError(said) => {
                let why = format!("the server refused to start a session: {}", said.message);
                let refusal = self.error(why, ProblemKind::SessionRefused);
                return Kinded::new(sent.masked(refusal.error), refusal.kind);
            }
            ClientInitializeError::TransportError { error, .. } => {
                match error.error.downcast_ref::<HttpError>() {
                    Some(StreamableHttpError::Client(e)) if e.is_redirect() => (
                        format!("the server redirected too many times{at}"),
                        unreachable,
                    ),
                    Some(StreamableHttpError::Client(e)) => (http_failure(e, &at), unreachable),
                    Some(StreamableHttpError::HttpStatus(e)) => refused(e.status),
                    Some(StreamableHttpError::InsufficientScope(_)) => {
                        (status(403), ProblemKind::CredentialsRefused)
                    }
                    Some(StreamableHttpError::UnexpectedServerResponse(said)) => {
                        status_named(said).map_or_else(|| (not_mcp(), ProblemKind::NotMcp), refused)
                    }
                    Some(StreamableHttpError::Auth(e)) => return self.auth_failed(e),
                    _ => (not_mcp(), ProblemKind::NotMcp),
                }
            }
            _ => (not_mcp(), ProblemKind::NotMcp),
        };
        self.error(why, kind)
    }

    async fn connect(&self, listener: Listener) -> Result<Session, Refusal> {
        // A connection that cannot even be made fails within the start
        // timeout. A whole request is not bounded here: the session's event
        // stream stays open; each call and start is bounded by its own timeout.
        // Without its query a connector is not connected to at all.
        let query = query(
            self.secrets.as_ref(),
            &self.name,
            &self.url,
            self.query_secret,
        )
        .map_err(|why| self.error(why.error, why.kind))?;
        self.still_there()?;
        let mut address = self.url.clone();
        if let Some(query) = &query {
            address.set_query(Some(query));
        }
        let elsewhere = Arc::new(AtomicBool::new(false));
        let client = reqwest::Client::builder()
            .connect_timeout(self.options.start_timeout)
            .redirect(redirects_within_origin(Arc::clone(&elsewhere)))
            .build()
            .map_err(|e| {
                let why = format!("the HTTP client could not be built: {e}");
                self.error(why, ProblemKind::ServerUnreachable)
            })?;
        let sent = Sent {
            remote: self.clone(),
            known: Arc::default(),
            query: query.iter().flat_map(|q| query_values(q)).collect(),
        };
        let http = Http {
            client,
            query: query.map(Into::into),
        };
        match &self.auth {
            RemoteAuth::None => {
                let config = self.config();
                self.serve(http, config, sent, &elsewhere, listener).await
            }
            RemoteAuth::Header { name } => {
                let config = self.config().custom_headers(self.header(name)?);
                self.serve(http, config, sent, &elsewhere, listener).await
            }
            RemoteAuth::OAuth { .. } => {
                // Discovery happens here, before the session opens.
                let manager = tokio::time::timeout(
                    self.options.start_timeout,
                    self.manager(&address, &sent.known),
                )
                .await
                .map_err(|_| {
                    self.error(
                        format!(
                            "the server's sign-in details did not come within {}",
                            in_words(self.options.start_timeout)
                        ),
                        ProblemKind::ServerDidNotAnswer,
                    )
                })??;
                let client = AuthClient::new(http, manager);
                let config = self.config();
                self.serve(client, config, sent, &elsewhere, listener).await
            }
        }
    }
}

impl Connect for Remote {
    fn open(&self, listener: Listener) -> BoxFuture<'_, Result<Session, Refusal>> {
        Box::pin(self.connect(listener))
    }
}

/// The credentials one session sent.
struct Sent {
    remote: Remote,
    /// For OAuth: the stored credentials the session started from.
    known: Known,
    /// The values of the query sent, which a server's error may repeat.
    query: Vec<String>,
}

/// rmcp has already refreshed a refused OAuth token once: the stored
/// credentials are of no more use and are removed, unless they are no
/// longer the ones the session used (`known`: a newer sign-in, or a
/// sign-out). Blocking: it reads and changes the secret store.
fn forget_refused_oauth(remote: &Remote, known: &Known) -> Refusal {
    let key = oauth_key(&remote.name);
    locked(&key, || {
        if remote.life.over() {
            return remote.error(REPLACED, ProblemKind::ConnectorChanged);
        }
        let current = match remote.secrets.get(&key) {
            Ok(current) => current,
            Err(e) => return remote.store_failed(e),
        };
        let Some(current) = current else {
            return remote.sign_in_first();
        };
        if Some(fingerprint(&current)) != known_now(known) {
            return remote.error("the server refused the credentials this call used; the connector was signed in again since, so try again", ProblemKind::CredentialsRefused);
        }
        match remote.secrets.delete(&key) {
            Ok(()) => remote.sign_in_first(),
            Err(e) => {
                let why = format!("the refused credentials could not be removed: {e}");
                let mut faults = remote.faults.lock().unwrap_or_else(|e| e.into_inner());
                if !remote.retired.load(Ordering::SeqCst) {
                    faults.insert(remote.name.clone(), why.clone());
                }
                remote.error(why, ProblemKind::SecretStore)
            }
        }
    })
}

impl Credentials for Sent {
    fn masked(&self, error: ErrorData) -> ErrorData {
        if self.query.is_empty() {
            return error;
        }
        Masker::new(&self.query).error(error)
    }

    fn rejected(&self, status: u16) -> Refusal {
        let why = format!(
            "the server answered HTTP {status}{}",
            place(&self.remote.url)
        );
        self.remote.error(why, status_kind(status))
    }

    fn forget_refused(&self) -> BoxFuture<'_, Refusal> {
        let remote = &self.remote;
        match &remote.auth {
            RemoteAuth::OAuth { .. } => {
                let (blocking_remote, known) = (remote.clone(), Arc::clone(&self.known));
                Box::pin(async move {
                    tokio::task::spawn_blocking(move || {
                        forget_refused_oauth(&blocking_remote, &known)
                    })
                    .await
                    .unwrap_or_else(|_| {
                        remote.error("the secret store stopped", ProblemKind::SecretStore)
                    })
                })
            }
            RemoteAuth::Header { name } => {
                let why = format!("the server refused the value of the header {name}");
                let e = remote.error(why, ProblemKind::CredentialsRefused);
                Box::pin(async move { e })
            }
            RemoteAuth::None => {
                let why = "the server asks for credentials this connector has none of";
                let e = remote.error(why, ProblemKind::CredentialsRefused);
                Box::pin(async move { e })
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
        AuthError::HttpError(e) => http_failure(e, &e.url().map(place).unwrap_or_default()),
        _ => "the sign-in failed".into(),
    }
}

/// A failed HTTP request: its status, or why there was none.
fn http_failure(e: &reqwest::Error, at: &str) -> String {
    match e.status() {
        Some(status) => format!("the server answered HTTP {}{at}", status.as_u16()),
        None if e.is_timeout() => format!("the server did not answer in time{at}"),
        None => format!("the server could not be reached{at}"),
    }
}

/// The status rmcp names when a server refuses a request without an MCP
/// answer: it says `HTTP 404 Not Found: <body>`. Only the number is read.
fn status_named(said: &str) -> Option<u16> {
    said.strip_prefix("HTTP ")?.get(..3)?.parse().ok()
}

/// `d` in words: "5 minutes", "30 seconds", "200 ms".
pub(crate) fn in_words(d: Duration) -> String {
    let secs = d.as_secs();
    let plural = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if d.subsec_nanos() != 0 || secs == 0 {
        format!("{} ms", d.as_millis())
    } else if secs.is_multiple_of(60) {
        plural(secs / 60, "minute")
    } else {
        plural(secs, "second")
    }
}

/// What kind of failure an authorization error of a sign-in is. rmcp keeps
/// only the text of a registration's or a token exchange's failure, so those
/// two are told apart by the words the libraries put in front of it, never by
/// what the server wrote after them.
fn sign_in_kind(e: &AuthError) -> ProblemKind {
    match e {
        AuthError::CredentialStoreError(_) => ProblemKind::SecretStore,
        AuthError::HttpError(e) => match e.status() {
            Some(status) => status_kind(status.as_u16()),
            None if e.is_timeout() => ProblemKind::ServerDidNotAnswer,
            None => ProblemKind::ServerUnreachable,
        },
        AuthError::DiscoveryRequestFailed { .. } => ProblemKind::ServerUnreachable,
        AuthError::RegistrationFailed(said) => registration_kind(said),
        AuthError::TokenExchangeFailed(said) => exchange_kind(said),
        _ => ProblemKind::SignInFailed,
    }
}

/// The words rmcp and `oauth2` put in front of a failure they keep only as
/// text. A version of either that words them otherwise gives the general kind
/// (`SignInFailed`, `TokenExchangeFailed`), and the tests of each kind fail.
mod said {
    /// rmcp wraps a failed registration's words twice.
    pub const REGISTRATION: &str = "Dynamic registration failed: Registration failed: ";
    /// A registration whose request was not answered.
    pub const NOT_SENT: &str = "HTTP request error: ";
    /// An exchange of the code whose request was not answered.
    pub const NO_ANSWER: &str = "Request failed";
    /// An OAuth error answer to the exchange; its code follows.
    pub const ERROR_ANSWER: &str = "Server returned error response: ";
}

/// What a failed registration is.
fn registration_kind(said: &str) -> ProblemKind {
    let why = said.strip_prefix(said::REGISTRATION);
    match why {
        Some(why) if why.starts_with(said::NOT_SENT) => ProblemKind::ServerUnreachable,
        Some(why) if matches!(status_named(why), Some(401 | 403)) => {
            ProblemKind::CredentialsRefused
        }
        _ => ProblemKind::SignInFailed,
    }
}

/// What a failed exchange of the code is, from `oauth2`'s words for it.
fn exchange_kind(said: &str) -> ProblemKind {
    // No answer came.
    if said == said::NO_ANSWER {
        return ProblemKind::ServerUnreachable;
    }
    // An OAuth error answer begins with its code.
    let code = said
        .strip_prefix(said::ERROR_ANSWER)
        .and_then(|answer| answer.split([':', ' ']).next());
    match code {
        Some("access_denied" | "invalid_client" | "invalid_grant" | "unauthorized_client") => {
            ProblemKind::CredentialsRefused
        }
        _ => ProblemKind::TokenExchangeFailed,
    }
}

/// Why a sign-in did not finish, when no other kind tells it.
fn unfinished(why: impl Into<String>) -> Kinded<String> {
    Kinded::new(why.into(), ProblemKind::SignInFailed)
}

/// One network step of a sign-in, bounded by `within`.
async fn step<T>(
    within: Duration,
    work: impl std::future::Future<Output = Result<T, AuthError>>,
) -> Result<T, Kinded<String>> {
    match tokio::time::timeout(within, work).await {
        Ok(result) => result.map_err(|e| Kinded::new(describe(&e), sign_in_kind(&e))),
        Err(_) => Err(Kinded::new(
            format!(
                "the server did not answer in time (within {})",
                in_words(within)
            ),
            ProblemKind::ServerDidNotAnswer,
        )),
    }
}

/// Signs a connector in: discovers the server's authorization server,
/// registers this app unless a client id is given, opens the person's
/// browser and waits up to [`SIGN_IN_TIMEOUT`] for it to come back to a
/// loopback address. Each network step is bounded by `network`. The
/// browser is told the outcome only once the token exchange is over. The
/// credentials end up in the secrets; the error never holds them.
pub(crate) async fn sign_in(
    connector: &str,
    url: &Url,
    client_id: Option<&str>,
    host: &Host,
    network: Duration,
    life: Life,
) -> Result<(), Kinded<String>> {
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
        unfinished(format!(
            "the sign-in could not listen on this computer: {e}"
        ))
    })?;
    let port = listener
        .local_addr()
        .map_err(|e| {
            unfinished(format!(
                "the sign-in could not listen on this computer: {e}"
            ))
        })?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let app_name = host.app_name.as_str();

    let store = SecretStore {
        secrets: Arc::clone(&host.secrets),
        key: oauth_key(connector),
        known: None,
        life,
    };
    let mut manager = step(network, oauth_manager(url, store)).await?;
    let resolution = step(network, manager.resolve_metadata()).await?;
    manager.set_metadata(resolution.metadata);
    let request = AuthorizationRequest::new(redirect_uri);
    let request = match client_id {
        Some(id) => request.with_preregistered_client(id),
        None => request.with_client_name(app_name),
    };
    let session = step(network, async {
        AuthorizationSession::new(manager, request)
            .await
            .map_err(|(_, e)| e)
    })
    .await?;

    let authorize = Url::parse(session.get_authorization_url())
        .map_err(|_| unfinished("the server's sign-in address is not valid"))?;
    // The server names this address, and the person's computer opens it.
    let web = match authorize.scheme() {
        "https" => true,
        "http" => crate::settings::is_loopback(&authorize),
        _ => false,
    };
    if !web {
        return Err(unfinished(
            "the server's sign-in address is neither https nor on this computer",
        ));
    }
    let state = authorize
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .ok_or_else(|| unfinished("the sign-in address carries no state"))?;
    (host.browser)(&authorize).map_err(|e| {
        let why = format!("the browser could not be opened: {e}");
        Kinded::new(why, ProblemKind::BrowserNotOpened)
    })?;

    let (callback, mut browser) =
        wait_for_callback(listener, &state, app_name, SIGN_IN_TIMEOUT).await?;
    let exchanged = step(
        network,
        session.handle_callback_with_issuer(&callback.code, &state, callback.issuer.as_deref()),
    )
    .await;
    match &exchanged {
        Ok(_) => {
            let done = format!("Signed in. You can close this tab and go back to {app_name}.");
            respond(&mut browser, "200 OK", app_name, &done).await;
        }
        Err(_) => {
            let failed = format!(
                "The sign-in did not finish. Go back to {app_name} to see why and try again."
            );
            respond(&mut browser, "502 Bad Gateway", app_name, &failed).await;
        }
    }
    exchanged.map(|_| ())
}

struct Callback {
    code: String,
    issuer: Option<String>,
}

/// What one request to the listener turned out to be.
enum Arrival {
    /// The callback this sign-in waits for, its browser still waiting for
    /// the outcome.
    Code(Callback, TcpStream),
    /// The real callback, saying the sign-in failed; already answered.
    Failed(Kinded<String>),
    /// Anything else; already answered and ignored.
    Stray,
}

/// Serves the callback listener until the real callback arrives or
/// `within` runs out. Each connection is served on its own task, so an
/// idle one (a browser preconnect) cannot hold up the real callback; a
/// stray request or a failed accept does not end the wait.
async fn wait_for_callback(
    listener: TcpListener,
    state: &str,
    app_name: &str,
    within: Duration,
) -> Result<(Callback, TcpStream), Kinded<String>> {
    let shared = Arc::new((state.to_string(), app_name.to_string()));
    let (tx, mut rx) = mpsc::channel::<Arrival>(1);
    let wait = async {
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else {
                        // A failed accept (too many open files, an aborted
                        // connection) passes; the next one may work.
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    };
                    let tx = tx.clone();
                    let shared = Arc::clone(&shared);
                    tokio::spawn(async move {
                        let arrival = serve_callback(stream, &shared.0, &shared.1).await;
                        let _ = tx.send(arrival).await;
                    });
                }
                Some(arrival) = rx.recv() => match arrival {
                    Arrival::Code(callback, stream) => return Ok((callback, stream)),
                    Arrival::Failed(why) => return Err(why),
                    Arrival::Stray => {}
                },
            }
        }
    };
    tokio::time::timeout(within, wait).await.map_err(|_| {
        let why = format!("the sign-in did not finish within {}", in_words(within));
        Kinded::new(why, ProblemKind::SignInTimedOut)
    })?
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

/// Reads one request. Only the real callback (its state matches) decides
/// anything; every other request is answered and ignored.
async fn serve_callback(mut stream: TcpStream, state: &str, app_name: &str) -> Arrival {
    let target = tokio::time::timeout(CALLBACK_READ_TIMEOUT, read_target(&mut stream))
        .await
        .ok()
        .flatten();
    let Some(url) = target.and_then(|t| Url::parse("http://127.0.0.1/").ok()?.join(&t).ok()) else {
        return Arrival::Stray;
    };
    if url.path() != "/callback" {
        respond(&mut stream, "404 Not Found", app_name, "Not found.").await;
        return Arrival::Stray;
    }
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if param("state").as_deref() != Some(state) {
        let message = format!(
            "This sign-in is not the one {app_name} is waiting for. Start it again from the app."
        );
        respond(&mut stream, "400 Bad Request", app_name, &message).await;
        return Arrival::Stray;
    }
    if let Some(error) = param("error") {
        let code = safe_error_code(&error).unwrap_or_else(|| "unknown_error".into());
        let message = format!("The server refused the sign-in ({code}). You can close this tab.");
        respond(&mut stream, "403 Forbidden", app_name, &message).await;
        // The codes that refuse, of those sent back to the browser.
        let kind = match code.as_str() {
            "access_denied" | "unauthorized_client" => ProblemKind::CredentialsRefused,
            _ => ProblemKind::SignInFailed,
        };
        let why = format!("the server refused the sign-in ({code})");
        return Arrival::Failed(Kinded::new(why, kind));
    }
    match param("code").filter(|code| !code.is_empty()) {
        Some(code) => Arrival::Code(
            Callback {
                code,
                issuer: param("iss"),
            },
            stream,
        ),
        None => {
            let message = "The sign-in came back without a code. Start it again from the app.";
            respond(&mut stream, "400 Bad Request", app_name, message).await;
            Arrival::Failed(unfinished("the sign-in came back without a code"))
        }
    }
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

    async fn wait(
        listener: TcpListener,
        state: &str,
        within: Duration,
    ) -> Result<String, Kinded<String>> {
        let (callback, mut stream) = wait_for_callback(listener, state, "Test", within).await?;
        respond(&mut stream, "200 OK", "Test", "Done.").await;
        Ok(callback.code)
    }

    #[test]
    fn nothing_a_server_wrote_stays_in_an_error_of_the_transport() {
        let told = |e: HttpError| scrubbed(e).to_string();
        let said =
            |body: &str| StreamableHttpError::UnexpectedServerResponse(body.to_string().into());
        assert_eq!(
            told(said("HTTP 401 Unauthorized: sent k-12345678")),
            "unexpected server response: HTTP 401"
        );
        assert_eq!(
            told(said("parse error near k-12345678")),
            "unexpected server response: not an MCP answer"
        );
        let typed = StreamableHttpError::UnexpectedContentType(Some("k-12345678".into()));
        assert!(!told(typed).contains("k-12345678"));
    }

    #[test]
    fn durations_read_as_words_and_the_readme_says_the_sign_in_timeout() {
        assert_eq!(in_words(Duration::from_secs(300)), "5 minutes");
        assert_eq!(in_words(Duration::from_secs(60)), "1 minute");
        assert_eq!(in_words(Duration::from_secs(20)), "20 seconds");
        assert_eq!(in_words(Duration::from_millis(1500)), "1500 ms");
        let readme = include_str!("../README.md");
        let says = format!("waits up to {}", in_words(SIGN_IN_TIMEOUT));
        assert!(readme.contains(&says), "the README should say \"{says}\"");
    }
    use crate::host::MemorySecrets;

    fn credentials(client: &str) -> StoredCredentials {
        serde_json::from_value(serde_json::json!({
            "client_id": client,
            "token_response": null,
            "granted_scopes": [],
        }))
        .unwrap()
    }

    #[test]
    fn the_secrets_to_mask_are_the_header_value_and_the_oauth_tokens() {
        let secrets = MemorySecrets::new();
        let header = RemoteAuth::Header {
            name: "X-Key".into(),
        };
        let oauth = RemoteAuth::OAuth { client_id: None };
        assert!(secret_values(&secrets, "gh", &header).unwrap().is_empty());
        assert!(secret_values(&secrets, "gh", &oauth).unwrap().is_empty());
        secrets.put(&header_key("gh"), "pasted").unwrap();
        assert_eq!(secret_values(&secrets, "gh", &header).unwrap(), ["pasted"]);
        // Stored as the credential store stores them.
        let signed_in: StoredCredentials = serde_json::from_value(serde_json::json!({
            "client_id": "c",
            "token_response": {
                "access_token": "acc-123",
                "token_type": "bearer",
                "refresh_token": "ref-456",
            },
            "granted_scopes": [],
        }))
        .unwrap();
        let json = serde_json::to_string(&signed_in).unwrap();
        secrets.put(&oauth_key("gh"), &json).unwrap();
        assert_eq!(
            secret_values(&secrets, "gh", &oauth).unwrap(),
            ["acc-123", "ref-456"]
        );
        assert!(secret_values(&secrets, "gh", &RemoteAuth::None)
            .unwrap()
            .is_empty());
    }

    fn session_store(secrets: &Arc<MemorySecrets>) -> SecretStore {
        SecretStore {
            secrets: Arc::clone(secrets) as Arc<dyn Secrets>,
            key: "k".into(),
            known: Some(Known::default()),
            life: Life::default(),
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
    async fn a_session_of_a_replaced_connector_neither_reads_nor_writes_credentials() {
        let secrets = Arc::new(MemorySecrets::new());
        let stored = serde_json::to_string(&credentials("a")).unwrap();
        secrets.put("k", &stored).unwrap();
        let store = session_store(&secrets);
        store.load().await.unwrap();
        store.life.end();
        // What the next connector stored, the very same text included.
        assert!(store.load().await.unwrap().is_none());
        assert!(store.save(credentials("refreshed")).await.is_err());
        store.clear().await.unwrap();
        assert_eq!(secrets.get("k").unwrap().as_deref(), Some(stored.as_str()));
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

    /// Secrets whose `put` of one key waits until the test releases it.
    #[derive(Default)]
    struct SlowPut {
        inner: MemorySecrets,
        slow_key: Mutex<Option<String>>,
        entered: std::sync::atomic::AtomicBool,
        released: std::sync::atomic::AtomicBool,
    }

    impl Secrets for SlowPut {
        fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
            self.inner.get(key)
        }
        fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
            use std::sync::atomic::Ordering::SeqCst;
            if self.slow_key.lock().unwrap().as_deref() == Some(key) {
                self.entered.store(true, SeqCst);
                while !self.released.load(SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            self.inner.put(key, value)
        }
        fn delete(&self, key: &str) -> Result<(), SecretError> {
            self.inner.delete(key)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn one_connectors_slow_secret_store_never_holds_up_another() {
        use std::sync::atomic::Ordering::SeqCst;
        let secrets = Arc::new(SlowPut::default());
        let store = |connector: &str| SecretStore {
            secrets: Arc::clone(&secrets) as Arc<dyn Secrets>,
            key: oauth_key(connector),
            known: Some(Known::default()),
            life: Life::default(),
        };
        let (a, b) = (store("a"), store("b"));
        for (connector, s) in [("a", &a), ("b", &b)] {
            let json = serde_json::to_string(&credentials(connector)).unwrap();
            secrets.put(&oauth_key(connector), &json).unwrap();
            s.load().await.unwrap();
        }
        *secrets.slow_key.lock().unwrap() = Some(oauth_key("a"));
        let saving = tokio::spawn(async move { a.save(credentials("a2")).await });
        while !secrets.entered.load(SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // While "a" waits on the store, "b" changes its own credentials.
        let (done, finished) = std::sync::mpsc::channel();
        let handle = tokio::runtime::Handle::current();
        std::thread::spawn(move || {
            let _ = done.send(handle.block_on(b.clear()));
        });
        let cleared = finished.recv_timeout(Duration::from_secs(2));
        secrets.released.store(true, SeqCst);
        assert!(
            matches!(cleared, Ok(Ok(()))),
            "the other connector waited: {cleared:?}"
        );
        saving.await.unwrap().unwrap();
        assert_eq!(secrets.get(&oauth_key("b")).unwrap(), None);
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

    /// Sends `GET target` to the listener on `port`; the response's status line.
    async fn get(port: u16, target: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response).await;
        response.lines().next().unwrap_or_default().to_string()
    }

    /// Waits for a callback with state `s1` on a fresh listener; its port
    /// and the outcome, the code or the error text.
    async fn listening(
        within: Duration,
    ) -> (u16, tokio::task::JoinHandle<Result<String, Kinded<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move { wait(listener, "s1", within).await });
        (port, task)
    }

    #[tokio::test]
    async fn a_stray_request_is_answered_and_ignored() {
        let (port, task) = listening(Duration::from_secs(5)).await;
        assert!(get(port, "/favicon.ico").await.contains("404"));
        assert!(get(port, "/callback?code=c&state=other")
            .await
            .contains("400"));
        assert!(get(port, "/callback?code=c").await.contains("400"));
        assert!(get(port, "/callback?error=access_denied&state=other")
            .await
            .contains("400"));
        assert!(!task.is_finished(), "a stray request ended the sign-in");
        let _ = get(port, "/callback?code=the-code&state=s1").await;
        assert_eq!(task.await.unwrap().unwrap(), "the-code");
    }

    #[tokio::test]
    async fn an_error_or_a_missing_code_in_the_real_callback_ends_the_sign_in() {
        let (port, task) = listening(Duration::from_secs(5)).await;
        assert!(get(port, "/callback?error=access_denied&state=s1")
            .await
            .contains("403"));
        let error = task.await.unwrap().unwrap_err();
        assert!(error.error.contains("access_denied"), "{error}");

        let (port, task) = listening(Duration::from_secs(5)).await;
        assert!(get(port, "/callback?state=s1").await.contains("400"));
        let error = task.await.unwrap().unwrap_err();
        assert!(error.error.contains("without a code"), "{error}");
    }

    #[tokio::test]
    async fn a_sign_in_nobody_finishes_stops_at_its_timeout() {
        let (_port, task) = listening(Duration::from_millis(200)).await;
        let error = task.await.unwrap().unwrap_err();
        assert_eq!(error.error, "the sign-in did not finish within 200 ms");
        assert_eq!(error.kind, ProblemKind::SignInTimedOut);
    }
}
