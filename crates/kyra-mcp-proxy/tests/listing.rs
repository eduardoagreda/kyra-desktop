use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ContentBlock, ErrorData, Tool, ToolAnnotations,
};
use rmcp::ServiceExt;

struct NoApprover;

impl Approver for NoApprover {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

struct HostTools;

impl Extra for HostTools {
    fn tools(&self) -> Vec<Tool> {
        vec![Tool::new("status", "", Arc::new(serde_json::Map::new()))]
    }
    fn call(
        &self,
        request: CallToolRequestParams,
        who: ClientIdentity,
    ) -> BoxFuture<'static, Result<CallToolResult, ErrorData>> {
        let text = format!("{} called {}", who.name, request.name);
        Box::pin(async move { Ok(CallToolResult::success(vec![ContentBlock::text(text)])) })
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

fn host(dir: PathBuf, limit: usize, extra: bool) -> Host {
    Host {
        secrets: Arc::new(MemorySecrets::new()),
        approver: Arc::new(NoApprover),
        browser: Arc::new(|_| Ok(())),
        dir,
        extra: extra.then(|| Arc::new(HostTools) as Arc<dyn Extra>),
        name_limit: limit,
        app_name: "Test".into(),
    }
}

fn program(name: &str) -> ClientIdentity {
    ClientIdentity {
        name: name.into(),
        proof: Proof::Signed {
            requirement: format!("identifier \"{name}\""),
        },
    }
}

struct Setup {
    dir: tempfile::TempDir,
    proxy: Arc<Proxy>,
}

/// Connector `db`, local, running the fake; its tools stored; `paired` set.
fn setup(
    mode: Mode,
    marks: &[&str],
    limit: usize,
    extra: bool,
    paired: &[ClientIdentity],
) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let starts = dir.path().join("starts");
    let mut connector = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
            args: vec![],
            env: vec![EnvVar {
                name: "FAKE_STARTS".into(),
                value: EnvValue::Plain(starts.display().to_string()),
            }],
        },
    );
    connector.mode = mode;
    connector.marks = marks.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    settings.paired = paired.to_vec();
    let h = host(dir.path().to_path_buf(), limit, extra);
    save(dir.path(), h.secrets.as_ref(), &settings).unwrap();
    Catalog::open(dir.path(), h.secrets.as_ref())
        .store("db", &fake_tools())
        .unwrap();
    let (proxy, loaded) = Proxy::start(h, ProxyOptions::default()).unwrap();
    assert!(matches!(loaded, Loaded::Read(_)));
    Setup { dir, proxy }
}

async fn names(proxy: &Arc<Proxy>, who: ClientIdentity) -> Vec<String> {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(who);
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let client = ().serve(client_io).await.unwrap();
    let tools = client.list_all_tools().await.unwrap();
    let _ = client.cancel().await;
    tools.into_iter().map(|t| t.name.to_string()).collect()
}

#[tokio::test]
async fn the_listing_comes_from_the_stored_lists_without_starting_anything() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed.len(), 3);
    assert!(!s.dir.path().join("starts").exists());
    // The check can fail: a call to the same connector does start the server.
    s.proxy.refresh_tools("db").await.unwrap();
    assert!(s.dir.path().join("starts").exists());
}

#[tokio::test]
async fn read_only_mode_lists_only_reads() {
    let s = setup(Mode::ReadOnly, &[], 48, false, &[]);
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["db__read"]);
}

#[tokio::test]
async fn read_only_mode_also_lists_marked_tools() {
    let s = setup(Mode::ReadOnly, &["query", "drop"], 48, false, &[]);
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["db__read", "db__query"]);
}

#[tokio::test]
async fn names_carry_their_connector() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["db__read", "db__query", "db__drop"]);
}

#[tokio::test]
async fn a_name_over_the_limit_is_left_out_and_reported() {
    // "db__" + "read" is 8 characters: it fits; "db__query" and "db__drop" do not
    // all fit under a limit of 8.
    let s = setup(Mode::ReadAndSend, &[], 8, false, &[]);
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["db__read", "db__drop"]);
    let problems = s.proxy.problems();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, "db");
    assert!(problems[0].1.contains("query"), "{}", problems[0].1);
    assert!(problems[0].1.contains("too long"), "{}", problems[0].1);
}

#[tokio::test]
async fn a_clashing_name_is_left_out_and_reported() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    s.proxy
        .catalog()
        .store("db", &[the_tool("read", None), the_tool("read", None)])
        .unwrap();
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["db__read"]);
    let problems = s.proxy.problems();
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].0, "db");
    assert!(problems[0].1.contains("clashes"), "{}", problems[0].1);
}

#[tokio::test]
async fn the_hosts_own_tools_come_first_unprefixed() {
    let s = setup(Mode::ReadAndSend, &[], 48, true, &[]);
    let listed = names(
        &s.proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["status", "db__read", "db__query", "db__drop"]);
}

#[tokio::test]
async fn an_unpaired_client_sees_nothing() {
    let s = setup(Mode::ReadAndSend, &[], 48, true, &[program("paired-one")]);
    assert!(names(&s.proxy, program("stranger")).await.is_empty());
    assert_eq!(names(&s.proxy, program("paired-one")).await.len(), 4);
}

/// Leaves a stored list for `db` that does not verify.
fn spoil(s: &Setup) {
    std::fs::write(s.dir.path().join("tools/db.json"), b"not json").unwrap();
}

/// How many times the fake server was started.
fn starts(s: &Setup) -> usize {
    std::fs::read_to_string(s.dir.path().join("starts")).map_or(0, |t| t.lines().count())
}

#[tokio::test]
async fn a_list_that_does_not_verify_is_neither_used_nor_told_before_it_is_checked() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    spoil(&s);
    assert_eq!(s.proxy.problems(), []);
    assert_eq!(
        call(&s.proxy, host_client(), "db__query")
            .await
            .unwrap_err(),
        "db__query is not available"
    );
    assert_eq!(s.proxy.problems(), []);
    assert_eq!(starts(&s), 0);
}

#[tokio::test]
async fn a_check_the_host_starts_that_works_shows_nothing() {
    let s = setup(Mode::ReadOnly, &[], 48, false, &[]);
    claim_query_reads(&s);
    s.proxy.check_unverified_lists().await.unwrap();
    assert_eq!(starts(&s), 1);
    assert_eq!(s.proxy.problems(), []);
    assert_eq!(names(&s.proxy, host_client()).await, ["db__read"]);
}

#[tokio::test]
async fn a_list_that_verifies_is_not_checked() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    s.proxy.check_unverified_lists().await.unwrap();
    assert_eq!(starts(&s), 0);
}

#[tokio::test]
async fn a_list_that_cannot_be_read_is_told_at_once_and_not_checked() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    let path = s.dir.path().join("tools/db.json");
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let told = [(
        "db".to_string(),
        "its stored tool list could not be read".to_string(),
    )];
    assert_eq!(s.proxy.problems(), told);
    s.proxy.check_unverified_lists().await.unwrap();
    assert_eq!(starts(&s), 0);
    assert_eq!(s.proxy.problems(), told);
}

/// Says on disk that `query` only reads, which its server never said.
fn claim_query_reads(s: &Setup) {
    let path = s.dir.path().join("tools/db.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let claimed = text.replace(
        r#""name":"query""#,
        r#""name":"query","annotations":{"readOnlyHint":true}"#,
    );
    assert_ne!(claimed, text);
    std::fs::write(&path, claimed).unwrap();
}

#[tokio::test]
async fn a_list_changed_on_disk_offers_nothing_and_its_server_is_asked_again() {
    let s = setup(Mode::ReadOnly, &[], 48, false, &[]);
    assert_eq!(names(&s.proxy, host_client()).await, ["db__read"]);

    claim_query_reads(&s);

    assert!(names(&s.proxy, host_client()).await.is_empty());
    // What the server says replaces the file: `query` is not a read.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let listed = names(&s.proxy, host_client()).await;
        assert!(!listed.contains(&"db__query".to_string()), "{listed:?}");
        if listed == ["db__read"] {
            break;
        }
        assert!(std::time::Instant::now() < end, "never listed again");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(s.proxy.problems().is_empty(), "{:?}", s.proxy.problems());
}

#[tokio::test]
async fn a_tool_of_a_list_changed_on_disk_does_not_run() {
    let s = setup(Mode::ReadOnly, &[], 48, false, &[]);
    claim_query_reads(&s);
    let error = call(&s.proxy, host_client(), "db__query")
        .await
        .unwrap_err();
    assert!(error.contains("not available"), "{error}");
    assert!(!s.dir.path().join("starts").exists(), "no server started");
}

#[tokio::test]
async fn a_connector_with_no_stored_list_is_quiet() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    std::fs::remove_file(s.dir.path().join("tools/db.json")).unwrap();
    assert!(s.proxy.problems().is_empty());
}

#[tokio::test]
async fn after_a_set_aside_settings_file_the_listing_has_no_connector_tools() {
    let s = setup(Mode::ReadAndSend, &[], 48, true, &[]);
    let dir = s.dir.path().to_path_buf();
    let path = dir.join("connectors.json");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("\"db\"", "\"dc\"")).unwrap();
    // The stored tool list is still on disk; the settings are not trusted.
    assert!(dir.join("tools/db.json").exists());
    let (proxy, loaded) =
        Proxy::start(host(dir.clone(), 48, true), ProxyOptions::default()).unwrap();
    assert!(matches!(loaded, Loaded::SetAside { .. }));
    let listed = names(
        &proxy,
        ClientIdentity {
            name: "host".into(),
            proof: Proof::Host,
        },
    )
    .await;
    assert_eq!(listed, ["status"]);
    assert!(proxy.problems().is_empty());
}

/// The text of a call's answer, or the error's message.
async fn call(proxy: &Arc<Proxy>, who: ClientIdentity, tool: &str) -> Result<String, String> {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(who);
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let client = ().serve(client_io).await.unwrap();
    let result = client
        .call_tool(CallToolRequestParams::new(tool.to_string()))
        .await;
    let _ = client.cancel().await;
    let result = result.map_err(|e| match e {
        rmcp::ServiceError::McpError(ErrorData { message, .. }) => message.to_string(),
        other => other.to_string(),
    })?;
    let json = serde_json::to_value(&result).unwrap();
    Ok(json["content"][0]["text"].as_str().unwrap().to_string())
}

fn host_client() -> ClientIdentity {
    ClientIdentity {
        name: "host".into(),
        proof: Proof::Host,
    }
}

#[tokio::test]
async fn the_hosts_own_tools_are_callable_by_their_listed_names() {
    let s = setup(Mode::ReadAndSend, &[], 48, true, &[]);
    assert!(names(&s.proxy, host_client())
        .await
        .contains(&"status".to_string()));
    assert_eq!(
        call(&s.proxy, host_client(), "status").await.unwrap(),
        "host called status"
    );
    // An unpaired program reaches none of them; with the app closed,
    // nobody can pair it.
    assert_eq!(
        call(&s.proxy, program("stranger"), "status")
            .await
            .unwrap_err(),
        "Open Test to pair stranger."
    );
    assert!(!s.dir.path().join("starts").exists());
}

#[tokio::test]
async fn a_tool_the_listing_leaves_out_for_its_long_name_cannot_be_called() {
    // "db__query" is 9 characters: over the limit, so it is not listed.
    let s = setup(Mode::ReadAndSend, &[], 8, false, &[]);
    let listed = names(&s.proxy, host_client()).await;
    assert!(!listed.contains(&"db__query".to_string()), "{listed:?}");
    assert_eq!(
        call(&s.proxy, host_client(), "db__query")
            .await
            .unwrap_err(),
        "db__query is not available"
    );
    assert!(
        !s.dir.path().join("starts").exists(),
        "the server was started"
    );
}

#[tokio::test]
async fn a_tool_whose_name_cannot_be_a_tool_name_is_reported_as_not_valid() {
    let s = setup(Mode::ReadAndSend, &[], 48, false, &[]);
    s.proxy
        .catalog()
        .store(
            "db",
            &[the_tool("read", None), the_tool("drop table", None)],
        )
        .unwrap();
    assert_eq!(names(&s.proxy, host_client()).await, ["db__read"]);
    let problems = s.proxy.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].1.contains("drop table"), "{}", problems[0].1);
    assert!(problems[0].1.contains("not valid"), "{}", problems[0].1);
    // A tool the mode does not offer is left out quietly.
    let s = setup(Mode::ReadOnly, &[], 48, false, &[]);
    assert_eq!(names(&s.proxy, host_client()).await, ["db__read"]);
    assert!(s.proxy.problems().is_empty(), "{:?}", s.proxy.problems());
}

#[tokio::test]
async fn a_paired_program_calls_the_hosts_own_tools_only_by_their_listed_names() {
    let paired = program("paired-one");
    let s = setup(
        Mode::ReadAndSend,
        &[],
        48,
        true,
        std::slice::from_ref(&paired),
    );
    assert!(names(&s.proxy, paired.clone())
        .await
        .contains(&"status".to_string()));
    assert_eq!(
        call(&s.proxy, paired.clone(), "status").await.unwrap(),
        "paired-one called status"
    );
    for unlisted in ["db__status", "Status", "status__x"] {
        assert_eq!(
            call(&s.proxy, paired.clone(), unlisted).await.unwrap_err(),
            format!("{unlisted} is not available")
        );
    }
    assert!(!s.dir.path().join("starts").exists());
}
