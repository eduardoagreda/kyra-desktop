use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, CallToolResult, ErrorData, Tool, ToolAnnotations};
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
        _: CallToolRequestParams,
        _: ClientIdentity,
    ) -> BoxFuture<'static, Result<CallToolResult, ErrorData>> {
        Box::pin(async { Ok(CallToolResult::success(vec![])) })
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
            requirement: "anchor apple".into(),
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
    catalog::store(dir.path(), "db", &fake_tools()).unwrap();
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
    catalog::store(
        s.dir.path(),
        "db",
        &[the_tool("read", None), the_tool("read", None)],
    )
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
