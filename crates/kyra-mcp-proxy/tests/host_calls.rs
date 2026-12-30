//! Calls the host makes for itself: no mode and no question, everything else
//! as for any call, and no client reaches them.

#[path = "support/accept.rs"]
mod accept;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, CallToolResult, ErrorData, Tool, ToolAnnotations};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{json, Value};

const SECRET: &str = "s3cr3t-value-42";

/// Nobody is to be asked anything here.
struct NeverAsked;

impl Approver for NeverAsked {
    fn tool(&self, ask: ToolApproval) -> BoxFuture<'static, Decision> {
        panic!("the person was asked about {}", ask.tool)
    }
    fn pairing(&self, who: ClientIdentity) -> BoxFuture<'static, Decision> {
        panic!("the person was asked to pair {}", who.name)
    }
}

/// Secrets of which the connectors' own cannot be read while `locked`, and
/// the next read of them waits, 5 s at most, once `hold` is set.
#[derive(Default)]
struct Locked {
    inner: MemorySecrets,
    locked: AtomicBool,
    hold: AtomicBool,
    held: AtomicBool,
    released: AtomicBool,
}

impl Secrets for Locked {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if self.locked.load(SeqCst) && key.ends_with("FAKE_TOKEN") {
            return Err(SecretError("the store is locked".into()));
        }
        if key.ends_with("FAKE_TOKEN") && self.hold.swap(false, SeqCst) {
            self.held.store(true, SeqCst);
            let end = Instant::now() + Duration::from_secs(5);
            while !self.released.load(SeqCst) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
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

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Locked>,
    proxy: Arc<Proxy>,
}

impl Fixture {
    /// What the fake server wrote: a line per start and per call.
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("starts"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn calls(&self) -> usize {
        self.log().iter().filter(|l| l.starts_with("call ")).count()
    }

    fn stored_list(&self) -> Vec<u8> {
        std::fs::read(self.dir.path().join("tools/db.json")).unwrap()
    }

    async fn host_calls(&self, tool: &str, arguments: Value) -> Result<String, String> {
        let arguments = arguments.as_object().cloned();
        text(self.proxy.call_as_host("db", tool, arguments).await)
    }
}

/// The text of an answer, or the error's message.
fn text(answer: Result<CallToolResult, ErrorData>) -> Result<String, String> {
    let answer = serde_json::to_value(answer.map_err(|e| e.message.to_string())?).unwrap();
    Ok(answer["content"][0]["text"].as_str().unwrap().to_string())
}

/// The fake's own list: a call that starts a server has its tools listed
/// again, and that changes nothing here.
fn stored_tools() -> Vec<Tool> {
    let tool = |name: &'static str| Tool::new(name, "", Arc::new(serde_json::Map::new()));
    vec![
        tool("read").with_annotations(ToolAnnotations::new().read_only(true)),
        tool("query"),
        tool("drop").with_annotations(ToolAnnotations::new().destructive(true)),
        tool("whoami"),
    ]
}

/// Connector `db`, local and read only, running the fake with the secret
/// `FAKE_TOKEN`, which writes its starts and calls to `log`.
fn db(log: &Path) -> Connector {
    let mut connector = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
            args: vec![],
            env: vec![
                EnvVar {
                    name: "FAKE_STARTS".into(),
                    value: EnvValue::Plain(log.display().to_string()),
                },
                EnvVar {
                    name: "FAKE_TOKEN".into(),
                    value: EnvValue::Secret,
                },
            ],
        },
    );
    connector.mode = Mode::ReadOnly;
    connector
}

/// A proxy with [`db`]; `tools` is its stored list.
fn fixture_with(
    tools: &[Tool],
    options: ProxyOptions,
    change: impl FnOnce(&mut Connector),
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Locked::default());
    secrets
        .put(&secret_key("db", "FAKE_TOKEN"), SECRET)
        .unwrap();
    let mut connector = db(&dir.path().join("starts"));
    change(&mut connector);
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    Catalog::open(dir.path(), secrets.as_ref())
        .store("db", tools)
        .unwrap();
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(NeverAsked),
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let (proxy, _) = Proxy::start(host, options).unwrap();
    Fixture {
        dir,
        secrets,
        proxy,
    }
}

fn fixture() -> Fixture {
    fixture_with(&stored_tools(), ProxyOptions::default(), |_| {})
}

async fn connect(proxy: &Arc<Proxy>) -> RunningService<RoleClient, ()> {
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

/// What a client is told by a call that must fail.
async fn refused(
    client: &RunningService<RoleClient, ()>,
    request: CallToolRequestParams,
) -> String {
    match client.call_tool(request).await {
        Err(rmcp::ServiceError::McpError(e)) => e.message.to_string(),
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn the_host_calls_a_tool_the_mode_hides_and_nobody_is_asked() {
    let f = fixture();
    assert_eq!(
        f.host_calls("query", json!({"k": "v"})).await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.calls(), 1);
}

#[tokio::test]
async fn the_host_calls_a_destructive_tool_and_nobody_is_asked() {
    let f = fixture();
    assert_eq!(
        f.host_calls("drop", json!({"k": "v"})).await.unwrap(),
        r#"drop:{"k":"v"}"#
    );
}

#[tokio::test]
async fn a_call_of_the_host_accepts_nothing() {
    let f = fixture();
    let client = connect(&f.proxy).await;
    assert_eq!(
        refused(&client, CallToolRequestParams::new("db__query")).await,
        "db__query is not available"
    );
    let settings = serde_json::to_value(f.proxy.settings()).unwrap();
    let list = f.stored_list();

    f.host_calls("query", json!({})).await.unwrap();

    assert_eq!(serde_json::to_value(f.proxy.settings()).unwrap(), settings);
    assert_eq!(f.stored_list(), list);
    assert_eq!(
        refused(&client, CallToolRequestParams::new("db__query")).await,
        "db__query is not available"
    );
    assert_eq!(f.calls(), 1);
    let _ = client.cancel().await;
}

#[tokio::test]
async fn a_secret_said_back_to_the_host_is_masked() {
    let f = fixture();
    let answer = f.host_calls("query", json!({"k": SECRET})).await.unwrap();
    assert!(answer.starts_with("query:"), "{answer}");
    assert!(!answer.contains(SECRET), "{answer}");

    let error = json!({"error": {"code": -32000, "message": format!("no {SECRET}")}});
    let error = f.host_calls("query", error).await.unwrap_err();
    assert!(error.contains("no "), "{error}");
    assert!(!error.contains(SECRET), "{error}");
}

#[tokio::test]
async fn a_tool_the_stored_list_lacks_is_left_to_its_server() {
    let f = fixture_with(&stored_tools()[..1], ProxyOptions::default(), |_| {});
    assert_eq!(
        f.host_calls("query", json!({"k": "v"})).await.unwrap(),
        r#"query:{"k":"v"}"#
    );
}

#[tokio::test]
async fn a_connector_that_is_not_there_is_an_error() {
    let f = fixture();
    let answer = f.proxy.call_as_host("ghost", "read", None).await;
    assert_eq!(text(answer).unwrap_err(), "ghost: no such connector");
}

#[tokio::test]
async fn a_connector_waiting_to_be_confirmed_is_not_started() {
    let f = fixture_with(&stored_tools(), ProxyOptions::default(), |c| {
        c.unconfirmed = true;
    });
    assert_eq!(
        f.host_calls("read", json!({})).await.unwrap_err(),
        "db: it is waiting for the person to confirm it"
    );
    assert!(f.log().is_empty());
}

/// `settings.add` lets it in; the proxy refuses to run it.
#[tokio::test]
async fn a_connector_the_rules_refuse_is_not_started() {
    let f = fixture_with(&stored_tools(), ProxyOptions::default(), |c| {
        let Kind::Local { env, .. } = &mut c.kind else {
            panic!("db is local")
        };
        env.push(EnvVar {
            name: "LD_PRELOAD".into(),
            value: EnvValue::Plain("/tmp/x".into()),
        });
    });
    assert_eq!(
        f.host_calls("read", json!({})).await.unwrap_err(),
        "db: the variable LD_PRELOAD is not allowed: it puts other code into the program"
    );
    assert!(f.log().is_empty());
}

#[tokio::test]
async fn secrets_that_cannot_be_read_stop_the_call() {
    let f = fixture();
    f.secrets.locked.store(true, SeqCst);
    assert_eq!(
        f.host_calls("read", json!({})).await.unwrap_err(),
        "db: its secrets could not be read, so the call was not made"
    );
    assert!(f.log().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_that_dies_is_not_called_again() {
    let f = fixture();
    let killer = async {
        let pid = loop {
            let log = f.log();
            if let Some(pid) = log.iter().find_map(|l| l.strip_prefix("call ")) {
                break pid.parse().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        // SAFETY: the pid is the fake server this test started.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    };
    let call = f.host_calls("read", json!({"delay_ms": 5000}));
    let both = async { tokio::join!(call, killer) };
    let (answer, ()) = tokio::time::timeout(Duration::from_secs(20), both)
        .await
        .expect("the call did not reach the server, or did not end, in time");
    let error = answer.unwrap_err();
    assert!(error.starts_with("db: "), "{error}");
    assert_eq!(f.calls(), 1);
}

#[tokio::test]
async fn a_call_of_the_host_that_takes_too_long_fails() {
    let options = ProxyOptions {
        call_timeout: Duration::from_millis(300),
        ..ProxyOptions::default()
    };
    let f = fixture_with(&stored_tools(), options, |_| {});
    let began = Instant::now();
    let answer = f.host_calls("read", json!({"delay_ms": 5000})).await;
    assert!(answer.unwrap_err().starts_with("db: "));
    assert!(began.elapsed() < Duration::from_secs(4));
}

/// The call was allowed for the connector there was: reading its secrets can
/// take long, and one put in its place meanwhile gets nothing.
#[tokio::test]
async fn a_connector_replaced_while_its_secrets_are_read_does_not_get_the_call() {
    let f = fixture();
    accept::accept_declared(&f.proxy, "db").await;
    // Started by a listing: a server a call starts is listed again on its
    // own, which reads the secrets too and could be what `hold` stops.
    f.proxy.refresh_tools("db").await.unwrap();
    let client = connect(&f.proxy).await;
    let read = || client.call_tool(CallToolRequestParams::new("db__read"));
    read().await.unwrap();

    f.secrets.hold.store(true, SeqCst);
    let replace = async {
        while !f.secrets.held.load(SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.proxy.remove("db").await.unwrap();
        let second = db(&f.dir.path().join("second"));
        let token = SECRET.to_string();
        f.proxy
            .add(second, vec![("FAKE_TOKEN".into(), token)])
            .await
            .unwrap();
        f.secrets.released.store(true, SeqCst);
    };
    let (answer, ()) = tokio::join!(read(), replace);

    assert!(answer.is_err(), "{answer:?}");
    assert_eq!(f.calls(), 1);
    let second = std::fs::read_to_string(f.dir.path().join("second")).unwrap_or_default();
    assert!(!second.contains("call "), "{second}");
    let _ = client.cancel().await;
}

/// No name and no argument leads to it, and nothing listed does.
#[tokio::test]
async fn no_client_reaches_the_call_of_the_host() {
    let f = fixture();
    let client = connect(&f.proxy).await;
    // `read` was accepted at the start; nothing else is offered.
    let listed = client.list_all_tools().await.unwrap();
    let names: Vec<_> = listed.iter().map(|t| t.name.as_ref()).collect();
    assert_eq!(names, ["db__read"]);
    let said = json!({"connector": "db", "tool": "query", "arguments": {}, "host": true});
    for name in ["query", "db__query", "host__query", "call_as_host"] {
        let bare = CallToolRequestParams::new(name);
        let telling = bare
            .clone()
            .with_arguments(said.as_object().unwrap().clone());
        for request in [bare, telling] {
            assert_eq!(
                refused(&client, request).await,
                format!("{name} is not available")
            );
        }
    }
    assert!(f.log().is_empty());
    let _ = client.cancel().await;
}
