//! Open clients are told when the tools they were offered change.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{
    CallToolRequest, CallToolRequestParams, CallToolResult, ClientRequest, ErrorData,
    ProtocolVersion, ServerNotification, SubscriptionFilter, Tool, ToolAnnotations,
};
use rmcp::service::{NotificationContext, PeerRequestOptions, RunningService};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt};
use tokio::sync::{mpsc, Notify};

struct NoApprover;

impl Approver for NoApprover {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// Answers a pairing when the test says so.
struct LateApprover(Arc<Notify>, Decision);

impl Approver for LateApprover {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        let (answered, decision) = (self.0.clone(), self.1);
        Box::pin(async move {
            answered.notified().await;
            decision
        })
    }
}

/// Allows a call when the test says so.
struct LateAllow {
    asked: Arc<Notify>,
    answered: Arc<Notify>,
}

impl Approver for LateAllow {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        let (asked, answered) = (self.asked.clone(), self.answered.clone());
        Box::pin(async move {
            asked.notify_one();
            answered.notified().await;
            Decision::Allow
        })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// The host's own tool `act`, which counts its calls.
#[derive(Default)]
struct Acts(AtomicUsize);

impl Extra for Acts {
    fn tools(&self) -> Vec<Tool> {
        vec![Tool::new("act", "", Arc::new(serde_json::Map::new()))]
    }
    fn call(
        &self,
        _: CallToolRequestParams,
        _: ClientIdentity,
    ) -> BoxFuture<'static, Result<CallToolResult, ErrorData>> {
        self.0.fetch_add(1, SeqCst);
        Box::pin(async { Ok(CallToolResult::success(vec![])) })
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
    proxy_asking(Arc::new(NoApprover), None)
}

fn proxy_asking(
    approver: Arc<dyn Approver>,
    extra: Option<Arc<dyn Extra>>,
) -> (tempfile::TempDir, Arc<Proxy>) {
    let dir = tempfile::tempdir().unwrap();
    let host = Host {
        secrets: Arc::new(MemorySecrets::new()),
        approver,
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra,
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
    Catalog::open(dir.path(), host.secrets.as_ref())
        .store("db", &[read, tool("write")])
        .unwrap();
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    (dir, proxy)
}

async fn connect(
    proxy: &Arc<Proxy>,
) -> (
    RunningService<RoleClient, Told>,
    mpsc::UnboundedReceiver<()>,
) {
    connect_as(proxy, ClientLifecycleMode::Initialize, Proof::Host).await
}

async fn connect_as(
    proxy: &Arc<Proxy>,
    lifecycle: ClientLifecycleMode,
    proof: Proof,
) -> (
    RunningService<RoleClient, Told>,
    mpsc::UnboundedReceiver<()>,
) {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(ClientIdentity {
        name: "host".into(),
        proof,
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
    let (client, _rx) = connect_as(&proxy, newest, Proof::Host).await;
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

/// A new program lists its tools and gives up before the person answers
/// `decision`; whether it is told to list them again, and what it gets.
async fn after_giving_up(decision: Decision) -> (bool, usize) {
    let answered = Arc::new(Notify::new());
    let (_dir, proxy) = proxy_asking(Arc::new(LateApprover(answered.clone(), decision)), None);
    let program = Proof::Signed {
        requirement: "identifier \"test\"".into(),
    };
    let (client, mut rx) = connect_as(&proxy, ClientLifecycleMode::Initialize, program).await;
    let listing = client
        .send_cancellable_request(
            ClientRequest::ListToolsRequest(Default::default()),
            PeerRequestOptions::no_options(),
        )
        .await
        .unwrap();
    listing.cancel(None).await.unwrap();
    // Time for the cancellation to be read.
    tokio::time::sleep(Duration::from_millis(100)).await;

    answered.notify_one();

    let told = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .is_ok_and(|told| told.is_some());
    (told, client.list_all_tools().await.unwrap().len())
}

#[tokio::test]
async fn a_program_paired_after_it_gave_up_is_told_to_list_again() {
    assert_eq!(after_giving_up(Decision::Allow).await, (true, 1));
}

#[tokio::test]
async fn a_program_refused_after_it_gave_up_is_told_nothing() {
    assert_eq!(after_giving_up(Decision::Refuse).await, (false, 0));
}

#[tokio::test]
async fn a_call_given_up_while_pairing_never_runs_once_paired() {
    let answered = Arc::new(Notify::new());
    let approver = LateApprover(answered.clone(), Decision::Allow);
    let acts = Arc::new(Acts::default());
    let (_dir, proxy) = proxy_asking(Arc::new(approver), Some(acts.clone()));
    let program = Proof::Signed {
        requirement: "identifier \"test\"".into(),
    };
    let (client, _rx) = connect_as(&proxy, ClientLifecycleMode::Initialize, program).await;
    let act = CallToolRequestParams::new("act");
    let given_up = client
        .send_cancellable_request(
            ClientRequest::CallToolRequest(CallToolRequest::new(act.clone())),
            PeerRequestOptions::no_options(),
        )
        .await
        .unwrap();
    given_up.cancel(None).await.unwrap();
    // Time for the cancellation to be read.
    tokio::time::sleep(Duration::from_millis(100)).await;

    answered.notify_one();

    client.call_tool(act).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(acts.0.load(SeqCst), 1);
}

/// `db__write` asks the person, who allows it late; the program may have
/// given the call up by then. Whether the call went on to its connector,
/// whose program is missing: a start that failed is among the problems.
async fn reached_the_connector(given_up: bool) -> bool {
    let (asked, answered) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let approver = LateAllow {
        asked: asked.clone(),
        answered: answered.clone(),
    };
    let (_dir, proxy) = proxy_asking(Arc::new(approver), None);
    proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    let (client, _rx) = connect(&proxy).await;
    let write = CallToolRequestParams::new("db__write");
    let call = client
        .send_cancellable_request(
            ClientRequest::CallToolRequest(CallToolRequest::new(write)),
            PeerRequestOptions::no_options(),
        )
        .await
        .unwrap();
    asked.notified().await;
    if given_up {
        call.cancel(None).await.unwrap();
        // Messages are read in order: an answer to a later request means
        // the cancellation was read first.
        client.list_all_tools().await.unwrap();
    }

    answered.notify_one();

    let tries = if given_up { 20 } else { 200 };
    for _ in 0..tries {
        if proxy
            .problems()
            .iter()
            .any(|(connector, _)| connector == "db")
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn a_call_allowed_late_runs_unless_it_was_given_up() {
    assert!(reached_the_connector(false).await);
    assert!(!reached_the_connector(true).await);
}
