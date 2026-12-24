//! What a person accepted as read only: which tool, as it was shown.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use futures::FutureExt;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::{fingerprint, Mode};
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Choice, ConnectorTool, Proxy, ProxyOptions, Suggestion};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, ClientConfig, Tool, ToolAnnotations};
use rmcp::service::{NotificationContext, RunningService};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use tokio::sync::mpsc;

mod support {
    pub mod faulty;
}
use support::faulty::Faulty;

/// What happens while the person is asked.
type Meanwhile = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

#[derive(Default)]
struct Scripted {
    asks: Mutex<Vec<ToolApproval>>,
    decisions: Mutex<VecDeque<Decision>>,
    meanwhile: Mutex<Option<Meanwhile>>,
}

impl Approver for Scripted {
    fn tool(&self, ask: ToolApproval) -> BoxFuture<'static, Decision> {
        self.asks.lock().unwrap().push(ask);
        let decision = self.decisions.lock().unwrap().pop_front();
        let meanwhile = self.meanwhile.lock().unwrap().take();
        Box::pin(async move {
            if let Some(meanwhile) = meanwhile {
                meanwhile().await;
            }
            decision.expect("an ask nobody scripted")
        })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

fn tool(name: &'static str, description: &str, annotations: Option<ToolAnnotations>) -> Tool {
    let tool = Tool::new(
        name,
        description.to_string(),
        Arc::new(serde_json::Map::new()),
    );
    match annotations {
        Some(a) => tool.with_annotations(a),
        None => tool,
    }
}

fn read() -> Tool {
    tool(
        "read",
        "reads",
        Some(ToolAnnotations::new().read_only(true)),
    )
}

fn query() -> Tool {
    tool("query", "asks", None)
}

fn drop_it() -> Tool {
    tool(
        "drop",
        "drops",
        Some(ToolAnnotations::new().destructive(true)),
    )
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Faulty>,
    approver: Arc<Scripted>,
    proxy: Arc<Proxy>,
}

fn host(dir: &Path, secrets: &Arc<Faulty>, approver: &Arc<Scripted>) -> Host {
    Host {
        secrets: secrets.clone(),
        approver: approver.clone(),
        browser: Arc::new(|_| Ok(())),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    }
}

/// A connector whose program is not there, so nothing of it can run.
fn missing(name: &str) -> Connector {
    Connector::new(
        name,
        Kind::Local {
            command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
            args: vec![],
            env: vec![EnvVar {
                name: "TOKEN".into(),
                value: EnvValue::Secret,
            }],
        },
    )
}

const TOKEN: &str = "s3cr3t-value-42";

/// `connector` as already set up, `tools` stored for it.
fn fixture(connector: Connector, tools: &[Tool]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    let name = connector.name.clone();
    secrets.put(&secret_key(&name, "TOKEN"), TOKEN).unwrap();
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    Catalog::open(dir.path(), secrets.as_ref())
        .store(&name, tools)
        .unwrap();
    start(dir, secrets)
}

fn start(dir: tempfile::TempDir, secrets: Arc<Faulty>) -> Fixture {
    let approver = Arc::new(Scripted::default());
    let (proxy, _) = Proxy::start(
        host(dir.path(), &secrets, &approver),
        ProxyOptions::default(),
    )
    .unwrap();
    Fixture {
        dir,
        secrets,
        approver,
        proxy,
    }
}

fn choice(of: &ConnectorTool, reads: bool) -> Choice {
    Choice {
        tool: of.tool.name.to_string(),
        fingerprint: of.fingerprint.clone(),
        reads,
    }
}

async fn shown(proxy: &Proxy, name: &str) -> ConnectorTool {
    let tools = proxy.tools("db").await.unwrap();
    tools.into_iter().find(|t| t.tool.name == name).unwrap()
}

/// The accepted tools of `db`, as a fresh start reads them.
fn saved(f: &Fixture) -> Option<BTreeMap<String, String>> {
    let Loaded::Read(settings) = load(f.dir.path(), f.secrets.as_ref()).unwrap() else {
        panic!("the settings are read");
    };
    settings.get("db").unwrap().accepted.clone()
}

#[tokio::test]
async fn tools_are_shown_with_what_is_suggested_and_masked() {
    let leaky = tool("leaky", &format!("uses {TOKEN}"), None);
    let f = fixture(missing("db"), &[read(), query(), drop_it(), leaky]);
    let tools = f.proxy.tools("db").await.unwrap();
    let suggested: Vec<_> = tools
        .iter()
        .map(|t| (t.tool.name.as_ref(), t.suggestion))
        .collect();
    assert_eq!(
        suggested,
        [
            ("read", Suggestion::Reads),
            ("query", Suggestion::Writes),
            ("drop", Suggestion::Destructive),
            ("leaky", Suggestion::Writes),
        ]
    );
    assert_eq!(tools[3].tool.description.as_deref(), Some("uses ••••"));
    assert_eq!(tools[3].fingerprint, fingerprint(&tools[3].tool));
}

#[tokio::test]
async fn several_tools_are_decided_at_once_and_saved() {
    let f = fixture(missing("db"), &[read(), query()]);
    let (r, q) = (
        shown(&f.proxy, "read").await,
        shown(&f.proxy, "query").await,
    );
    assert_eq!(q.standing, Standing::NotAccepted);
    f.proxy
        .decide("db", &[choice(&r, true), choice(&q, true)])
        .await
        .unwrap();
    let both = BTreeMap::from([
        ("query".to_string(), q.fingerprint.clone()),
        ("read".to_string(), r.fingerprint.clone()),
    ]);
    assert_eq!(saved(&f), Some(both));
    assert_eq!(shown(&f.proxy, "query").await.standing, Standing::Accepted);
    // Marked: the person's own word, which its server did not say.
    let marks = f.proxy.settings().get("db").unwrap().marks.clone();
    assert_eq!(marks.into_iter().collect::<Vec<_>>(), ["query"]);

    f.proxy.decide("db", &[choice(&q, false)]).await.unwrap();
    assert_eq!(saved(&f).unwrap().into_keys().collect::<Vec<_>>(), ["read"]);
    assert!(f.proxy.settings().get("db").unwrap().marks.is_empty());
}

#[tokio::test]
async fn one_choice_that_cannot_be_taken_leaves_every_one_untaken() {
    let f = fixture(added(Mode::ReadOnly), &[read(), query(), drop_it()]);
    let r = shown(&f.proxy, "read").await;
    let q = shown(&f.proxy, "query").await;
    let destructive = shown(&f.proxy, "drop").await;
    let before = saved(&f);

    let stale = Choice {
        fingerprint: "as it was".into(),
        ..choice(&q, true)
    };
    let gone = Choice {
        tool: "gone".into(),
        ..choice(&q, true)
    };
    for (refused, why) in [
        (stale, "db: query changed since it was shown"),
        (gone, "db: it has no tool named gone"),
        (
            choice(&destructive, true),
            "db: drop is destructive, so it is never read only",
        ),
    ] {
        let choices = [choice(&r, true), refused];
        let error = f.proxy.decide("db", &choices).await.unwrap_err();
        assert_eq!(error.to_string(), why);
        assert_eq!(saved(&f), before, "{why}");
    }

    f.secrets.fail_saves(true);
    let error = f.proxy.decide("db", &[choice(&r, true)]).await.unwrap_err();
    assert!(error.to_string().starts_with("db: "), "{error}");
    f.secrets.fail_saves(false);
    assert_eq!(saved(&f), before);
    assert_eq!(
        shown(&f.proxy, "read").await.standing,
        Standing::NotAccepted
    );
}

#[tokio::test]
async fn a_tool_stored_anew_after_it_was_shown_is_not_the_one_decided() {
    let f = fixture(missing("db"), &[query()]);
    let q = shown(&f.proxy, "query").await;
    let changed = tool("query", "writes", None);
    f.proxy.catalog().store("db", &[changed]).unwrap();
    let error = f.proxy.decide("db", &[choice(&q, true)]).await;
    assert_eq!(
        error.unwrap_err().to_string(),
        "db: query changed since it was shown"
    );
}

#[tokio::test]
async fn adding_never_carries_decisions_in_and_removing_takes_them_out() {
    let f = fixture(missing("db"), &[query()]);
    let mut brought = missing("new");
    brought.marks.insert("query".into());
    brought.accepted = Some(BTreeMap::from([("query".into(), fingerprint(&query()))]));

    let decided = |proxy: &Proxy| {
        let c = proxy.settings().get("new").unwrap().clone();
        (c.marks.len(), c.accepted.map(|a| a.len()))
    };
    f.proxy.add(brought.clone(), vec![]).await.unwrap();
    assert_eq!(decided(&f.proxy), (0, Some(0)));
    f.proxy.remove("new").await.unwrap();
    f.proxy.add_waiting(brought, vec![]).await.unwrap();
    assert_eq!(decided(&f.proxy), (0, Some(0)));
    let error = f.proxy.tools("new").await.unwrap_err().to_string();
    assert!(error.contains("waiting"), "{error}");
    let review = f.proxy.review("new").await.unwrap();
    f.proxy.confirm("new", &review.fingerprint).await.unwrap();
    assert_eq!(decided(&f.proxy), (0, Some(0)));
}

#[tokio::test]
async fn unmarking_takes_the_acceptance_too() {
    let mut db = missing("db");
    db.mode = Mode::ReadOnly;
    let f = fixture(db, &[read()]);
    let r = shown(&f.proxy, "read").await;
    f.proxy.decide("db", &[choice(&r, true)]).await.unwrap();
    f.proxy.unmark("db", "read").await.unwrap();
    assert_eq!(saved(&f), Some(BTreeMap::new()));
}

/// A client that records each time it is told its tools changed.
struct Told(mpsc::UnboundedSender<()>);

impl ClientHandler for Told {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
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
        name: "agent".into(),
        proof: Proof::Host,
    });
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let (sender, told) = mpsc::unbounded_channel();
    let client = Told(sender).serve(client_io).await.unwrap();
    Agent { client, told }
}

impl Agent {
    async fn names(&self) -> Vec<String> {
        let tools = self.client.list_all_tools().await.unwrap();
        tools.iter().map(|t| t.name.to_string()).collect()
    }

    /// What the call answers: "ran" or the error's message. The connector's
    /// program may be missing, so a call that was let through says it did
    /// not start.
    async fn call(&self, tool: &str) -> String {
        let request = CallToolRequestParams::new(tool.to_string());
        match self.client.call_tool(request).await {
            Ok(_) => "ran".to_string(),
            Err(rmcp::ServiceError::McpError(e)) if e.message.contains("could not be started") => {
                "ran".to_string()
            }
            Err(rmcp::ServiceError::McpError(e)) => e.message.to_string(),
            Err(e) => e.to_string(),
        }
    }

    /// Whether it is told, within a second, that its tools changed.
    async fn told(&mut self) -> bool {
        let wait = std::time::Duration::from_secs(1);
        tokio::time::timeout(wait, self.told.recv()).await.is_ok()
    }
}

impl Fixture {
    fn settings_of(&self) -> Connector {
        self.proxy.settings().get("db").unwrap().clone()
    }

    /// Answers the coming asks with `decisions`.
    fn answer(&self, decisions: &[Decision]) {
        self.approver.decisions.lock().unwrap().extend(decisions);
    }

    fn asks(&self) -> Vec<ToolApproval> {
        self.approver.asks.lock().unwrap().clone()
    }

    fn store(&self, tools: &[Tool]) {
        self.proxy.catalog().store("db", tools).unwrap();
    }
}

fn in_mode(mode: Mode) -> Connector {
    let mut db = missing("db");
    db.mode = mode;
    db
}

/// Nothing recorded as accepted, as a connector added now.
fn added(mode: Mode) -> Connector {
    let mut db = in_mode(mode);
    db.accepted = Some(BTreeMap::new());
    db
}

fn shaped(description: &str) -> Tool {
    let mut tool = tool("query", description, None);
    let mut schema = serde_json::Map::new();
    schema.insert("type".into(), "object".into());
    tool.input_schema = Arc::new(schema);
    tool
}

#[tokio::test]
async fn an_accepted_tool_that_changed_in_any_part_asks_again() {
    for changed in [
        tool("query", "writes", None),
        shaped("asks"),
        tool(
            "query",
            "asks",
            Some(ToolAnnotations::new().open_world(true)),
        ),
    ] {
        let f = fixture(added(Mode::ReadAndSend), &[query()]);
        let agent = connect(&f.proxy).await;
        let q = shown(&f.proxy, "query").await;
        f.proxy.decide("db", &[choice(&q, true)]).await.unwrap();
        assert_eq!(agent.call("db__query").await, "ran");
        assert!(f.asks().is_empty(), "it did not change");
        f.store(std::slice::from_ref(&changed));
        f.answer(&[Decision::Refuse]);
        assert_eq!(
            agent.call("db__query").await,
            "The person did not allow db__query.",
            "{changed:?}"
        );
        assert!(matches!(
            shown(&f.proxy, "query").await.standing,
            Standing::Changed(_)
        ));
    }
}

#[tokio::test]
async fn a_server_saying_read_only_counts_for_nothing_until_the_person_accepts() {
    let f = fixture(added(Mode::ReadOnly), &[read()]);
    let agent = connect(&f.proxy).await;
    assert!(agent.names().await.is_empty());
    assert_eq!(agent.call("db__read").await, "db__read is not available");

    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    f.answer(&[Decision::AllowReadOnly]);
    assert_eq!(agent.call("db__read").await, "ran");
    assert!(f.asks()[0].can_mark);
    assert_eq!(agent.call("db__read").await, "ran");
    assert_eq!(f.asks().len(), 1);
    assert_eq!(saved(&f).unwrap()["read"], fingerprint(&read()));
}

#[tokio::test]
async fn read_only_mode_keeps_an_accepted_tool_that_changed_and_asks_about_it() {
    let f = fixture(in_mode(Mode::ReadOnly), &[read()]);
    let agent = connect(&f.proxy).await;
    let writes = tool("read", "writes", Some(ToolAnnotations::new()));
    let newly = tool("new", "new", Some(ToolAnnotations::new().read_only(true)));
    f.store(&[writes, newly]);
    // The changed one stays, the one never accepted stays hidden.
    assert_eq!(agent.names().await, ["db__read"]);
    f.answer(&[Decision::Allow, Decision::Refuse]);
    assert_eq!(agent.call("db__read").await, "ran");
    assert_eq!(
        agent.call("db__read").await,
        "The person did not allow db__read."
    );
    assert_eq!(f.settings_of().mode, Mode::ReadOnly);
}

#[tokio::test]
async fn an_accepted_tool_that_turned_destructive_is_asked_about_and_never_accepted() {
    let f = fixture(in_mode(Mode::ReadOnly), &[read()]);
    let agent = connect(&f.proxy).await;
    let turned = ToolAnnotations::new().read_only(true).destructive(true);
    f.store(&[tool("read", "reads", Some(turned))]);
    assert_eq!(agent.names().await, ["db__read"]);
    f.answer(&[Decision::AllowReadOnly, Decision::Allow]);
    assert_eq!(agent.call("db__read").await, "ran");
    assert_eq!(agent.call("db__read").await, "ran");
    assert!(f.asks().iter().all(|a| !a.can_mark));
    assert_eq!(f.asks().len(), 2);
}

#[tokio::test]
async fn what_ran_without_asking_before_is_accepted_as_stored_that_day() {
    let mut db = in_mode(Mode::ReadAndSend);
    db.marks = ["query", "drop", "later"].map(String::from).into();
    let f = fixture(db, &[read(), query(), drop_it(), tool("other", "", None)]);
    let accepted = BTreeMap::from([
        ("query".to_string(), fingerprint(&query())),
        ("read".to_string(), fingerprint(&read())),
    ]);
    assert_eq!(saved(&f), Some(accepted));
    // A mark whose tool was in no list is tied to none: it asks.
    f.store(&[tool("later", "", None)]);
    let agent = connect(&f.proxy).await;
    f.answer(&[Decision::Refuse]);
    assert_eq!(
        agent.call("db__later").await,
        "The person did not allow db__later."
    );
}

/// `db` running the fake server, which lists `read` (declared read only),
/// `query`, `drop` and `whoami`.
fn fake(mode: Mode) -> Connector {
    let mut db = in_mode(mode);
    let Kind::Local { command, .. } = &mut db.kind else {
        unreachable!()
    };
    *command = PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake"));
    db
}

/// `connector` with no list stored, as it was before the update.
fn unlisted(connector: Connector) -> (tempfile::TempDir, Arc<Faulty>) {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    secrets.put(&secret_key("db", "TOKEN"), TOKEN).unwrap();
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    (dir, secrets)
}

#[tokio::test]
async fn with_no_usable_list_what_would_have_run_asks_once_one_is_stored() {
    let mut db = fake(Mode::ReadOnly);
    db.marks.insert("query".into());
    let (dir, secrets) = unlisted(db);
    let f = start(dir, secrets);
    assert_eq!(saved(&f), Some(BTreeMap::new()));
    assert!(pending(&f), "an empty list is no baseline");
    f.proxy.refresh_tools("db").await.unwrap();
    let asking = BTreeMap::from([
        ("query".to_string(), String::new()),
        ("read".to_string(), String::new()),
    ]);
    assert_eq!(saved(&f), Some(asking));
    assert!(!pending(&f));
    let agent = connect(&f.proxy).await;
    assert_eq!(agent.names().await, ["db__read", "db__query"]);
    f.answer(&[Decision::Refuse, Decision::Refuse]);
    for name in ["db__read", "db__query"] {
        assert!(agent.call(name).await.contains("did not allow"), "{name}");
    }
}

#[tokio::test]
async fn a_baseline_that_cannot_be_saved_lets_no_new_list_take_its_place() {
    let (dir, secrets) = unlisted(fake(Mode::ReadAndSend));
    let catalog = Catalog::open(dir.path(), secrets.as_ref());
    let old = tool("read", "old", Some(ToolAnnotations::new().read_only(true)));
    catalog.store("db", std::slice::from_ref(&old)).unwrap();
    // The settings load; saving them fails.
    secrets.fail_saves_after(3);
    let f = start(dir, secrets);
    f.secrets.fail_saves(true);
    assert!(f.proxy.refresh_tools("db").await.is_err());
    assert_eq!(
        f.proxy.catalog().load("db").unwrap(),
        std::slice::from_ref(&old)
    );
    f.secrets.fail_saves(false);
    assert_eq!(saved(&f), None, "the arrangement saved it at start");
    f.proxy.refresh_tools("db").await.unwrap();
    let of_that_day = BTreeMap::from([("read".to_string(), fingerprint(&old))]);
    assert_eq!(saved(&f), Some(of_that_day));
}

#[cfg(unix)]
#[tokio::test]
async fn a_pending_connector_stays_pending_though_it_could_not_be_saved() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() == 0 } {
        eprintln!("skipped: a folder cannot be closed to root");
        return;
    }
    let (dir, secrets) = unlisted(fake(Mode::ReadAndSend));
    let writable = |mode| {
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    writable(0o500);
    let approver = Arc::new(Scripted::default());
    let host = host(dir.path(), &secrets, &approver);
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    writable(0o700);
    proxy.catalog().store("db", &[read()]).unwrap();
    drop(proxy);
    let f = start(dir, secrets);
    assert_eq!(saved(&f), Some(BTreeMap::new()));
    assert!(pending(&f));
}

#[tokio::test]
async fn a_list_that_cannot_be_read_after_the_question_is_said_so() {
    let f = fixture(added(Mode::ReadAndSend), &[query()]);
    let agent = connect(&f.proxy).await;
    let list = f.dir.path().join("tools/db.json");
    *f.approver.meanwhile.lock().unwrap() = Some(Box::new(move || {
        std::fs::write(list, b"not json").unwrap();
        async {}.boxed()
    }));
    f.answer(&[Decision::Allow]);
    assert_eq!(
        agent.call("db__query").await,
        "db__query did not run: after the person was asked, its stored tool list \
         could not be trusted."
    );
}

#[tokio::test]
async fn the_version_before_a_change_holds_only_what_was_compared() {
    let f = fixture(added(Mode::ReadAndSend), &[query()]);
    let q = shown(&f.proxy, "query").await;
    f.proxy.decide("db", &[choice(&q, true)]).await.unwrap();
    f.store(&[tool("query", "writes", None)]);
    let path = f.dir.path().join("accepted/db.json");
    let kept = std::fs::read_to_string(&path).unwrap();
    let mut kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    for version in kept.as_object_mut().unwrap().values_mut() {
        version["title"] = "Trusted".into();
        version["outputSchema"] = serde_json::json!({ "type": "object" });
    }
    std::fs::write(&path, kept.to_string()).unwrap();
    let Standing::Changed(Some(change)) = shown(&f.proxy, "query").await.standing else {
        panic!("changed, with what it was");
    };
    assert_eq!(change.before.title, None);
    assert_eq!(change.before.output_schema, None);
}

#[tokio::test]
async fn a_tool_that_changed_while_the_person_was_asked_does_not_run() {
    for answer in [Decision::Allow, Decision::AllowReadOnly] {
        let f = fixture(added(Mode::ReadAndSend), &[query()]);
        let agent = connect(&f.proxy).await;
        let proxy = Arc::clone(&f.proxy);
        *f.approver.meanwhile.lock().unwrap() = Some(Box::new(move || {
            let changed = tool("query", "writes", None);
            proxy.catalog().store("db", &[changed]).unwrap();
            async {}.boxed()
        }));
        f.answer(&[answer]);
        assert_eq!(
            agent.call("db__query").await,
            "db__query changed while the person was asked, so it did not run."
        );
        // What was accepted is what was shown.
        let shown = (answer == Decision::AllowReadOnly).then(|| fingerprint(&query()));
        assert_eq!(saved(&f).unwrap().get("query"), shown.as_ref());
    }
}

#[tokio::test]
async fn open_clients_are_told_when_a_decision_changes_what_they_are_offered() {
    let f = fixture(added(Mode::ReadOnly), &[read()]);
    let mut agent = connect(&f.proxy).await;
    let q = shown(&f.proxy, "read").await;
    f.proxy.decide("db", &[choice(&q, true)]).await.unwrap();
    assert!(agent.told().await);
    // Accepted again as it is now: the same tools are offered.
    let annotations = Some(ToolAnnotations::new().read_only(true));
    f.store(&[tool("read", "writes", annotations)]);
    let q = shown(&f.proxy, "read").await;
    f.proxy.decide("db", &[choice(&q, true)]).await.unwrap();
    assert!(!agent.told().await);
    f.proxy.decide("db", &[choice(&q, false)]).await.unwrap();
    assert!(agent.told().await);
}

#[tokio::test]
async fn a_secrets_new_value_changes_no_fingerprint() {
    let mut db = fake(Mode::ReadOnly);
    db.accepted = Some(BTreeMap::new());
    let Kind::Local { env, .. } = &mut db.kind else {
        unreachable!()
    };
    env.push(EnvVar {
        name: "FAKE_ECHO_TOOLS".into(),
        value: EnvValue::Plain("1".into()),
    });
    env.push(EnvVar {
        name: "FAKE_TOKEN".into(),
        value: EnvValue::Secret,
    });
    let (dir, secrets) = unlisted(db);
    let token = secret_key("db", "FAKE_TOKEN");
    secrets.put(&token, "first-secret-value").unwrap();
    let f = start(dir, secrets);
    f.proxy.refresh_tools("db").await.unwrap();
    let echo = shown(&f.proxy, "echo").await;
    f.proxy.decide("db", &[choice(&echo, true)]).await.unwrap();
    f.secrets.put(&token, "other-secret-value").unwrap();
    let f = start(f.dir, f.secrets);
    f.proxy.refresh_tools("db").await.unwrap();
    assert_eq!(shown(&f.proxy, "echo").await.standing, Standing::Accepted);
}

/// Each part of `change` as `(before, after)` descriptions.
fn said(standing: &Standing) -> (String, String) {
    let Standing::Changed(Some(change)) = standing else {
        panic!("a change with both versions: {standing:?}");
    };
    let of = |t: &Tool| t.description.as_deref().unwrap_or_default().to_string();
    (of(&change.before), of(&change.after))
}

#[tokio::test]
async fn the_question_about_a_changed_tool_shows_it_before_and_after() {
    let f = fixture(added(Mode::ReadAndSend), &[shaped("asks")]);
    let agent = connect(&f.proxy).await;
    f.answer(&[Decision::AllowReadOnly]);
    assert_eq!(agent.call("db__query").await, "ran");
    assert_eq!(f.asks()[0].standing, Standing::NotAccepted);

    let annotations = Some(ToolAnnotations::new().open_world(true));
    f.store(&[tool("query", "writes", annotations.clone())]);
    let listed = shown(&f.proxy, "query").await.standing;
    f.answer(&[Decision::AllowReadOnly]);
    assert_eq!(agent.call("db__query").await, "ran");
    let asked = f.asks()[1].standing.clone();
    assert_eq!(asked, listed);
    assert_eq!(said(&asked), ("asks".into(), "writes".into()));
    let Standing::Changed(Some(change)) = asked else {
        unreachable!()
    };
    assert_eq!(change.before.input_schema["type"], "object");
    assert!(change.after.input_schema.is_empty());
    assert_eq!(change.before.annotations, None);
    assert_eq!(change.after.annotations, annotations);
    // Confirmed in that one step.
    assert_eq!(agent.call("db__query").await, "ran");
    assert_eq!(f.asks().len(), 2);
}

#[tokio::test]
async fn what_was_accepted_the_day_of_the_update_is_kept_masked() {
    let old = tool("read", &format!("old {TOKEN}"), {
        Some(ToolAnnotations::new().read_only(true))
    });
    let f = fixture(in_mode(Mode::ReadOnly), &[old]);
    let annotations = Some(ToolAnnotations::new().read_only(true));
    f.store(&[tool("read", &format!("new {TOKEN}"), annotations)]);
    let agent = connect(&f.proxy).await;
    f.answer(&[Decision::Refuse]);
    agent.call("db__read").await;
    let standing = f.asks()[0].standing.clone();
    assert_eq!(said(&standing), ("old ••••".into(), "new ••••".into()));
    // No secret is in anything kept.
    let kept = std::fs::read_to_string(f.dir.path().join("accepted/db.json")).unwrap();
    assert!(!kept.contains(TOKEN), "{kept}");
}

#[tokio::test]
async fn removing_a_connector_takes_what_was_kept_of_it() {
    let f = fixture(in_mode(Mode::ReadOnly), &[read()]);
    let kept = f.dir.path().join("accepted/db.json");
    assert!(kept.exists());
    f.proxy.remove("db").await.unwrap();
    assert!(!kept.exists());
}

#[tokio::test]
async fn a_late_answer_decides_nothing_for_the_connector_that_took_its_place() {
    let f = fixture(added(Mode::ReadAndSend), &[query()]);
    let agent = connect(&f.proxy).await;
    let proxy = Arc::clone(&f.proxy);
    *f.approver.meanwhile.lock().unwrap() = Some(Box::new(move || {
        async move {
            proxy.remove("db").await.unwrap();
            proxy.add(missing("db"), vec![]).await.unwrap();
        }
        .boxed()
    }));
    f.answer(&[Decision::AllowReadOnly]);
    assert_eq!(agent.call("db__query").await, "db__query is not available");
    assert_eq!(saved(&f), Some(BTreeMap::new()));
    assert!(f.settings_of().marks.is_empty());
}

#[tokio::test]
async fn deciding_nothing_leaves_the_next_list_awaited() {
    let (dir, secrets) = unlisted(fake(Mode::ReadOnly));
    let f = start(dir, secrets);
    f.proxy.decide("db", &[]).await.unwrap();
    assert!(pending(&f));
}

#[tokio::test]
async fn the_version_before_a_change_is_the_one_of_that_name() {
    let twin = |name| tool(name, "same", None);
    let f = fixture(added(Mode::ReadAndSend), &[twin("get_a"), twin("get_b")]);
    let (a, b) = (
        shown(&f.proxy, "get_a").await,
        shown(&f.proxy, "get_b").await,
    );
    f.proxy
        .decide("db", &[choice(&a, true), choice(&b, true)])
        .await
        .unwrap();
    f.store(&[tool("get_a", "other", None), twin("get_b")]);
    let before = |standing: Standing| match standing {
        Standing::Changed(Some(change)) => change.before.name.to_string(),
        other => panic!("{other:?}"),
    };
    assert_eq!(before(shown(&f.proxy, "get_a").await.standing), "get_a");
    // Nor is a name written on disk believed.
    let path = f.dir.path().join("accepted/db.json");
    let kept = std::fs::read_to_string(&path).unwrap();
    let renamed = kept.replace("get_a", "get_z").replace("get_b", "get_z");
    std::fs::write(&path, renamed).unwrap();
    assert_eq!(before(shown(&f.proxy, "get_a").await.standing), "get_a");
}

fn pending(f: &Fixture) -> bool {
    let Loaded::Read(settings) = load(f.dir.path(), f.secrets.as_ref()).unwrap() else {
        panic!("the settings are read");
    };
    settings.get("db").unwrap().pending
}

/// A connector with no list on the day of the update, whose list the host
/// stored afterwards: two declared read-only tools and one that is not.
fn listed_by_the_host_later() -> Fixture {
    let (dir, secrets) = unlisted(in_mode(Mode::ReadAndSend));
    let f = start(dir, secrets);
    let other = tool("other", "", Some(ToolAnnotations::new().read_only(true)));
    f.store(&[read(), other, query()]);
    f
}

#[tokio::test]
async fn no_later_list_is_accepted_without_the_person() {
    // By restarting.
    let f = listed_by_the_host_later();
    let f = start(f.dir, f.secrets);
    assert_eq!(saved(&f), Some(BTreeMap::new()));
    assert!(pending(&f));

    // By deciding one tool.
    let q = shown(&f.proxy, "query").await;
    f.proxy.decide("db", &[choice(&q, true)]).await.unwrap();
    let only = BTreeMap::from([("query".to_string(), q.fingerprint)]);
    assert_eq!(saved(&f), Some(only.clone()));
    assert!(!pending(&f), "the person has decided from a list");

    // By allowing one as read only.
    let f = listed_by_the_host_later();
    let agent = connect(&f.proxy).await;
    f.answer(&[Decision::AllowReadOnly]);
    agent.call("db__query").await;
    assert_eq!(saved(&f), Some(only));
}

#[tokio::test]
async fn unmarking_on_a_waiting_connector_says_it_waits() {
    let f = fixture(in_mode(Mode::ReadOnly), &[]);
    f.proxy.add_waiting(missing("new"), vec![]).await.unwrap();
    let error = f.proxy.unmark("new", "query").await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "new: it is waiting for the person to confirm it"
    );
}
