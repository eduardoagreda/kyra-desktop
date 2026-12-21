#[path = "support/fake_remote.rs"]
mod fake_remote;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fake_remote::{Check, FakeRemote};
use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ConnectorState, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, ErrorData, Tool};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use url::Url;

struct NoApprover;

impl Approver for NoApprover {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// The URLs the proxy opened in the "browser".
type Opened = Arc<Mutex<Vec<Url>>>;

/// A browser that follows the authorize URL, as a person who agrees would.
fn following(opened: Opened) -> Browser {
    Arc::new(move |url: &Url| {
        opened.lock().unwrap().push(url.clone());
        let url = url.clone();
        tokio::spawn(async move {
            let _ = reqwest::get(url).await;
        });
        Ok(())
    })
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<MemorySecrets>,
    opened: Opened,
    proxy: Arc<Proxy>,
}

fn fixture(
    name: &str,
    url: &str,
    auth: RemoteAuth,
    secrets: Arc<MemorySecrets>,
    idle: Duration,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let opened = Opened::default();
    let mut connector = Connector::new(
        name,
        Kind::Remote {
            url: Url::parse(url).unwrap(),
            auth,
        },
    );
    connector.mode = Mode::ReadAndSend;
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(NoApprover),
        browser: following(opened.clone()),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    save(dir.path(), host.secrets.as_ref(), &settings).unwrap();
    let options = ProxyOptions {
        idle,
        ..ProxyOptions::default()
    };
    let (proxy, _) = Proxy::start(host, options).unwrap();
    Fixture {
        dir,
        secrets,
        opened,
        proxy,
    }
}

fn oauth(remote: &FakeRemote, client_id: Option<&str>) -> Fixture {
    fixture(
        "notion",
        &remote.url,
        RemoteAuth::OAuth {
            client_id: client_id.map(str::to_string),
        },
        Arc::new(MemorySecrets::new()),
        Duration::from_secs(300),
    )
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

async fn names(client: &Client) -> Vec<String> {
    client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect()
}

/// The text of a call's answer, or the error's message.
async fn call(client: &Client, tool: &str) -> Result<String, String> {
    let mut args = serde_json::Map::new();
    args.insert("id".into(), "hi".into());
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
async fn a_header_token_reaches_the_server() {
    let remote = FakeRemote::start(Check::Header {
        name: "x-api-key".into(),
        value: "k-123".into(),
    })
    .await;
    let secrets = Arc::new(MemorySecrets::new());
    secrets.put(&secret_key("api", "header"), "k-123").unwrap();
    let f = fixture(
        "api",
        &remote.url,
        RemoteAuth::Header {
            name: "X-Api-Key".into(),
        },
        secrets,
        Duration::from_secs(300),
    );
    assert_eq!(f.proxy.state("api"), ConnectorState::Ready);
    assert_eq!(f.proxy.refresh_tools("api").await.unwrap(), 2);
    let client = connect(&f.proxy).await;
    assert_eq!(call(&client, "api__echo").await.unwrap(), "hi");
    assert_eq!(remote.calls(), ["echo"]);

    f.proxy.sign_out("api").unwrap();
    assert_eq!(f.secrets.get(&secret_key("api", "header")).unwrap(), None);
    assert!(matches!(f.proxy.state("api"), ConnectorState::Problem(_)));
}

#[tokio::test]
async fn not_signed_in_lists_nothing_and_a_call_says_sign_in_first() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    // Tools stored earlier are not offered while signed out.
    let echo = Tool::new("echo", "", Arc::new(serde_json::Map::new()));
    catalog::store(f.dir.path(), "notion", &[echo]).unwrap();

    let client = connect(&f.proxy).await;
    assert!(names(&client).await.is_empty());
    assert_eq!(
        call(&client, "notion__echo").await.unwrap_err(),
        "notion: sign in first, in Test's connectors"
    );
    assert!(
        f.opened.lock().unwrap().is_empty(),
        "a call opened a browser"
    );
    assert_eq!(remote.sessions(), 0);
    assert_eq!(f.proxy.state("notion"), ConnectorState::NeedsSignIn);
}

#[tokio::test]
async fn the_connection_closes_after_idle() {
    let remote = FakeRemote::start(Check::None).await;
    let f = fixture(
        "open",
        &remote.url,
        RemoteAuth::None,
        Arc::new(MemorySecrets::new()),
        Duration::from_millis(300),
    );
    assert_eq!(f.proxy.state("open"), ConnectorState::Ready);
    f.proxy.refresh_tools("open").await.unwrap();
    let client = connect(&f.proxy).await;
    assert_eq!(call(&client, "open__echo").await.unwrap(), "hi");
    assert_eq!(remote.sessions(), 1);

    let end = Instant::now() + Duration::from_secs(5);
    while remote.closed() == 0 {
        assert!(Instant::now() < end, "the connection did not close");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(call(&client, "open__echo").await.unwrap(), "hi");
    assert_eq!(remote.sessions(), 2);
}
