//! The proxy: one endpoint for every connector. Listings come from the
//! stored tool lists; calls go to the connector's server.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use futures::future::{BoxFuture, FutureExt, WeakShared};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ErrorData, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, SubscriptionFilter, Tool,
};
use rmcp::service::{NotificationContext, RequestContext, SubscriptionContext};
use rmcp::{RoleServer, ServerHandler};
use tokio::sync::watch;

use crate::catalog::{self, Catalog};
use crate::gate::{
    can_mark, declared_destructive, declared_read_only, fingerprint, listed_name, offered,
    qualified, reads, split, version, Mode,
};
use crate::host::{
    secret_key, ClientIdentity, Decision, Host, Proof, Remembered, Said, Secrets, Standing,
    ToolApproval, ToolChange,
};
pub use crate::kind::{Kinded, Problem, ProblemKind};
use crate::local;
use crate::preview::{fields, Masker, APPROVAL_BYTES, FIELD_BYTES, MASK};
use crate::remote;
use crate::settings::{
    self, Connector, EnvValue, Kind, Loaded, RemoteAuth, Settings, SettingsError,
};
use crate::upstream::{Life, Upstream};

#[derive(Debug, Clone, Copy)]
pub struct ProxyOptions {
    /// How long a local server or remote connection may sit unused.
    pub idle: Duration,
    /// How long one call may take.
    pub call_timeout: Duration,
    /// How long a local server may take to start.
    pub start_timeout: Duration,
}

impl Default for ProxyOptions {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(5 * 60),
            call_timeout: Duration::from_secs(30),
            start_timeout: Duration::from_secs(20),
        }
    }
}

#[derive(Debug)]
pub enum ProxyError {
    Settings(SettingsError),
    NoSuchConnector(String),
    /// Something about one connector, its message starting with its name.
    Connector(String),
    /// The settings could not be saved, and why.
    Saving(String),
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Settings(e) => e.fmt(f),
            Self::NoSuchConnector(name) => write!(f, "there is no connector named \"{name}\""),
            Self::Connector(m) | Self::Saving(m) => f.write_str(m),
        }
    }
}

/// What [`Proxy::review`] shows of a connector before the person says yes to
/// it. It holds no secret value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub name: String,
    pub kind: ReviewKind,
    /// The secrets that are stored for it, by name.
    pub secrets_set: Vec<String>,
    /// Stands for all of the above and the secrets' values:
    /// [`Proxy::confirm`] takes it.
    pub fingerprint: String,
}

/// What a connector would run or connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewKind {
    Local {
        command: PathBuf,
        args: Vec<String>,
        env: Vec<ReviewedVar>,
    },
    Remote {
        /// Without its query, which is a secret.
        address: String,
        has_query: bool,
        auth: RemoteAuth,
    },
}

impl ReviewKind {
    fn of(connector: &Connector) -> Self {
        match &connector.kind {
            Kind::Local { command, args, env } => Self::Local {
                command: command.clone(),
                args: args.clone(),
                env: env
                    .iter()
                    .map(|v| ReviewedVar {
                        name: v.name.clone(),
                        value: v.value.clone(),
                        changes_what_is_loaded: settings::changes_what_is_loaded(&v.name),
                    })
                    .collect(),
            },
            Kind::Remote { url, auth } => {
                let mut shown = url.clone();
                shown.set_query(None);
                // Refused when added; never shown from a file that holds one.
                let _ = shown.set_username("");
                let _ = shown.set_password(None);
                Self::Remote {
                    address: shown.to_string(),
                    has_query: connector.query_secret || settings::query_of(url).is_some(),
                    auth: auth.clone(),
                }
            }
        }
    }
}

/// A variable a local connector's program would be given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedVar {
    pub name: String,
    /// The plain value, or that it is a secret one.
    pub value: EnvValue,
    /// As [`settings::changes_what_is_loaded`] says.
    pub changes_what_is_loaded: bool,
}

/// One of a connector's tools, for a person to decide about. See
/// [`Proxy::tools`].
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectorTool {
    /// As stored: its secrets masked.
    pub tool: Tool,
    pub suggestion: Suggestion,
    pub standing: Standing,
    /// Stands for the tool as shown here: [`Choice`] gives it back.
    pub fingerprint: String,
}

/// What a tool's server says of it. Never a decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Suggestion {
    Reads,
    Writes,
    Destructive,
}

impl Suggestion {
    fn of(tool: &Tool) -> Self {
        if declared_destructive(tool) {
            Self::Destructive
        } else if declared_read_only(tool) {
            Self::Reads
        } else {
            Self::Writes
        }
    }
}

/// The person's decision about one tool, for [`Proxy::decide`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub tool: String,
    /// The one of the [`ConnectorTool`] that was shown.
    pub fingerprint: String,
    /// Whether it is accepted as read only.
    pub reads: bool,
}

/// Whether a connector can be used now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorState {
    Ready,
    /// A remote connector that signs in with OAuth and has no credentials.
    NeedsSignIn,
    Problem(String),
    /// Added with [`Proxy::add_waiting`] and not yet confirmed: nothing of
    /// it runs.
    Waiting,
}

impl std::error::Error for ProxyError {}

impl From<SettingsError> for ProxyError {
    fn from(e: SettingsError) -> Self {
        Self::Settings(e)
    }
}

/// A pairing question its connections share.
type Question = WeakShared<BoxFuture<'static, Decision>>;

pub struct Proxy {
    host: Host,
    /// What the secret store's errors said, which no client is told.
    store_said: Said,
    options: ProxyOptions,
    settings: Mutex<Settings>,
    /// Held across a save of the settings, so saves happen one at a time
    /// while `settings` stays free for listings and calls. Every change of
    /// the settings takes it.
    saving: tokio::sync::Mutex<()>,
    /// Held by adding and removing connectors, across their secrets' work
    /// as well as the change of the settings.
    managing: tokio::sync::Mutex<()>,
    /// The stored tool lists.
    catalog: Catalog,
    /// One per connector, ended when it is removed or replaced.
    lives: Mutex<HashMap<String, Life>>,
    /// Connectors asked again for a list that did not verify: when, and
    /// whether a listing has succeeded since.
    relisted: Mutex<BTreeMap<String, (Instant, bool)>>,
    /// One per connector, made on first use and shared by every client.
    upstreams: Mutex<HashMap<String, Shared>>,
    /// Remote connectors that cannot be used until signed in or out again.
    faults: remote::Faults,
    /// Connectors whose tools could not be listed, and why.
    unlisted: Mutex<HashMap<String, Problem>>,
    /// Connectors whose tools were to be listed again and have not been, and
    /// what failed.
    unrefreshed: Mutex<BTreeMap<String, &'static str>>,
    /// Local connectors whose last start failed, and why.
    start_failures: local::StartFailures,
    /// What the host holds back program starts with.
    start_guard: local::StartGuard,
    /// Connectors whose last read-only mark could not be saved, and why.
    mark_failures: Mutex<HashMap<String, Kinded<String>>>,
    /// Connectors whose leftovers could not be cleared once their removal
    /// or change was saved, or whose query could not be moved to the secrets
    /// at start, and why.
    leftovers: Mutex<HashMap<String, Kinded<String>>>,
    /// The pairing questions waiting for an answer, held weakly: one that no
    /// connection waits on any more is dropped, and the next one asks anew.
    asking: Mutex<Vec<(Proof, Question)>>,
    /// Programs whose last pairing could not be saved: their proof, the
    /// name they gave, and why.
    pairing_failures: Mutex<Vec<(Proof, String, String)>>,
    /// Counts unpairings, so a connection allowed before one asks again.
    unpairs: AtomicU64,
    /// Counts the host's notices that the person can be asked, so a
    /// connection nobody answered asks again only after a new one.
    notices: AtomicU64,
    /// The connections whose pairing nobody answered, in the order they were
    /// left, each with a weak hold of its token: one that ended is dead.
    unanswered: Mutex<Vec<(ClientIdentity, Weak<Again>)>>,
    /// A baseline is in use that the file does not hold yet: no list takes
    /// the place of the one it came from until it is saved.
    unsaved: AtomicBool,
    /// Marked whenever the tools offered to clients may have changed.
    tools_changed: watch::Sender<()>,
    /// The least time between two listings a connector's server brings on.
    relist_every: Mutex<Duration>,
    /// This proxy, for the work it starts and outlives a call.
    me: Weak<Proxy>,
}

/// How often at most a connector's server has its tools listed again.
const RELIST_EVERY: Duration = Duration::from_secs(60);

/// Told while a listing a connector's server brought on has not succeeded,
/// with what of it failed.
fn not_relisted(what: &str) -> String {
    format!(
        "its server said its tools changed, or was started again, and {what}, \
         so its accepted tools ask until a listing succeeds"
    )
}

/// The secret that says a connector had no list to take its baseline from, on
/// a day the settings could not be saved.
const UNRECORDED: &str = "pending baseline";

/// Why a connector's tools are held back while its secrets cannot be read:
/// there is nothing to mask them with.
const NOT_MASKED: &str = "its secrets could not be read, so its tools are not listed";

/// Why nothing of a connector that waits for the person is used.
const WAITING: &str = "it is waiting for the person to confirm it";

/// Signed ahead of what a review's fingerprint stands for, so nothing else the
/// key signs can pass for one.
const REVIEW: &[u8] = b"kyra-mcp-proxy review 1\0";

/// How a connector comes to be added.
#[derive(Clone, Copy, PartialEq)]
enum Arrival {
    /// Typed by the person now.
    New,
    /// Got from elsewhere, and waiting for the person.
    Waiting,
    /// The person's from before this proxy.
    FromBefore,
}

/// A connector's shared connection, and the flag that, once set, keeps
/// work it still runs from recording anything.
struct Shared {
    upstream: Arc<Upstream>,
    retired: Arc<AtomicBool>,
}

struct Listing {
    tools: Vec<Tool>,
    problems: Vec<Problem>,
    /// Connectors whose stored list did not verify.
    untrusted: Vec<String>,
}

impl Proxy {
    /// Loads the settings and returns what loading found alongside the proxy.
    /// A file that was set aside leaves the proxy with no connectors.
    ///
    /// A stored address that still has a query, from before queries were
    /// secrets, is converted here; one that cannot be is left as it was and
    /// is among [`Proxy::problems`].
    pub fn start(host: Host, options: ProxyOptions) -> Result<(Arc<Proxy>, Loaded), ProxyError> {
        let mut host = host;
        let (secrets, store_said) = Remembered::wrap(host.secrets);
        host.secrets = secrets;
        let loaded = settings::load(&host.dir, host.secrets.as_ref())?;
        let (mut loaded, mut unmoved) = (loaded, Vec::new());
        let mut settings = match &mut loaded {
            Loaded::Fresh(s) => s.clone(),
            Loaded::Read(s) => {
                unmoved = move_queries(&host, s);
                s.clone()
            }
            Loaded::SetAside { .. } => Settings::default(),
        };
        let catalog = Catalog::open(&host.dir, host.secrets.as_ref());
        let unsaved = take_baselines(&host, &catalog, &mut settings);
        let proxy = Arc::new_cyclic(|me| Proxy {
            host,
            store_said,
            options,
            catalog,
            relisted: Mutex::new(BTreeMap::new()),
            lives: Mutex::new(HashMap::new()),
            settings: Mutex::new(settings),
            saving: tokio::sync::Mutex::new(()),
            managing: tokio::sync::Mutex::new(()),
            upstreams: Mutex::new(HashMap::new()),
            faults: remote::Faults::default(),
            unlisted: Mutex::new(HashMap::new()),
            unrefreshed: Mutex::new(BTreeMap::new()),
            start_failures: local::StartFailures::default(),
            start_guard: local::StartGuard::default(),
            mark_failures: Mutex::new(HashMap::new()),
            leftovers: Mutex::new(
                unmoved
                    .into_iter()
                    .map(|name| {
                        let why = "the query of its address could not be moved to the secret store";
                        (name, Kinded::new(why.to_string(), ProblemKind::SecretStore))
                    })
                    .collect(),
            ),
            pairing_failures: Mutex::new(Vec::new()),
            asking: Mutex::new(Vec::new()),
            unpairs: AtomicU64::new(0),
            notices: AtomicU64::new(0),
            unanswered: Mutex::new(Vec::new()),
            unsaved: AtomicBool::new(unsaved),
            tools_changed: watch::Sender::new(()),
            relist_every: Mutex::new(RELIST_EVERY),
            me: me.clone(),
        });
        Ok((proxy, loaded))
    }

    /// Gives the proxy a lock of the host's to hold while it starts a local
    /// connector's program, from before the fork until the program is running
    /// and never while it waits for the server to speak. A host that must make
    /// descriptors no child process may inherit, and cannot make them so in
    /// one step, holds the same lock while it makes and marks them.
    ///
    /// The host's one rule: while it holds the lock it neither calls the proxy
    /// nor awaits anything. A start that finds it held for the whole start
    /// timeout fails, so breaking the rule costs a failed start and never a
    /// deadlock.
    ///
    /// Give it right after [`Proxy::start`], which starts no program. Only the
    /// first lock given is used.
    pub fn set_start_guard(&self, guard: Arc<Mutex<()>>) {
        let _ = self.start_guard.set(guard);
    }

    /// The stored tool lists, as the listing reads them.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// A copy of the settings in use.
    pub fn settings(&self) -> Settings {
        self.locked().clone()
    }

    /// Changes how often a connector that keeps saying its tools changed is
    /// listed: once a minute unless a test says otherwise.
    #[doc(hidden)]
    pub fn list_again_at_most_every(&self, interval: Duration) {
        *self.relist_every.lock().unwrap_or_else(|e| e.into_inner()) = interval;
    }

    /// The host calls this once it can ask the person again, such as when
    /// its app connects or the person opens a pending program: each connection
    /// whose pairing nobody answered is told to list its tools again, and
    /// asks for it on its next request. No other client is told.
    pub fn someone_can_be_asked(&self) {
        // Counted first, so a client told of it already finds it counted.
        self.notices.fetch_add(1, Ordering::SeqCst);
        // Only those that wait are told: nothing changed for the others.
        let unanswered = self.unanswered.lock().unwrap_or_else(|e| e.into_inner());
        for (_, token) in unanswered.iter() {
            if let Some(again) = token.upgrade() {
                again.send_replace(());
            }
        }
    }

    pub fn options(&self) -> &ProxyOptions {
        &self.options
    }

    pub fn client(self: &Arc<Self>, who: ClientIdentity) -> ProxyClient {
        ProxyClient {
            proxy: Arc::clone(self),
            who,
            pairing: tokio::sync::Mutex::new(None),
            token: Arc::new(watch::channel(()).0),
            changes: self.tools_changed.subscribe(),
            telling: Mutex::new(None),
        }
    }

    /// What the person should know about, as `(connector, reason)`: tools
    /// left out, lists that could not be read, starts that failed, marks
    /// that could not be saved, leftovers of a removed connector that
    /// could not be deleted. A pairing that could not be saved is told
    /// as `(program name, reason)`. A stored list that does not verify is
    /// not one by itself: only a failure to ask its server again is.
    pub fn problems(&self) -> Vec<(String, String)> {
        self.problems_with_kinds()
            .into_iter()
            .map(|p| (p.connector, p.reason))
            .collect()
    }

    /// [`Proxy::problems`], in the same order, each with its kind.
    pub fn problems_with_kinds(&self) -> Vec<Problem> {
        let mut problems = self.listing_from(Catalog::brief, false).problems;
        let unlisted = self.unlisted.lock().unwrap_or_else(|e| e.into_inner());
        problems.extend(unlisted.values().cloned());
        drop(unlisted);
        let stale = self.unrefreshed().clone();
        problems.extend(
            stale.into_iter().map(|(c, what)| {
                Problem::new(&c, not_relisted(what), ProblemKind::ToolsNotRelisted)
            }),
        );
        problems.extend(self.start_failures());
        let kinded = |(c, why): (&String, &Kinded<String>)| Problem::new(c, &why.error, why.kind);
        for records in [&self.mark_failures, &self.leftovers] {
            let records = records.lock().unwrap_or_else(|e| e.into_inner());
            problems.extend(records.iter().map(kinded));
        }
        let pairings = self
            .pairing_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        problems.extend(
            pairings
                .iter()
                .map(|(_, name, why)| Problem::new(name, why, ProblemKind::NotSaved)),
        );
        problems
    }

    /// Why local connectors' last starts failed, in name order.
    fn start_failures(&self) -> Vec<Problem> {
        let failures = self
            .start_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut failures: Vec<_> = failures
            .iter()
            .map(|(c, why)| Problem::new(c, &why.error, why.kind))
            .collect();
        failures.sort_by(|a, b| a.connector.cmp(&b.connector));
        failures
    }

    /// Holds a listing that failed against `connector`.
    fn hold_unlisted(&self, problem: Problem) {
        let mut unlisted = self.unlisted.lock().unwrap_or_else(|e| e.into_inner());
        unlisted.insert(problem.connector.clone(), problem);
    }

    fn fault(&self, connector: &str) -> Option<String> {
        let faults = self.faults.lock().unwrap_or_else(|e| e.into_inner());
        faults.get(connector).cloned()
    }

    /// Clears what a sign-in or sign-out settles.
    fn settle(&self, connector: &str) {
        self.faults
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(connector);
        self.unlisted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(connector);
    }

    fn unrefreshed(&self) -> MutexGuard<'_, BTreeMap<String, &'static str>> {
        self.unrefreshed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Forgets what was held against `connector`'s list: one was just stored.
    fn listed_now(&self, connector: &str) {
        self.unlisted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(connector);
        self.unrefreshed().remove(connector);
        // One that stops verifying from now on is checked again.
        if let Some(asked) = self.relisted().get_mut(connector) {
            asked.1 = true;
        }
    }

    fn relisted(&self) -> MutexGuard<'_, BTreeMap<String, (Instant, bool)>> {
        self.relisted.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Why `connector`, though stored, is not to be used.
    fn refusal(&self, connector: &str) -> Option<String> {
        self.locked()
            .get(connector)
            .and_then(settings::refused)
            .map(settings::Refusal::why)
    }

    /// Whether `connector` waits for the person's yes.
    fn waits(&self, connector: &str) -> bool {
        self.locked().get(connector).is_some_and(|c| c.unconfirmed)
    }

    fn locked(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The [`Life`] of connector `name` as it is now.
    fn life(&self, name: &str) -> Life {
        let mut lives = self.lives.lock().unwrap_or_else(|e| e.into_inner());
        lives.entry(name.to_string()).or_default().clone()
    }

    fn end_life(&self, name: &str) {
        let mut lives = self.lives.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(life) = lives.remove(name) {
            life.end();
        }
    }

    /// The shared connection to connector `name`'s server.
    fn upstream(&self, name: &str) -> Option<Arc<Upstream>> {
        let mut upstreams = self.upstreams.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(shared) = upstreams.get(name) {
            return Some(Arc::clone(&shared.upstream));
        }
        // Taken before the settings are read: see `Life`.
        let life = self.life(name);
        let Connector {
            kind, query_secret, ..
        } = self
            .locked()
            .get(name)
            .filter(|c| !c.unconfirmed && settings::refused(c).is_none())?
            .clone();
        let retired = Arc::new(AtomicBool::new(false));
        let upstream = match kind {
            Kind::Local { command, args, env } => local::upstream(
                name,
                command,
                args,
                env,
                &self.host,
                self.catalog.clone(),
                self.options,
                Arc::clone(&self.start_failures),
                Arc::clone(&retired),
                life,
                Arc::clone(&self.start_guard),
            ),
            Kind::Remote { url, auth } => remote::upstream(
                name,
                url,
                auth,
                query_secret,
                &self.host,
                self.catalog.clone(),
                self.options,
                Arc::clone(&self.faults),
                Arc::clone(&retired),
                life,
            ),
        };
        let upstream = Arc::new(upstream);
        let shared = Shared {
            upstream: Arc::clone(&upstream),
            retired,
        };
        upstreams.insert(name.to_string(), shared);
        self.hear(name, &upstream);
        Some(upstream)
    }

    /// Lists `connector` again whenever `upstream` says there is something
    /// to list, at most once in each interval: what it says meanwhile is
    /// listed at the end of it, so the last change is not lost.
    fn hear(&self, connector: &str, upstream: &Arc<Upstream>) {
        let mut said = upstream.changes();
        let (proxy, upstream) = (self.me.clone(), Arc::downgrade(upstream));
        let connector = connector.to_string();
        tokio::spawn(async move {
            let mut retry = false;
            loop {
                if !retry && said.changed().await.is_err() {
                    return;
                }
                // A retry that something new was said before is not the last.
                let last = retry && !said.has_changed().unwrap_or(false);
                said.borrow_and_update();
                let (Some(proxy), Some(upstream)) = (proxy.upgrade(), upstream.upgrade()) else {
                    return;
                };
                // Listed by other means meanwhile: nothing left to try.
                if last && !proxy.unrefreshed().contains_key(&connector) {
                    retry = false;
                    continue;
                }
                let listed = proxy.list_again(&connector, &upstream).await;
                // One more try after a failed one, and no more.
                retry = !listed && !last;
                let every = *proxy.relist_every.lock().unwrap_or_else(|e| e.into_inner());
                drop((proxy, upstream));
                tokio::time::sleep(every).await;
            }
        });
    }

    /// Lists a connector's tools because its server brought it on, asking
    /// only a server that is running. A listing that fails changes nothing
    /// that is stored and is held against the connector; clients are told
    /// only if what they are offered of it changed. Whether nothing is left
    /// to do.
    async fn list_again(&self, connector: &str, upstream: &Arc<Upstream>) -> bool {
        if self.waits(connector) || self.refusal(connector).is_some() {
            return true;
        }
        let Ok(found) = self.connector(connector) else {
            return true;
        };
        let listed = self.masked_tools(&found, upstream, false).await;
        let managing = self.managing.lock().await;
        if !self.still_connected(connector, upstream) {
            return true;
        }
        let before = self.of(connector);
        let failed = match listed {
            Err(_) => Some("they could not be listed"),
            Ok(tools) => {
                if self.settle_baseline(connector, &tools).await.is_err() {
                    Some("what had to be recorded about them could not be saved")
                } else {
                    let stored = upstream.store(&tools);
                    stored.err().map(|_| "the list could not be stored")
                }
            }
        };
        match failed {
            None => self.listed_now(connector),
            Some(what) => {
                self.unrefreshed().insert(connector.to_string(), what);
            }
        }
        let after = self.of(connector);
        drop(managing);
        let limit = self.host.name_limit;
        if before != after && offered_of(before, limit) != offered_of(after, limit) {
            self.tools_changed.send_replace(());
        }
        failed.is_none()
    }

    /// `connector` as the settings and its stored list have it now.
    fn of(&self, connector: &str) -> (Option<Connector>, Vec<Tool>) {
        let settings = self.locked().get(connector).cloned();
        (settings, self.catalog.load(connector).unwrap_or_default())
    }

    /// Whether `upstream` is still the connection of `connector`: removing or
    /// replacing a connector drops it.
    fn still_connected(&self, connector: &str, upstream: &Arc<Upstream>) -> bool {
        self.upstreams
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(connector)
            .is_some_and(|shared| Arc::ptr_eq(&shared.upstream, upstream))
    }

    /// Asks a connector's server for its tools, connecting if needed, and
    /// stores the answer for later listings. The answer is kept only if the
    /// connector is still the one asked, checked while nothing can remove
    /// it.
    pub async fn refresh_tools(&self, connector: &str) -> Result<usize, ErrorData> {
        self.refresh_tools_kinded(connector)
            .await
            .map_err(|failed| failed.error)
    }

    /// [`Proxy::refresh_tools`], its error with its kind.
    pub async fn refresh_tools_kinded(&self, connector: &str) -> Result<usize, Kinded<ErrorData>> {
        let gone = || {
            let why = format!("{connector}: no such connector");
            let error = ErrorData::invalid_params(why, None);
            Kinded::new(error, ProblemKind::NoSuchConnector)
        };
        let refused = |why: &str, kind| {
            let error = ErrorData::invalid_request(format!("{connector}: {why}"), None);
            Kinded::new(error, kind)
        };
        if self.waits(connector) {
            return Err(refused(WAITING, ProblemKind::Waiting));
        }
        if let Some(why) = self.refusal(connector) {
            return Err(refused(&why, ProblemKind::NotAllowed));
        }
        let upstream = self.upstream(connector).ok_or_else(gone)?;
        let found = self.connector(connector).map_err(|_| gone())?;
        let answer = self.masked_tools(&found, &upstream, true).await;
        let tools = {
            let _managing = self.managing.lock().await;
            // The one asked is still the connector's only if it is unchanged.
            let current = self.still_connected(connector, &upstream);
            if !current {
                return Err(match self.locked().get(connector) {
                    None => gone(),
                    Some(_) => Kinded::new(
                        ErrorData::invalid_params(
                            format!(
                                "{connector}: the connector changed while its tools were asked for"
                            ),
                            None,
                        ),
                        ProblemKind::ConnectorChanged,
                    ),
                });
            }
            let tools = answer?;
            let stored = match self.settle_baseline(connector, &tools).await {
                Ok(()) => upstream.store(&tools),
                Err(why) => {
                    let why = format!("{connector}: the tool list was not stored: {why}");
                    Err(ErrorData::internal_error(why, None))
                }
            };
            let stored = stored.map_err(|e| Kinded::new(e, ProblemKind::NotSaved));
            // A record made for this list may have moved what is offered.
            if stored.is_err() {
                self.tools_changed.send_replace(());
            }
            stored?;
            tools
        };
        self.listed_now(connector);
        self.tools_changed.send_replace(());
        Ok(tools.len())
    }

    /// Calls `tool` of `connector` for the host itself: whatever the
    /// connector's mode and what the person accepted, and asking nobody.
    ///
    /// The rest is as for any call: a connector that waits, is refused or
    /// needs a sign-in is not contacted, its secrets are masked in the answer
    /// and in the error, and the call has the same time limit. A call that
    /// failed is not repeated, and nothing is accepted or marked.
    ///
    /// No client reaches it. Never give it a name or an argument that came
    /// from one: that would answer the client without asking the person.
    pub async fn call_as_host(
        &self,
        connector: &str,
        tool: &str,
        arguments: Option<serde_json::Map<String, serde_json::Value>>,
    ) -> Result<CallToolResult, ErrorData> {
        let call = async {
            let gone = || {
                let why = format!("{connector}: no such connector");
                ErrorData::invalid_params(why, None)
            };
            let found = self.connector(connector).map_err(|_| gone())?;
            if !self.usable(&found)? {
                let why = format!("{connector}: {WAITING}");
                return Err(ErrorData::invalid_request(why, None));
            }
            let upstream = self.upstream(connector).ok_or_else(gone)?;
            let mut request = CallToolRequestParams::new(tool.to_string());
            request.arguments = arguments;
            self.run(&found, &upstream, request, false).await
        };
        call.await.map_err(|e| self.without_store_words(e))
    }

    /// Whether a call may go to `found` now: `false` while it waits for the
    /// person, an error that says why when it cannot be used.
    fn usable(&self, found: &Connector) -> Result<bool, ErrorData> {
        let connector = found.name.as_str();
        if found.unconfirmed {
            return Ok(false);
        }
        // A connector the rules refuse says which, and nothing of it runs.
        if let Some(why) = self.refusal(connector) {
            return Err(ErrorData::invalid_request(
                format!("{connector}: {why}"),
                None,
            ));
        }
        // A remote connector that cannot be used says why, and sends nothing.
        if let Kind::Remote { .. } = &found.kind {
            let why = match self.state(connector) {
                ConnectorState::Ready => return Ok(true),
                ConnectorState::Waiting => return Ok(false),
                ConnectorState::NeedsSignIn => {
                    remote::sign_in_first(connector, &self.host.app_name)
                }
                ConnectorState::Problem(why) => format!("{connector}: {why}"),
            };
            return Err(ErrorData::invalid_request(why, None));
        }
        Ok(true)
    }

    /// Runs a call already allowed, `request` naming the tool as its server
    /// does, and masks what comes back.
    async fn run(
        &self,
        found: &Connector,
        upstream: &Upstream,
        request: CallToolRequestParams,
        retry: bool,
    ) -> Result<CallToolResult, ErrorData> {
        let connector = found.name.as_str();
        // What the server answers is masked, so its secrets are read before
        // anything runs, and again after: a token refreshed meanwhile is
        // masked as the old and as the new one.
        let unread = |then: &str| {
            let why = format!("{connector}: its secrets could not be read{then}");
            ErrorData::internal_error(why, None)
        };
        let mut secrets = self
            .answer_secrets(found)
            .await
            .map_err(|_| unread(", so the call was not made"))?;
        let answer = upstream.call(request, retry).await;
        let withheld = match answer {
            Ok(_) => ": the call ran, but its answer is withheld",
            Err(_) => ": the call failed, and why is withheld",
        };
        secrets.extend(
            self.answer_secrets(found)
                .await
                .map_err(|_| unread(withheld))?,
        );
        // A server's error is masked as its results are. A large answer takes
        // long to walk, so it is walked off the async threads.
        let unmasked = {
            let why = format!("{connector}: its answer could not be masked{withheld}");
            ErrorData::internal_error(why, None)
        };
        let unwalked = unmasked.clone();
        tokio::task::spawn_blocking(move || {
            let masker = Masker::for_results(&secrets);
            let result = answer.map_err(|e| masker.error(e))?;
            masker.result(result).map_err(|_| unmasked)
        })
        .await
        .map_err(|_| unwalked)?
    }

    /// Starts asking for the tools of every connector whose stored list does
    /// not verify, without waiting for a client to list them: a host calls
    /// it when it starts. A list that does not verify is not among
    /// [`Proxy::problems`] until its server was asked and failed.
    ///
    /// Each connector is asked once while the proxy runs, whether this or a
    /// client's listing asked first. Nothing is started for a list that
    /// verifies or cannot be read, for a connector that needs a sign-in, or
    /// for one that is refused.
    ///
    /// Returns at once. The handle finishes when the checks this call
    /// started are over, and may be dropped: they run on without it. Call it
    /// within a Tokio runtime.
    pub fn check_unverified_lists(self: &Arc<Proxy>) -> tokio::task::JoinHandle<()> {
        let proxy = Arc::clone(self);
        tokio::spawn(async move {
            // Reading the lists and the secrets may take its time.
            let reader = Arc::clone(&proxy);
            let read =
                tokio::task::spawn_blocking(move || reader.listing_from(Catalog::brief, true));
            let Ok(listing) = read.await else {
                return;
            };
            let checks: Vec<_> = listing
                .untrusted
                .into_iter()
                .filter_map(|connector| Proxy::relist(&proxy, connector))
                .collect();
            futures::future::join_all(checks).await;
        })
    }

    /// Asks `connector`'s server for its tools again, because its stored list
    /// did not verify; `None` when it was asked before and either no listing
    /// has succeeded since or the interval has not passed. A listing that fails is among [`Proxy::problems`].
    fn relist(proxy: &Arc<Proxy>, connector: String) -> Option<tokio::task::JoinHandle<()>> {
        {
            // Read before the other lock is taken.
            let every = *proxy.relist_every.lock().unwrap_or_else(|e| e.into_inner());
            let mut relisted = proxy.relisted();
            let again = relisted
                .get(&connector)
                .is_none_or(|(at, listed)| *listed && at.elapsed() >= every);
            if !again {
                return None;
            }
            // A file that keeps failing to verify, however it is listed, has
            // its server asked at most once in the interval.
            relisted.insert(connector.clone(), (Instant::now(), false));
        }
        let proxy = Arc::clone(proxy);
        Some(tokio::spawn(async move {
            let Err(e) = proxy.refresh_tools_kinded(&connector).await else {
                return;
            };
            // Nothing to tell of a connector removed or listed meanwhile.
            let _managing = proxy.managing.lock().await;
            let still = proxy.catalog.brief(&connector);
            if still.is_err_and(|why| why == catalog::NOT_TRUSTED) {
                let why = format!("its tool list could not be read: {}", e.error.message);
                let kind = ProblemKind::ListNotVerified;
                proxy.hold_unlisted(Problem::new(&connector, why, kind));
            }
        }))
    }

    /// Signs a remote OAuth connector in, opening the person's browser, then
    /// lists its tools once and stores them. A listing that fails then does
    /// not undo the sign-in: it is reported among [`Proxy::problems`]. Only
    /// the host app calls this, when the person asks.
    pub async fn sign_in(&self, connector: &str) -> Result<(), ProxyError> {
        self.sign_in_kinded(connector)
            .await
            .map_err(|failed| failed.error)
    }

    /// [`Proxy::sign_in`], its error with its kind.
    pub async fn sign_in_kinded(&self, connector: &str) -> Result<(), Kinded<ProxyError>> {
        let refused = |why: &str, kind| about(connector, why, kind);
        if self.waits(connector) {
            return Err(refused(WAITING, ProblemKind::Waiting));
        }
        if let Some(why) = self.refusal(connector) {
            return Err(refused(&why, ProblemKind::NotAllowed));
        }
        // Taken before the settings are read: see `Life`.
        let life = self.life(connector);
        let replaced = || {
            let why = "it was removed or added again while signing in, so nothing was stored";
            refused(why, ProblemKind::ConnectorChanged)
        };
        let found = self.connector(connector).map_err(no_such)?;
        let (url, client_id) = match found.kind.clone() {
            Kind::Remote {
                url,
                auth: RemoteAuth::OAuth { client_id },
            } => (url, client_id),
            _ => {
                let why = "this connector does not sign in with OAuth";
                return Err(refused(why, ProblemKind::Invalid));
            }
        };
        let (secrets, name) = (Arc::clone(&self.host.secrets), connector.to_string());
        let query_secret = found.query_secret;
        let url = tokio::task::spawn_blocking(move || {
            remote::full_address(secrets.as_ref(), &name, &url, query_secret)
        })
        .await
        .unwrap_or_else(|_| {
            let why = "the secret store stopped".to_string();
            Err(Kinded::new(why, ProblemKind::SecretStore))
        })
        .map_err(|why| refused(&why.error, why.kind))?;
        // The query just read may be another connector's by now.
        if life.over() {
            return Err(replaced());
        }
        let signed = remote::sign_in(
            connector,
            &url,
            client_id.as_deref(),
            &self.host,
            self.options.start_timeout,
            life.clone(),
        )
        .await;
        // Nothing was stored once it is over, or the removal deleted it.
        if life.over() {
            return Err(replaced());
        }
        if let Err(Kinded { error: why, kind }) = signed {
            // The reason may hold what the server sent the browser back with:
            // with the secrets unreadable there is nothing to mask it with.
            let why = match self.answer_secrets(&found).await {
                Ok(mut secrets) => {
                    secrets.extend(url.query().into_iter().flat_map(remote::query_values));
                    Masker::for_results(&secrets).text(&why)
                }
                Err(_) => "its secrets could not be read, so why is withheld".to_string(),
            };
            let why = format!("the sign-in failed: {why}");
            return Err(refused(&why, kind));
        }
        self.settle(connector);
        // A connection opened before held no credentials.
        self.forget_upstream(connector);
        let listed = self.refresh_tools_kinded(connector).await;
        if let Some(e) = listed.err().filter(|_| !life.over()) {
            let why = format!(
                "its tool list could not be read after signing in: {}",
                e.error.message
            );
            let mut problem = Problem::new(connector, why, e.kind);
            problem.after_sign_in = true;
            self.hold_unlisted(problem);
            // Signed in, the tools stored before are offered again.
            self.tools_changed.send_replace(());
        }
        Ok(())
    }

    /// Forgets a remote connector's credentials and closes its connection.
    pub fn sign_out(&self, connector: &str) -> Result<(), ProxyError> {
        if let Kind::Remote { auth, .. } = self.kind(connector)? {
            remote::sign_out(self.host.secrets.as_ref(), connector, &auth).map_err(|e| {
                ProxyError::Connector(format!("{connector}: the secret store failed: {e}"))
            })?;
        }
        self.settle(connector);
        self.forget_upstream(connector);
        self.tools_changed.send_replace(());
        Ok(())
    }

    /// Adds a connector and stores its secrets, each `(name, value)` under
    /// [`secret_key`]: a local connector's secret variables, or a remote
    /// one's `header`. Nothing is stored unless the connector is valid and
    /// new and every secret is one it uses. Whatever an earlier connector by
    /// its name left in the secrets is deleted first, so a secret given no
    /// value is not set and an OAuth connector needs signing in.
    ///
    /// A remote address with a user name or password, and a variable that
    /// puts other code into a program (`DYLD_INSERT_LIBRARIES`, `LD_PRELOAD`,
    /// `LD_AUDIT`), are refused. The query of an address is taken out of it
    /// and stored as the secret `query`. Its tools are then listed once,
    /// if it can be used without signing in; a listing that fails does not
    /// undo the add and is among [`Proxy::problems`].
    ///
    /// The connector is read only with no marks, whatever it was handed in
    /// with: only [`Proxy::set_mode`] and the person's answer to a call change
    /// that. This is for what the person typed themselves: it runs at once.
    /// What a host got from elsewhere goes to [`Proxy::add_waiting`].
    pub async fn add(
        &self,
        connector: Connector,
        secrets: Vec<(String, String)>,
    ) -> Result<(), ProxyError> {
        let added = self.add_kinded(connector, secrets).await;
        added.map_err(|failed| failed.error)
    }

    /// [`Proxy::add`], its error with its kind.
    pub async fn add_kinded(
        &self,
        connector: Connector,
        secrets: Vec<(String, String)>,
    ) -> Result<(), Kinded<ProxyError>> {
        self.put_in(connector, secrets, Arrival::New).await
    }

    /// [`Proxy::add`] for a connector the person has not seen, such as an
    /// imported one: it is refused for the same reasons and stored the same
    /// way, but waits. Nothing of it runs, connects, signs in, or is listed or
    /// offered to a client, across restarts, until [`Proxy::confirm`]. A host
    /// shows it with [`Proxy::review`] and discards it with [`Proxy::remove`].
    pub async fn add_waiting(
        &self,
        connector: Connector,
        secrets: Vec<(String, String)>,
    ) -> Result<(), ProxyError> {
        let added = self.add_waiting_kinded(connector, secrets).await;
        added.map_err(|failed| failed.error)
    }

    /// [`Proxy::add_waiting`], its error with its kind.
    pub async fn add_waiting_kinded(
        &self,
        connector: Connector,
        secrets: Vec<(String, String)>,
    ) -> Result<(), Kinded<ProxyError>> {
        self.put_in(connector, secrets, Arrival::Waiting).await
    }

    /// [`Proxy::add`] for a connector the person already had in an older
    /// installation, handed over after the proxy started. It is stored as
    /// [`Proxy::start`] records one it finds in the settings with no list:
    /// its mode and marks are kept, nothing is accepted, and it is pending,
    /// so the tools of the first list the proxy stores that are declared read
    /// only or marked are offered and ask. None runs without asking. It is
    /// refused for the same reasons as by [`Proxy::add`], and its tools are
    /// listed once. One given as `unconfirmed` waits as it did: nothing of it
    /// runs or is listed until [`Proxy::confirm`].
    ///
    /// Only for what the person had: anything else goes to
    /// [`Proxy::add`] or [`Proxy::add_waiting`].
    pub async fn add_from_before(
        &self,
        connector: Connector,
        secrets: Vec<(String, String)>,
    ) -> Result<(), Kinded<ProxyError>> {
        self.put_in(connector, secrets, Arrival::FromBefore).await
    }

    async fn put_in(
        &self,
        connector: Connector,
        secrets: Vec<(String, String)>,
        arrival: Arrival,
    ) -> Result<(), Kinded<ProxyError>> {
        let (mut connector, mut secrets) = (connector, secrets);
        // One from before that the person had not confirmed yet still waits,
        // as it would had it been in the settings at the start.
        let waits = match arrival {
            Arrival::New => false,
            Arrival::Waiting => true,
            Arrival::FromBefore => connector.unconfirmed,
        };
        if arrival != Arrival::FromBefore {
            connector.mode = Mode::ReadOnly;
            connector.marks.clear();
        }
        connector.accepted = Some(BTreeMap::new());
        connector.pending = arrival == Arrival::FromBefore && !waits;
        connector.unconfirmed = waits;
        let name = connector.name.clone();
        let managing = self.managing.lock().await;
        let unfit = |e: SettingsError, kind| Kinded::new(ProxyError::Settings(e), kind);
        let fail = |why: String, kind| about(&name, &why, kind);
        self.locked()
            .clone()
            .add(connector.clone())
            .map_err(|e| unfit(e, ProblemKind::Invalid))?;
        if let Some(refusal) = settings::refused(&connector) {
            return Err(unfit(refusal.into(), ProblemKind::NotAllowed));
        }
        if let Some(query) = settings::take_query(&mut connector) {
            secrets.retain(|(secret, _)| secret != "query");
            secrets.push(("query".to_string(), query));
        }
        let uses = secret_names(&connector);
        if let Some((unknown, _)) = secrets.iter().find(|(s, _)| !uses.contains(s)) {
            let why = format!("{unknown} is not one of its secrets");
            return Err(fail(why, ProblemKind::Invalid));
        }
        // Should the save that converts the file fail, the secrets and the
        // tool list deleted below are put back.
        let (dir, store) = (self.host.dir.clone(), Arc::clone(&self.host.secrets));
        let (catalog, owner) = (self.catalog.clone(), name.clone());
        let names = [uses.as_slice(), &remote_names()].concat();
        let before = tokio::task::spawn_blocking(move || {
            Kept::before_conversion(&dir, store.as_ref(), &catalog, &owner, &names)
        })
        .await
        .unwrap_or_else(|_| Err("the secret store stopped".to_string()))
        .map_err(|why| fail(why, ProblemKind::SecretStore))?;
        // Whatever an earlier connector by this name left behind.
        self.forget(&name)
            .await
            .map_err(|why| fail(why, ProblemKind::LeftBehind))?;
        let store = Arc::clone(&self.host.secrets);
        let owner = name.clone();
        let earlier = uses_keys(&name, &uses);
        let stored = tokio::task::spawn_blocking(move || {
            // An earlier connector's secrets are never inherited: those this
            // one reads, and a remote one's header and sign-in.
            for key in &earlier {
                store
                    .delete(key)
                    .map_err(|e| format!("an earlier secret could not be deleted: {e}"))?;
            }
            remote::forget_all(store.as_ref(), &owner)
                .map_err(|e| format!("an earlier secret could not be deleted: {e}"))?;
            for (secret, value) in &secrets {
                store.put(&secret_key(&owner, secret), value).map_err(|e| {
                    // The store's message should hold no value; one that
                    // does is not repeated.
                    let e = e.to_string();
                    if secrets
                        .iter()
                        .any(|(_, v)| !v.is_empty() && e.contains(v.as_str()))
                    {
                        format!("the secret {secret} could not be stored")
                    } else {
                        format!("the secret {secret} could not be stored: {e}")
                    }
                })?;
            }
            Ok(())
        })
        .await
        .unwrap_or_else(|_| Err("the secret store stopped".to_string()));
        let added = match stored {
            Ok(()) => self
                .change(|s| s.add(connector).map(|()| true).map_err(|e| e.to_string()))
                .await
                .map_err(|why| Kinded::new(why, ProblemKind::NotSaved)),
            Err(why) => Err(Kinded::new(why, ProblemKind::SecretStore)),
        };
        if let Err(why) = added {
            // Nothing of a connector that was not added is kept.
            let (store, keys) = (Arc::clone(&self.host.secrets), uses_keys(&name, &uses));
            let (catalog, owner) = (self.catalog.clone(), name.clone());
            let _ = tokio::task::spawn_blocking(move || {
                for key in keys {
                    let _ = store.delete(&key);
                }
                before.restore(store.as_ref(), &catalog, &owner);
            })
            .await;
            return Err(fail(why.error, why.kind));
        }
        drop(managing);
        if self.state(&name) == ConnectorState::Ready {
            self.list_once(&name).await;
        }
        Ok(())
    }

    /// The server's tools with the connector's secrets masked, as they are
    /// stored, or why they could not be listed, masked the same way: every
    /// listing asked of a server is made here, so nothing it says is kept or
    /// returned as it came. The secrets are read before the server is asked
    /// and after, as for a call's result.
    async fn masked_tools(
        &self,
        connector: &Connector,
        upstream: &Upstream,
        start: bool,
    ) -> Result<Vec<Tool>, Kinded<ErrorData>> {
        let before = self.answer_secrets(connector).await;
        let listed = if start {
            upstream.tools().await
        } else {
            upstream.tools_if_running().await
        };
        let error = |why: &str, kind| {
            let why = format!("{}: {why}", connector.name);
            Kinded::new(ErrorData::internal_error(why, None), kind)
        };
        let after = self.answer_secrets(connector).await;
        let (Ok(mut secrets), Ok(after)) = (before, after) else {
            let why = match listed {
                Ok(_) => "its secrets could not be read, so its tools were not stored",
                Err(_) => {
                    "its secrets could not be read, so why its tools were not listed is withheld"
                }
            };
            return Err(error(why, ProblemKind::SecretStore));
        };
        secrets.extend(after);
        let tools = listed
            .map_err(|e| Kinded::new(Masker::for_results(&secrets).error(e.error), e.kind))?;
        mask_tools(&secrets, &tools).map_err(|_| {
            error(
                "its tool list could not be masked",
                ProblemKind::ListUnreadable,
            )
        })
    }

    /// What the person is to be shown of a connector before saying yes to it,
    /// with the fingerprint [`Proxy::confirm`] takes. Nothing is run or sent.
    pub async fn review(&self, name: &str) -> Result<Review, ProxyError> {
        let _managing = self.managing.lock().await;
        let connector = self.connector(name)?;
        self.reviewed(&connector).await
    }

    /// The person's yes to the waiting connector `name`, with the fingerprint
    /// [`Proxy::review`] gave of what they saw. A connector that is not that
    /// any more, in its definition or in any of its secrets, stays waiting.
    /// From here on it is as one added with [`Proxy::add`]: it is saved as
    /// confirmed first and its tools are then listed once. An error leaves it
    /// waiting, with nothing run.
    pub async fn confirm(&self, name: &str, fingerprint: &str) -> Result<(), ProxyError> {
        self.confirm_kinded(name, fingerprint)
            .await
            .map_err(|failed| failed.error)
    }

    /// [`Proxy::confirm`], its error with its kind.
    pub async fn confirm_kinded(
        &self,
        name: &str,
        fingerprint: &str,
    ) -> Result<(), Kinded<ProxyError>> {
        let refused = |why: &str, kind| about(name, why, kind);
        let managing = self.managing.lock().await;
        let connector = self.connector(name).map_err(no_such)?;
        if !connector.unconfirmed {
            return Err(refused(
                "it is not waiting to be confirmed",
                ProblemKind::Invalid,
            ));
        }
        if let Some(why) = self.refusal(name) {
            return Err(refused(&why, ProblemKind::NotAllowed));
        }
        let reviewed = self.reviewed(&connector).await;
        let reviewed = reviewed.map_err(|e| Kinded::new(e, ProblemKind::SecretStore))?;
        if reviewed.fingerprint != fingerprint {
            let why = "it changed since it was shown; review it again";
            return Err(refused(why, ProblemKind::ConnectorChanged));
        }
        self.change_connector(name, |c| {
            // Nothing was decided about a connector that never ran.
            c.marks.clear();
            c.accepted = Some(BTreeMap::new());
            c.pending = false;
            std::mem::replace(&mut c.unconfirmed, false)
        })
        .await
        .map_err(|e| Kinded::new(e, ProblemKind::NotSaved))?;
        drop(managing);
        if self.state(name) == ConnectorState::Ready {
            self.list_once(name).await;
        }
        Ok(())
    }

    /// [`Proxy::review`] of `connector`, its secrets read now.
    async fn reviewed(&self, connector: &Connector) -> Result<Review, ProxyError> {
        let (secrets, found) = (Arc::clone(&self.host.secrets), connector.clone());
        let stored = tokio::task::spawn_blocking(move || stored_secrets(secrets.as_ref(), &found))
            .await
            .unwrap_or_else(|_| Err("the secret store stopped".to_string()));
        let fail = |why: String| ProxyError::Connector(format!("{}: {why}", connector.name));
        let stored = stored.map_err(fail)?;
        // The definition and each secret's value, so a yes never lands on a
        // value the person did not see stored.
        let fingerprint = serde_json::to_vec(&(connector, &stored))
            .ok()
            .and_then(|bytes| self.catalog.seal(REVIEW, &bytes))
            .ok_or_else(|| fail("it could not be fingerprinted".to_string()))?;
        Ok(Review {
            name: connector.name.clone(),
            kind: ReviewKind::of(connector),
            secrets_set: stored.into_iter().map(|(name, _)| name).collect(),
            fingerprint,
        })
    }

    /// Lists a connector's tools once, just after it was added. A listing
    /// that fails is among [`Proxy::problems`]. What it found is kept only
    /// if the connector is still the one added, checked while nothing can
    /// remove it.
    async fn list_once(&self, name: &str) {
        let life = self.life(name);
        let (Some(upstream), Ok(found)) = (self.upstream(name), self.connector(name)) else {
            return;
        };
        // Not one that was added again to wait meanwhile.
        if found.unconfirmed {
            return;
        }
        let tools = self.masked_tools(&found, &upstream, true).await;
        let _managing = self.managing.lock().await;
        if life.over() {
            return;
        }
        let stored = match tools {
            Ok(tools) => match self.settle_baseline(name, &tools).await {
                Ok(()) => upstream.store(&tools),
                Err(why) => Err(ErrorData::internal_error(why, None)),
            }
            .map_err(|e| Kinded::new(e, ProblemKind::NotSaved)),
            Err(e) => Err(e),
        };
        if let Err(e) = stored {
            let why = format!("its tool list could not be read: {}", e.error.message);
            self.hold_unlisted(Problem::new(name, why, e.kind));
        } else {
            self.listed_now(name);
        }
        // A record made for this list may have moved what is offered, stored
        // or not.
        self.tools_changed.send_replace(());
    }

    /// Removes a connector with every secret it may hold (secret variables,
    /// a header, OAuth credentials), its stored tool list and its problems;
    /// its server stops once no call uses it. Once the removal is saved, a
    /// secret that cannot be deleted is the error; a stored tool list that
    /// cannot be is among [`Proxy::problems`].
    pub async fn remove(&self, name: &str) -> Result<(), ProxyError> {
        let _managing = self.managing.lock().await;
        let removed = self
            .locked()
            .get(name)
            .cloned()
            .ok_or_else(|| ProxyError::NoSuchConnector(name.to_string()))?;
        self.change(|s| Ok(s.remove(name).is_some()))
            .await
            .map_err(|why| ProxyError::Connector(format!("{name}: {why}")))?;
        // Saved: the secrets are deleted whatever else failed; what could
        // not be is the error, never a value.
        let store = Arc::clone(&self.host.secrets);
        tokio::task::spawn_blocking(move || delete_secrets(store.as_ref(), &removed))
            .await
            .unwrap_or_else(|_| Err("the secret store stopped".to_string()))
            .map_err(|why| ProxyError::Connector(format!("{name}: {why}")))
    }

    /// Sets which of a connector's tools are offered.
    pub async fn set_mode(&self, name: &str, mode: Mode) -> Result<(), ProxyError> {
        self.change_connector(name, |c| std::mem::replace(&mut c.mode, mode) != mode)
            .await
    }

    /// Takes the person's read-only mark off a tool: its calls ask again.
    ///
    /// One that waits for the person has nothing to take off and says it
    /// waits.
    pub async fn unmark(&self, name: &str, tool: &str) -> Result<(), ProxyError> {
        if self.waits(name) {
            return Err(ProxyError::Connector(format!("{name}: {WAITING}")));
        }
        self.change_connector(name, |c| take_off(c, tool)).await
    }

    /// Every stored tool of `connector`, for the person to decide about.
    /// Nothing is sent to its server.
    pub async fn tools(&self, connector: &str) -> Result<Vec<ConnectorTool>, ProxyError> {
        let _managing = self.managing.lock().await;
        let (found, tools) = self.decidable(connector).await?;
        Ok(tools
            .into_iter()
            .map(|tool| {
                let fingerprint = fingerprint(&tool);
                ConnectorTool {
                    suggestion: Suggestion::of(&tool),
                    standing: standing(&self.catalog, &found, &tool, &fingerprint),
                    fingerprint,
                    tool,
                }
            })
            .collect())
    }

    /// Takes the person's decisions about several of `connector`'s tools, all
    /// or none of them. Each names the tool as [`Proxy::tools`] showed it: one
    /// that changed since, or a destructive one accepted as read only, refuses
    /// them all.
    pub async fn decide(&self, connector: &str, choices: &[Choice]) -> Result<(), ProxyError> {
        let _managing = self.managing.lock().await;
        let (_, tools) = self.decidable(connector).await?;
        let refused = |why: String| ProxyError::Connector(format!("{connector}: {why}"));
        let mut taken = Vec::new();
        for choice in choices {
            let name = &choice.tool;
            let tool = tools
                .iter()
                .find(|t| t.name == name.as_str())
                .ok_or_else(|| refused(format!("it has no tool named {name}")))?;
            if fingerprint(tool) != choice.fingerprint {
                return Err(refused(format!("{name} changed since it was shown")));
            }
            if choice.reads && declared_destructive(tool) {
                let why = format!("{name} is destructive, so it is never read only");
                return Err(refused(why));
            }
            taken.push((choice, tool));
        }
        if taken.is_empty() {
            return Ok(());
        }
        let found = self.connector(connector)?;
        let kept: Vec<_> = taken
            .iter()
            .filter_map(|(choice, tool)| choice.reads.then_some(*tool))
            .collect();
        self.catalog
            .keep(connector, found.accepted.as_ref(), &kept)
            .map_err(|e| refused(format!("what was accepted could not be kept: {e}")))?;
        self.change_connector(connector, |c| {
            let before = (c.marks.clone(), c.accepted.clone(), c.pending);
            // What the person decided from a list is all there is to it.
            c.pending = false;
            for (choice, tool) in taken {
                if choice.reads {
                    let declared = declared_read_only(tool);
                    accept(c, &choice.tool, &choice.fingerprint, declared);
                } else {
                    take_off(c, &choice.tool);
                }
            }
            before != (c.marks.clone(), c.accepted.clone(), c.pending)
        })
        .await
    }

    /// `connector` and its stored tools as a person may be shown them: each
    /// name once, none that holds a secret.
    async fn decidable(&self, connector: &str) -> Result<(Connector, Vec<Tool>), ProxyError> {
        let refused = |why: String| ProxyError::Connector(format!("{connector}: {why}"));
        let found = self.connector(connector)?;
        if found.unconfirmed {
            return Err(refused(WAITING.to_string()));
        }
        if let Some(why) = self.refusal(connector) {
            return Err(refused(why));
        }
        let mut tools = self.read_tools(&found).await.map_err(refused)?;
        let mut names = BTreeSet::new();
        tools.retain(|t| !t.name.contains(MASK) && names.insert(t.name.clone()));
        Ok((found, tools))
    }

    /// The stored tools of `connector`, masked. A list not yet masked reads
    /// the secrets, off the async threads.
    async fn read_tools(&self, connector: &Connector) -> Result<Vec<Tool>, String> {
        if !self.catalog.unmasked(&connector.name) {
            return self.catalog.load(&connector.name);
        }
        let (catalog, secrets) = (self.catalog.clone(), Arc::clone(&self.host.secrets));
        let of = connector.clone();
        tokio::task::spawn_blocking(move || {
            masked_stored(&catalog, secrets.as_ref(), &of, Catalog::load, true)
        })
        .await
        .unwrap_or_else(|_| Err(NOT_MASKED.to_string()))
    }

    /// Forgets the program paired by `who`, and any pairing of the same
    /// program that could not be saved (see [`Proxy::unsaved_pairings`]).
    /// Its connections, open ones included, ask to pair again; a program
    /// that was neither leaves every connection as it is. An unverified
    /// program is never paired, so unpairing one changes nothing.
    pub async fn unpair(&self, who: &Proof) -> Result<(), ProxyError> {
        if let Proof::Unverified { .. } = who {
            return Ok(());
        }
        let mut removed = false;
        self.change(|s| {
            let before = s.paired.len();
            s.paired.retain(|p| p.proof != *who);
            removed = s.paired.len() != before;
            Ok(removed)
        })
        .await
        .map_err(ProxyError::Saving)?;
        let mut failures = self
            .pairing_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let before = failures.len();
        failures.retain(|(proof, ..)| !same_program(proof, who));
        if removed || failures.len() != before {
            self.unpairs.fetch_add(1, Ordering::SeqCst);
            self.tools_changed.send_replace(());
        }
        Ok(())
    }

    /// Changes connector `name` with `edit`, which answers whether it
    /// changed anything.
    async fn change_connector(
        &self,
        name: &str,
        edit: impl FnOnce(&mut Connector) -> bool,
    ) -> Result<(), ProxyError> {
        let mut missing = false;
        self.change(|s| match s.get_mut(name) {
            Some(c) => Ok(edit(c)),
            None => {
                missing = true;
                Ok(false)
            }
        })
        .await
        .map_err(|why| ProxyError::Connector(format!("{name}: {why}")))?;
        if missing {
            return Err(ProxyError::NoSuchConnector(name.to_string()));
        }
        Ok(())
    }

    /// Whether `connector` can be used now. Nothing is sent to its server.
    pub fn state(&self, connector: &str) -> ConnectorState {
        self.state_and_kind(connector).0
    }

    /// The kind of what [`Proxy::state`] says keeps `connector` from being
    /// used: none for one that is ready or waits.
    pub fn state_kind(&self, connector: &str) -> Option<ProblemKind> {
        self.state_and_kind(connector).1
    }

    fn state_and_kind(&self, connector: &str) -> (ConnectorState, Option<ProblemKind>) {
        let problem = |why: String, kind| (ConnectorState::Problem(why), Some(kind));
        if self.waits(connector) {
            return (ConnectorState::Waiting, None);
        }
        if let Some(why) = self.refusal(connector) {
            return problem(why, ProblemKind::NotAllowed);
        }
        let found = match self.connector(connector) {
            Ok(found) => found,
            Err(e) => return problem(e.to_string(), ProblemKind::NoSuchConnector),
        };
        match found.kind {
            Kind::Local { .. } => {
                let failures = self
                    .start_failures
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                match failures.get(connector) {
                    Some(why) => problem(why.error.clone(), why.kind),
                    None => (ConnectorState::Ready, None),
                }
            }
            Kind::Remote { auth, .. } => match self.fault(connector) {
                // Only credentials that could not be removed are held.
                Some(why) => problem(why, ProblemKind::SecretStore),
                None => remote::state(
                    self.host.secrets.as_ref(),
                    connector,
                    &auth,
                    found.query_secret,
                ),
            },
        }
    }

    fn kind(&self, connector: &str) -> Result<Kind, ProxyError> {
        self.connector(connector).map(|c| c.kind)
    }

    fn connector(&self, connector: &str) -> Result<Connector, ProxyError> {
        self.locked()
            .get(connector)
            .cloned()
            .ok_or_else(|| ProxyError::NoSuchConnector(connector.to_string()))
    }

    /// Drops the shared connection to `connector`, which records nothing
    /// from then on; the next use opens a new one.
    fn forget_upstream(&self, connector: &str) -> Option<Arc<Upstream>> {
        let mut upstreams = self.upstreams.lock().unwrap_or_else(|e| e.into_inner());
        let shared = upstreams.remove(connector)?;
        shared.retired.store(true, Ordering::SeqCst);
        Some(shared.upstream)
    }

    /// `error` as a calling client may be told it: without what the secret
    /// store's errors said, which may repeat a secret.
    fn without_store_words(&self, error: ErrorData) -> ErrorData {
        let said = self.store_said.lock().unwrap_or_else(|e| e.into_inner());
        Masker::new(&said).error(error)
    }

    /// [`values_to_mask`], read on a blocking thread: a store such as a
    /// keychain may take its time.
    async fn answer_secrets(&self, connector: &Connector) -> Result<Vec<String>, String> {
        let (secrets, connector) = (Arc::clone(&self.host.secrets), connector.clone());
        tokio::task::spawn_blocking(move || values_to_mask(secrets.as_ref(), &connector))
            .await
            .unwrap_or_else(|_| Err("the secret store stopped".to_string()))
    }

    /// [`stored_values`], read on a blocking thread.
    async fn secret_values(&self, connector: &Connector) -> Result<Vec<String>, String> {
        let (secrets, connector) = (Arc::clone(&self.host.secrets), connector.clone());
        tokio::task::spawn_blocking(move || stored_values(secrets.as_ref(), &connector))
            .await
            .unwrap_or_else(|_| Err("the secret store stopped".to_string()))
    }

    /// The one way to change the settings: `edit` changes a copy, which is
    /// saved and only then becomes the settings, so memory always matches the
    /// file. Changes run one at a time, so none is lost to another; the save
    /// runs on a blocking thread while the settings stay readable. `edit`
    /// answers whether it changed anything; nothing is saved when it did not.
    /// An error means nothing changed. A connector the change drops, or
    /// changes the kind of, is forgotten; what of it cannot be is among
    /// [`Proxy::problems`], since the change itself was made.
    pub(crate) async fn change(
        &self,
        edit: impl FnOnce(&mut Settings) -> Result<bool, String>,
    ) -> Result<(), String> {
        if self.change_quietly(edit).await? {
            self.tools_changed.send_replace(());
        }
        Ok(())
    }

    /// [`Proxy::change`] that tells no client: whether what they are offered
    /// may have moved, for the caller to tell.
    async fn change_quietly(
        &self,
        edit: impl FnOnce(&mut Settings) -> Result<bool, String>,
    ) -> Result<bool, String> {
        let _saving = self.saving.lock().await;
        let mut next = self.locked().clone();
        if !edit(&mut next)? {
            return Ok(false);
        }
        let saved = next.clone();
        let (dir, secrets) = (self.host.dir.clone(), Arc::clone(&self.host.secrets));
        tokio::task::spawn_blocking(move || settings::save(&dir, secrets.as_ref(), &saved))
            .await
            .map_err(|_| "the save stopped".to_string())?
            .map_err(|e| e.to_string())?;
        self.unsaved.store(false, Ordering::SeqCst);
        let before = std::mem::replace(&mut *self.locked(), next.clone());
        for old in &before.connectors {
            if next.get(&old.name).map(|c| &c.kind) != Some(&old.kind) {
                if let Err(why) = self.forget(&old.name).await {
                    self.leftovers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(old.name.clone(), Kinded::new(why, ProblemKind::LeftBehind));
                }
            }
        }
        Ok(!offers_alike(&before, &next))
    }

    /// Forgets everything kept about `connector` besides its settings and
    /// secrets: its problems, its stored tool list, and its connection, whose
    /// server stops once no call uses it and records nothing more.
    async fn forget(&self, connector: &str) -> Result<(), String> {
        // First, before anything of another connector by this name is stored.
        self.end_life(connector);
        let upstream = self.forget_upstream(connector);
        self.settle(connector);
        self.unrefreshed().remove(connector);
        self.relisted().remove(connector);
        for records in [&*self.start_failures, &self.mark_failures, &self.leftovers] {
            records
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(connector);
        }
        if let Some(upstream) = upstream {
            upstream.close().await;
        }
        self.catalog
            .remove(connector)
            .map_err(|e| format!("its stored tool list could not be deleted: {e}"))
    }

    /// Records, and saves, that the person accepted `tool` of `connector` as
    /// read only as it was shown, `fingerprint` standing for that.
    async fn mark(&self, connector: &str, tool: &Tool, fingerprint: &str) -> Result<(), String> {
        let _managing = self.managing.lock().await;
        let declared = declared_read_only(tool);
        let accepted = self.connector(connector).ok().and_then(|c| c.accepted);
        self.catalog
            .keep(connector, accepted.as_ref(), &[tool])
            .map_err(|e| format!("what was accepted could not be kept: {e}"))?;
        self.change(|settings| match settings.get_mut(connector) {
            Some(c) => {
                accept(c, &tool.name, fingerprint, declared);
                Ok(true)
            }
            None => Err(format!("{connector} is no longer a connector")),
        })
        .await
    }

    /// Before `coming`, a list the proxy is about to store, takes its place:
    /// saves a baseline that is not saved yet, and records what of it would
    /// have run without asking as accepted as no tool in particular, so it
    /// asks, for a connector that had no list to take one from. The caller
    /// holds `managing`.
    async fn settle_baseline(&self, connector: &str, coming: &[Tool]) -> Result<(), String> {
        let Ok(found) = self.connector(connector) else {
            return Ok(());
        };
        if !found.pending && !self.unsaved.load(Ordering::SeqCst) {
            return Ok(());
        }
        // Quietly: whoever stores the list tells the clients, once.
        self.change_quietly(|settings| {
            if let Some(c) = settings.get_mut(connector).filter(|c| c.pending) {
                let asking = baseline(c, coming, |_| String::new());
                let accepted = c.accepted.get_or_insert_with(BTreeMap::new);
                for (tool, stands) in asking {
                    accepted.entry(tool).or_insert(stands);
                }
                c.pending = false;
            }
            Ok(true)
        })
        .await
        .map(|_| ())
    }

    /// Marks a tool the person allowed as read only. A mark that cannot be
    /// saved is shown to the app and only means the next call asks again.
    async fn mark_allowed(&self, connector: &str, shown: &Tool, fingerprint: &str) -> bool {
        let tool = shown.name.as_ref();
        let marked = self.mark(connector, shown, fingerprint).await;
        let still_there = self.locked().get(connector).is_some();
        let mut failures = self.mark_failures.lock().unwrap_or_else(|e| e.into_inner());
        match marked {
            Ok(()) => {
                failures.remove(connector);
                true
            }
            Err(why) => {
                if still_there {
                    let why = format!("the read-only mark on {tool} could not be saved: {why}");
                    failures.insert(
                        connector.to_string(),
                        Kinded::new(why, ProblemKind::NotSaved),
                    );
                }
                false
            }
        }
    }

    /// Asks the person about one call of a tool that does not read. Returns
    /// whether the tool reads from now on, or the error the agent gets.
    async fn approve(
        &self,
        who: &ClientIdentity,
        name: &str,
        found: &Connector,
        stored: &Tool,
        listed: &str,
        arguments: Option<&rmcp::model::JsonObject>,
    ) -> Result<bool, ErrorData> {
        // Taken before asking: what is answered for a connector that was
        // removed meanwhile is no decision about the next one by its name.
        let life = self.life(found.name.as_str());
        let connector = found.name.as_str();
        let secrets = self
            .secret_values(found)
            .await
            .map_err(|why| ErrorData::internal_error(format!("{connector}: {why}"), None))?;
        let empty = rmcp::model::JsonObject::new();
        let arguments = arguments.unwrap_or(&empty);
        // Too large to show whole: not asked, so not allowed and not marked.
        // The agent is not told the size, which is measured after masking
        // and would tell it whether its arguments held a secret.
        let fields = fields(arguments, &secrets);
        // Each field counts what travels beside its name and value too.
        let taken: usize = fields.iter().map(|f| f.bytes + FIELD_BYTES).sum();
        if taken > APPROVAL_BYTES {
            return Err(ErrorData::invalid_request(
                format!(
                    "{name} was not asked: its arguments are too large to show, and an \
                     approval shows at most {APPROVAL_BYTES} bytes."
                ),
                None,
            ));
        }
        let markable = can_mark(stored);
        let ask = ToolApproval {
            client: who.name.clone(),
            connector: connector.to_string(),
            tool: stored.name.to_string(),
            fields,
            can_mark: markable,
            standing: standing(&self.catalog, found, stored, listed),
        };
        match self.host.approver.tool(ask).await {
            Decision::Allow => Ok(false),
            Decision::AllowReadOnly if markable && !life.over() => {
                Ok(self.mark_allowed(connector, stored, listed).await)
            }
            Decision::AllowReadOnly => Ok(false),
            Decision::Refuse => Err(ErrorData::invalid_request(
                format!("The person did not allow {name}."),
                None,
            )),
            Decision::Unavailable => Err(ErrorData::invalid_request(
                format!("Open {} to approve this.", self.host.app_name),
                None,
            )),
        }
    }

    /// Programs allowed whose pairing could not be saved, as they
    /// connected: what [`Proxy::problems`] names, with the proof that
    /// [`Proxy::unpair`] takes.
    pub fn unsaved_pairings(&self) -> Vec<ClientIdentity> {
        let failures = self
            .pairing_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        failures
            .iter()
            .map(|(proof, name, _)| ClientIdentity {
                name: name.clone(),
                proof: proof.clone(),
            })
            .collect()
    }

    /// Programs with an open connection whose pairing nobody answered, as
    /// they connected, each once, in the order they were first left: what the
    /// host shows as pending. A program paired since is not among them.
    pub fn unanswered_pairings(&self) -> Vec<ClientIdentity> {
        let waiting: Vec<ClientIdentity> = {
            let mut unanswered = self.unanswered.lock().unwrap_or_else(|e| e.into_inner());
            unanswered.retain(|(_, token)| token.strong_count() > 0);
            unanswered.iter().map(|(who, _)| who.clone()).collect()
        };
        let mut listed = Vec::new();
        for who in waiting {
            if !self.is_paired(&who) && !listed.contains(&who) {
                listed.push(who);
            }
        }
        listed
    }

    /// Lists the connection holding `token` as left without an answer, where
    /// it already was if it is there.
    fn left_unanswered(&self, who: &ClientIdentity, token: &Arc<Again>) {
        let token = Arc::downgrade(token);
        let mut unanswered = self.unanswered.lock().unwrap_or_else(|e| e.into_inner());
        // Those that ended are dropped here too, for a host that never reads.
        unanswered.retain(|(_, other)| other.strong_count() > 0);
        if !unanswered.iter().any(|(_, other)| other.ptr_eq(&token)) {
            unanswered.push((who.clone(), token));
        }
    }

    /// The person answered the connection holding `token`: it waits no more.
    fn answered(&self, token: &Arc<Again>) {
        let token = Arc::downgrade(token);
        self.unanswered
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(_, other)| !other.ptr_eq(&token));
    }

    /// The host itself, or a program paired by the same proof: a program
    /// that only copies a paired one's name does not pass, and an
    /// unverified one never does.
    fn is_paired(&self, who: &ClientIdentity) -> bool {
        match &who.proof {
            Proof::Host => true,
            Proof::Unverified { .. } => false,
            proof => self.locked().paired.iter().any(|p| p.proof == *proof),
        }
    }

    /// Remembers `who` as paired. An unsigned program's earlier pairing by
    /// the same path, for a file that has since changed, is replaced.
    /// A pairing that cannot be saved is shown to the app until a later
    /// pairing of the same program is saved, or it is refused or unpaired.
    /// An unverified program is never remembered.
    async fn pair(&self, who: &ClientIdentity) {
        if let Proof::Unverified { .. } = who.proof {
            return;
        }
        let paired = self
            .change(|s| {
                s.paired.retain(|p| !same_program(&p.proof, &who.proof));
                s.paired.push(who.clone());
                Ok(true)
            })
            .await;
        let mut failures = self
            .pairing_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        failures.retain(|(proof, ..)| !same_program(proof, &who.proof));
        if let Err(why) = paired {
            let why = format!("the pairing of {} could not be saved: {why}", who.name);
            failures.push((who.proof.clone(), who.name.clone(), why));
        }
    }

    /// Asks to pair `who` and records the answer. A verified program has one
    /// question at a time, and every connection of it waiting gets that
    /// answer. An unverified one is asked for each connection.
    async fn ask_to_pair(self: &Arc<Self>, who: &ClientIdentity) -> Decision {
        if let Proof::Unverified { .. } = who.proof {
            return self.put_pairing(who).await;
        }
        let question = {
            let mut asking = self.asking.lock().unwrap_or_else(|e| e.into_inner());
            asking.retain(|(_, q)| q.upgrade().is_some_and(|q| q.peek().is_none()));
            // The whole proof, not `same_program`: an unsigned program whose
            // file changed must not be let in by the answer for the old file.
            let waiting = asking
                .iter()
                .find(|(proof, _)| *proof == who.proof)
                .and_then(|(_, q)| q.upgrade());
            waiting.unwrap_or_else(|| {
                let (proxy, asker) = (Arc::clone(self), who.clone());
                let question = async move { proxy.put_pairing(&asker).await };
                let question = question.boxed().shared();
                if let Some(weak) = question.downgrade() {
                    asking.push((who.proof.clone(), weak));
                }
                question
            })
        };
        question.await
    }

    /// Asks the person once. No answer records nothing.
    async fn put_pairing(&self, who: &ClientIdentity) -> Decision {
        let decision = self.host.approver.pairing(who.clone()).await;
        match decision {
            // A pairing that cannot be saved still lets this connection
            // through and is shown to the app; the next one asks again.
            Decision::Allow | Decision::AllowReadOnly => self.pair(who).await,
            Decision::Refuse => self.refused(who),
            Decision::Unavailable => {}
        }
        decision
    }

    /// The person refused `who`: a pairing of it that could not be saved
    /// is settled.
    fn refused(&self, who: &ClientIdentity) {
        self.pairing_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(proof, ..)| !same_program(proof, &who.proof));
    }

    /// The host's tools unprefixed, then each connector's stored tools that
    /// its mode offers, qualified, in settings order.
    fn listing(&self) -> Listing {
        self.listing_from(Catalog::load, true)
    }

    /// The listing, with each connector's stored tools read by `load`; `keep`
    /// says whether a list masked on the way is stored back.
    fn listing_from(
        &self,
        load: fn(&Catalog, &str) -> Result<Vec<Tool>, String>,
        keep: bool,
    ) -> Listing {
        let mut tools = self
            .host
            .extra
            .as_ref()
            .map_or_else(Vec::new, |e| e.tools());
        let mut taken: BTreeSet<String> = tools.iter().map(|t| t.name.to_string()).collect();
        let mut problems = Vec::new();
        let mut untrusted = Vec::new();
        // Copy what is needed out of the lock: the files are read without it.
        let connectors = self.locked().connectors.clone();
        for connector in &connectors {
            let Connector {
                name,
                kind,
                mode,
                marks,
                accepted,
                ..
            } = connector;
            let accepted = accepted.as_ref();
            // Nothing of it is read or said until the person confirmed it.
            if connector.unconfirmed {
                continue;
            }
            if let Some(why) = self.refusal(name) {
                problems.push(Problem::new(name, why, ProblemKind::NotAllowed));
                continue;
            }
            if let Kind::Remote { .. } = kind {
                let (state, kind) = self.state_and_kind(name);
                match state {
                    ConnectorState::Ready => {}
                    ConnectorState::NeedsSignIn | ConnectorState::Waiting => continue,
                    ConnectorState::Problem(why) => {
                        let kind = kind.unwrap_or(ProblemKind::SecretStore);
                        problems.push(Problem::new(name, why, kind));
                        continue;
                    }
                }
            }
            let secrets = self.host.secrets.as_ref();
            let stored = match masked_stored(&self.catalog, secrets, connector, load, keep) {
                Ok(stored) => stored,
                Err(why) => {
                    // Said only once its server was asked and failed.
                    if why == catalog::NOT_TRUSTED {
                        untrusted.push(name.clone());
                    } else {
                        let kind = if why == NOT_MASKED {
                            ProblemKind::SecretStore
                        } else {
                            ProblemKind::ListUnreadable
                        };
                        problems.push(Problem::new(name, why, kind));
                    }
                    continue;
                }
            };
            for mut tool in stored {
                let original = tool.name.to_string();
                if original.contains(MASK) {
                    let why = "a tool was left out: its name holds a secret";
                    problems.push(Problem::new(name, why, ProblemKind::ToolLeftOut));
                    continue;
                }
                let limit = self.host.name_limit;
                let Some(full) = listed_name(name, &tool, *mode, marks, accepted, limit) else {
                    // A tool the mode does not offer is left out quietly.
                    if offered(&tool, *mode, marks, accepted) {
                        let why = if qualified(name, &original, usize::MAX).is_some() {
                            "its name is too long"
                        } else {
                            "its name is not valid"
                        };
                        let why = format!("tool {original} was left out: {why}");
                        problems.push(Problem::new(name, why, ProblemKind::ToolLeftOut));
                    }
                    continue;
                };
                if !taken.insert(full.clone()) {
                    let why =
                        format!("tool {original} was left out: its name clashes with another tool");
                    problems.push(Problem::new(name, why, ProblemKind::ToolLeftOut));
                    continue;
                }
                tool.name = full.into();
                tools.push(tool);
            }
        }
        Listing {
            tools,
            problems,
            untrusted,
        }
    }
}

/// What is refused of the connector `name`, and its kind.
fn about(name: &str, why: &str, kind: ProblemKind) -> Kinded<ProxyError> {
    Kinded::new(ProxyError::Connector(format!("{name}: {why}")), kind)
}

/// The error of asking for a connector there is none of.
fn no_such(error: ProxyError) -> Kinded<ProxyError> {
    Kinded::new(error, ProblemKind::NoSuchConnector)
}

/// The stored tools of `connector` as a client may be given them. A list not
/// yet masked is masked with the secrets, read here, and stored back when
/// `keep` says so; a secret that cannot be read is an error.
fn masked_stored(
    catalog: &Catalog,
    secrets: &dyn Secrets,
    connector: &Connector,
    load: fn(&Catalog, &str) -> Result<Vec<Tool>, String>,
    keep: bool,
) -> Result<Vec<Tool>, String> {
    let name = &connector.name;
    if !catalog.unmasked(name) {
        return load(catalog, name);
    }
    // The file as it was, so a newer one is never written over.
    let was = catalog.file(name).ok().flatten();
    let tools = catalog.load(name)?;
    let secrets = values_to_mask(secrets, connector).map_err(|_| NOT_MASKED.to_string())?;
    let masked = mask_tools(&secrets, &tools)
        .map_err(|_| "its tool list could not be masked".to_string())?;
    if let Some(was) = was.filter(|_| keep) {
        // One that cannot be stored is masked again the next time.
        let _ = catalog.mask_over(name, &was, &masked);
    }
    Ok(masked)
}

/// What the person decided about `tool`, which `fingerprint` stands for.
fn standing(catalog: &Catalog, connector: &Connector, tool: &Tool, fingerprint: &str) -> Standing {
    let name = tool.name.as_ref();
    let accepted = connector.accepted.as_ref().and_then(|a| a.get(name));
    let destructive = declared_destructive(tool);
    match accepted {
        Some(was) if was == fingerprint && !destructive => Standing::Accepted,
        Some(was) => {
            let change = catalog.kept(&connector.name, name, was).map(|before| {
                Box::new(ToolChange {
                    before,
                    after: version(tool),
                })
            });
            Standing::Changed(change)
        }
        None if connector.marks.contains(name) && !destructive => Standing::Changed(None),
        None => Standing::NotAccepted,
    }
}

/// Records that the person accepted `tool` as read only, as `fingerprint`
/// says it was shown. One its server did not call read only is also marked.
fn accept(connector: &mut Connector, tool: &str, fingerprint: &str, declared: bool) {
    let accepted = connector.accepted.get_or_insert_with(BTreeMap::new);
    accepted.insert(tool.to_string(), fingerprint.to_string());
    if !declared {
        connector.marks.insert(tool.to_string());
    }
}

/// Takes off `tool` whatever the person decided in its favour.
fn take_off(connector: &mut Connector, tool: &str) -> bool {
    let marked = connector.marks.remove(tool);
    let accepted = connector.accepted.as_mut();
    accepted.is_some_and(|a| a.remove(tool).is_some()) || marked
}

/// The values of `connector`'s secrets, for masking an approval's preview.
/// The error names what failed, never a value.
fn stored_values(secrets: &dyn Secrets, connector: &Connector) -> Result<Vec<String>, String> {
    match &connector.kind {
        Kind::Local { env, .. } => local::secret_values(&connector.name, env, secrets),
        Kind::Remote { url, auth } => remote::secret_values(secrets, &connector.name, auth)
            .and_then(|mut values| {
                values.extend(remote::query_secret_values(
                    secrets,
                    &connector.name,
                    url,
                    connector.query_secret,
                )?);
                Ok(values)
            })
            .map_err(|e| format!("the secret store failed: {e}")),
    }
}

/// The values to mask in what `connector`'s server says: [`stored_values`],
/// and what of a header's value is secret on its own.
fn values_to_mask(secrets: &dyn Secrets, connector: &Connector) -> Result<Vec<String>, String> {
    let mut values = stored_values(secrets, connector)?;
    if let Kind::Remote {
        auth: RemoteAuth::Header { .. },
        ..
    } = &connector.kind
    {
        // The header's value is the first of them, when it is set.
        let credentials = values.first().map(|v| remote::header_credentials(v));
        values.extend(credentials.unwrap_or_default());
    }
    Ok(values)
}

/// Every secret `connector` may hold that is stored, with its value. The error
/// names what could not be read, never a value or what the store said.
fn stored_secrets(
    secrets: &dyn Secrets,
    connector: &Connector,
) -> Result<Vec<(String, String)>, String> {
    let mut names = secret_names(connector);
    if let Kind::Remote { .. } = connector.kind {
        names.extend(remote_names());
    }
    names.sort();
    names.dedup();
    let mut stored = Vec::new();
    for name in names {
        let value = secrets
            .get(&secret_key(&connector.name, &name))
            .map_err(|_| format!("the secret {name} could not be read"))?;
        stored.extend(value.map(|value| (name, value)));
    }
    Ok(stored)
}

/// `tools` with `secrets` masked as they are in a result.
fn mask_tools(secrets: &[String], tools: &[Tool]) -> Result<Vec<Tool>, serde_json::Error> {
    let masker = Masker::for_results(secrets);
    tools.iter().map(|tool| masker.tool(tool)).collect()
}

/// Moves the query of each address that holds one to the secrets: the secret
/// first, the settings second, so a failure of either leaves the connector as
/// it was and loses nothing. Answers the connectors left that way.
fn move_queries(host: &Host, settings: &mut Settings) -> Vec<String> {
    let secrets = host.secrets.as_ref();
    let mut next = settings.clone();
    let (mut moved, mut unmoved) = (Vec::new(), Vec::new());
    for (c, was) in next.connectors.iter_mut().zip(&settings.connectors) {
        let Some(query) = settings::take_query(c) else {
            continue;
        };
        match secrets.put(&secret_key(&c.name, "query"), &query) {
            Ok(()) => moved.push(c.name.clone()),
            Err(_) => {
                *c = was.clone();
                unmoved.push(c.name.clone());
            }
        }
    }
    if moved.is_empty() {
        return unmoved;
    }
    match settings::save(&host.dir, secrets, &next) {
        Ok(()) => *settings = next,
        Err(_) => {
            for name in &moved {
                let _ = secrets.delete(&secret_key(name, "query"));
            }
            unmoved.extend(moved);
        }
    }
    unmoved
}

/// What of `tools` ran without asking before there was a record of what was
/// accepted: the first of each name that is declared read only or marked, and
/// not destructive, under what `stands` says of it.
fn baseline(
    connector: &Connector,
    tools: &[Tool],
    stands: impl Fn(&Tool) -> String,
) -> BTreeMap<String, String> {
    let mut names = BTreeSet::new();
    tools
        .iter()
        .filter(|t| names.insert(t.name.clone()))
        .filter(|t| {
            let marked = connector.marks.contains(t.name.as_ref());
            !declared_destructive(t) && (declared_read_only(t) || marked)
        })
        .map(|t| (t.name.to_string(), stands(t)))
        .collect()
}

/// The [`baseline`] of `connector` from its stored list, which is stored back
/// with each tool's fingerprint. `None` without a list that can be used: an
/// empty one is never guessed from that.
fn stored_baseline(
    catalog: &Catalog,
    secrets: &dyn Secrets,
    connector: &Connector,
) -> Option<BTreeMap<String, String>> {
    let was = catalog.file(&connector.name).ok().flatten()?;
    let tools = masked_stored(catalog, secrets, connector, Catalog::load, true).ok()?;
    // One that cannot be stored is compared by its whole tools all the same.
    let _ = catalog.mask_over(&connector.name, &was, &tools);
    let accepted = baseline(connector, &tools, fingerprint);
    let kept: Vec<_> = tools
        .iter()
        .filter(|t| accepted.get(t.name.as_ref()) == Some(&fingerprint(t)))
        .collect();
    // Without it the question about a change shows no earlier version.
    let _ = catalog.keep(&connector.name, None, &kept);
    Some(accepted)
}

/// Gives every connector from before its baseline, as its list is stored now,
/// or marks it as pending one, and saves them. A version 1 file with nothing
/// pending is left for the first change to convert. Whether a baseline is in
/// use that the file does not hold.
fn take_baselines(host: &Host, catalog: &Catalog, settings: &mut Settings) -> bool {
    let secrets = host.secrets.as_ref();
    let mut taken = false;
    let mut pending = false;
    for c in settings.connectors.iter_mut() {
        if c.accepted.is_some() {
            continue;
        }
        // One that waits never ran: nothing of it was ever accepted.
        let marker = secret_key(&c.name, UNRECORDED);
        let stored = if c.unconfirmed {
            Some(BTreeMap::new())
        } else if !matches!(secrets.get(&marker), Ok(None)) {
            // It had no list on a day that could not be recorded.
            None
        } else {
            stored_baseline(catalog, secrets, c)
        };
        // With no list to take it from, nothing of a later one is accepted.
        c.pending = stored.is_none();
        pending |= c.pending;
        c.accepted = Some(stored.unwrap_or_default());
        taken = true;
    }
    let saved = || {
        (pending || matches!(settings::is_version_1(&host.dir, secrets), Ok(false)))
            && settings::save(&host.dir, secrets, settings).is_ok()
    };
    let unsaved = taken && !saved();
    if unsaved {
        for c in settings.connectors.iter().filter(|c| c.pending) {
            // Kept where a data folder that cannot be written does not reach.
            let _ = secrets.put(&secret_key(&c.name, UNRECORDED), "1");
        }
    }
    unsaved
}

/// The tools of a connector, from its settings and stored list, that a client
/// would be offered.
fn offered_of((connector, tools): (Option<Connector>, Vec<Tool>), limit: usize) -> Vec<Tool> {
    let Some(c) = connector.filter(|c| !c.unconfirmed) else {
        return Vec::new();
    };
    tools
        .into_iter()
        .filter(|t| !t.name.contains(MASK))
        .filter(|t| {
            let accepted = c.accepted.as_ref();
            listed_name(&c.name, t, c.mode, &c.marks, accepted, limit).is_some()
        })
        .collect()
}

/// Whether the connectors of `a` and `b` offer the same tools, as far as the
/// settings say: a read-only mark moves none in read-and-send mode.
fn offers_alike(a: &Settings, b: &Settings) -> bool {
    let offers = |c: &Connector| {
        let chosen = (c.mode == Mode::ReadOnly).then(|| {
            let accepted = c.accepted.iter().flat_map(|a| a.keys());
            c.marks.iter().chain(accepted).collect::<BTreeSet<_>>()
        });
        (
            c.name.clone(),
            c.kind.clone(),
            c.mode,
            chosen.map(|names| names.into_iter().cloned().collect::<Vec<_>>()),
            c.unconfirmed,
        )
    };
    a.connectors
        .iter()
        .map(offers)
        .eq(b.connectors.iter().map(offers))
}

/// The names of the secrets `connector` uses.
fn secret_names(connector: &Connector) -> Vec<String> {
    let mut names = match &connector.kind {
        Kind::Local { env, .. } => env
            .iter()
            .filter(|v| v.value == EnvValue::Secret)
            .map(|v| v.name.clone())
            .collect(),
        Kind::Remote {
            auth: RemoteAuth::Header { .. },
            ..
        } => vec!["header".to_string()],
        Kind::Remote { .. } => Vec::new(),
    };
    if connector.query_secret && matches!(connector.kind, Kind::Remote { .. }) {
        names.push("query".to_string());
    }
    names
}

fn uses_keys(connector: &str, names: &[String]) -> Vec<String> {
    names.iter().map(|n| secret_key(connector, n)).collect()
}

/// The names of the secrets a remote connector may hold, whichever way it
/// signs in and whatever its address holds.
fn remote_names() -> [String; 3] {
    [
        "header".to_string(),
        "oauth".to_string(),
        "query".to_string(),
    ]
}

/// What is stored under a name before a change deletes it, to put back if
/// the file cannot be converted.
#[derive(Default)]
struct Kept {
    secrets: Vec<(String, String)>,
    list: Option<Vec<u8>>,
}

impl Kept {
    /// Reads `connector`'s secrets `names` and its stored tool list while the
    /// file is still to be converted; otherwise keeps nothing. An error names
    /// what could not be read and never repeats the store's text, which may
    /// hold a value.
    fn before_conversion(
        dir: &Path,
        secrets: &dyn Secrets,
        catalog: &Catalog,
        connector: &str,
        names: &[String],
    ) -> Result<Kept, String> {
        let converting = settings::is_version_1(dir, secrets).map_err(|e| match e {
            SettingsError::Secret(_) => {
                "the secret that signs the settings could not be read".to_string()
            }
            e => e.to_string(),
        })?;
        let mut kept = Kept::default();
        if !converting {
            return Ok(kept);
        }
        for name in names {
            let key = secret_key(connector, name);
            let value = secrets
                .get(&key)
                .map_err(|_| format!("the secret {name} could not be read"))?;
            kept.secrets.extend(value.map(|v| (key, v)));
        }
        kept.list = catalog
            .file(connector)
            .map_err(|e| format!("its stored tool list could not be read: {e}"))?;
        Ok(kept)
    }

    /// Puts back what was kept, as far as the store and the disk allow.
    fn restore(self, secrets: &dyn Secrets, catalog: &Catalog, connector: &str) {
        for (key, value) in self.secrets {
            let _ = secrets.put(&key, &value);
        }
        if let Some(list) = self.list {
            let _ = catalog.put_back(connector, &list);
        }
    }
}

/// Deletes every secret `c` may hold, trying each. The error names every
/// secret that could not be deleted, never a value.
fn delete_secrets(secrets: &dyn Secrets, c: &Connector) -> Result<(), String> {
    // No secret: one left behind says nothing once a baseline is recorded.
    let _ = secrets.delete(&secret_key(&c.name, UNRECORDED));
    let failures: Vec<String> = match &c.kind {
        Kind::Local { .. } => secret_names(c)
            .into_iter()
            .filter_map(|name| {
                let deleted = secrets.delete(&secret_key(&c.name, &name));
                deleted
                    .err()
                    .map(|e| format!("the secret {name} could not be deleted: {e}"))
            })
            .collect(),
        Kind::Remote { .. } => remote::forget_all(secrets, &c.name)
            .err()
            .map(|e| format!("its credentials could not be deleted: {e}"))
            .into_iter()
            .collect(),
    };
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

/// Whether two proofs are the same program, an unsigned one by its path.
/// An unverified proof is never the same program as any, itself included.
fn same_program(a: &Proof, b: &Proof) -> bool {
    match (a, b) {
        (Proof::Unverified { .. }, _) | (_, Proof::Unverified { .. }) => false,
        (Proof::Unsigned { path: x, .. }, Proof::Unsigned { path: y, .. }) => x == y,
        _ => a == b,
    }
}

/// What a connection's program was answered when it asked to pair.
enum Pairing {
    /// Allowed, before the unpairing numbered here.
    Allowed { unpairs: u64 },
    /// Not allowed: the error its calls answer.
    Refused(String),
    /// Nobody answered, before the host's notice numbered here.
    Unanswered { notices: u64 },
}

/// One connected program's view of the proxy.
pub struct ProxyClient {
    proxy: Arc<Proxy>,
    who: ClientIdentity,
    /// Held while the person is asked, so a connection asks once.
    pairing: tokio::sync::Mutex<Option<Pairing>>,
    /// Lives as long as the connection: what lists it as unanswered.
    token: Arc<Again>,
    /// The changes of the tools since this connection was made.
    changes: watch::Receiver<()>,
    /// Tells the client of those changes while the connection is open.
    telling: Mutex<Option<Telling>>,
}

/// Tells one connection to list its tools again, and nobody else.
type Again = watch::Sender<()>;

/// A task that ends with its connection.
struct Telling(tokio::task::JoinHandle<()>);

impl Drop for Telling {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl ProxyClient {
    /// Lets a paired program through. Any other is asked about once per
    /// connection; allowed, it is remembered in the settings, unless it is
    /// unverified, which only this connection lets through. Refused, the
    /// error its calls answer. With nobody answering, an error too, and the
    /// connection is listed as waiting: it asks again only after
    /// [`Proxy::someone_can_be_asked`], and nothing is saved.
    async fn admit(&self) -> Result<(), String> {
        let proxy = &self.proxy;
        if proxy.is_paired(&self.who) {
            return Ok(());
        }
        let mut pairing = self.pairing.lock().await;
        // Both read before asking: what happens while the question waits
        // counts as after it.
        let unpairs = proxy.unpairs.load(Ordering::SeqCst);
        let notices = proxy.notices.load(Ordering::SeqCst);
        let (name, app) = (&self.who.name, &proxy.host.app_name);
        let unanswered = || format!("Open {app} to pair {name}.");
        match &*pairing {
            _ if proxy.is_paired(&self.who) => return Ok(()),
            Some(Pairing::Refused(why)) => return Err(why.clone()),
            Some(Pairing::Allowed { unpairs: then }) if *then == unpairs => return Ok(()),
            Some(Pairing::Unanswered { notices: then }) if *then == notices => {
                return Err(unanswered())
            }
            _ => {}
        }
        let (answer, admitted) = match proxy.ask_to_pair(&self.who).await {
            Decision::Allow | Decision::AllowReadOnly => {
                proxy.answered(&self.token);
                (Pairing::Allowed { unpairs }, Ok(()))
            }
            Decision::Refuse => {
                proxy.answered(&self.token);
                let why = format!("{name} is not paired with {app}.");
                (Pairing::Refused(why.clone()), Err(why))
            }
            Decision::Unavailable => {
                proxy.left_unanswered(&self.who, &self.token);
                // A notice that came while the question waited found this
                // connection not listed yet: it is told now, not left out.
                if proxy.notices.load(Ordering::SeqCst) != notices {
                    self.token.send_replace(());
                }
                (Pairing::Unanswered { notices }, Err(unanswered()))
            }
        };
        *pairing = Some(answer);
        admitted
    }
}

impl ServerHandler for ProxyClient {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
    }

    /// From here on the client is told when its tools may have changed, so a
    /// session that stays open lists them again.
    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        let mut changes = self.changes.clone();
        let mut again = self.token.subscribe();
        let task = tokio::spawn(async move {
            loop {
                let open = tokio::select! {
                    changed = changes.changed() => changed.is_ok(),
                    asked = again.changed() => asked.is_ok(),
                };
                if !open || context.peer.notify_tool_list_changed().await.is_err() {
                    return;
                }
            }
        });
        *self.telling.lock().unwrap_or_else(|e| e.into_inner()) = Some(Telling(task));
    }

    /// Newer clients are told through a subscription of theirs instead.
    fn accepted_subscription_filter(
        &self,
        requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(requested.supported_by(&self.get_info().capabilities))
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let mut changes = self.changes.clone();
        let mut again = self.token.subscribe();
        loop {
            let open = tokio::select! {
                () = context.cancelled() => return Ok(()),
                changed = changes.changed() => changed.is_ok(),
                asked = again.changed() => asked.is_ok(),
            };
            if !open || context.sink().notify_tool_list_changed().await.is_err() {
                return Ok(());
            }
        }
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = if self.admit().await.is_ok() {
            // Allowed after the client stopped waiting for this answer: it is
            // told to list again.
            if context.ct.is_cancelled() {
                self.proxy.tools_changed.send_replace(());
            }
            let listing = self.proxy.listing();
            for connector in listing.untrusted {
                Proxy::relist(&self.proxy, connector);
            }
            listing.tools
        } else {
            Vec::new()
        };
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let proxy = &self.proxy;
        self.admit()
            .await
            .map_err(|why| ErrorData::invalid_request(why, None))?;
        // Cancelled while the person was asked to pair: nobody waits for it.
        if context.ct.is_cancelled() {
            return Err(ErrorData::internal_error("The call was cancelled.", None));
        }
        let name = request.name.to_string();
        // The host's own tools are listed unprefixed, ahead of the
        // connectors', so the same name reaches them here. They carry their
        // own approvals, if any.
        if let Some(extra) = &proxy.host.extra {
            if extra.tools().iter().any(|t| t.name == name) {
                return Ok(extra.call(request, self.who.clone()).await?.into());
            }
        }
        self.call_connector(request, context)
            .await
            .map_err(|e| proxy.without_store_words(e))
    }
}

impl ProxyClient {
    /// Runs one call of a connector's tool.
    async fn call_connector(
        &self,
        mut request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let proxy = &self.proxy;
        let name = request.name.to_string();
        let not_available = || ErrorData::invalid_params(format!("{name} is not available"), None);
        let (connector, tool) = split(&name).ok_or_else(not_available)?;
        let found = proxy.connector(connector).map_err(|_| not_available())?;
        let mode = found.mode;
        if !proxy.usable(&found)? {
            return Err(not_available());
        }
        // A list not yet masked is masked first, which reads the secrets.
        let stored = proxy.read_tools(&found).await;
        if stored.as_ref().is_err_and(|why| why == NOT_MASKED) {
            let why =
                format!("{connector}: its secrets could not be read, so the call was not made");
            return Err(ErrorData::internal_error(why, None));
        }
        let stored = stored
            .unwrap_or_default()
            .into_iter()
            .find(|t| t.name == tool);
        // Only what the listing offers right now may run; the server is not
        // contacted otherwise.
        let limit = proxy.host.name_limit;
        let Some(stored) = stored.filter(|t| {
            let accepted = found.accepted.as_ref();
            listed_name(connector, t, mode, &found.marks, accepted, limit).as_deref() == Some(&name)
        }) else {
            return Err(not_available());
        };
        // A tool that reads runs; any other waits for the person, before
        // any server is contacted.
        let shown = fingerprint(&stored);
        // Not while its server's tools are to be listed and have not been.
        let stale = proxy.unrefreshed().contains_key(connector);
        let mut retry = !stale && reads(&stored, &shown, found.accepted.as_ref());
        if !retry {
            let marked = proxy
                .approve(
                    &self.who,
                    &name,
                    &found,
                    &stored,
                    &shown,
                    request.arguments.as_ref(),
                )
                .await?;
            // Given up while the person was asked: nobody waits for it.
            if context.ct.is_cancelled() {
                return Err(ErrorData::internal_error("The call was cancelled.", None));
            }
            // The person may have changed the connector while asked: the
            // call runs only if the listing still offers it.
            let Some(now) = proxy.locked().get(connector).cloned().filter(|c| {
                let accepted = c.accepted.as_ref();
                let offered = listed_name(connector, &stored, c.mode, &c.marks, accepted, limit);
                !c.unconfirmed && offered.as_deref() == Some(&name)
            }) else {
                return Err(not_available());
            };
            // A list may have been stored meanwhile: only what the person was
            // shown runs.
            let listed = proxy.read_tools(&now).await.map_err(|why| {
                let why = format!("{name} did not run: after the person was asked, {why}.");
                ErrorData::internal_error(why, None)
            })?;
            let again = listed.iter().find(|t| t.name == tool);
            if again.map(fingerprint) != Some(shown.clone()) {
                let why = format!("{name} changed while the person was asked, so it did not run.");
                return Err(ErrorData::invalid_request(why, None));
            }
            retry = marked || reads(&stored, &shown, now.accepted.as_ref());
        }
        let found = proxy.connector(connector).map_err(|_| not_available())?;
        // Taken before `run` reads the secrets, which can take long: a
        // connector replaced meanwhile must not get the call allowed for the
        // earlier one, nor have its answer masked with the earlier secrets.
        let upstream = proxy.upstream(connector).ok_or_else(not_available)?;
        request.name = tool.to_string().into();
        let result = proxy.run(&found, &upstream, request, retry).await?;
        Ok(result.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::Mode;
    use crate::host::{Approver, MemorySecrets};
    use crate::settings::Connector;
    use futures::future::BoxFuture;
    use rmcp::ServiceExt;
    use std::sync::OnceLock;

    /// While asked, changes the settings as `meanwhile` says, then answers.
    struct Meanwhile {
        proxy: Arc<OnceLock<Arc<Proxy>>>,
        meanwhile: fn(&mut Settings),
        answer: Decision,
    }

    impl Approver for Meanwhile {
        fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
            let proxy = self.proxy.get().expect("the proxy is set").clone();
            let (meanwhile, answer) = (self.meanwhile, self.answer);
            Box::pin(async move {
                let changed = proxy.change(|settings| {
                    meanwhile(settings);
                    Ok(true)
                });
                changed.await.expect("the change is saved");
                answer
            })
        }
        fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
            Box::pin(async { Decision::Unavailable })
        }
    }

    /// Connector `db` in read-and-send, its program missing, `query` stored.
    fn proxy_with(
        meanwhile: fn(&mut Settings),
        answer: Decision,
    ) -> (tempfile::TempDir, Arc<Proxy>) {
        let dir = tempfile::tempdir().unwrap();
        let slot = Arc::new(OnceLock::new());
        let host = Host {
            secrets: Arc::new(MemorySecrets::new()),
            approver: Arc::new(Meanwhile {
                proxy: Arc::clone(&slot),
                meanwhile,
                answer,
            }),
            browser: Arc::new(|_| Ok(())),
            dir: dir.path().to_path_buf(),
            extra: None,
            name_limit: 48,
            app_name: "Test".into(),
        };
        let mut connector = Connector::new(
            "db",
            Kind::Local {
                command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
                args: vec![],
                env: vec![],
            },
        );
        connector.mode = Mode::ReadAndSend;
        let mut settings = Settings::default();
        settings.add(connector).unwrap();
        settings::save(dir.path(), host.secrets.as_ref(), &settings).unwrap();
        let query = Tool::new("query", "", Arc::new(serde_json::Map::new()));
        Catalog::open(dir.path(), host.secrets.as_ref())
            .store("db", &[query])
            .unwrap();
        let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
        slot.set(Arc::clone(&proxy)).ok();
        (dir, proxy)
    }

    async fn call(proxy: &Arc<Proxy>, tool: &str) -> String {
        let (server_io, client_io) = tokio::io::duplex(65536);
        let handler = proxy.client(ClientIdentity {
            name: "agent".into(),
            proof: Proof::Host,
        });
        tokio::spawn(async move {
            if let Ok(service) = handler.serve(server_io).await {
                let _ = service.waiting().await;
            }
        });
        let client = ().serve(client_io).await.unwrap();
        let error = client
            .call_tool(CallToolRequestParams::new(tool.to_string()))
            .await
            .unwrap_err();
        let _ = client.cancel().await;
        match error {
            rmcp::ServiceError::McpError(e) => e.message.to_string(),
            other => other.to_string(),
        }
    }

    /// Secrets whose reads of connectors' secrets wait until released,
    /// or 2 s at most.
    #[derive(Default)]
    struct SlowGet {
        inner: MemorySecrets,
        entered: std::sync::atomic::AtomicBool,
        released: std::sync::atomic::AtomicBool,
        timed_out: std::sync::atomic::AtomicBool,
    }

    impl Secrets for SlowGet {
        fn get(&self, key: &str) -> Result<Option<String>, crate::host::SecretError> {
            use std::sync::atomic::Ordering::SeqCst;
            if key.starts_with("connector/") {
                self.entered.store(true, SeqCst);
                let end = std::time::Instant::now() + Duration::from_secs(2);
                while !self.released.load(SeqCst) {
                    if std::time::Instant::now() > end {
                        self.timed_out.store(true, SeqCst);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            self.inner.get(key)
        }
        fn put(&self, key: &str, value: &str) -> Result<(), crate::host::SecretError> {
            self.inner.put(key, value)
        }
        fn delete(&self, key: &str) -> Result<(), crate::host::SecretError> {
            self.inner.delete(key)
        }
    }

    /// On a runtime of one thread: had the approval read the secrets there,
    /// nothing else could run until the store answered.
    #[tokio::test]
    async fn an_approval_reads_the_secrets_off_the_async_threads() {
        use std::sync::atomic::Ordering::SeqCst;
        let (dir, proxy) = proxy_with(|_| {}, Decision::Refuse);
        let secrets = Arc::new(SlowGet::default());
        let mut settings = proxy.settings();
        if let Kind::Local { env, .. } = &mut settings.get_mut("db").unwrap().kind {
            env.push(crate::settings::EnvVar {
                name: "TOKEN".into(),
                value: EnvValue::Secret,
            });
        }
        settings::save(dir.path(), secrets.as_ref(), &settings).unwrap();
        // Signed again: the list was signed with the first store's key.
        let query = Tool::new("query", "", Arc::new(serde_json::Map::new()));
        Catalog::open(dir.path(), secrets.as_ref())
            .store("db", &[query])
            .unwrap();
        let host = Host {
            secrets: Arc::clone(&secrets) as Arc<dyn Secrets>,
            approver: Arc::new(Meanwhile {
                proxy: Arc::new(OnceLock::from(Arc::clone(&proxy))),
                meanwhile: |_| {},
                answer: Decision::Refuse,
            }),
            browser: Arc::new(|_| Ok(())),
            dir: dir.path().to_path_buf(),
            extra: None,
            name_limit: 48,
            app_name: "Test".into(),
        };
        let (slow, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
        let calling = tokio::spawn(async move { call(&slow, "db__query").await });
        while !secrets.entered.load(SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        secrets.released.store(true, SeqCst);
        let answer = calling.await.unwrap();
        assert!(
            !secrets.timed_out.load(SeqCst),
            "the store was read in line"
        );
        assert_eq!(answer, "The person did not allow db__query.");
    }

    #[tokio::test]
    async fn a_tool_the_mode_stopped_offering_while_the_person_was_asked_does_not_run() {
        let (_dir, proxy) = proxy_with(
            |s| s.get_mut("db").unwrap().mode = Mode::ReadOnly,
            Decision::Allow,
        );
        assert_eq!(
            call(&proxy, "db__query").await,
            "db__query is not available"
        );
    }

    #[tokio::test]
    async fn a_connector_removed_while_the_person_was_asked_does_not_run() {
        for answer in [Decision::Allow, Decision::AllowReadOnly] {
            let (_dir, proxy) = proxy_with(
                |s| {
                    s.remove("db");
                },
                answer,
            );
            assert_eq!(
                call(&proxy, "db__query").await,
                "db__query is not available"
            );
        }
    }

    #[tokio::test]
    async fn marking_a_tool_of_a_connector_that_is_gone_is_an_error() {
        let (_dir, proxy) = proxy_with(|_| {}, Decision::Allow);
        let query = Tool::new("query", "", Arc::new(serde_json::Map::new()));
        assert!(proxy.mark("db", &query, "shown").await.is_ok());
        let removed = proxy.change(|settings| Ok(settings.remove("db").is_some()));
        removed.await.unwrap();
        let error = proxy.mark("db", &query, "shown").await.unwrap_err();
        assert!(error.contains("no longer"), "{error}");
    }

    #[tokio::test]
    async fn a_mode_set_while_a_mark_is_saved_and_the_mark_both_reach_the_file() {
        for _ in 0..20 {
            let (dir, proxy) = proxy_with(|_| {}, Decision::Allow);
            let query = Tool::new("query", "", Arc::new(serde_json::Map::new()));
            let (marked, moded) = tokio::join!(
                proxy.mark("db", &query, "shown"),
                proxy.set_mode("db", Mode::ReadOnly)
            );
            marked.unwrap();
            moded.unwrap();
            let loaded = settings::load(dir.path(), proxy.host.secrets.as_ref()).unwrap();
            let settings::Loaded::Read(saved) = loaded else {
                panic!("the saved settings are read back");
            };
            let file = saved.get("db").unwrap().clone();
            assert_eq!(file.mode, Mode::ReadOnly);
            assert!(file.marks.contains("query"));
            let memory = proxy.settings().get("db").unwrap().clone();
            assert_eq!((memory.mode, memory.marks), (file.mode, file.marks));
        }
    }

    #[tokio::test]
    async fn a_change_made_while_a_mark_is_saved_reaches_the_file_too() {
        let (dir, proxy) = proxy_with(|_| {}, Decision::Allow);
        let mode = proxy.change(|settings| {
            settings.get_mut("db").unwrap().mode = Mode::ReadOnly;
            Ok(true)
        });
        let query = Tool::new("query", "", Arc::new(serde_json::Map::new()));
        let (marked, moded) = tokio::join!(proxy.mark("db", &query, "shown"), mode);
        marked.unwrap();
        moded.unwrap();
        let loaded = settings::load(dir.path(), proxy.host.secrets.as_ref()).unwrap();
        let settings::Loaded::Read(saved) = loaded else {
            panic!("the saved settings are read back");
        };
        let file = saved.get("db").unwrap().clone();
        assert_eq!(file.mode, Mode::ReadOnly);
        assert!(file.marks.contains("query"));
        let memory = proxy.settings().get("db").unwrap().clone();
        assert_eq!((memory.mode, memory.marks), (file.mode, file.marks));
    }

    /// A proxy on the version 1 file, its secrets holding what an earlier
    /// connector named `new` left behind.
    fn proxy_on_version_1() -> (tempfile::TempDir, Arc<MemorySecrets>, Arc<Proxy>) {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecrets::new());
        let key = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
        secrets.put(crate::host::SETTINGS_KEY, &key).unwrap();
        for name in ["TOKEN", "header", "oauth"] {
            secrets.put(&secret_key("new", name), "earlier").unwrap();
        }
        let old = include_bytes!("../tests/fixtures/settings-v1.json");
        std::fs::write(dir.path().join("connectors.json"), old).unwrap();
        // A stored list for every connector of the file, so none is pending a
        // baseline and the start leaves the file as it is, and one for `new`.
        let catalog = Catalog::open(dir.path(), secrets.as_ref());
        for name in ["open", "keyed", "oauth", "dynamic", "files", "new"] {
            let tool = Tool::new("list", "", Arc::new(serde_json::Map::new()));
            catalog.store(name, &[tool]).unwrap();
        }
        secrets
            .put(&secret_key("files", "TOKEN"), "of files")
            .unwrap();
        let host = Host {
            secrets: Arc::clone(&secrets) as Arc<dyn Secrets>,
            approver: Arc::new(Meanwhile {
                proxy: Arc::new(OnceLock::new()),
                meanwhile: |_| {},
                answer: Decision::Refuse,
            }),
            browser: Arc::new(|_| Ok(())),
            dir: dir.path().to_path_buf(),
            extra: None,
            name_limit: 48,
            app_name: "Test".into(),
        };
        let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
        (dir, secrets, proxy)
    }

    async fn add_new(proxy: &Proxy) -> Result<(), ProxyError> {
        let connector = Connector::new(
            "new",
            Kind::Local {
                command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
                args: vec![],
                env: vec![crate::settings::EnvVar {
                    name: "TOKEN".into(),
                    value: EnvValue::Secret,
                }],
            },
        );
        proxy
            .add(connector, vec![("TOKEN".into(), "given".into())])
            .await
    }

    #[tokio::test]
    async fn an_add_whose_conversion_fails_once_is_applied() {
        let (dir, secrets, proxy) = proxy_on_version_1();
        let path = dir.path().join("connectors.json");
        crate::atomic::test_hook::fail_writes(&path, 1);
        add_new(&proxy).await.unwrap();
        let loaded = settings::load(dir.path(), secrets.as_ref()).unwrap();
        assert!(matches!(loaded, Loaded::Read(s) if s.get("new").is_some()));
        assert!(std::fs::read(path).unwrap().ends_with(b"}"));
        assert!(dir.path().join("connectors.json.v1").exists());
        let token = secrets.get(&secret_key("new", "TOKEN")).unwrap();
        assert_eq!(token.as_deref(), Some("given"));
    }

    #[tokio::test]
    async fn an_add_whose_conversion_fails_twice_leaves_everything_as_it_was() {
        let (dir, secrets, proxy) = proxy_on_version_1();
        let path = dir.path().join("connectors.json");
        let (old, settings) = (std::fs::read(&path).unwrap(), proxy.settings());
        let list = dir.path().join("tools/new.json");
        let listed = std::fs::read(&list).unwrap();
        crate::atomic::test_hook::fail_writes(&path, 2);
        assert!(add_new(&proxy).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), old);
        assert_eq!(proxy.settings(), settings);
        assert_eq!(std::fs::read(list).ok(), Some(listed));
        for name in ["TOKEN", "header", "oauth"] {
            let value = secrets.get(&secret_key("new", name)).unwrap();
            assert_eq!(value.as_deref(), Some("earlier"), "{name}");
        }
    }

    #[tokio::test]
    async fn no_other_change_whose_conversion_fails_twice_touches_anything() {
        use crate::atomic::test_hook::{fail_writes, failures_left};
        let (dir, secrets, proxy) = proxy_on_version_1();
        let path = dir.path().join("connectors.json");
        let list = dir.path().join("tools/files.json");
        // A tool to mark, besides the one the file has marked already.
        let tools = ["list", "other"].map(|n| Tool::new(n, "", Arc::new(serde_json::Map::new())));
        Catalog::open(dir.path(), secrets.as_ref())
            .store("files", &tools)
            .unwrap();
        let as_it_is = || {
            (
                std::fs::read(&path).unwrap(),
                std::fs::read(&list).unwrap(),
                secrets.get(&secret_key("files", "TOKEN")).unwrap(),
                proxy.settings(),
            )
        };
        let before = as_it_is();
        let paired = before.3.paired[1].clone();
        let unwritten = "the settings file could not be written: the file could not be written";
        // One failure more than the two attempts, to count them.
        let arm = || fail_writes(&path, 3);
        let failed_twice = |step: &str| {
            assert_eq!(failures_left(&path), 1, "{step}");
            assert_eq!(as_it_is(), before, "{step}");
        };

        arm();
        let error = proxy.remove("files").await.unwrap_err();
        assert_eq!(error.to_string(), format!("files: {unwritten}"));
        failed_twice("remove");

        arm();
        let error = proxy.set_mode("files", Mode::ReadOnly).await.unwrap_err();
        assert_eq!(error.to_string(), format!("files: {unwritten}"));
        failed_twice("set_mode");

        arm();
        let error = proxy.unmark("files", "list").await.unwrap_err();
        assert_eq!(error.to_string(), format!("files: {unwritten}"));
        failed_twice("unmark");

        arm();
        let error = proxy.unpair(&paired.proof).await.unwrap_err();
        assert!(
            matches!(&error, ProxyError::Saving(why) if why == unwritten),
            "{error:?}"
        );
        failed_twice("unpair");

        arm();
        let error = proxy.mark("files", &tools[1], "shown").await.unwrap_err();
        assert_eq!(error, unwritten);
        failed_twice("mark");

        let mut other = paired;
        other.name = "Other".into();
        other.proof = Proof::Signed {
            requirement: "identifier \"other\"".into(),
        };
        arm();
        proxy.pair(&other).await;
        assert_eq!(proxy.unsaved_pairings(), [other]);
        let why = format!("the pairing of Other could not be saved: {unwritten}");
        assert!(proxy.problems().contains(&("Other".to_string(), why)));
        failed_twice("pair");
    }

    #[tokio::test]
    async fn a_tool_list_that_cannot_be_put_back_stays_missing_and_the_add_error_stands() {
        use crate::atomic::test_hook::{fail_writes, failures_left};
        let (dir, secrets, proxy) = proxy_on_version_1();
        let path = dir.path().join("connectors.json");
        let list = dir.path().join("tools/new.json");
        fail_writes(&path, 2);
        fail_writes(&list, 1);
        let error = add_new(&proxy).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "new: the settings file could not be written: the file could not be written"
        );
        assert_eq!(failures_left(&list), 0);
        assert!(!list.exists());
        let token = secrets.get(&secret_key("new", "TOKEN")).unwrap();
        assert_eq!(token.as_deref(), Some("earlier"));
    }
    /// Answers each pairing with the next scripted decision, once let through.
    struct Held {
        asked: AtomicU64,
        answers: Mutex<Vec<Decision>>,
        gate: Arc<tokio::sync::Semaphore>,
    }

    impl Approver for Held {
        fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
            panic!("no tool is called")
        }
        fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let answer = self.answers.lock().unwrap().remove(0);
            let gate = Arc::clone(&self.gate);
            Box::pin(async move {
                gate.acquire().await.unwrap().forget();
                answer
            })
        }
    }

    #[tokio::test]
    async fn a_shared_pairing_question_gives_its_answer_once_and_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let held = Arc::new(Held {
            asked: AtomicU64::new(0),
            answers: Mutex::new(vec![
                Decision::Unavailable,
                Decision::Refuse,
                Decision::Allow,
                Decision::Allow,
            ]),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
        });
        let host = Host {
            secrets: Arc::new(MemorySecrets::new()),
            approver: held.clone(),
            browser: Arc::new(|_| Ok(())),
            dir: dir.path().to_path_buf(),
            extra: None,
            name_limit: 48,
            app_name: "Test".into(),
        };
        let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
        let who = ClientIdentity {
            name: "Editor".into(),
            proof: Proof::Signed {
                requirement: "identifier \"editor\"".into(),
            },
        };
        let asked = || held.asked.load(Ordering::SeqCst);
        // Nobody answers, then the person refuses: both waiters get each.
        for _ in 0..2 {
            let before = asked();
            let mut a = Box::pin(proxy.ask_to_pair(&who));
            let mut b = Box::pin(proxy.ask_to_pair(&who));
            assert!(futures::poll!(&mut a).is_pending());
            assert!(futures::poll!(&mut b).is_pending());
            assert_eq!(asked(), before + 1);
            held.gate.add_permits(1);
            let (a, b) = (a.await, b.await);
            assert!(matches!(a, Decision::Unavailable | Decision::Refuse));
            assert_eq!(a, b);
            assert_eq!(asked(), before + 1);
            assert!(!proxy.is_paired(&who));
        }
        // Every waiter gone: the question goes with them, and the next asks.
        let mut gone = Box::pin(proxy.ask_to_pair(&who));
        assert!(futures::poll!(&mut gone).is_pending());
        drop(gone);
        assert_eq!(asked(), 3);
        held.gate.add_permits(1);
        assert!(matches!(proxy.ask_to_pair(&who).await, Decision::Allow));
        assert_eq!(asked(), 4);
        assert!(proxy.is_paired(&who));
    }
}
