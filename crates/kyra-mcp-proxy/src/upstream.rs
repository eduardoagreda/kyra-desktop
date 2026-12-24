//! A connection to one connector's server, local or remote. It opens on the
//! first call or listing, is shared by every client, and closes after it sat
//! unused.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use rmcp::model::{CallToolRequestParams, CallToolResult, ErrorData, Tool};
use rmcp::service::{NotificationContext, RunningService, ServiceError};
use rmcp::{ClientHandler, RoleClient};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::catalog::Catalog;
use crate::kind::{Kinded, ProblemKind};
use crate::proxy::ProxyOptions;
use crate::remote;

/// How long a stopping server gets to exit before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(3);

/// How a connector's server is reached.
pub(crate) trait Connect: Send + Sync + 'static {
    /// Opens a new session with the server. Errors already name the connector.
    /// `listener` hears what the server says on the session.
    fn open(&self, listener: Listener) -> BoxFuture<'_, Result<Session, Refusal>>;
}

/// Why a request or a session failed, and its kind.
pub(crate) type Refusal = Kinded<ErrorData>;

/// The client's side of a session: marks that the server said its tools
/// changed.
pub(crate) struct Listener(watch::Sender<()>);

impl ClientHandler for Listener {
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.0.send_replace(());
    }
}

/// The credentials one session sent, if it sent any.
pub(crate) trait Credentials: Send + Sync {
    /// The server refused these credentials: drops them if they are still
    /// the stored ones, and says what the call answers.
    fn forget_refused(&self) -> BoxFuture<'_, Refusal>;

    /// The server answered a request of the open session with 401 or 403
    /// and asked for no sign-in: nothing stored is touched.
    fn rejected(&self, status: u16) -> Refusal {
        let why = ErrorData::internal_error(format!("the server answered HTTP {status}"), None);
        Kinded::new(why, ProblemKind::CredentialsRefused)
    }

    /// A server's own error, without what of these credentials it repeats.
    fn masked(&self, error: ErrorData) -> ErrorData {
        error
    }
}

/// Whether the connector something was begun for is still there. It is over
/// once that connector is removed or replaced; one added again by its name,
/// however alike, has another. What is begun for a connector takes this
/// before reading its settings and looks at it after reading a secret, so a
/// secret stored for the next one is never used: it is ended before any is.
#[derive(Clone, Default)]
pub(crate) struct Life(Arc<AtomicBool>);

impl Life {
    pub(crate) fn over(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn end(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Why something begun for a connector that is over goes no further.
pub(crate) const REPLACED: &str = "the connector was removed or added again";

/// One open session with a connector's server.
pub(crate) struct Session {
    pub(crate) service: RunningService<RoleClient, Listener>,
    /// `None` for a session that sends no credentials (a local server): an
    /// authorization error from it is no refusal; it ends the session like
    /// any other transport failure (see [`failure`]).
    pub(crate) credentials: Option<Box<dyn Credentials>>,
}

/// A session in use. Every call holds it, so a session that is discarded
/// while other calls still run on it lives until the last of them ends.
struct Running {
    session: Session,
    generation: u64,
}

#[derive(Default)]
struct State {
    running: Option<Arc<Running>>,
    next_generation: u64,
    /// The last failed start and the number of the attempt it ended.
    last_failure: Option<(u64, Refusal)>,
}

struct Activity {
    in_flight: usize,
    last_used: Instant,
}

struct Inner {
    name: String,
    connect: Box<dyn Connect>,
    catalog: Catalog,
    options: ProxyOptions,
    /// Held while a server starts, so concurrent first calls start one.
    state: tokio::sync::Mutex<State>,
    activity: Mutex<Activity>,
    /// Start attempts finished so far (read without the lock).
    attempts: AtomicU64,
    /// Marked when the server's tools are to be listed again: it said they
    /// changed, or it was started for a call, having said nothing while
    /// stopped.
    changed: watch::Sender<()>,
}

/// Keeps the server in use while it lives.
struct InUse(Arc<Inner>);

/// What one call holds while it runs.
struct Lease {
    running: Arc<Running>,
    _in_use: InUse,
}

impl InUse {
    fn new(inner: &Arc<Inner>) -> Self {
        inner.activity().in_flight += 1;
        Self(Arc::clone(inner))
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        let mut a = self.0.activity();
        a.in_flight -= 1;
        a.last_used = Instant::now();
    }
}

/// Why one attempt failed.
enum Failure {
    /// The server went away during the attempt, or answered it with an HTTP
    /// status.
    Died(Option<u16>),
    /// No session opened.
    Unopened(Refusal),
    /// The server refused the session's credentials; what the call answers.
    Refused(Refusal),
    /// The server did not answer in time.
    TimedOut(ErrorData),
    Other(ErrorData),
}

impl Failure {
    /// Whether the session is of no more use after this failure.
    fn ends_session(&self) -> bool {
        !matches!(self, Failure::Other(_) | Failure::Unopened(_))
    }
}

/// How a failed request is told: an authorization error is a refusal only
/// for a session that sent credentials, which are then forgotten.
async fn failure(name: &str, e: ServiceError, credentials: Option<&dyn Credentials>) -> Failure {
    match credentials {
        Some(credentials) if e.is_authorization_required() => {
            Failure::Refused(credentials.forget_refused().await)
        }
        _ if credentials.is_some() && matches!(remote::http_status(&e), Some(401 | 403)) => {
            let status = remote::http_status(&e).unwrap_or(401);
            Failure::Refused(credentials.expect("checked").rejected(status))
        }
        _ => match (classify(name, e), credentials) {
            (Failure::Other(error), Some(credentials)) => Failure::Other(credentials.masked(error)),
            (failure, _) => failure,
        },
    }
}

/// Anything the server said is passed on, prefixed with the connector's
/// name; a transport that closed or failed to send (an authorization error
/// without credentials among them) means the server went away.
fn classify(name: &str, e: ServiceError) -> Failure {
    let status = remote::http_status(&e);
    match e {
        ServiceError::McpError(mut e) => {
            e.message = format!("{name}: {}", e.message).into();
            Failure::Other(e)
        }
        ServiceError::TransportClosed
        | ServiceError::TransportSend(_)
        | ServiceError::Cancelled { .. } => Failure::Died(status),
        other => Failure::Other(ErrorData::internal_error(format!("{name}: {other}"), None)),
    }
}

pub(crate) struct Upstream {
    inner: Arc<Inner>,
}

impl Inner {
    fn activity(&self) -> std::sync::MutexGuard<'_, Activity> {
        self.activity.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn error(&self, what: impl std::fmt::Display) -> ErrorData {
        ErrorData::internal_error(format!("{}: {what}", self.name), None)
    }

    /// The running server's peer, started if needed, with a claim that keeps
    /// it running. The claim is made under the state lock, so the idle
    /// watcher cannot stop the server in between.
    async fn acquire(self: &Arc<Self>, for_call: bool) -> Result<Lease, Refusal> {
        let seen = self.attempts.load(Ordering::SeqCst);
        let mut state = self.state.lock().await;
        if state.running.as_ref().is_some_and(|r| {
            r.session.service.is_closed() || r.session.service.is_transport_closed()
        }) {
            state.running = None;
        }
        if state.running.is_none() {
            // A start that failed while this caller waited is this caller's
            // result too: waiting callers share one start, not one each.
            if let Some((attempt, error)) = &state.last_failure {
                if *attempt > seen {
                    return Err(error.clone());
                }
            }
            let listener = Listener(self.changed.clone());
            let started = self.connect.open(listener).await;
            let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
            let session = match started {
                Ok(session) => session,
                Err(error) => {
                    state.last_failure = Some((attempt, error.clone()));
                    return Err(error);
                }
            };
            state.next_generation += 1;
            let generation = state.next_generation;
            state.running = Some(Arc::new(Running {
                session,
                generation,
            }));
            self.activity().last_used = Instant::now();
            tokio::spawn(watch_idle(Arc::downgrade(self), generation));
            if for_call {
                self.changed.send_replace(());
            }
        }
        let running = state.running.as_ref().expect("just started");
        Ok(Lease {
            running: Arc::clone(running),
            _in_use: InUse::new(self),
        })
    }

    /// Forgets generation `generation` if it is still the one running.
    async fn discard(&self, generation: u64) {
        let mut state = self.state.lock().await;
        if state
            .running
            .as_ref()
            .is_some_and(|r| r.generation == generation)
        {
            let running = state.running.take();
            drop(state);
            // Closing may take a while; the caller does not wait for it.
            tokio::spawn(stop(running));
        }
    }

    /// What a failed attempt answers.
    fn answer(&self, failure: Failure) -> Refusal {
        match failure {
            Failure::Died(None) => Kinded::new(
                self.error("the server stopped during the call"),
                ProblemKind::ServerStopped,
            ),
            Failure::Died(Some(status)) => Kinded::new(
                self.error(format!("the server answered HTTP {status}")),
                remote::status_kind(status),
            ),
            Failure::Unopened(refusal) | Failure::Refused(refusal) => refusal,
            Failure::TimedOut(e) => Kinded::new(e, ProblemKind::ServerDidNotAnswer),
            Failure::Other(e) => Kinded::new(e, ProblemKind::ListingFailed),
        }
    }

    /// Runs one request on the running session. A session that died, was
    /// refused or did not answer in time is discarded, so the next request
    /// opens a new one; calls still running on it are left to finish.
    async fn attempt<T, F>(
        self_: &Arc<Self>,
        for_call: bool,
        request: impl FnOnce(rmcp::Peer<RoleClient>) -> F,
    ) -> Result<T, Failure>
    where
        F: std::future::Future<Output = Result<T, ServiceError>>,
    {
        let lease = self_.acquire(for_call).await.map_err(Failure::Unopened)?;
        let generation = lease.running.generation;
        let peer = lease.running.session.service.peer().clone();
        let timeout = self_.options.call_timeout;
        let failure = match tokio::time::timeout(timeout, request(peer)).await {
            Ok(Ok(answer)) => return Ok(answer),
            Err(_) => Failure::TimedOut(self_.error(format!("no answer within {timeout:?}"))),
            Ok(Err(e)) => {
                failure(&self_.name, e, lease.running.session.credentials.as_deref()).await
            }
        };
        if failure.ends_session() {
            drop(lease);
            self_.discard(generation).await;
        }
        Err(failure)
    }
}

/// Closes a session no call uses any more. One that calls still use is only
/// let go: the last of them drops it, which closes it (a local server is
/// killed then).
async fn stop(running: Option<Arc<Running>>) {
    if let Some(Ok(mut running)) = running.map(Arc::try_unwrap) {
        // Dropping the service kills the child if it does not leave in time.
        let _ = tokio::time::timeout(STOP_GRACE, running.session.service.close()).await;
    }
}

/// Stops generation `generation` once it has sat unused for `options.idle`.
/// Holds the connector only while it checks, so a dropped connector is freed.
async fn watch_idle(inner: Weak<Inner>, generation: u64) {
    loop {
        let wait = {
            let Some(inner) = inner.upgrade() else { return };
            let idle = inner.options.idle;
            let a = inner.activity();
            if a.in_flight > 0 {
                idle
            } else {
                (a.last_used + idle).saturating_duration_since(Instant::now())
            }
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
            continue;
        }
        let Some(inner) = inner.upgrade() else { return };
        let mut state = inner.state.lock().await;
        if !state
            .running
            .as_ref()
            .is_some_and(|r| r.generation == generation)
        {
            return;
        }
        let unused = {
            let a = inner.activity();
            a.in_flight == 0 && Instant::now() >= a.last_used + inner.options.idle
        };
        if unused {
            let running = state.running.take();
            drop(state);
            stop(running).await;
            return;
        }
    }
}

impl Upstream {
    pub(crate) fn new(
        name: &str,
        connect: Box<dyn Connect>,
        catalog: Catalog,
        options: ProxyOptions,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                name: name.to_string(),
                connect,
                catalog,
                options,
                state: tokio::sync::Mutex::new(State::default()),
                attempts: AtomicU64::new(0),
                changed: watch::Sender::new(()),
                activity: Mutex::new(Activity {
                    in_flight: 0,
                    last_used: Instant::now(),
                }),
            }),
        }
    }

    /// Calls a tool. When the server died during the call, a read is tried
    /// once more on a fresh server; anything else is not repeated.
    pub(crate) async fn call(
        &self,
        request: CallToolRequestParams,
        retry: bool,
    ) -> Result<CallToolResult, ErrorData> {
        let inner = &self.inner;
        let call = |request: CallToolRequestParams| {
            Inner::attempt(inner, true, move |peer| async move {
                peer.call_tool(request).await
            })
        };
        let mut outcome = call(request.clone()).await;
        if retry && matches!(outcome, Err(Failure::Died(_))) {
            outcome = call(request).await;
        }
        outcome.map_err(|f| inner.answer(f).error)
    }

    /// Closes the session now, used or not; calls still running keep it
    /// until they end. The next call opens a new one.
    pub(crate) async fn close(&self) {
        let running = self.inner.state.lock().await.running.take();
        stop(running).await;
    }

    /// The server's tools, asked for now and not stored.
    pub(crate) async fn tools(&self) -> Result<Vec<Tool>, Refusal> {
        let inner = &self.inner;
        Inner::attempt(
            inner,
            false,
            |peer| async move { peer.list_all_tools().await },
        )
        .await
        .map_err(|f| inner.answer(f))
    }

    /// The server's tools asked of the server that is running, and not
    /// stored: none is started for it, its idle time goes on, and a failure
    /// leaves the session as it is for the next call to find.
    pub(crate) async fn tools_if_running(&self) -> Result<Vec<Tool>, Refusal> {
        let inner = &self.inner;
        let failed = |what: ErrorData| Kinded::new(what, ProblemKind::ListingFailed);
        let running = inner.state.lock().await.running.clone();
        let running = running
            .filter(|r| !r.session.service.is_closed())
            .ok_or_else(|| failed(inner.error("its server is not running")))?;
        let peer = running.session.service.peer().clone();
        let listed = tokio::time::timeout(inner.options.call_timeout, peer.list_all_tools()).await;
        // Closes it if it was let go meanwhile.
        stop(Some(running)).await;
        listed
            .map_err(|_| failed(inner.error("no answer to the listing")))?
            .map_err(|e| {
                let kind =
                    remote::http_status(&e).map_or(ProblemKind::ListingFailed, remote::status_kind);
                Kinded::new(inner.error(e), kind)
            })
    }

    /// Marked each time the tools are to be listed again. It ends with the
    /// connection's owner.
    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.inner.changed.subscribe()
    }

    /// Stores `tools`, their secrets masked, for later listings.
    pub(crate) fn store(&self, tools: &[Tool]) -> Result<(), ErrorData> {
        let inner = &self.inner;
        inner
            .catalog
            .store_masked(&inner.name, tools)
            .map_err(|e| inner.error(format!("the tool list could not be stored: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::{
        CallToolResponse, ContentBlock, ListToolsResult, PaginatedRequestParams,
        ServerCapabilities, ServerConfig,
    };
    use rmcp::service::RequestContext;
    use rmcp::transport::auth::AuthError;
    use rmcp::transport::DynamicTransportError;
    use rmcp::{RoleServer, ServerHandler, ServiceExt};
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    struct Forget(Arc<AtomicUsize>);

    impl Credentials for Forget {
        fn forget_refused(&self) -> BoxFuture<'_, Refusal> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                let said = ErrorData::invalid_request("x: sign in first", None);
                Kinded::new(said, ProblemKind::NeedsSignIn)
            })
        }
    }

    fn auth_required() -> ServiceError {
        ServiceError::TransportSend(DynamicTransportError::from_parts(
            "test",
            std::any::TypeId::of::<()>(),
            Box::new(AuthError::AuthorizationRequired),
        ))
    }

    #[tokio::test]
    async fn an_authorization_error_is_a_refusal_only_for_a_session_with_credentials() {
        let forgotten = Arc::new(AtomicUsize::new(0));
        let creds = Forget(Arc::clone(&forgotten));
        match failure("x", auth_required(), Some(&creds)).await {
            Failure::Refused(e) => assert_eq!(e.error.message, "x: sign in first"),
            _ => panic!("not a refusal"),
        }
        assert_eq!(forgotten.load(Ordering::SeqCst), 1);
        // Without credentials nothing is forgotten and nothing is refused:
        // the session ends as if the server had stopped.
        assert!(matches!(
            failure("x", auth_required(), None).await,
            Failure::Died(None)
        ));
        assert_eq!(forgotten.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_servers_own_error_is_passed_on_with_the_connector_name() {
        let creds = Forget(Arc::new(AtomicUsize::new(0)));
        for credentials in [None, Some(&creds as &dyn Credentials)] {
            let e = ServiceError::McpError(ErrorData::invalid_params("bad id", None));
            match failure("db", e, credentials).await {
                Failure::Other(e) => assert_eq!(e.message, "db: bad id"),
                _ => panic!("not passed on"),
            }
        }
        assert!(matches!(
            failure("db", ServiceError::TransportClosed, None).await,
            Failure::Died(None)
        ));
        assert!(matches!(
            failure("db", auth_required(), Some(&creds)).await,
            Failure::Refused(_)
        ));
    }

    /// An in-process server whose `call_tool` waits `delay_ms` milliseconds.
    struct Slow;

    impl ServerHandler for Slow {
        fn get_info(&self) -> ServerConfig {
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
        }

        async fn list_tools(
            &self,
            _request: Option<PaginatedRequestParams>,
            _context: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, ErrorData> {
            Ok(ListToolsResult::with_all_items(vec![]))
        }

        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            _context: RequestContext<RoleServer>,
        ) -> Result<CallToolResponse, ErrorData> {
            let ms = request
                .arguments
                .as_ref()
                .and_then(|a| a.get("delay_ms"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            tokio::time::sleep(Duration::from_millis(ms)).await;
            Ok(CallToolResult::success(vec![ContentBlock::text("done")]).into())
        }
    }

    /// Opens sessions to in-process servers, counting them.
    struct InProcess(Arc<AtomicUsize>);

    impl Connect for InProcess {
        fn open(&self, listener: Listener) -> BoxFuture<'_, Result<Session, Refusal>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {
                let (server_io, client_io) = tokio::io::duplex(65536);
                tokio::spawn(async move {
                    if let Ok(service) = Slow.serve(server_io).await {
                        let _ = service.waiting().await;
                    }
                });
                let service = listener.serve(client_io).await.unwrap();
                Ok(Session {
                    service,
                    credentials: None,
                })
            })
        }
    }

    fn request(delay_ms: u64) -> CallToolRequestParams {
        let mut args = serde_json::Map::new();
        args.insert("delay_ms".into(), delay_ms.into());
        CallToolRequestParams::new("t").with_arguments(args)
    }

    #[tokio::test]
    async fn a_timed_out_session_is_discarded_and_the_next_call_opens_another() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Arc::new(AtomicUsize::new(0));
        let options = ProxyOptions {
            call_timeout: Duration::from_millis(300),
            ..ProxyOptions::default()
        };
        let upstream = Upstream::new(
            "x",
            Box::new(InProcess(Arc::clone(&opened))),
            Catalog::open(dir.path(), &crate::host::MemorySecrets::new()),
            options,
        );
        upstream.call(request(0), false).await.unwrap();
        upstream.call(request(0), false).await.unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        let error = upstream.call(request(2000), false).await.unwrap_err();
        assert!(
            error.message.starts_with("x: no answer within"),
            "{error:?}"
        );
        upstream.call(request(0), false).await.unwrap();
        assert_eq!(opened.load(Ordering::SeqCst), 2);
    }
}
