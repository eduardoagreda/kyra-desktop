//! Open clients are told when the tools they were offered change.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{ProtocolVersion, ServerNotification, SubscriptionFilter, Tool, ToolAnnotations};
use rmcp::service::{NotificationContext, RunningService};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt};
use tokio::sync::mpsc;

struct NoApprover;

impl Approver for NoApprover {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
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

/// Connector `db`, read only, with `read` (declared read only) and `write`.
fn proxy() -> (tempfile::TempDir, Arc<Proxy>) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host {
        secrets: Arc::new(MemorySecrets::new()),
        approver: Arc::new(NoApprover),
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let mut connector = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from("/nonexistent"),
            args: vec![],
            env: vec![],
        },
    );
    connector.mode = Mode::ReadOnly;
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), host.secrets.as_ref(), &settings).unwrap();
    let tool = |name: &'static str| Tool::new(name, "", Arc::new(serde_json::Map::new()));
    let read = tool("read").with_annotations(ToolAnnotations::new().read_only(true));
    catalog::store(dir.path(), "db", &[read, tool("write")]).unwrap();
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    (dir, proxy)
}

async fn connect(
    proxy: &Arc<Proxy>,
) -> (
    RunningService<RoleClient, Told>,
    mpsc::UnboundedReceiver<()>,
) {
    connect_as(proxy, ClientLifecycleMode::Initialize).await
}

async fn connect_as(
    proxy: &Arc<Proxy>,
    lifecycle: ClientLifecycleMode,
) -> (
    RunningService<RoleClient, Told>,
    mpsc::UnboundedReceiver<()>,
) {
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
    let (tx, rx) = mpsc::unbounded_channel();
    let client = Told(tx).serve_with_lifecycle(client_io, lifecycle).await;
    (client.unwrap(), rx)
}

async fn told(rx: &mut mpsc::UnboundedReceiver<()>) -> bool {
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .is_ok_and(|told| told.is_some())
}

#[tokio::test]
async fn an_open_client_is_told_when_a_mode_changes_its_tools() {
    let (_dir, proxy) = proxy();
    let (client, mut rx) = connect(&proxy).await;
    let capabilities = client.peer_info().unwrap().capabilities.clone();
    assert_eq!(capabilities.tools.unwrap().list_changed, Some(true));
    assert_eq!(client.list_all_tools().await.unwrap().len(), 1);

    proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();

    assert!(told(&mut rx).await);
    assert_eq!(client.list_all_tools().await.unwrap().len(), 2);
}

#[tokio::test]
async fn an_open_client_is_told_when_a_connector_is_removed() {
    let (_dir, proxy) = proxy();
    let (client, mut rx) = connect(&proxy).await;

    proxy.remove("db").await.unwrap();

    assert!(told(&mut rx).await);
    assert!(client.list_all_tools().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_change_that_moves_no_tool_tells_nobody() {
    let (_dir, proxy) = proxy();
    let (_client, mut rx) = connect(&proxy).await;

    proxy.set_mode("db", Mode::ReadOnly).await.unwrap();

    let quiet = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await;
    assert!(quiet.is_err());
}

#[tokio::test]
async fn a_client_that_subscribed_is_told_through_its_subscription() {
    let (_dir, proxy) = proxy();
    let newest = ClientLifecycleMode::Discover {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
    };
    let (client, _rx) = connect_as(&proxy, newest).await;
    let wanted = SubscriptionFilter::builder().tools_list_changed().build();
    let Ok(mut subscription) = client.listen(wanted).await else {
        panic!("the subscription was not accepted");
    };

    proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();

    let next = tokio::time::timeout(Duration::from_secs(5), subscription.next()).await;
    assert!(matches!(
        next,
        Ok(Ok(Some(ServerNotification::ToolListChangedNotification(_))))
    ));
}
