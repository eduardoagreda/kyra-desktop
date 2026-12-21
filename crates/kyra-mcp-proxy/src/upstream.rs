//! A connection to one connector's server, local or remote. It opens on the
//! first call or listing, is shared by every client, and closes after it sat
//! unused.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use rmcp::model::{CallToolRequestParams, CallToolResult, ErrorData, Tool};
use rmcp::service::{RunningService, ServiceError};
use rmcp::RoleClient;
use tokio::time::Instant;

use crate::catalog;
use crate::proxy::ProxyOptions;

/// How long a stopping server gets to exit before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(3);

/// How a connector's server is reached.
pub(crate) trait Connect: Send + Sync + 'static {
    /// Opens a new session with the server. Errors already name the connector.
    fn open(&self) -> BoxFuture<'_, Result<RunningService<RoleClient, ()>, ErrorData>>;

    /// What a call answers when the server refused its credentials, after
    /// whatever the connector does about it.
    fn refused(&self) -> ErrorData;
}

struct Running {
    service: RunningService<RoleClient, ()>,
    generation: u64,
}

#[derive(Default)]
struct State {
    running: Option<Running>,
    next_generation: u64,
    /// The last failed start and the number of the attempt it ended.
    last_failure: Option<(u64, ErrorData)>,
}

struct Activity {
    in_flight: usize,
    last_used: Instant,
}

struct Inner {
    name: String,
    connect: Box<dyn Connect>,
    dir: PathBuf,
    options: ProxyOptions,
    /// Held while a server starts, so concurrent first calls start one.
    state: tokio::sync::Mutex<State>,
    activity: Mutex<Activity>,
    /// Start attempts finished so far (read without the lock).
    attempts: AtomicU64,
}

/// Keeps the server in use while it lives.
struct InUse(Arc<Inner>);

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
    /// The server went away during the attempt.
    Died,
    /// The server refused the credentials.
    Refused,
    Other(ErrorData),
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
    async fn acquire(self: &Arc<Self>) -> Result<(rmcp::Peer<RoleClient>, u64, InUse), ErrorData> {
        let seen = self.attempts.load(Ordering::SeqCst);
        let mut state = self.state.lock().await;
        if state
            .running
            .as_ref()
            .is_some_and(|r| r.service.is_closed() || r.service.is_transport_closed())
        {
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
            let started = self.connect.open().await;
            let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
            let service = match started {
                Ok(service) => service,
                Err(error) => {
                    state.last_failure = Some((attempt, error.clone()));
                    return Err(error);
                }
            };
            state.next_generation += 1;
            let generation = state.next_generation;
            state.running = Some(Running {
                service,
                generation,
            });
            self.activity().last_used = Instant::now();
            tokio::spawn(watch(Arc::downgrade(self), generation));
        }
        let running = state.running.as_ref().expect("just started");
        Ok((
            running.service.peer().clone(),
            running.generation,
            InUse::new(self),
        ))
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
            stop(running).await;
        }
    }

    fn failure(&self, e: ServiceError) -> Failure {
        if e.is_authorization_required() {
            return Failure::Refused;
        }
        match e {
            ServiceError::McpError(mut e) => {
                e.message = format!("{}: {}", self.name, e.message).into();
                Failure::Other(e)
            }
            ServiceError::TransportClosed
            | ServiceError::TransportSend(_)
            | ServiceError::Cancelled { .. } => Failure::Died,
            other => Failure::Other(self.error(other)),
        }
    }

    /// What a failed attempt answers.
    fn answer(&self, failure: Failure) -> ErrorData {
        match failure {
            Failure::Died => self.error("the server stopped during the call"),
            Failure::Refused => self.connect.refused(),
            Failure::Other(e) => e,
        }
    }

    async fn attempt_call(
        self_: &Arc<Self>,
        request: CallToolRequestParams,
    ) -> Result<CallToolResult, Failure> {
        let (peer, generation, _in_use) = self_.acquire().await.map_err(Failure::Other)?;
        let timeout = self_.options.call_timeout;
        let outcome = tokio::time::timeout(timeout, peer.call_tool(request)).await;
        match outcome {
            Err(_) => Err(Failure::Other(
                self_.error(format!("no answer within {timeout:?}")),
            )),
            Ok(Ok(result)) => Ok(result),
            Ok(Err(e)) => {
                let failure = self_.failure(e);
                if matches!(failure, Failure::Died | Failure::Refused) {
                    self_.discard(generation).await;
                }
                Err(failure)
            }
        }
    }

    async fn attempt_list(self_: &Arc<Self>) -> Result<Vec<Tool>, Failure> {
        let (peer, generation, _in_use) = self_.acquire().await.map_err(Failure::Other)?;
        let timeout = self_.options.call_timeout;
        match tokio::time::timeout(timeout, peer.list_all_tools()).await {
            Err(_) => Err(Failure::Other(
                self_.error(format!("no answer within {timeout:?}")),
            )),
            Ok(Ok(tools)) => Ok(tools),
            Ok(Err(e)) => {
                let failure = self_.failure(e);
                if matches!(failure, Failure::Died | Failure::Refused) {
                    self_.discard(generation).await;
                }
                Err(failure)
            }
        }
    }
}

async fn stop(running: Option<Running>) {
    if let Some(mut running) = running {
        // Dropping the service kills the child if it does not leave in time.
        let _ = tokio::time::timeout(STOP_GRACE, running.service.close()).await;
    }
}

/// Stops generation `generation` once it has sat unused for `options.idle`.
/// Holds the connector only while it checks, so a dropped connector is freed.
async fn watch(inner: Weak<Inner>, generation: u64) {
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
        dir: PathBuf,
        options: ProxyOptions,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                name: name.to_string(),
                connect,
                dir,
                options,
                state: tokio::sync::Mutex::new(State::default()),
                attempts: AtomicU64::new(0),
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
        let mut outcome = Inner::attempt_call(inner, request.clone()).await;
        if retry && matches!(outcome, Err(Failure::Died)) {
            outcome = Inner::attempt_call(inner, request).await;
        }
        outcome.map_err(|f| inner.answer(f))
    }

    /// The server's tools, which are also stored for later listings.
    pub(crate) async fn list(&self) -> Result<Vec<Tool>, ErrorData> {
        let inner = &self.inner;
        let tools = Inner::attempt_list(inner)
            .await
            .map_err(|f| inner.answer(f))?;
        catalog::store(&inner.dir, &inner.name, &tools)
            .map_err(|e| inner.error(format!("the tool list could not be stored: {e}")))?;
        Ok(tools)
    }
}
