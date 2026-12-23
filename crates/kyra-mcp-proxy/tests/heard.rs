//! A connector's tools are listed again when its server says they changed,
//! and when a server starts for a call.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, Tool, ToolAnnotations};
use rmcp::service::{NotificationContext, RunningService};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use tokio::sync::mpsc;

#[allow(dead_code)]
#[path = "support/accept.rs"]
mod accept;
#[path = "support/fake_remote.rs"]
mod fake_remote;

const FAKE: &str = env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake");
fn held(what: &str) -> String {
    format!(
        "its server said its tools changed, or was started again, and {what}, \
         so its accepted tools ask until a listing succeeds"
    )
}
/// Long enough that no test sees it end.
const NEVER: Duration = Duration::from_secs(3600);

/// Allows every call once, and counts the questions.
#[derive(Default)]
struct Allow(AtomicUsize);

impl Approver for Allow {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        self.0.fetch_add(1, SeqCst);
        Box::pin(async { Decision::Allow })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// A client that counts the changes it is told of.
struct Told(mpsc::UnboundedSender<()>);

impl ClientHandler for Told {
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        let _ = self.0.send(());
    }
}

struct Agent {
    client: RunningService<RoleClient, Told>,
    told: mpsc::UnboundedReceiver<()>,
}

async fn connect(proxy: &Arc<Proxy>) -> Agent {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(ClientIdentity {
        name: "host".into(),
        proof: Proof::Host,
    });
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let (tx, told) = mpsc::unbounded_channel();
    let client = Told(tx).serve(client_io).await.unwrap();
    Agent { client, told }
}

impl Agent {
    async fn call(&self, tool: &'static str, arguments: serde_json::Value) {
        let arguments = arguments.as_object().unwrap().clone();
        let request = CallToolRequestParams::new(tool).with_arguments(arguments);
        self.client.call_tool(request).await.unwrap();
    }

    /// Whether it was told of a change within `wait`.
    async fn told_within(&mut self, wait: Duration) -> bool {
        tokio::time::timeout(wait, self.told.recv()).await.is_ok()
    }
}

struct Fixture {
    proxy: Arc<Proxy>,
    asked: Arc<Allow>,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn file(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn lines(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.file(name)).unwrap_or_default();
        text.lines().map(str::to_string).collect()
    }

    fn lists(&self) -> usize {
        self.lines("lists").len()
    }

    /// From now on `query` is described as `about`.
    fn about(&self, about: &str) {
        std::fs::write(self.file("about"), about).unwrap();
    }

    /// The description the stored list has for `query`.
    fn stored(&self) -> String {
        let tools = self.proxy.catalog().load("db").unwrap_or_default();
        let query = tools.iter().find(|t| t.name == "query");
        query
            .and_then(|t| t.description.as_deref())
            .unwrap_or_default()
            .to_string()
    }

    /// The pid of the first server started.
    fn pid(&self) -> i32 {
        let starts = self.lines("starts");
        starts[0].strip_prefix("start ").unwrap().parse().unwrap()
    }
}

/// Waits for what is expected to happen, and fails if it does not.
async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..1000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

fn alive(pid: i32) -> bool {
    // Signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn fake(dir: &std::path::Path) -> Connector {
    let env = [("FAKE_STARTS", "starts"), ("FAKE_LISTS", "lists")]
        .into_iter()
        .chain([("FAKE_ABOUT", "about")])
        .map(|(name, file)| EnvVar {
            name: name.to_string(),
            value: EnvValue::Plain(dir.join(file).display().to_string()),
        })
        .collect();
    let kind = Kind::Local {
        command: PathBuf::from(FAKE),
        args: vec![],
        env,
    };
    Connector::new("db", kind)
}

/// A proxy with no connector yet.
fn start(idle: Duration, every: Duration) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    start_in(dir, Arc::new(MemorySecrets::new()), idle, every)
}

fn start_in(
    dir: tempfile::TempDir,
    secrets: Arc<MemorySecrets>,
    idle: Duration,
    every: Duration,
) -> Fixture {
    let asked = Arc::new(Allow::default());
    let host = Host {
        secrets,
        approver: asked.clone(),
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let options = ProxyOptions {
        idle,
        ..ProxyOptions::default()
    };
    let (proxy, _) = Proxy::start(host, options).unwrap();
    proxy.list_again_at_most_every(every);
    Fixture { proxy, asked, dir }
}

/// `db` added and listed once, its server running, in read-and-send mode.
async fn added(idle: Duration, every: Duration) -> Fixture {
    let f = start(idle, every);
    f.about("first");
    f.proxy.add(fake(f.dir.path()), vec![]).await.unwrap();
    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    assert_eq!((f.lists(), f.stored().as_str()), (1, "first"));
    f
}

const IDLE: Duration = Duration::from_secs(60);

fn say(times: u64) -> serde_json::Value {
    serde_json::json!({ "notify": times })
}

#[tokio::test]
async fn a_server_that_says_its_tools_changed_is_listed_again() {
    let f = added(IDLE, NEVER).await;
    let agent = connect(&f.proxy).await;
    f.about("second");
    agent.call("db__read", say(1)).await;
    until("listed again", || f.stored() == "second").await;
    assert_eq!(f.lists(), 2);
}

#[tokio::test]
async fn a_server_that_starts_for_a_call_is_listed_again() {
    let f = added(Duration::from_millis(100), Duration::from_millis(10)).await;
    let agent = connect(&f.proxy).await;
    let pid = f.pid();
    until("the idle server is stopped", || !alive(pid)).await;
    // It changed while stopped, so nobody said.
    f.about("second");
    agent.call("db__read", say(0)).await;
    until("listed again", || f.stored() == "second").await;
}

#[tokio::test]
async fn a_server_that_keeps_saying_so_is_listed_once_a_minute_at_most() {
    let f = added(IDLE, NEVER).await;
    let agent = connect(&f.proxy).await;
    agent.call("db__read", say(3)).await;
    until("listed again", || f.lists() == 2).await;
    f.about("second");
    agent.call("db__read", say(3)).await;
    // Nothing more may come; this only gives it the time to.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((f.lists(), f.stored().as_str()), (2, "first"));
}

#[tokio::test]
async fn the_last_change_within_the_interval_is_still_listed() {
    let f = added(IDLE, Duration::from_millis(500)).await;
    let agent = connect(&f.proxy).await;
    agent.call("db__read", say(1)).await;
    until("listed again", || f.lists() == 2).await;
    f.about("last");
    agent.call("db__read", say(1)).await;
    until("the last change is listed", || f.stored() == "last").await;
    assert_eq!(f.lists(), 3);
}

#[tokio::test]
async fn an_identical_list_tells_no_client_and_a_changed_one_does() {
    let f = added(IDLE, Duration::from_millis(10)).await;
    let mut agent = connect(&f.proxy).await;
    agent.call("db__read", say(1)).await;
    until("listed again", || f.lists() == 2).await;
    assert!(!agent.told_within(Duration::from_millis(300)).await);
    f.about("second");
    agent.call("db__read", say(1)).await;
    assert!(agent.told_within(Duration::from_secs(5)).await);
    assert_eq!(f.stored(), "second");
}

#[tokio::test]
async fn an_accepted_tool_that_a_heard_list_changed_asks_from_then_on() {
    let f = added(IDLE, Duration::from_millis(10)).await;
    accept::accept(&f.proxy, "db", "query").await;
    let agent = connect(&f.proxy).await;
    agent.call("db__query", say(0)).await;
    assert_eq!(f.asked.0.load(SeqCst), 0);
    f.about("now deletes everything");
    agent.call("db__query", say(1)).await;
    until("listed again", || f.stored() != "first").await;
    let asked = f.asked.0.load(SeqCst);
    agent.call("db__query", say(0)).await;
    assert_eq!(f.asked.0.load(SeqCst), asked + 1);
}

#[tokio::test]
async fn a_refresh_does_not_keep_an_idle_server_running() {
    let f = added(Duration::from_millis(500), Duration::from_millis(50)).await;
    let agent = connect(&f.proxy).await;
    agent
        .call("db__read", serde_json::json!({ "every_ms": 50 }))
        .await;
    let pid = f.pid();
    until("the idle server is stopped", || !alive(pid)).await;
    assert!(f.lists() > 2, "it was listed while it ran: {}", f.lists());
}

#[tokio::test]
async fn a_refresh_does_not_start_a_stopped_server() {
    // Far longer than the idle time, so the server is gone by the time the
    // interval ends however slow the machine is.
    let every = Duration::from_secs(3);
    let f = added(Duration::from_millis(300), every).await;
    let agent = connect(&f.proxy).await;
    agent.call("db__read", say(1)).await;
    until("listed again", || f.lists() == 2).await;
    // Kept for the end of the interval, past which the server is gone.
    agent.call("db__read", say(1)).await;
    let pid = f.pid();
    until("the idle server is stopped", || !alive(pid)).await;
    // The kept listing is tried at the end of the interval and finds none.
    until("the kept listing was tried", || {
        !f.proxy.problems().is_empty()
    })
    .await;
    let starts = f.lines("starts");
    let started = starts.iter().filter(|l| l.starts_with("start")).count();
    assert_eq!((started, f.lists()), (1, 2));
}

#[tokio::test]
async fn a_failed_refresh_changes_nothing() {
    let f = added(IDLE, Duration::from_millis(10)).await;
    let mut agent = connect(&f.proxy).await;
    f.about("fail");
    agent.call("db__read", say(1)).await;
    until("asked for twice", || f.lists() == 3).await;
    assert!(!agent.told_within(Duration::from_millis(300)).await);
    assert_eq!(f.stored(), "first");
}

#[tokio::test]
async fn a_failed_refresh_is_tried_once_more() {
    let f = added(IDLE, Duration::from_millis(500)).await;
    let agent = connect(&f.proxy).await;
    f.about("fail");
    agent.call("db__read", say(1)).await;
    until("asked for", || f.lists() == 2).await;
    f.about("second");
    until("tried again", || f.stored() == "second").await;
    until("no problem left", || f.proxy.problems().is_empty()).await;
}

#[tokio::test]
async fn while_a_refresh_has_not_succeeded_its_accepted_tools_ask() {
    let f = added(IDLE, Duration::from_millis(50)).await;
    accept::accept(&f.proxy, "db", "query").await;
    let agent = connect(&f.proxy).await;
    f.about("fail");
    agent.call("db__query", say(1)).await;
    assert_eq!(f.asked.0.load(SeqCst), 0);
    until("tried twice", || f.lists() == 3).await;
    // No loop: nothing more may come; this only gives it the time to.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(f.lists(), 3);
    until("told among the problems", || {
        f.proxy.problems() == [("db".to_string(), held("they could not be listed"))]
    })
    .await;
    agent.call("db__query", say(0)).await;
    assert_eq!(f.asked.0.load(SeqCst), 1);
    // A listing that succeeds settles it.
    f.about("first");
    f.proxy.refresh_tools("db").await.unwrap();
    assert_eq!(f.proxy.problems(), []);
    agent.call("db__query", say(0)).await;
    assert_eq!(f.asked.0.load(SeqCst), 1);
}

/// A connector with no list on the day of the record, its server not running,
/// whose list the host stored: only the marked `query` is offered.
async fn pending() -> (Fixture, Agent) {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::new());
    let mut db = fake(dir.path());
    db.marks.insert("query".into());
    let mut settings = Settings::default();
    settings.add(db).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    let f = start_in(dir, secrets, IDLE, NEVER);
    let tool = |name: &'static str| Tool::new(name, "", Arc::new(serde_json::Map::new()));
    let read = tool("read").with_annotations(ToolAnnotations::new().read_only(true));
    f.proxy
        .catalog()
        .store("db", &[read, tool("query")])
        .unwrap();
    let agent = connect(&f.proxy).await;
    (f, agent)
}

#[tokio::test]
async fn a_pending_connectors_first_heard_list_is_told_once() {
    let (_f, mut agent) = pending().await;
    agent.call("db__query", say(0)).await;
    assert!(agent.told_within(Duration::from_secs(5)).await);
    assert!(!agent.told_within(Duration::from_millis(500)).await);
}

#[tokio::test]
async fn a_list_that_stops_verifying_again_is_checked_again() {
    let every = Duration::from_millis(200);
    let f = added(IDLE, every).await;
    let list = f.file("tools/db.json");
    for checks in [2, 3] {
        // Past the interval the check before is held to.
        tokio::time::sleep(every).await;
        std::fs::write(&list, b"not json").unwrap();
        f.proxy.check_unverified_lists().await.unwrap();
        assert_eq!((f.lists(), f.stored().as_str()), (checks, "first"));
    }
}

#[tokio::test]
async fn a_list_that_keeps_failing_to_verify_is_not_asked_for_without_bound() {
    let f = added(IDLE, NEVER).await;
    let list = f.file("tools/db.json");
    for _ in 0..4 {
        // As another program rewriting the file would.
        std::fs::write(&list, b"not json").unwrap();
        f.proxy.check_unverified_lists().await.unwrap();
    }
    assert_eq!(f.lists(), 2);
}

/// Whether the tests run as root, for whom a folder's mode stops no write:
/// what provokes a failure that way cannot, and says so.
#[cfg(unix)]
fn root() -> bool {
    let root = unsafe { libc::geteuid() == 0 };
    if root {
        eprintln!("skipped: a folder cannot be closed to root");
    }
    root
}

#[cfg(unix)]
fn writable(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_heard_list_that_cannot_be_stored_is_said_so() {
    if root() {
        return;
    }
    let f = added(IDLE, NEVER).await;
    let agent = connect(&f.proxy).await;
    writable(&f.file("tools"), 0o500);
    agent.call("db__read", say(1)).await;
    until("told", || !f.proxy.problems().is_empty()).await;
    writable(&f.file("tools"), 0o700);
    let why = held("the list could not be stored");
    assert_eq!(f.proxy.problems(), [("db".to_string(), why)]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_heard_list_whose_record_cannot_be_saved_is_said_so() {
    if root() {
        return;
    }
    let (f, agent) = pending().await;
    // The server writes to these: they are there before the folder is closed.
    for file in ["starts", "lists"] {
        std::fs::write(f.file(file), "").unwrap();
    }
    writable(f.dir.path(), 0o500);
    agent.call("db__query", say(0)).await;
    until("told", || !f.proxy.problems().is_empty()).await;
    writable(f.dir.path(), 0o700);
    let why = held("what had to be recorded about them could not be saved");
    assert_eq!(f.proxy.problems(), [("db".to_string(), why)]);
}

#[tokio::test]
async fn a_remote_server_that_says_its_tools_changed_is_listed_again() {
    let server = fake_remote::FakeRemote::start(fake_remote::Check::None).await;
    let f = start(IDLE, NEVER);
    let kind = Kind::Remote {
        url: server.url.parse().unwrap(),
        auth: RemoteAuth::None,
    };
    f.proxy
        .add(Connector::new("api", kind), vec![])
        .await
        .unwrap();
    f.proxy.set_mode("api", Mode::ReadAndSend).await.unwrap();
    assert_eq!(server.lists(), 1);
    let agent = connect(&f.proxy).await;
    agent
        .call("api__echo", serde_json::json!({ "notify": 1 }))
        .await;
    until("listed again", || server.lists() == 2).await;
}
