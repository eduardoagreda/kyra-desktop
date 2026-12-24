use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ConnectorState, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, ErrorData, Tool, ToolAnnotations};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};

/// Allows every call: these tests are about reaching servers, not the gate.
struct AllowAll;

impl Approver for AllowAll {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Allow })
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
        the_tool("whoami", None),
    ]
}

/// A local connector running the fake server, its starts logged to
/// `starts-<name>` in the settings directory.
struct Spec {
    name: &'static str,
    env: Vec<(&'static str, EnvValue)>,
}

fn spec(name: &'static str, env: &[(&'static str, &str)]) -> Spec {
    Spec {
        name,
        env: env
            .iter()
            .map(|(k, v)| (*k, EnvValue::Plain(v.to_string())))
            .collect(),
    }
}

fn options(idle_ms: u64, call_ms: u64, start_ms: u64) -> ProxyOptions {
    ProxyOptions {
        idle: Duration::from_millis(idle_ms),
        call_timeout: Duration::from_millis(call_ms),
        start_timeout: Duration::from_millis(start_ms),
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<MemorySecrets>,
    proxy: Arc<Proxy>,
}

fn fixture(specs: Vec<Spec>, secrets: Arc<MemorySecrets>, options: ProxyOptions) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = Settings::default();
    for s in specs {
        let mut env = vec![EnvVar {
            name: "FAKE_STARTS".into(),
            value: EnvValue::Plain(
                dir.path()
                    .join(format!("starts-{}", s.name))
                    .display()
                    .to_string(),
            ),
        }];
        env.extend(s.env.into_iter().map(|(name, value)| EnvVar {
            name: name.into(),
            value,
        }));
        let mut connector = Connector::new(
            s.name,
            Kind::Local {
                command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
                args: vec![],
                env,
            },
        );
        connector.mode = Mode::ReadAndSend;
        settings.add(connector).unwrap();
        Catalog::open(dir.path(), secrets.as_ref())
            .store(s.name, &fake_tools())
            .unwrap();
    }
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(AllowAll),
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    save(dir.path(), host.secrets.as_ref(), &settings).unwrap();
    let (proxy, loaded) = Proxy::start(host, options).unwrap();
    assert!(matches!(loaded, Loaded::Read(_)));
    Fixture {
        dir,
        secrets,
        proxy,
    }
}

fn simple(options: ProxyOptions) -> Fixture {
    fixture(
        vec![spec("db", &[])],
        Arc::new(MemorySecrets::new()),
        options,
    )
}

impl Fixture {
    fn starts_file(&self, name: &str) -> PathBuf {
        self.dir.path().join(format!("starts-{name}"))
    }

    /// The pids of every start of `name`, oldest first.
    fn pids(&self, name: &str) -> Vec<i32> {
        pids_in(&self.starts_file(name))
    }

    /// Drops the proxy and, on unix, waits for every server it started to
    /// be gone.
    async fn finish(self, names: &[&str]) {
        let pids: Vec<i32> = names.iter().flat_map(|n| self.pids(n)).collect();
        drop(self.proxy);
        #[cfg(unix)]
        for pid in pids {
            assert!(gone(pid).await, "process {pid} is still running");
        }
        #[cfg(not(unix))]
        let _ = pids;
    }
}

fn pids_in(path: &Path) -> Vec<i32> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("start ")?.trim().parse().ok())
        .collect()
}

/// Only unix can probe a process this way: elsewhere the tests that check
/// a server is gone do not run, rather than pass without checking.
#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// How many calls the servers of `name` have begun.
fn calls_begun(f: &Fixture, name: &str) -> usize {
    std::fs::read_to_string(f.starts_file(name))
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with("call "))
        .count()
}

/// Waits up to 5 s for a process to be gone.
#[cfg(unix)]
async fn gone(pid: i32) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        if Instant::now() > end {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    true
}

type Client = RunningService<RoleClient, ()>;

async fn connect(proxy: &Arc<Proxy>) -> Client {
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
    ().serve(client_io).await.unwrap()
}

/// The text of a call's answer, or the error's message.
async fn call(client: &Client, tool: &str) -> Result<String, String> {
    let mut args = serde_json::Map::new();
    args.insert("k".into(), "v".into());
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

#[tokio::test]
async fn a_first_call_starts_the_server_and_answers() {
    let f = simple(ProxyOptions::default());
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.pids("db").len(), 1);
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn two_first_calls_at_once_start_one_process() {
    let f = simple(ProxyOptions::default());
    let a = connect(&f.proxy).await;
    let b = connect(&f.proxy).await;
    let (x, y) = tokio::join!(call(&a, "db__read"), call(&b, "db__query"));
    assert_eq!(x.unwrap(), r#"read:{"k":"v"}"#);
    assert_eq!(y.unwrap(), r#"query:{"k":"v"}"#);
    assert_eq!(f.pids("db").len(), 1);
    let _ = a.cancel().await;
    let _ = b.cancel().await;
    f.finish(&["db"]).await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_server_stops_after_idle_and_starts_again_on_the_next_call() {
    let f = simple(options(200, 5000, 5000));
    let client = connect(&f.proxy).await;
    call(&client, "db__read").await.unwrap();
    let first = f.pids("db")[0];
    assert!(gone(first).await, "the idle server was not stopped");
    call(&client, "db__read").await.unwrap();
    let pids = f.pids("db");
    assert_eq!(pids.len(), 2);
    assert_ne!(pids[0], pids[1]);
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn a_call_in_flight_keeps_it_running() {
    let f = fixture(
        vec![spec("db", &[("FAKE_DELAY_MS", "700")])],
        Arc::new(MemorySecrets::new()),
        options(200, 5000, 5000),
    );
    let client = connect(&f.proxy).await;
    // The call lasts three times the idle time; the server must survive it.
    call(&client, "db__read").await.unwrap();
    assert_eq!(f.pids("db").len(), 1);
    // The idle time counts from the end of the call, not from its start.
    call(&client, "db__read").await.unwrap();
    assert_eq!(f.pids("db").len(), 1);
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn a_secret_reaches_the_server_only_in_its_environment() {
    let secret = "s3cr3t-value-42";
    let secrets = Arc::new(MemorySecrets::new());
    secrets
        .put(&secret_key("db", "FAKE_TOKEN"), secret)
        .unwrap();
    secrets
        .put(&secret_key("slow", "FAKE_TOKEN"), secret)
        .unwrap();
    let mut db = spec("db", &[]);
    db.env.push(("FAKE_TOKEN", EnvValue::Secret));
    let mut slow = spec("slow", &[("FAKE_HANG", "1")]);
    slow.env.push(("FAKE_TOKEN", EnvValue::Secret));
    let f = fixture(vec![db, slow], secrets.clone(), options(5000, 5000, 400));
    let client = connect(&f.proxy).await;
    // The server has it, and what it repeats of it is masked.
    assert_eq!(call(&client, "db__whoami").await.unwrap(), "••••");

    let mut texts = vec![
        call(&client, "slow__read").await.unwrap_err(),
        call(&client, "db__nope")
            .await
            .map(|_| String::new())
            .unwrap_or_else(|e| e),
        call(&client, "ghost__read").await.unwrap_err(),
    ];
    // A secret that is not stored fails by name, never by value.
    secrets.delete(&secret_key("db", "FAKE_TOKEN")).unwrap();
    let _ = client.cancel().await;
    let f2 = fixture(
        vec![{
            let mut s = spec("db", &[]);
            s.env.push(("FAKE_TOKEN", EnvValue::Secret));
            s
        }],
        secrets.clone(),
        options(5000, 5000, 400),
    );
    let c2 = connect(&f2.proxy).await;
    texts.push(call(&c2, "db__whoami").await.unwrap_err());
    assert!(texts[3].contains("FAKE_TOKEN"), "{}", texts[3]);
    for t in &texts {
        assert!(!t.contains(secret), "an error text holds the secret: {t}");
    }
    let json = serde_json::to_string(&settings_of(&f)).unwrap();
    assert!(!json.contains(secret), "{json}");
    let file = std::fs::read_to_string(f.dir.path().join("connectors.json")).unwrap();
    assert!(!file.contains(secret));
    let _ = c2.cancel().await;
    f2.finish(&["db"]).await;
    f.finish(&["db", "slow"]).await;
}

fn settings_of(f: &Fixture) -> Vec<Connector> {
    match load(f.dir.path(), f.secrets.as_ref()).unwrap() {
        Loaded::Read(s) | Loaded::Fresh(s) => s.connectors,
        Loaded::SetAside { .. } => panic!("set aside"),
    }
}

#[tokio::test]
async fn a_server_that_never_answers_fails_within_the_start_timeout() {
    let f = fixture(
        vec![spec("slow", &[("FAKE_HANG", "1")]), spec("db", &[])],
        Arc::new(MemorySecrets::new()),
        options(5000, 5000, 400),
    );
    let client = connect(&f.proxy).await;
    let began = Instant::now();
    let error = call(&client, "slow__read").await.unwrap_err();
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(error, "slow did not start; see the app");
    // The other connector and the listing are not affected.
    assert_eq!(
        call(&client, "db__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    assert_eq!(client.list_all_tools().await.unwrap().len(), 8);
    // The server that never answered was killed.
    #[cfg(unix)]
    for pid in f.pids("slow") {
        assert!(gone(pid).await);
    }
    let _ = client.cancel().await;
    f.finish(&["db", "slow"]).await;
}

#[tokio::test]
async fn noise_before_the_protocol_fails_the_call_cleanly() {
    let f = fixture(
        vec![spec("noisy", &[("FAKE_NOISE", "only")]), spec("db", &[])],
        Arc::new(MemorySecrets::new()),
        options(5000, 3000, 3000),
    );
    let client = connect(&f.proxy).await;
    // A server that prints something that is not MCP and never speaks.
    let began = Instant::now();
    let error = call(&client, "noisy__read").await.unwrap_err();
    assert!(
        began.elapsed() < Duration::from_secs(3),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(error, "noisy did not start; see the app");
    // The proxy and the other connectors keep working.
    assert_eq!(
        call(&client, "db__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    let _ = client.cancel().await;
    f.finish(&["noisy", "db"]).await;
}

#[tokio::test]
async fn a_noise_line_before_a_server_that_does_speak_is_ignored() {
    // rmcp drops lines that are not JSON, so a banner does no harm.
    let f = fixture(
        vec![spec("noisy", &[("FAKE_NOISE", "1")])],
        Arc::new(MemorySecrets::new()),
        options(5000, 3000, 3000),
    );
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "noisy__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    let _ = client.cancel().await;
    f.finish(&["noisy"]).await;
}

/// Starts a call that lasts 600 ms and kills the server once the call has
/// reached it.
#[cfg(unix)]
async fn kill_during(f: &Fixture, tool: &'static str) -> Result<String, String> {
    let client = connect(&f.proxy).await;
    let call_task = {
        let client = client;
        tokio::spawn(async move {
            let r = call(&client, tool).await;
            let _ = client.cancel().await;
            r
        })
    };
    let end = Instant::now() + Duration::from_secs(5);
    while calls_begun(f, "db") < 1 {
        assert!(Instant::now() < end, "the call never reached the server");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // SAFETY: the pid is the fake server this test started.
    unsafe { libc::kill(f.pids("db")[0], libc::SIGKILL) };
    call_task.await.unwrap()
}

#[cfg(unix)]
fn slow_db() -> Fixture {
    fixture(
        vec![spec("db", &[("FAKE_DELAY_MS", "600")])],
        Arc::new(MemorySecrets::new()),
        options(5000, 5000, 5000),
    )
}

#[cfg(unix)]
#[tokio::test]
async fn a_dead_server_is_retried_once_only_for_reads() {
    // A read is run again on a fresh server.
    let f = slow_db();
    assert_eq!(
        kill_during(&f, "db__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    assert_eq!(f.pids("db").len(), 2);
    f.finish(&["db"]).await;

    // Anything else fails, and is not run again.
    let f = slow_db();
    let error = kill_during(&f, "db__query").await.unwrap_err();
    assert!(error.starts_with("db: "), "{error}");
    assert_eq!(f.pids("db").len(), 1);
    // The next call starts a fresh server.
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__query").await.unwrap(),
        r#"query:{"k":"v"}"#
    );
    assert_eq!(f.pids("db").len(), 2);
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn a_call_that_takes_too_long_fails_after_the_call_timeout() {
    let f = fixture(
        vec![spec("db", &[("FAKE_DELAY_MS", "3000")])],
        Arc::new(MemorySecrets::new()),
        options(5000, 300, 5000),
    );
    let client = connect(&f.proxy).await;
    let began = Instant::now();
    let error = call(&client, "db__read").await.unwrap_err();
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    assert!(error.starts_with("db: "), "{error}");
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn refreshing_asks_the_server_and_stores_its_tools() {
    let f = simple(ProxyOptions::default());
    f.proxy.catalog().store("db", &[]).unwrap();
    assert_eq!(f.proxy.refresh_tools("db").await.unwrap(), 4);
    let stored: Vec<String> = f
        .proxy
        .catalog()
        .stored("db")
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    assert_eq!(stored, ["read", "query", "drop", "whoami"]);
    assert!(f.proxy.refresh_tools("ghost").await.is_err());
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn concurrent_calls_to_a_hung_server_share_one_failed_start() {
    let f = fixture(
        vec![spec("slow", &[("FAKE_HANG", "1")])],
        Arc::new(MemorySecrets::new()),
        options(5000, 5000, 500),
    );
    let a = connect(&f.proxy).await;
    let b = connect(&f.proxy).await;
    let c = connect(&f.proxy).await;
    let began = Instant::now();
    let (x, y, z) = tokio::join!(
        call(&a, "slow__read"),
        call(&b, "slow__read"),
        call(&c, "slow__query")
    );
    // One start timeout, not one per caller.
    assert!(
        began.elapsed() < Duration::from_millis(900),
        "{:?}",
        began.elapsed()
    );
    for e in [x, y, z] {
        assert_eq!(e.unwrap_err(), "slow did not start; see the app");
    }
    assert_eq!(f.pids("slow").len(), 1);
    let _ = a.cancel().await;
    let _ = b.cancel().await;
    let _ = c.cancel().await;
    f.finish(&["slow"]).await;
}

/// The same connector, restarted with its mode set to read only.
fn read_only_db() -> Fixture {
    let f = simple(ProxyOptions::default());
    let mut connectors = settings_of(&f);
    connectors[0].mode = Mode::ReadOnly;
    let mut settings = Settings::default();
    for c in connectors {
        settings.add(c).unwrap();
    }
    save(f.dir.path(), f.secrets.as_ref(), &settings).unwrap();
    let host = Host {
        secrets: f.secrets.clone(),
        approver: Arc::new(AllowAll),
        browser: Arc::new(|_| Ok(())),
        dir: f.dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    Fixture { proxy, ..f }
}

#[tokio::test]
async fn a_tool_the_listing_hides_is_refused_without_starting_the_server() {
    let f = read_only_db();
    let client = connect(&f.proxy).await;
    let refused = call(&client, "db__drop").await.unwrap_err();
    assert_eq!(refused, "db__drop is not available");
    assert_eq!(
        call(&client, "db__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    assert_eq!(f.pids("db").len(), 1, "only the offered call started it");
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn a_tool_missing_from_the_catalog_is_refused_without_starting_the_server() {
    let f = simple(ProxyOptions::default());
    let client = connect(&f.proxy).await;
    let refused = call(&client, "db__ghost").await.unwrap_err();
    assert_eq!(refused, "db__ghost is not available");
    assert!(f.pids("db").is_empty());
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

/// Calls `tool` with a `delay_ms` argument: the fake takes that long.
async fn call_slow(client: &Client, tool: &str, delay_ms: u64) -> Result<String, String> {
    let mut args = serde_json::Map::new();
    args.insert("delay_ms".into(), delay_ms.into());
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

/// The pid of every call the servers of `name` began, in order.
fn call_pids(f: &Fixture, name: &str) -> Vec<i32> {
    std::fs::read_to_string(f.starts_file(name))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("call ")?.trim().parse().ok())
        .collect()
}

/// Waits up to 5 s for the servers of `name` to have begun `n` calls.
async fn calls_reach(f: &Fixture, name: &str, n: usize) {
    let end = Instant::now() + Duration::from_secs(5);
    while calls_begun(f, name) < n {
        assert!(Instant::now() < end, "call {n} never reached the server");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_call_that_times_out_leaves_the_next_call_a_fresh_server() {
    let f = simple(options(10_000, 1500, 5000));
    let client = connect(&f.proxy).await;
    call(&client, "db__read").await.unwrap();
    let first = f.pids("db")[0];

    // A call that will time out, and, while it waits, one that runs on the
    // same server until the test lets it finish.
    let stuck = {
        let c = connect(&f.proxy).await;
        tokio::spawn(async move { call_slow(&c, "db__query", 10_000).await })
    };
    calls_reach(&f, "db", 2).await;
    // Well inside the stuck call's timeout, and leaving the next call room
    // within its own.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let release = f.dir.path().join("release");
    let in_flight = {
        let c = connect(&f.proxy).await;
        let mut args = serde_json::Map::new();
        args.insert("wait_for".into(), release.display().to_string().into());
        tokio::spawn(async move {
            let result = c
                .call_tool(CallToolRequestParams::new("db__read").with_arguments(args))
                .await
                .map_err(|e| e.to_string())?;
            let json = serde_json::to_value(&result).unwrap();
            Ok::<_, String>(json["content"][0]["text"].as_str().unwrap().to_string())
        })
    };
    calls_reach(&f, "db", 3).await;
    assert_eq!(call_pids(&f, "db")[2], first, "not on the old server");

    let error = stuck.await.unwrap().unwrap_err();
    assert!(error.starts_with("db: no answer within"), "{error}");
    // The call still running on the old server is not cut short.
    assert!(!in_flight.is_finished(), "the call ended with the timeout");
    std::fs::write(&release, b"").unwrap();
    assert!(in_flight.await.unwrap().unwrap().starts_with("read:"));
    // The next call starts a new server; the old one goes away.
    call(&client, "db__read").await.unwrap();
    let pids = f.pids("db");
    assert_eq!(pids.len(), 2, "{pids:?}");
    #[cfg(unix)]
    assert!(gone(first).await, "the timed-out server was not stopped");
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn a_failed_start_tells_the_agent_to_see_the_app_and_shows_the_app_the_masked_error_output() {
    let secret = "s3cr3t-stderr-77";
    let secrets = Arc::new(MemorySecrets::new());
    secrets
        .put(&secret_key("noisy", "FAKE_TOKEN"), secret)
        .unwrap();
    let mut lines: Vec<String> = (1..=30).map(|n| format!("line-{n:02}")).collect();
    lines.push("the token is $FAKE_TOKEN".into());
    let stderr = lines.join("\\n");
    let mut noisy = spec("noisy", &[("FAKE_NOISE", "only"), ("FAKE_STDERR", &stderr)]);
    noisy.env.push(("FAKE_TOKEN", EnvValue::Secret));
    let f = fixture(vec![noisy], secrets, options(5000, 3000, 3000));
    assert_eq!(f.proxy.state("noisy"), ConnectorState::Ready);
    let client = connect(&f.proxy).await;
    // The agent learns only that it did not start: the error output may
    // hold secrets the proxy cannot know.
    let error = call(&client, "noisy__read").await.unwrap_err();
    assert_eq!(error, "noisy did not start; see the app");
    // The app sees why, with the end of the error output, secrets masked.
    let problems = f.proxy.problems();
    let shown: Vec<&String> = problems
        .iter()
        .filter(|(c, _)| c == "noisy")
        .map(|(_, why)| why)
        .collect();
    assert_eq!(shown.len(), 1, "{problems:?}");
    let why = shown[0];
    assert!(why.contains("the token is ••••"), "{why}");
    assert!(!why.contains(secret), "{why}");
    assert!(why.contains("line-30"), "{why}");
    assert!(
        !why.contains("line-01"),
        "only the last lines are kept: {why}"
    );
    assert!(why.len() < 2048 + 512, "{}", why.len());
    match f.proxy.state("noisy") {
        ConnectorState::Problem(state) => assert_eq!(&state, why),
        other => panic!("expected a problem, got {other:?}"),
    }
    let _ = client.cancel().await;
    f.finish(&["noisy"]).await;
}

#[tokio::test]
async fn a_start_that_works_again_clears_the_problem() {
    let marks = tempfile::tempdir().unwrap();
    let once = marks.path().join("failed-once");
    let f = fixture(
        vec![spec(
            "db",
            &[("FAKE_FAIL_ONCE", &once.display().to_string())],
        )],
        Arc::new(MemorySecrets::new()),
        options(5000, 5000, 3000),
    );
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "db__read").await.unwrap_err(),
        "db did not start; see the app"
    );
    assert!(matches!(f.proxy.state("db"), ConnectorState::Problem(_)));
    assert!(f.proxy.problems().iter().any(|(c, _)| c == "db"));
    assert_eq!(
        call(&client, "db__read").await.unwrap(),
        r#"read:{"k":"v"}"#
    );
    assert_eq!(f.proxy.state("db"), ConnectorState::Ready);
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[test]
fn a_variable_that_changes_what_is_loaded_is_flagged() {
    for name in [
        "DYLD_INSERT_LIBRARIES",
        "DYLD_LIBRARY_PATH",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "PATH",
        "NODE_OPTIONS",
        "NODE_PATH",
        "PYTHONPATH",
        "PYTHONHOME",
        "RUBYOPT",
        "PERL5LIB",
        "JAVA_TOOL_OPTIONS",
        "BASH_ENV",
    ] {
        assert!(changes_what_is_loaded(name), "{name}");
    }
    for name in ["TOKEN", "HOME", "LANG", "PATHS", "OLD_VALUE"] {
        assert!(!changes_what_is_loaded(name), "{name}");
    }
}

#[tokio::test]
async fn a_secret_variable_of_8_characters_or_more_is_masked_in_a_result() {
    // Counted in characters: the first is 7 of them in 14 bytes.
    let (short, long) = ("ééééééé", "éééééééa");
    let secrets = Arc::new(MemorySecrets::new());
    secrets.put(&secret_key("db", "SHORT"), short).unwrap();
    secrets.put(&secret_key("db", "LONG"), long).unwrap();
    let mut db = spec("db", &[]);
    db.env.push(("SHORT", EnvValue::Secret));
    db.env.push(("LONG", EnvValue::Secret));
    let f = fixture(vec![db], secrets, options(5000, 5000, 5000));
    let client = connect(&f.proxy).await;
    let said = serde_json::json!({
        "result": {"content": [{"type": "text", "text": format!("{long} {short}")}]},
    });
    let got = client
        .call_tool(
            CallToolRequestParams::new("db__read")
                .with_arguments(said.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    let got = serde_json::to_value(&got).unwrap();
    assert_eq!(got["content"][0]["text"], format!("•••• {short}"));
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}

#[tokio::test]
async fn a_local_servers_error_that_repeats_a_secret_variable_is_masked() {
    let secrets = Arc::new(MemorySecrets::new());
    secrets
        .put(&secret_key("db", "FAKE_TOKEN"), "tok-secret-1")
        .unwrap();
    let mut db = spec("db", &[]);
    db.env.push(("FAKE_TOKEN", EnvValue::Secret));
    let f = fixture(vec![db], secrets, options(5000, 5000, 5000));
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({"error": {
        "code": -32602,
        "message": "bad token tok-secret-1",
        "data": {"tok-secret-1": ["tok-secret-1"]},
    }});
    let request =
        CallToolRequestParams::new("db__read").with_arguments(args.as_object().unwrap().clone());
    let Err(rmcp::ServiceError::McpError(error)) = client.call_tool(request).await else {
        panic!("a JSON-RPC error");
    };
    assert_eq!(error.message, "db: bad token ••••");
    assert_eq!(error.data, Some(serde_json::json!({"••••": ["••••"]})));
    let _ = client.cancel().await;
    f.finish(&["db"]).await;
}
