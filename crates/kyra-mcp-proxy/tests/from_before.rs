//! A connector a host migrates from an older installation is in the same state
//! whether the host wrote it in the settings before the proxy started or hands
//! it over afterwards.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::future::BoxFuture;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ConnectorState, ProblemKind, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};

struct Refusing;

impl Approver for Refusing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Refuse })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// Local connector `db` running the fake, with `query` marked as read only
/// as an older installation had it. Its listing is told by `about`.
fn old(dir: &Path) -> Connector {
    let env = vec![EnvVar {
        name: "FAKE_ABOUT".into(),
        value: EnvValue::Plain(dir.join("about").display().to_string()),
    }];
    let command = PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake"));
    let args = vec![];
    let mut connector = Connector::new("db", Kind::Local { command, args, env });
    connector.marks.insert("query".into());
    connector
}

fn start(dir: &Path, secrets: Arc<MemorySecrets>) -> Arc<Proxy> {
    let host = Host {
        secrets,
        approver: Arc::new(Refusing),
        browser: Arc::new(|_| Ok(())),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    Proxy::start(host, ProxyOptions::default()).unwrap().0
}

/// Migrated on time: in the settings when the proxy starts.
fn on_time(dir: &Path) -> Arc<Proxy> {
    let secrets = Arc::new(MemorySecrets::new());
    let mut settings = Settings::default();
    settings.add(old(dir)).unwrap();
    save(dir, secrets.as_ref(), &settings).unwrap();
    start(dir, secrets)
}

/// A proxy that started without it.
fn late(dir: &Path) -> Arc<Proxy> {
    start(dir, Arc::new(MemorySecrets::new()))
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

/// The connector as stored, what a client is listed, and that the tool the
/// server declares read only asks.
async fn seen(proxy: &Arc<Proxy>) -> (Connector, Vec<String>) {
    let client = connect(proxy).await;
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    if names.iter().any(|n| n == "db__read") {
        let call = CallToolRequestParams::new("db__read");
        let error = client.call_tool(call).await.unwrap_err().to_string();
        assert!(error.contains("did not allow db__read"), "{error}");
    }
    let mut connector = proxy.settings().connectors[0].clone();
    // The two run in directories of their own.
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.clear();
    }
    (connector, names)
}

#[tokio::test]
async fn added_late_from_before_is_as_migrated_on_time() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let on_time = on_time(first.path());
    on_time.refresh_tools("db").await.unwrap();
    let late = late(second.path());
    late.add_from_before(old(second.path()), vec![])
        .await
        .unwrap();
    let (connector, names) = seen(&late).await;
    assert_eq!((connector.clone(), names.clone()), seen(&on_time).await);
    assert_eq!(names, ["db__read", "db__query"]);
    assert!(!connector.pending);
}

#[tokio::test]
async fn one_that_cannot_be_listed_yet_stays_pending_both_ways() {
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for dir in [&first, &second] {
        std::fs::write(dir.path().join("about"), "fail").unwrap();
    }
    let on_time = on_time(first.path());
    assert!(on_time.refresh_tools("db").await.is_err());
    let late = late(second.path());
    late.add_from_before(old(second.path()), vec![])
        .await
        .unwrap();
    let (connector, names) = seen(&late).await;
    assert!(connector.pending && names.is_empty());
    assert_eq!((connector, names), seen(&on_time).await);
    // The next list it gives is taken the same way.
    std::fs::write(second.path().join("about"), "").unwrap();
    late.refresh_tools("db").await.unwrap();
    assert_eq!(seen(&late).await.1, ["db__read", "db__query"]);
}

#[tokio::test]
async fn an_added_one_is_new_with_nothing_offered() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = late(dir.path());
    let mut connector = old(dir.path());
    connector.mode = Mode::ReadAndSend;
    proxy.add(connector, vec![]).await.unwrap();
    let (stored, _) = seen(&proxy).await;
    assert_eq!(stored.mode, Mode::ReadOnly);
    assert!(stored.marks.is_empty() && !stored.pending);
    assert_eq!(stored.accepted, Some(Default::default()));
}

#[tokio::test]
async fn one_from_before_is_refused_as_any_other() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = late(dir.path());
    proxy.add(old(dir.path()), vec![]).await.unwrap();
    let failed = proxy.add_from_before(old(dir.path()), vec![]).await;
    assert_eq!(failed.unwrap_err().kind, ProblemKind::Invalid);
}

#[tokio::test]
async fn one_that_was_still_waiting_keeps_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let proxy = late(dir.path());
    let mut connector = old(dir.path());
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.push(EnvVar {
            name: "FAKE_STARTS".into(),
            value: EnvValue::Plain(dir.path().join("starts").display().to_string()),
        });
    }
    connector.unconfirmed = true;
    proxy.add_from_before(connector, vec![]).await.unwrap();
    assert!(!dir.path().join("starts").exists());
    assert_eq!(proxy.state("db"), ConnectorState::Waiting);
    let stored = proxy.settings().connectors[0].clone();
    assert!(stored.unconfirmed && !stored.pending);
    assert_eq!(seen(&proxy).await.1, Vec::<String>::new());
    assert!(!dir.path().join("starts").exists());

    let shown = proxy.review("db").await.unwrap();
    proxy.confirm("db", &shown.fingerprint).await.unwrap();
    assert!(dir.path().join("starts").exists());
    assert_eq!(proxy.state("db"), ConnectorState::Ready);
    let stored = proxy.settings().connectors[0].clone();
    assert!(!stored.unconfirmed && !stored.pending && stored.marks.is_empty());
}
