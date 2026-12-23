//! Managing connectors: what only the host app does, when the person asks.
//! Every change is saved in the signed settings.

#[path = "support/accept.rs"]
mod accept;
#[path = "support/fake_remote.rs"]
mod fake_remote;
use accept::{accept, accept_declared};
use fake_remote::{Check, FakeRemote};
#[path = "support/faulty.rs"]
mod faulty;

use std::collections::{BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ConnectorState, Proxy, ProxyError, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, ErrorData};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use url::Url;

use faulty::Faulty;

/// Answers tool and pairing asks with the scripted decisions, in order,
/// counting each kind.
#[derive(Default)]
struct Scripted {
    tools: Mutex<VecDeque<Decision>>,
    pairings: Mutex<VecDeque<Decision>>,
    tool_asks: Mutex<usize>,
    pairing_asks: Mutex<usize>,
}

impl Scripted {
    fn new(tools: &[Decision], pairings: &[Decision]) -> Arc<Self> {
        Arc::new(Self {
            tools: Mutex::new(tools.iter().copied().collect()),
            pairings: Mutex::new(pairings.iter().copied().collect()),
            ..Self::default()
        })
    }

    fn tool_asks(&self) -> usize {
        *self.tool_asks.lock().unwrap()
    }

    fn pairing_asks(&self) -> usize {
        *self.pairing_asks.lock().unwrap()
    }
}

impl Approver for Scripted {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        *self.tool_asks.lock().unwrap() += 1;
        let d = self.tools.lock().unwrap().pop_front().expect("unscripted");
        Box::pin(async move { d })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        *self.pairing_asks.lock().unwrap() += 1;
        let d = self
            .pairings
            .lock()
            .unwrap()
            .pop_front()
            .expect("unscripted");
        Box::pin(async move { d })
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Faulty>,
    proxy: Arc<Proxy>,
}

fn host(dir: &Path, secrets: &Arc<Faulty>, approver: Arc<Scripted>) -> Host {
    Host {
        secrets: secrets.clone(),
        approver,
        browser: Arc::new(|_| Ok(())),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    }
}

fn fixture(settings: Settings, approver: Arc<Scripted>) -> Fixture {
    fixture_with(settings, approver, ProxyOptions::default())
}

fn fixture_with(settings: Settings, approver: Arc<Scripted>, options: ProxyOptions) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    let host = host(dir.path(), &secrets, approver);
    let (proxy, _) = Proxy::start(host, options).unwrap();
    Fixture {
        dir,
        secrets,
        proxy,
    }
}

impl Fixture {
    /// The settings a new proxy reads from the same files.
    fn saved(&self) -> Settings {
        let host = host(self.dir.path(), &self.secrets, Scripted::new(&[], &[]));
        Proxy::start(host, ProxyOptions::default())
            .unwrap()
            .0
            .settings()
    }

    fn secret(&self, connector: &str, name: &str) -> Option<String> {
        self.secrets.get(&secret_key(connector, name)).unwrap()
    }

    fn starts(&self) -> PathBuf {
        self.dir.path().join("starts")
    }

    fn list_file(&self, connector: &str) -> PathBuf {
        self.dir
            .path()
            .join("tools")
            .join(format!("{connector}.json"))
    }
}

/// Local connector `name` running the fake, its starts logged to `starts`,
/// with the secret variable `FAKE_TOKEN`.
fn fake(name: &str, dir: &Path) -> Connector {
    Connector::new(
        name,
        Kind::Local {
            command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
            args: vec![],
            env: vec![
                EnvVar {
                    name: "FAKE_STARTS".into(),
                    value: EnvValue::Plain(dir.join("starts").display().to_string()),
                },
                EnvVar {
                    name: "FAKE_TOKEN".into(),
                    value: EnvValue::Secret,
                },
            ],
        },
    )
}

fn token(value: &str) -> Vec<(String, String)> {
    vec![("FAKE_TOKEN".into(), value.into())]
}

fn pids(path: &Path) -> Vec<i32> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("start ")?.trim().parse().ok())
        .collect()
}

/// Waits up to 5 s for a process to be gone. Only unix can probe a
/// process this way.
#[cfg(unix)]
async fn gone(pid: i32) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    // SAFETY: signal 0 only checks that the process exists.
    while unsafe { libc::kill(pid, 0) == 0 } {
        if std::time::Instant::now() > end {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    true
}

type Client = RunningService<RoleClient, ()>;

fn the_host() -> ClientIdentity {
    ClientIdentity {
        name: "host".into(),
        proof: Proof::Host,
    }
}

fn editor() -> ClientIdentity {
    ClientIdentity {
        name: "Editor".into(),
        proof: Proof::Signed {
            requirement: "identifier \"editor\"".into(),
        },
    }
}

async fn connect(proxy: &Arc<Proxy>, who: ClientIdentity) -> Client {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(who);
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    ().serve(client_io).await.unwrap()
}

async fn names(client: &Client) -> Vec<String> {
    let tools = client.list_all_tools().await.unwrap();
    tools.into_iter().map(|t| t.name.to_string()).collect()
}

async fn call(client: &Client, tool: &str) -> Result<String, String> {
    let result = client
        .call_tool(CallToolRequestParams::new(tool.to_string()))
        .await
        .map_err(|e| match e {
            rmcp::ServiceError::McpError(ErrorData { message, .. }) => message.to_string(),
            other => other.to_string(),
        })?;
    let json = serde_json::to_value(&result).unwrap();
    Ok(json["content"][0]["text"].as_str().unwrap().to_string())
}

fn problems_of(proxy: &Proxy, connector: &str) -> Vec<String> {
    proxy
        .problems()
        .into_iter()
        .filter(|(c, _)| c == connector)
        .map(|(_, why)| why)
        .collect()
}

#[tokio::test]
async fn adding_a_local_connector_stores_its_secrets_and_lists_it_once() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    assert_eq!(f.secret("db", "FAKE_TOKEN").as_deref(), Some("tok-1"));
    assert!(f.list_file("db").exists(), "the tools were listed at add");
    assert_eq!(pids(&f.starts()).len(), 1);
    assert_eq!(f.saved().get("db"), f.proxy.settings().get("db"));
    // The settings file holds no secret.
    let file = std::fs::read_to_string(f.dir.path().join("connectors.json")).unwrap();
    assert!(!file.contains("tok-1"));
    accept_declared(&f.proxy, "db").await;
    let client = connect(&f.proxy, the_host()).await;
    assert_eq!(names(&client).await, ["db__read"]);
}

#[tokio::test]
async fn adding_checks_the_connector_and_its_secrets_before_storing_anything() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    let duplicate = f.proxy.add(fake("db", f.dir.path()), token("tok-2")).await;
    assert!(
        matches!(
            duplicate,
            Err(ProxyError::Settings(SettingsError::Duplicate(_)))
        ),
        "{duplicate:?}"
    );
    assert_eq!(f.secret("db", "FAKE_TOKEN").as_deref(), Some("tok-1"));
    let unknown = f
        .proxy
        .add(
            fake("other", f.dir.path()),
            vec![("NOPE".into(), "tok-3".into())],
        )
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(unknown, "other: NOPE is not one of its secrets");
    assert_eq!(f.secret("other", "NOPE"), None);
    assert!(f.proxy.settings().get("other").is_none());
    let invalid = f
        .proxy
        .add(fake("Bad Name", f.dir.path()), token("tok-4"))
        .await;
    assert!(
        matches!(
            invalid,
            Err(ProxyError::Settings(SettingsError::InvalidName(_)))
        ),
        "{invalid:?}"
    );
    assert_eq!(f.secret("Bad Name", "FAKE_TOKEN"), None);
}

#[tokio::test]
async fn removing_a_connector_deletes_its_secrets_and_list() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.secrets
        .put(&secret_key("keep", "FAKE_TOKEN"), "kept")
        .unwrap();
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    let pid = pids(&f.starts())[0];
    f.proxy.remove("db").await.unwrap();
    assert_eq!(f.secret("db", "FAKE_TOKEN"), None);
    assert!(!f.list_file("db").exists());
    assert!(f.proxy.settings().get("db").is_none());
    assert!(f.saved().get("db").is_none());
    assert_eq!(f.secret("keep", "FAKE_TOKEN").as_deref(), Some("kept"));
    #[cfg(unix)]
    assert!(gone(pid).await, "the server of a removed connector stopped");
    #[cfg(not(unix))]
    let _ = pid;
    let client = connect(&f.proxy, the_host()).await;
    assert!(names(&client).await.is_empty());
    assert!(matches!(
        f.proxy.remove("db").await,
        Err(ProxyError::NoSuchConnector(_))
    ));
}

#[tokio::test]
async fn removing_a_remote_connector_deletes_its_header_and_its_sign_in() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    let api = Connector::new(
        "api",
        Kind::Remote {
            // Nothing listens there: the listing at add fails.
            url: Url::parse("http://127.0.0.1:9/mcp").unwrap(),
            auth: RemoteAuth::Header {
                name: "Authorization".into(),
            },
        },
    );
    f.proxy
        .add(api, vec![("header".into(), "Bearer tok-1".into())])
        .await
        .unwrap();
    assert_eq!(f.secret("api", "header").as_deref(), Some("Bearer tok-1"));
    let problems = problems_of(&f.proxy, "api");
    assert!(!problems.is_empty(), "the failed listing is shown");
    assert!(
        problems.iter().all(|p| !p.contains("tok-1")),
        "{problems:?}"
    );
    // Left from an earlier sign-in with OAuth.
    f.secrets
        .put(&secret_key("api", "oauth"), "{\"stale\":true}")
        .unwrap();
    f.proxy.remove("api").await.unwrap();
    assert_eq!(f.secret("api", "header"), None);
    assert_eq!(f.secret("api", "oauth"), None);
    assert!(problems_of(&f.proxy, "api").is_empty());
}

/// Connector `db`, whose server answers a `tools/list` only once
/// `<gate>.go` exists, and the gate.
fn listing_held(dir: &Path) -> (Fixture, PathBuf) {
    let gate = dir.join("list");
    let mut held = fake("db", dir);
    if let Kind::Local { env, .. } = &mut held.kind {
        env.push(EnvVar {
            name: "FAKE_LIST_GATE".into(),
            value: EnvValue::Plain(gate.display().to_string()),
        });
    }
    let mut settings = Settings::default();
    settings.add(held).unwrap();
    let f = fixture(settings, Scripted::new(&[], &[]));
    f.secrets
        .put(&secret_key("db", "FAKE_TOKEN"), "tok-1")
        .unwrap();
    (f, gate)
}

/// Waits until the server behind `gate` was asked for its tools.
async fn begun(gate: &Path) {
    let end = Instant::now() + Duration::from_secs(10);
    while !gate.with_extension("begun").exists() {
        assert!(Instant::now() < end, "the server was never asked");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_connector_removed_while_its_tools_are_asked_for_leaves_no_list() {
    let dir = tempfile::tempdir().unwrap();
    let (f, gate) = listing_held(dir.path());
    let proxy = Arc::clone(&f.proxy);
    let refreshing = tokio::spawn(async move { proxy.refresh_tools("db").await });
    begun(&gate).await;

    f.proxy.remove("db").await.unwrap();

    std::fs::write(gate.with_extension("go"), b"").unwrap();
    let error = refreshing.await.unwrap().unwrap_err();
    assert_eq!(error.message, "db: no such connector");
    assert!(!f.list_file("db").exists());
}

#[tokio::test]
async fn a_connector_replaced_while_its_tools_are_asked_for_keeps_no_list_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (f, gate) = listing_held(dir.path());
    let proxy = Arc::clone(&f.proxy);
    let refreshing = tokio::spawn(async move { proxy.refresh_tools("db").await });
    begun(&gate).await;

    f.proxy.remove("db").await.unwrap();
    let other = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
            args: vec![],
            env: vec![],
        },
    );
    f.proxy.add(other, vec![]).await.unwrap();

    std::fs::write(gate.with_extension("go"), b"").unwrap();
    let error = refreshing.await.unwrap().unwrap_err();
    assert_eq!(
        error.message,
        "db: the connector changed while its tools were asked for"
    );
    assert!(!f.list_file("db").exists());
}

#[tokio::test]
async fn a_removed_connector_leaves_no_problem_and_a_new_one_by_its_name_starts_clean() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    let broken = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
            args: vec![],
            env: vec![],
        },
    );
    f.proxy.add(broken, vec![]).await.unwrap();
    assert!(matches!(f.proxy.state("db"), ConnectorState::Problem(_)));
    assert!(!problems_of(&f.proxy, "db").is_empty());
    f.proxy.remove("db").await.unwrap();
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
    assert_eq!(
        f.proxy.state("db"),
        ConnectorState::Problem("there is no connector named \"db\"".into())
    );
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    assert_eq!(f.proxy.state("db"), ConnectorState::Ready);
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

#[tokio::test]
async fn a_connector_added_again_runs_with_its_new_settings() {
    let approver = Scripted::new(&[Decision::Allow, Decision::Allow], &[]);
    let f = fixture(Settings::default(), approver);
    let db = fake("db", f.dir.path());
    f.proxy.add(db.clone(), token("tok-1")).await.unwrap();
    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    let client = connect(&f.proxy, the_host()).await;
    assert_eq!(call(&client, "db__whoami").await.unwrap(), "tok-1");
    f.proxy.remove("db").await.unwrap();
    f.proxy.add(db, token("tok-2")).await.unwrap();
    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    assert_eq!(call(&client, "db__whoami").await.unwrap(), "tok-2");
    let pids = pids(&f.starts());
    #[cfg(unix)]
    assert!(gone(pids[0]).await, "the old server stopped");
    assert_eq!(pids.len(), 2);
}

#[tokio::test]
async fn set_mode_changes_what_is_listed_and_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = Settings::default();
    settings.add(fake("db", dir.path())).unwrap();
    let f = fixture(settings, Scripted::new(&[], &[]));
    let client = connect(&f.proxy, the_host()).await;
    f.secrets
        .put(&secret_key("db", "FAKE_TOKEN"), "tok-1")
        .unwrap();
    f.proxy.refresh_tools("db").await.unwrap();
    assert_eq!(names(&client).await, ["db__read"]);
    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    assert_eq!(
        names(&client).await,
        ["db__read", "db__query", "db__drop", "db__whoami"]
    );
    assert_eq!(f.saved().get("db").unwrap().mode, Mode::ReadAndSend);
    assert!(matches!(
        f.proxy.set_mode("nope", Mode::ReadOnly).await,
        Err(ProxyError::NoSuchConnector(_))
    ));
}

#[tokio::test]
async fn unmark_puts_the_approval_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = fake("db", dir.path());
    db.mode = Mode::ReadAndSend;
    db.marks = BTreeSet::from(["query".to_string()]);
    let mut settings = Settings::default();
    settings.add(db).unwrap();
    let approver = Scripted::new(&[Decision::Refuse], &[]);
    let f = fixture(settings, approver.clone());
    f.secrets
        .put(&secret_key("db", "FAKE_TOKEN"), "tok-1")
        .unwrap();
    f.proxy.refresh_tools("db").await.unwrap();
    // Its mark had no list to be tied to: the person says it again.
    accept(&f.proxy, "db", "query").await;
    let client = connect(&f.proxy, the_host()).await;
    assert_eq!(call(&client, "db__query").await.unwrap(), "query:{}");
    assert_eq!(approver.tool_asks(), 0, "a marked tool runs");
    f.proxy.unmark("db", "query").await.unwrap();
    assert_eq!(
        call(&client, "db__query").await.unwrap_err(),
        "The person did not allow db__query."
    );
    assert_eq!(approver.tool_asks(), 1);
    assert!(f.saved().get("db").unwrap().marks.is_empty());
    // Unmarking what is not marked changes nothing.
    f.proxy.unmark("db", "query").await.unwrap();
    assert!(matches!(
        f.proxy.unmark("nope", "query").await,
        Err(ProxyError::NoSuchConnector(_))
    ));
}

#[tokio::test]
async fn unpair_asks_again() {
    let approver = Scripted::new(&[], &[Decision::Allow, Decision::Refuse]);
    let dir = tempfile::tempdir().unwrap();
    let mut settings = Settings::default();
    settings.add(fake("db", dir.path())).unwrap();
    let f = fixture(settings, approver.clone());
    f.secrets
        .put(&secret_key("db", "FAKE_TOKEN"), "tok-1")
        .unwrap();
    f.proxy.refresh_tools("db").await.unwrap();
    let client = connect(&f.proxy, editor()).await;
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(f.saved().paired, [editor()]);
    f.proxy.unpair(&editor().proof).await.unwrap();
    assert!(f.saved().paired.is_empty());
    // The same connection is asked again, and this time refused.
    assert!(names(&client).await.is_empty());
    assert_eq!(approver.pairing_asks(), 2);
    assert_eq!(
        call(&client, "db__read").await.unwrap_err(),
        "Editor is not paired with Test."
    );
}

#[tokio::test]
async fn a_mode_or_unmarking_that_cannot_be_saved_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = Settings::default();
    let mut db = fake("db", dir.path());
    db.marks.insert("query".into());
    settings.add(db).unwrap();
    let f = fixture(settings, Scripted::new(&[], &[]));
    f.secrets.fail_saves(true);
    let moded = f.proxy.set_mode("db", Mode::ReadAndSend).await;
    let unmarked = f.proxy.unmark("db", "query").await;
    f.secrets.fail_saves(false);
    for error in [moded.unwrap_err(), unmarked.unwrap_err()] {
        let error = error.to_string();
        assert!(error.starts_with("db: "), "{error}");
        assert!(error.contains("the store refused"), "{error}");
    }
    for settings in [f.proxy.settings(), f.saved()] {
        let db = settings.get("db").unwrap();
        assert_eq!(db.mode, Mode::ReadOnly);
        assert!(db.marks.contains("query"));
    }
}

#[tokio::test]
async fn settings_is_a_copy() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    let mut copy = f.proxy.settings();
    copy.add(fake("db", f.dir.path())).unwrap();
    assert!(f.proxy.settings().connectors.is_empty());
}

/// Local connector `db` whose program is not there: nothing is listed.
fn missing(dir: &Path) -> Connector {
    let mut db = fake("db", dir);
    db.kind = match db.kind {
        Kind::Local { env, .. } => Kind::Local {
            command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
            args: vec![],
            env,
        },
        other => other,
    };
    db
}

#[tokio::test]
async fn a_removal_whose_tool_list_cannot_be_deleted_is_done_and_shows_a_problem() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.proxy
        .add(missing(f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    // A directory where the stored list belongs cannot be deleted as a file.
    std::fs::create_dir_all(f.list_file("db").join("inside")).unwrap();
    // The removal is saved: it is not an error, the leftover is a problem.
    f.proxy.remove("db").await.unwrap();
    assert_eq!(f.secret("db", "FAKE_TOKEN"), None);
    assert!(f.proxy.settings().get("db").is_none());
    assert!(f.saved().get("db").is_none());
    let problems = problems_of(&f.proxy, "db");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("its stored tool list could not be deleted"),
        "{problems:?}"
    );
    assert!(!problems[0].contains("tok-1"), "{problems:?}");
    // Once the leftover can go, a new connector by the name clears it.
    std::fs::remove_dir_all(f.list_file("db")).unwrap();
    f.proxy
        .add(missing(f.dir.path()), token("tok-2"))
        .await
        .unwrap();
    assert!(!problems_of(&f.proxy, "db")
        .iter()
        .any(|p| p.contains("stored tool list")));
}

#[tokio::test]
async fn a_removal_whose_secrets_cannot_be_deleted_is_saved_and_says_so() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    assert!(f.list_file("db").exists());
    f.secrets.fail_deletes(true);
    let error = f.proxy.remove("db").await.unwrap_err().to_string();
    f.secrets.fail_deletes(false);
    assert_eq!(
        error,
        "db: the secret FAKE_TOKEN could not be deleted: the store refused"
    );
    // Every other step was done all the same.
    assert!(f.proxy.settings().get("db").is_none());
    assert!(f.saved().get("db").is_none());
    assert!(!f.list_file("db").exists());
}

#[tokio::test]
async fn an_add_whose_secret_cannot_be_stored_keeps_nothing() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    let mut db = fake("db", f.dir.path());
    if let Kind::Local { env, .. } = &mut db.kind {
        env.push(EnvVar {
            name: "OTHER".into(),
            value: EnvValue::Secret,
        });
    }
    f.secrets.fail_puts_of("/OTHER");
    let mut secrets = token("tok-1");
    secrets.push(("OTHER".into(), "other-1".into()));
    let error = f.proxy.add(db, secrets).await.unwrap_err().to_string();
    assert_eq!(
        error,
        "db: the secret OTHER could not be stored: the store refused"
    );
    assert_eq!(
        f.secret("db", "FAKE_TOKEN"),
        None,
        "stored before, then undone"
    );
    assert!(f.proxy.settings().get("db").is_none());
    assert!(f.saved().get("db").is_none());
}

#[tokio::test]
async fn an_add_whose_settings_cannot_be_saved_keeps_nothing() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.secrets.fail_saves(true);
    let error = f
        .proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap_err()
        .to_string();
    f.secrets.fail_saves(false);
    assert!(error.starts_with("db: "), "{error}");
    assert!(!error.contains("tok-1"), "{error}");
    assert_eq!(f.secret("db", "FAKE_TOKEN"), None);
    assert!(f.proxy.settings().get("db").is_none());
    assert!(f.saved().get("db").is_none());
    assert!(!f.list_file("db").exists());
}

#[tokio::test]
async fn an_add_never_inherits_what_an_earlier_connector_by_its_name_left() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    // What a removal that could not delete its secrets left behind.
    let leftovers = [("api", "oauth"), ("api", "header"), ("db", "FAKE_TOKEN")];
    for (connector, name) in leftovers {
        f.secrets
            .put(&secret_key(connector, name), "left-over")
            .unwrap();
    }
    let api = Connector::new(
        "api",
        Kind::Remote {
            url: Url::parse("https://example.com/mcp").unwrap(),
            auth: RemoteAuth::OAuth { client_id: None },
        },
    );
    f.proxy.add(api, vec![]).await.unwrap();
    assert_eq!(f.proxy.state("api"), ConnectorState::NeedsSignIn);
    // Given no value, its secret variable is not set.
    f.proxy.add(missing(f.dir.path()), vec![]).await.unwrap();
    for (connector, name) in leftovers {
        assert_eq!(f.secret(connector, name), None, "{connector}/{name}");
    }
}

#[tokio::test]
async fn a_removal_during_an_adds_listing_leaves_no_list_and_no_problem() {
    let options = ProxyOptions {
        start_timeout: Duration::from_millis(500),
        ..ProxyOptions::default()
    };
    let f = fixture_with(Settings::default(), Scripted::new(&[], &[]), options);
    let mut db = fake("db", f.dir.path());
    // A server that never answers: the listing waits out its start.
    if let Kind::Local { env, .. } = &mut db.kind {
        env.push(EnvVar {
            name: "FAKE_HANG".into(),
            value: EnvValue::Plain("1".into()),
        });
    }
    let proxy = Arc::clone(&f.proxy);
    let adding = tokio::spawn(async move { proxy.add(db, token("tok-1")).await });
    while pids(&f.starts()).is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    f.proxy.remove("db").await.unwrap();
    adding.await.unwrap().unwrap();
    assert!(f.proxy.settings().get("db").is_none());
    assert!(!f.list_file("db").exists());
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

/// A store that refuses connectors' secrets with a message that, against
/// its contract, repeats the value.
struct Leaky(MemorySecrets);

impl Secrets for Leaky {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.0.get(key)
    }
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        if key.starts_with("connector/") {
            return Err(SecretError(format!("refused {value}")));
        }
        self.0.put(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.0.delete(key)
    }
}

#[tokio::test]
async fn a_store_error_that_repeats_a_secret_is_not_passed_on() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host {
        secrets: Arc::new(Leaky(MemorySecrets::new())),
        approver: Scripted::new(&[], &[]),
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    let error = proxy
        .add(fake("db", dir.path()), token("tok-1"))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(error, "db: the secret FAKE_TOKEN could not be stored");
    assert!(proxy.settings().get("db").is_none());
}

/// A store whose reads, once told to, fail with an error that repeats a
/// secret's value.
#[derive(Default)]
struct LeakyReads {
    inner: MemorySecrets,
    /// Reads of keys starting with this fail.
    failing: Mutex<Option<&'static str>>,
}

impl Secrets for LeakyReads {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        let failing = *self.failing.lock().unwrap();
        if failing.is_some_and(|start| key.starts_with(start)) {
            return Err(SecretError("cannot read tok-old".into()));
        }
        self.inner.get(key)
    }

    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.inner.put(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.inner.delete(key)
    }
}

#[tokio::test]
async fn a_read_error_that_repeats_a_secret_is_not_passed_on() {
    for (failing, told) in [
        ("connector/", "db: the secret FAKE_TOKEN could not be read"),
        (
            SETTINGS_KEY,
            "db: the secret that signs the settings could not be read",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(LeakyReads::default());
        let old = version_1_file(dir.path(), secrets.as_ref());
        secrets
            .put(&secret_key("db", "FAKE_TOKEN"), "tok-old")
            .unwrap();
        let host = Host {
            secrets: secrets.clone(),
            approver: Scripted::new(&[], &[]),
            browser: Arc::new(|_| Ok(())),
            dir: dir.path().to_path_buf(),
            extra: None,
            name_limit: 48,
            app_name: "Test".into(),
        };
        let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
        *secrets.failing.lock().unwrap() = Some(failing);
        let error = proxy
            .add(fake("db", dir.path()), token("tok-1"))
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(error, told);
        assert!(proxy.settings().get("db").is_none());
        let path = dir.path().join("connectors.json");
        assert_eq!(std::fs::read(path).unwrap(), old);
    }
}

#[tokio::test]
async fn an_add_over_version_1_with_a_tool_list_it_cannot_read_changes_nothing() {
    let (f, _) = started_on(|dir, secrets| {
        version_1_file(dir, secrets);
    });
    // A directory where the list belongs cannot be read as a file.
    let list = f.list_file("db");
    std::fs::create_dir_all(&list).unwrap();
    std::fs::write(list.join("inside"), "kept").unwrap();
    f.secrets
        .put(&secret_key("db", "FAKE_TOKEN"), "tok-old")
        .unwrap();
    let path = f.dir.path().join("connectors.json");
    let old = std::fs::read(&path).unwrap();
    let error = f
        .proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("db: its stored tool list could not be read: "),
        "{error}"
    );
    for held in ["tok-old", "tok-1", "kept"] {
        assert!(!error.contains(held), "{error}");
    }
    assert_eq!(std::fs::read(path).unwrap(), old);
    assert!(f.proxy.settings().get("db").is_none());
    assert_eq!(f.secret("db", "FAKE_TOKEN").as_deref(), Some("tok-old"));
    assert_eq!(
        std::fs::read_to_string(list.join("inside")).unwrap(),
        "kept"
    );
}

#[tokio::test]
async fn a_secret_that_cannot_be_put_back_stays_missing_and_the_add_error_stands() {
    let (f, _) = started_on(|dir, secrets| {
        version_1_file(dir, secrets);
        std::fs::create_dir(dir.join("connectors.json.v1")).unwrap();
    });
    for name in ["FAKE_TOKEN", "oauth"] {
        f.secrets.put(&secret_key("db", name), "earlier").unwrap();
    }
    // The add stores no sign-in of its own, so only putting it back fails.
    f.secrets.fail_puts_of("/oauth");
    let error = f
        .proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("db: the settings file could not be written: "),
        "{error}"
    );
    assert_eq!(f.secret("db", "oauth"), None);
    assert_eq!(f.secret("db", "FAKE_TOKEN").as_deref(), Some("earlier"));
}

/// A directory whose settings file holds `file`, and a proxy started on it.
fn started_on(file: impl Fn(&Path, &Faulty)) -> (Fixture, Loaded) {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    file(dir.path(), &secrets);
    let host = host(dir.path(), &secrets, Scripted::new(&[], &[]));
    let (proxy, loaded) = Proxy::start(host, ProxyOptions::default()).unwrap();
    let fixture = Fixture {
        dir,
        secrets,
        proxy,
    };
    (fixture, loaded)
}

/// The signature of `bytes` with the key `version_1_file` stored.
fn signed(secrets: &dyn Secrets, bytes: &[u8]) -> String {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use hmac::{Hmac, KeyInit, Mac};

    let key = STANDARD
        .decode(secrets.get(SETTINGS_KEY).unwrap().unwrap())
        .unwrap();
    let mut mac = <Hmac<sha2::Sha256> as KeyInit>::new_from_slice(&key).unwrap();
    mac.update(bytes);
    STANDARD.encode(mac.finalize().into_bytes())
}

/// A version 1 file holding no connectors, and its key.
fn version_1_file(dir: &Path, secrets: &dyn Secrets) -> Vec<u8> {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;

    secrets
        .put(SETTINGS_KEY, &STANDARD.encode([9u8; 32]))
        .unwrap();
    let settings = r#"{"connectors":[],"paired":[]}"#;
    let mac = signed(secrets, settings.as_bytes());
    let file = format!(r#"{{"v":1,"settings":{settings},"mac":"{mac}"}}"#).into_bytes();
    std::fs::write(dir.join("connectors.json"), &file).unwrap();
    file
}

/// A version 2 file holding `json`, signed as the program signs.
fn version_2_file(json: &str, secrets: &Faulty) -> Vec<u8> {
    let mut file = signed(
        secrets,
        &[b"kyra-mcp-proxy settings\0", json.as_bytes()].concat(),
    );
    file.push('\n');
    (file + json).into_bytes()
}

/// Starts on the signed file `file` makes, expects it set aside whole, and
/// adds a connector.
async fn keeps_working_after_setting_aside(file: impl Fn(&Faulty) -> Vec<u8>) {
    let written = Mutex::new(Vec::new());
    let (f, loaded) = started_on(|dir, secrets| {
        version_1_file(dir, secrets);
        let bytes = file(secrets);
        std::fs::write(dir.join("connectors.json"), &bytes).unwrap();
        *written.lock().unwrap() = bytes;
    });
    let Loaded::SetAside { moved_to } = loaded else {
        panic!("expected SetAside, got {loaded:?}");
    };
    assert!(f.proxy.settings().connectors.is_empty());
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    assert!(f.saved().get("db").is_some());
    assert_eq!(f.secret("db", "FAKE_TOKEN").as_deref(), Some("tok-1"));
    assert_eq!(std::fs::read(moved_to).unwrap(), *written.lock().unwrap());
}

#[tokio::test]
async fn after_a_signed_newer_file_is_set_aside_the_proxy_adds_and_saves() {
    keeps_working_after_setting_aside(|secrets| {
        let json = r#"{"v":99,"settings":{"connectors":[],"paired":[]}}"#;
        version_2_file(json, secrets)
    })
    .await;
}

#[tokio::test]
async fn after_a_signed_file_with_an_unknown_field_is_set_aside_the_proxy_adds_and_saves() {
    keeps_working_after_setting_aside(|secrets| {
        let json = r#"{"v":2,"settings":{"connectors":[],"paired":[],"waiting":true}}"#;
        version_2_file(json, secrets)
    })
    .await;
    // Version 1 signs its settings written out again, without the field.
    keeps_working_after_setting_aside(|secrets| {
        let mac = signed(secrets, br#"{"connectors":[],"paired":[]}"#);
        let settings = r#"{"connectors":[],"paired":[],"waiting":true}"#;
        format!(r#"{{"v":1,"settings":{settings},"mac":"{mac}"}}"#).into_bytes()
    })
    .await;
}

#[tokio::test]
async fn a_change_that_cannot_convert_the_file_changes_nothing_and_works_when_tried_again() {
    let dir_of_copy = |dir: &Path| dir.join("connectors.json.v1");
    let (f, loaded) = started_on(|dir, secrets| {
        version_1_file(dir, secrets);
        std::fs::create_dir(dir_of_copy(dir)).unwrap();
    });
    assert!(matches!(loaded, Loaded::Read(_)), "{loaded:?}");
    let path = f.dir.path().join("connectors.json");
    let old = std::fs::read(&path).unwrap();
    assert!(old.starts_with(br#"{"v":1,"#));
    let error = f
        .proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("db: the settings file could not be written"),
        "{error}"
    );
    assert!(!error.contains("tok-1"));
    assert_eq!(std::fs::read(&path).unwrap(), old);
    assert!(f.proxy.settings().get("db").is_none());
    assert_eq!(f.secret("db", "FAKE_TOKEN"), None);
    std::fs::remove_dir(dir_of_copy(f.dir.path())).unwrap();
    f.proxy
        .add(fake("db", f.dir.path()), token("tok-1"))
        .await
        .unwrap();
    assert_eq!(std::fs::read(dir_of_copy(f.dir.path())).unwrap(), old);
    assert!(f.saved().get("db").is_some());
    // The next change leaves no way back to what was there before.
    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    assert!(!dir_of_copy(f.dir.path()).exists());
}

/// A remote connector at `url`, with no credentials.
fn at(name: &str, url: &str) -> Connector {
    Connector::new(
        name,
        Kind::Remote {
            url: Url::parse(url).unwrap(),
            auth: RemoteAuth::None,
        },
    )
}

/// A server on this computer that counts the connections made to it, and
/// its `host:port`.
async fn counting_server() -> (String, Arc<Mutex<usize>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let count = Arc::new(Mutex::new(0));
    let counted = Arc::clone(&count);
    tokio::spawn(async move {
        loop {
            let _ = listener.accept().await.unwrap();
            *counted.lock().unwrap() += 1;
        }
    });
    (address, count)
}

/// The fake as `name`, with one more plain variable.
fn fake_with(name: &str, dir: &Path, variable: &str) -> Connector {
    let mut connector = fake(name, dir);
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.push(EnvVar {
            name: variable.into(),
            value: EnvValue::Plain("/nonexistent/lib".into()),
        });
    }
    connector
}

#[tokio::test]
async fn an_address_with_a_user_name_or_password_is_refused() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    for url in [
        "https://bob:hunter2@example.com/mcp",
        "https://hunter2@example.com/mcp",
        "https://:hunter2@example.com/mcp?token=hunter3",
    ] {
        let error = f.proxy.add(at("api", url), vec![]).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "the address must not hold a user name or password: use a header",
            "{url}"
        );
        assert!(!format!("{error:?}").contains("hunter"), "{error:?}");
        assert!(f.proxy.settings().get("api").is_none());
        assert_eq!(f.secret("api", "query"), None);
    }
}

#[tokio::test]
async fn a_variable_that_injects_code_is_refused() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    for variable in [
        "DYLD_INSERT_LIBRARIES",
        "LD_PRELOAD",
        "LD_AUDIT",
        // The same variable, with the start of its value in its name.
        "LD_PRELOAD=/nonexistent/first",
    ] {
        let connector = fake_with("db", f.dir.path(), variable);
        let error = f.proxy.add(connector, token("tok-1")).await.unwrap_err();
        let shown = variable.split('=').next().unwrap();
        assert_eq!(
            error.to_string(),
            format!("the variable {shown} is not allowed: it puts other code into the program")
        );
        assert!(f.proxy.settings().get("db").is_none());
        assert_eq!(f.secret("db", "FAKE_TOKEN"), None);
        assert!(!f.starts().exists(), "{variable}");
    }
}

#[tokio::test]
async fn other_variables_that_change_what_is_loaded_are_allowed() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    for (i, variable) in ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "NODE_OPTIONS"]
        .into_iter()
        .enumerate()
    {
        let name = format!("db{i}");
        let connector = fake_with(&name, f.dir.path(), variable);
        f.proxy.add(connector, token("tok-1")).await.unwrap();
        assert!(f.proxy.settings().get(&name).is_some());
    }
}

#[tokio::test]
async fn an_existing_connector_the_new_rules_refuse_is_kept_and_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let (address, connections) = counting_server().await;
    let mut settings = Settings::default();
    settings.add(fake("good", dir.path())).unwrap();
    let mut loads = fake_with("loads", dir.path(), "LD_PRELOAD");
    loads.mode = Mode::ReadAndSend;
    settings.add(loads).unwrap();
    let url = format!("http://bob:hunter2@{address}/mcp");
    settings.add(at("keyed", &url)).unwrap();
    let mut signs = at("signs", &url);
    if let Kind::Remote { auth, .. } = &mut signs.kind {
        *auth = RemoteAuth::OAuth { client_id: None };
    }
    settings.add(signs).unwrap();
    let f = fixture(settings.clone(), Scripted::new(&[], &[]));
    let read = rmcp::model::Tool::new("read", "", Arc::new(serde_json::Map::new()))
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    for name in ["good", "loads", "keyed", "signs"] {
        let tools = std::slice::from_ref(&read);
        f.proxy.catalog().store(name, tools).unwrap();
    }
    f.secrets
        .put(&secret_key("loads", "FAKE_TOKEN"), "tok-1")
        .unwrap();
    let mut started = settings.clone();
    for c in &mut started.connectors {
        // With no list on that day, each is recorded as pending one.
        (c.accepted, c.pending) = (Some(Default::default()), true);
    }
    assert_eq!(f.proxy.settings(), started, "kept as it is");
    // It had no list when the proxy started, so nothing of it is accepted.
    accept_declared(&f.proxy, "good").await;
    let client = connect(&f.proxy, the_host()).await;
    assert_eq!(names(&client).await, ["good__read"]);
    let loads = "the variable LD_PRELOAD is not allowed: it puts other code into the program";
    let held = "the address must not hold a user name or password: use a header";
    for (name, why) in [("loads", loads), ("keyed", held), ("signs", held)] {
        assert_eq!(f.proxy.state(name), ConnectorState::Problem(why.into()));
        assert_eq!(problems_of(&f.proxy, name), [why]);
        let told = format!("{name}: {why}");
        assert_eq!(
            call(&client, &format!("{name}__read")).await.unwrap_err(),
            told
        );
        assert_eq!(f.proxy.refresh_tools(name).await.unwrap_err().message, told);
    }
    assert_eq!(
        f.proxy.sign_in("signs").await.unwrap_err().to_string(),
        format!("signs: {held}")
    );
    // Not even to check a stored list that does not verify.
    for name in ["loads", "keyed", "signs"] {
        let list = f.dir.path().join(format!("tools/{name}.json"));
        std::fs::write(list, b"not json").unwrap();
    }
    f.proxy.check_unverified_lists().await.unwrap();
    assert!(!f.starts().exists(), "nothing started");
    assert_eq!(*connections.lock().unwrap(), 0, "nothing was contacted");
    assert!(!format!("{:?}", f.proxy.problems()).contains("hunter2"));
    // A change to another connector keeps them in the file.
    f.proxy.set_mode("good", Mode::ReadAndSend).await.unwrap();
    assert_eq!(f.saved().connectors.len(), 4);
    f.proxy.remove("keyed").await.unwrap();
    assert!(f.saved().get("keyed").is_none());
}

#[tokio::test]
async fn debug_output_never_holds_a_password_or_a_query() {
    let connector = at("api", "https://bob:hunter2@example.com/mcp?token=s3cret");
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    let shown = format!("{:?}", Loaded::Read(settings));
    for held in ["bob", "hunter2", "s3cret", "token="] {
        assert!(!shown.contains(held), "{shown}");
    }
    assert!(shown.contains("example.com"), "{shown}");
}

/// A connector added before queries were secrets, as the file holds it.
fn old_with_a_query(dir: &Path, secrets: &Faulty, version: u32) -> Vec<u8> {
    old_at(
        dir,
        secrets,
        version,
        "https://example.com/mcp?token=s3cret",
    )
}

fn old_at(dir: &Path, secrets: &Faulty, version: u32, url: &str) -> Vec<u8> {
    let kind = format!(r#"{{"Remote":{{"url":"{url}","auth":"None"}}}}"#);
    let settings = format!(
        r#"{{"connectors":[{{"name":"api","kind":{kind},"mode":"read-only","marks":[]}}],"paired":[]}}"#
    );
    version_1_file(dir, secrets);
    let file = if version == 1 {
        let mac = signed(secrets, settings.as_bytes());
        format!(r#"{{"v":1,"settings":{settings},"mac":"{mac}"}}"#).into_bytes()
    } else {
        version_2_file(&format!(r#"{{"v":2,"settings":{settings}}}"#), secrets)
    };
    std::fs::write(dir.join("connectors.json"), &file).unwrap();
    file
}

/// Every file under `dir` whose bytes hold `needle`.
fn holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .flat_map(|path| match std::fs::read(&path) {
            Ok(bytes) if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) => {
                vec![path]
            }
            Ok(_) => vec![],
            Err(_) => holding(&path, needle),
        })
        .collect()
}

fn url_of(settings: &Settings, name: &str) -> String {
    match &settings.get(name).unwrap().kind {
        Kind::Remote { url, .. } => url.to_string(),
        Kind::Local { .. } => panic!("a remote connector"),
    }
}

#[tokio::test]
async fn an_existing_address_with_a_query_is_converted() {
    for version in [1, 2] {
        let (f, loaded) = started_on(|dir, secrets| {
            old_with_a_query(dir, secrets, version);
        });
        let Loaded::Read(read) = loaded else {
            panic!("expected Read, got {loaded:?}");
        };
        // With no list on that day, the proxy records it as pending a baseline.
        let mut started = read.clone();
        for c in &mut started.connectors {
            (c.accepted, c.pending) = (Some(Default::default()), true);
        }
        assert_eq!(started, f.proxy.settings(), "{version}");
        assert_eq!(f.secret("api", "query").as_deref(), Some("token=s3cret"));
        assert!(read.get("api").unwrap().query_secret);
        assert_eq!(url_of(&read, "api"), "https://example.com/mcp");
        assert_eq!(f.saved(), started, "{version}");
        // Nor does any copy the conversion made hold it.
        let left = holding(f.dir.path(), "s3cret");
        assert!(left.is_empty(), "{version}: {left:?}");
        assert!(f
            .proxy
            .problems()
            .iter()
            .all(|(_, why)| !why.contains("s3cret")));
    }
}

#[tokio::test]
async fn a_query_that_cannot_be_stored_leaves_the_connector_as_it_was() {
    for version in [1, 2] {
        let server = FakeRemote::start(Check::None).await;
        let url = format!("{}?token=s3cret", server.url);
        let (f, _) = started_on(|dir, secrets| {
            old_at(dir, secrets, version, &url);
            secrets.fail_puts_of("/query");
        });
        // Only the missing baseline is recorded, so the file is written.
        let saved = f.saved();
        assert!(saved.get("api").unwrap().pending);
        assert_eq!(url_of(&saved, "api"), url);
        let settings = f.proxy.settings();
        assert!(!settings.get("api").unwrap().query_secret);
        assert_eq!(url_of(&settings, "api"), url);
        assert_eq!(
            problems_of(&f.proxy, "api"),
            ["the query of its address could not be moved to the secret store"]
        );
        assert_eq!(f.proxy.state("api"), ConnectorState::Ready);
        // No copy of the file is left, which would hold the query again.
        assert!(
            !f.dir.path().join("connectors.json.v1").exists(),
            "{version}"
        );
        // Unconverted, it still reaches its server with the query.
        f.proxy.refresh_tools("api").await.unwrap();
        let sent = server.queries();
        assert!(!sent.is_empty(), "{version}");
        assert!(sent.iter().all(|q| q.as_deref() == Some("token=s3cret")));
    }
}

#[tokio::test]
async fn a_conversion_of_a_query_that_cannot_be_saved_changes_nothing() {
    let written = Mutex::new(Vec::new());
    let (f, _) = started_on(|dir, secrets| {
        *written.lock().unwrap() = old_with_a_query(dir, secrets, 2);
        // The key is read to load the file and cannot be read to save it.
        secrets.fail_saves_after(1);
    });
    let path = f.dir.path().join("connectors.json");
    assert_eq!(std::fs::read(path).unwrap(), *written.lock().unwrap());
    let settings = f.proxy.settings();
    assert!(!settings.get("api").unwrap().query_secret);
    assert_eq!(f.secret("api", "query"), None);
    assert_eq!(
        problems_of(&f.proxy, "api"),
        ["the query of its address could not be moved to the secret store"]
    );
}

#[tokio::test]
async fn removing_a_connector_deletes_its_query_secret() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.secrets
        .put(&secret_key("api", "query"), "left-over")
        .unwrap();
    f.proxy
        .add(at("api", "http://127.0.0.1:9/mcp"), vec![])
        .await
        .unwrap();
    assert_eq!(f.secret("api", "query"), None, "not inherited");
    f.proxy.remove("api").await.unwrap();
    f.proxy
        .add(at("api", "http://127.0.0.1:9/mcp?token=s3cret"), vec![])
        .await
        .unwrap();
    assert_eq!(f.secret("api", "query").as_deref(), Some("token=s3cret"));
    f.proxy.remove("api").await.unwrap();
    assert_eq!(f.secret("api", "query"), None);
}

#[tokio::test]
async fn an_add_whose_query_cannot_be_stored_keeps_nothing() {
    let f = fixture(Settings::default(), Scripted::new(&[], &[]));
    f.secrets.fail_puts_of("/query");
    let error = f
        .proxy
        .add(at("api", "https://example.com/mcp?token=s3cret"), vec![])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.starts_with("api: the secret query could not be stored"),
        "{error}"
    );
    assert!(!error.contains("s3cret"), "{error}");
    assert!(f.proxy.settings().get("api").is_none());
}
