//! The approval gate on every call: reads run, everything else waits for the
//! person.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::FieldKind;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::preview::FIELD_BYTES;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, ErrorData, Tool, ToolAnnotations};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use tokio::sync::Notify;

const SECRET: &str = "s3cr3t-value-42";

/// Records every ask and answers with the scripted decisions, in order.
/// With `hold`, each answer waits until the test releases it.
#[derive(Default)]
struct Scripted {
    asks: Mutex<Vec<ToolApproval>>,
    decisions: Mutex<VecDeque<Decision>>,
    hold: Option<Arc<Notify>>,
}

impl Scripted {
    fn asks(&self) -> Vec<ToolApproval> {
        self.asks.lock().unwrap().clone()
    }
}

impl Approver for Scripted {
    fn tool(&self, ask: ToolApproval) -> BoxFuture<'static, Decision> {
        self.asks.lock().unwrap().push(ask);
        let decision = self
            .decisions
            .lock()
            .unwrap()
            .pop_front()
            .expect("an ask nobody scripted");
        let hold = self.hold.clone();
        Box::pin(async move {
            if let Some(hold) = hold {
                hold.notified().await;
            }
            decision
        })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

fn the_tool(name: &'static str, ann: Option<ToolAnnotations>) -> Tool {
    let t = Tool::new(name, "", Arc::new(serde_json::Map::new()));
    match ann {
        Some(a) => t.with_annotations(a),
        None => t,
    }
}

fn fake_tools() -> Vec<Tool> {
    vec![
        the_tool("read", Some(ToolAnnotations::new().read_only(true))),
        the_tool("query", None),
        the_tool("drop", Some(ToolAnnotations::new().destructive(true))),
    ]
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<dyn Secrets>,
    approver: Arc<Scripted>,
    proxy: Arc<Proxy>,
}

fn host(dir: &Path, secrets: &Arc<dyn Secrets>, approver: &Arc<Scripted>) -> Host {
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

/// Connector `db`, local, running the fake with the secret `FAKE_TOKEN`.
fn fixture(mode: Mode, approver: Scripted) -> Fixture {
    fixture_with(mode, approver, Arc::new(MemorySecrets::new()))
}

fn fixture_with(mode: Mode, approver: Scripted, secrets: Arc<dyn Secrets>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    secrets
        .put(&secret_key("db", "FAKE_TOKEN"), SECRET)
        .unwrap();
    let mut connector = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
            args: vec![],
            env: vec![
                EnvVar {
                    name: "FAKE_STARTS".into(),
                    value: EnvValue::Plain(dir.path().join("starts").display().to_string()),
                },
                EnvVar {
                    name: "FAKE_TOKEN".into(),
                    value: EnvValue::Secret,
                },
            ],
        },
    );
    connector.mode = mode;
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    Catalog::open(dir.path(), secrets.as_ref())
        .store("db", &fake_tools())
        .unwrap();
    let approver = Arc::new(approver);
    let (proxy, loaded) = Proxy::start(
        host(dir.path(), &secrets, &approver),
        ProxyOptions::default(),
    )
    .unwrap();
    assert!(matches!(loaded, Loaded::Read(_)));
    Fixture {
        dir,
        secrets,
        approver,
        proxy,
    }
}

fn scripted(decisions: &[Decision]) -> Scripted {
    Scripted {
        decisions: Mutex::new(decisions.iter().copied().collect()),
        ..Scripted::default()
    }
}

impl Fixture {
    /// How many calls reached the server.
    fn calls(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("starts"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("call "))
            .count()
    }

    /// The marks of `db` as a fresh start reads them from the file.
    fn saved_marks(&self) -> Vec<String> {
        let approver = Arc::new(Scripted::default());
        let (_, loaded) = Proxy::start(
            host(self.dir.path(), &self.secrets, &approver),
            ProxyOptions::default(),
        )
        .unwrap();
        let Loaded::Read(settings) = loaded else {
            panic!("the settings were not read: {loaded:?}");
        };
        settings.get("db").unwrap().marks.iter().cloned().collect()
    }
}

type Client = RunningService<RoleClient, ()>;

async fn connect(proxy: &Arc<Proxy>) -> Client {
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
    ().serve(client_io).await.unwrap()
}

/// The text of a call's answer, or the error's message.
async fn call_with(client: &Client, tool: &str, args: serde_json::Value) -> Result<String, String> {
    let args = args.as_object().unwrap().clone();
    let result = client
        .call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(args))
        .await
        .map_err(|e| match e {
            rmcp::ServiceError::McpError(ErrorData { message, .. }) => message.to_string(),
            other => other.to_string(),
        })?;
    let json = serde_json::to_value(&result).unwrap();
    Ok(json["content"][0]["text"].as_str().unwrap().to_string())
}

async fn call(client: &Client, tool: &str) -> Result<String, String> {
    call_with(client, tool, serde_json::json!({"k": "v"})).await
}

#[tokio::test]
async fn a_read_runs_without_asking() {
    let f = fixture(Mode::ReadAndSend, scripted(&[]));
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    assert!(f.approver.asks().is_empty());
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_write_waits_for_the_approver_and_runs_when_allowed() {
    let hold = Arc::new(Notify::new());
    let f = fixture(
        Mode::ReadAndSend,
        Scripted {
            hold: Some(hold.clone()),
            ..scripted(&[Decision::Allow])
        },
    );
    let client = Arc::new(connect(&f.proxy).await);
    let pending = tokio::spawn({
        let client = client.clone();
        async move { call(&client, "db__query").await }
    });
    let asked = async {
        while f.approver.asks().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(5), asked)
        .await
        .expect("the approver was never asked");
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(f.calls(), 0, "the call ran before the person answered");
    hold.notify_one();
    assert_eq!(pending.await.unwrap().unwrap(), r#"query:{"k":"v"}"#);
    assert_eq!(f.calls(), 1);
    let asks = f.approver.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].client, "agent");
    assert_eq!(asks[0].connector, "db");
    assert_eq!(asks[0].tool, "query");
    assert!(asks[0].can_mark);
    assert_eq!(values(&asks[0]), serde_json::json!({"k": "v"}));
    // Allow runs it once: the next call asks again.
    f.approver
        .decisions
        .lock()
        .unwrap()
        .push_back(Decision::Allow);
    hold.notify_one();
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.approver.asks().len(), 2);
    assert_eq!(f.calls(), 2, "the allowed call did not reach the server");
}

#[tokio::test]
async fn a_refusal_answers_the_agent_and_never_reaches_the_server() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::Refuse]));
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap_err(),
        "The person did not allow db__query."
    );
    assert_eq!(f.calls(), 0);
    assert!(
        !f.dir.path().join("starts").exists(),
        "the server was started"
    );
    let _ = client.cancel().await;
}

#[tokio::test]
async fn allow_read_only_marks_the_tool_and_the_next_call_does_not_ask() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::AllowReadOnly]));
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.approver.asks().len(), 1);
    assert_eq!(f.calls(), 2);
    // The mark is in the signed file: a new start keeps it.
    assert_eq!(f.saved_marks(), ["query"]);
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_destructive_tool_is_never_marked() {
    let f = fixture(
        Mode::ReadAndSend,
        scripted(&[Decision::AllowReadOnly, Decision::Allow]),
    );
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__drop").await.unwrap(),
        r#"drop:{"k":"v"}"#
    );
    assert_eq!(
        call(&client, "db__drop").await.unwrap(),
        r#"drop:{"k":"v"}"#
    );
    let asks = f.approver.asks();
    assert_eq!(asks.len(), 2, "the second call did not ask");
    assert!(asks.iter().all(|a| !a.can_mark));
    assert!(f.saved_marks().is_empty());
    let _ = client.cancel().await;
}

#[tokio::test]
async fn unavailable_says_open_the_app() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::Unavailable]));
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap_err(),
        "Open Test to approve this."
    );
    assert_eq!(f.calls(), 0);
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_tool_hidden_by_the_mode_cannot_be_called() {
    let f = fixture(Mode::ReadOnly, scripted(&[]));
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap_err(),
        "db__query is not available"
    );
    assert_eq!(
        call(&client, "ghost__read").await.unwrap_err(),
        "ghost__read is not available"
    );
    assert!(f.approver.asks().is_empty());
    assert_eq!(f.calls(), 0);
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_mark_that_cannot_be_saved_is_undone_shown_to_the_app_and_the_call_still_runs_once() {
    let f = fixture(
        Mode::ReadAndSend,
        scripted(&[Decision::AllowReadOnly, Decision::Allow]),
    );
    // The settings file cannot be replaced any more.
    let file = f.dir.path().join("connectors.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.calls(), 1);
    let problems = f.proxy.problems();
    assert!(
        problems.iter().any(|(c, why)| c == "db"
            && why.contains("query")
            && why.contains("could not be saved")),
        "{problems:?}"
    );
    // The mark was not kept: the next call asks again.
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.approver.asks().len(), 2);
    assert_eq!(f.calls(), 2);
    let _ = client.cancel().await;
}

/// Secrets whose reads of the settings key wait, once armed, until released.
#[derive(Default)]
struct SlowSettingsKey {
    inner: MemorySecrets,
    armed: AtomicBool,
    entered: AtomicBool,
    released: AtomicBool,
}

impl Secrets for SlowSettingsKey {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if key == SETTINGS_KEY && self.armed.load(SeqCst) {
            self.entered.store(true, SeqCst);
            while !self.released.load(SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_listing_never_waits_for_a_mark_being_saved() {
    let secrets = Arc::new(SlowSettingsKey::default());
    let f = fixture_with(
        Mode::ReadAndSend,
        scripted(&[Decision::AllowReadOnly]),
        secrets.clone(),
    );
    secrets.armed.store(true, SeqCst);
    let client = connect(&f.proxy).await;
    let pending = tokio::spawn(async move {
        let r = call(&client, "db__query").await;
        let _ = client.cancel().await;
        r
    });
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !secrets.entered.load(SeqCst) {
        assert!(std::time::Instant::now() < end, "the mark was never saved");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    // The save waits on the secret store; the settings stay readable.
    let (done, listed) = std::sync::mpsc::channel();
    let proxy = f.proxy.clone();
    std::thread::spawn(move || {
        let _ = done.send(proxy.problems());
    });
    let listed = listed.recv_timeout(std::time::Duration::from_secs(2));
    secrets.released.store(true, SeqCst);
    assert!(listed.is_ok(), "the listing waited for the save");
    assert_eq!(pending.await.unwrap().unwrap(), r#"query:{"k":"v"}"#);
    assert_eq!(f.saved_marks(), ["query"]);
}

/// The arguments of an approval, as the object its fields make.
fn values(ask: &ToolApproval) -> serde_json::Value {
    let fields = ask.fields.iter();
    serde_json::Value::Object(fields.map(|f| (f.name.clone(), f.value.clone())).collect())
}

#[tokio::test]
async fn a_long_argument_reaches_the_approver_whole_and_folded() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::Allow]));
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({"body": "x".repeat(5000), "to": "someone"});
    call_with(&client, "db__query", args.clone()).await.unwrap();
    let asks = f.approver.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(values(&asks[0]), args);
    let got: Vec<_> = asks[0]
        .fields
        .iter()
        .map(|f| (f.kind, f.size, f.bytes, f.masked, f.folded))
        .collect();
    assert_eq!(
        got,
        [
            (FieldKind::Text, 5000, 6 + 5002, false, true),
            (FieldKind::Text, 7, 4 + 9, false, false),
        ]
    );
    assert_eq!(f.calls(), 1);
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_secret_is_masked_in_the_fields() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::Refuse]));
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({
        "token": SECRET,
        "nested": {"x": [format!("Bearer {SECRET}"), "plain"]},
        "body": format!("{}{SECRET} tail", "x".repeat(5000)),
        SECRET: "under a key",
    });
    call_with(&client, "db__query", args).await.unwrap_err();
    let ask = &f.approver.asks()[0];
    assert_eq!(
        values(ask),
        serde_json::json!({
            "token": "••••",
            "nested": {"x": ["Bearer ••••", "plain"]},
            "body": format!("{}•••• tail", "x".repeat(5000)),
            "••••": "under a key",
        })
    );
    assert!(ask.fields.iter().all(|f| f.masked), "{:?}", ask.fields);
    let _ = client.cancel().await;
}

/// The refusal of a call whose arguments are over the ceiling. It gives no
/// size of its own: one measured after masking would tell the agent whether
/// what it sent held a secret.
const TOO_LARGE: &str = "db__query was not asked: its arguments are too large to show, and an \
                         approval shows at most 65536 bytes.";

/// Two arguments that count `bytes` against the ceiling: `"a"` or `"b"` and
/// the quotes of its text add 5 to each, and each field counts `FIELD_BYTES`
/// more for what travels beside its name and value.
fn taking(bytes: usize) -> serde_json::Value {
    let rest = bytes - 30_000 - 10 - 2 * FIELD_BYTES;
    serde_json::json!({"a": "x".repeat(30_000), "b": "x".repeat(rest)})
}

#[tokio::test]
async fn a_call_over_the_ceiling_is_refused_and_marks_nothing() {
    // Nothing scripted: an ask would fail the test.
    let f = fixture(Mode::ReadAndSend, scripted(&[]));
    let client = connect(&f.proxy).await;
    assert_eq!(
        call_with(&client, "db__query", taking(65_537))
            .await
            .unwrap_err(),
        TOO_LARGE
    );
    assert!(f.approver.asks().is_empty());
    assert_eq!(f.calls(), 0);
    assert!(f.saved_marks().is_empty());
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_call_at_the_ceiling_is_asked() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::Refuse]));
    let client = connect(&f.proxy).await;
    let args = taking(65_536);
    call_with(&client, "db__query", args.clone())
        .await
        .unwrap_err();
    let asks = f.approver.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(values(&asks[0]), args);
    assert_eq!(
        asks[0].fields.iter().map(|f| f.bytes).sum::<usize>(),
        65_536 - 2 * FIELD_BYTES
    );
    let _ = client.cancel().await;
}

/// Each field travels with more than its name and value, so many tiny
/// arguments are too large to show though their own bytes are few.
#[tokio::test]
async fn many_tiny_arguments_over_the_ceiling_are_refused() {
    let f = fixture(Mode::ReadAndSend, scripted(&[]));
    let client = connect(&f.proxy).await;
    let tiny: serde_json::Map<String, serde_json::Value> =
        (0..700).map(|i| (format!("a{i:03}"), 1.into())).collect();
    // `"a000"` and `1`: 7 bytes each, far under the ceiling by themselves.
    const { assert!(700 * 7 < 65_536 && 700 * (7 + FIELD_BYTES) > 65_536) };
    assert_eq!(
        call_with(&client, "db__query", tiny.into())
            .await
            .unwrap_err(),
        TOO_LARGE
    );
    assert!(f.approver.asks().is_empty());
    assert_eq!(f.calls(), 0);
    assert!(f.saved_marks().is_empty());
    let _ = client.cancel().await;
}

/// Indented, this list took more than the ceiling; what counts now is its
/// compact JSON.
#[tokio::test]
async fn a_long_list_of_short_numbers_is_asked() {
    let f = fixture(Mode::ReadAndSend, scripted(&[Decision::Allow]));
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({"ids": vec![1; 15_000]});
    assert!(serde_json::to_string_pretty(&args).unwrap().len() > 65_536);
    call_with(&client, "db__query", args.clone()).await.unwrap();
    let asks = f.approver.asks();
    assert_eq!(asks.len(), 1);
    assert_eq!(values(&asks[0]), args);
    let ids = &asks[0].fields[0];
    assert_eq!(
        (ids.size, ids.bytes, ids.folded),
        (15_000, 5 + 30_001, true)
    );
    assert_eq!(f.calls(), 1);
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_read_over_the_ceiling_still_runs_without_asking() {
    let f = fixture(Mode::ReadAndSend, scripted(&[]));
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({"k": "x".repeat(70_000)});
    let answer = call_with(&client, "db__read", args).await.unwrap();
    assert!(answer.starts_with(r#"read:{"k":"xxx"#), "{}", &answer[..40]);
    assert!(f.approver.asks().is_empty());
    assert_eq!(f.calls(), 1);
    let _ = client.cancel().await;
}

#[test]
fn a_host_can_build_an_approval_for_its_own_tests() {
    // Over the ceiling: a host's test may want an approval of any size.
    let args = serde_json::json!({"body": "x".repeat(70_000), "n": 3});
    let ask = ToolApproval::new("agent", "db", "query", args.as_object().unwrap().clone());
    assert_eq!(
        (
            ask.client.as_str(),
            ask.connector.as_str(),
            ask.tool.as_str()
        ),
        ("agent", "db", "query")
    );
    assert_eq!(values(&ask), args);
    let got: Vec<_> = ask
        .fields
        .iter()
        .map(|f| (f.kind, f.size, f.bytes, f.masked, f.folded))
        .collect();
    assert_eq!(
        got,
        [
            (FieldKind::Text, 70_000, 6 + 70_002, false, true),
            (FieldKind::Number, 1, 3 + 1, false, false),
        ]
    );
    assert!(!ask.can_mark);
    assert_eq!(ask.standing, Standing::NotAccepted);
}
