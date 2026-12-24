//! A connector that waits for the person: nothing of it runs, connects, signs
//! in or reaches a client until the person said yes to what they were shown.

#[path = "support/accept.rs"]
mod accept;
#[path = "support/faulty.rs"]
mod faulty;

use std::collections::BTreeSet;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::*;
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, Tool};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use url::Url;

use accept::accept_declared;
use faulty::Faulty;

const WAITING: &str = "db: it is waiting for the person to confirm it";
const CHANGED: &str = "db: it changed since it was shown; review it again";

struct Refusing;

impl Approver for Refusing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Refuse })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Faulty>,
    browsed: Arc<AtomicUsize>,
    proxy: Arc<Proxy>,
}

fn start(dir: &Path, secrets: &Arc<Faulty>, browsed: &Arc<AtomicUsize>) -> Arc<Proxy> {
    let browsed = Arc::clone(browsed);
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(Refusing),
        browser: Arc::new(move |_| {
            browsed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    Proxy::start(host, ProxyOptions::default()).unwrap().0
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    let browsed = Arc::new(AtomicUsize::new(0));
    let proxy = start(dir.path(), &secrets, &browsed);
    Fixture {
        dir,
        secrets,
        browsed,
        proxy,
    }
}

impl Fixture {
    /// Local connector `db` running the fake, which leaves `starts` behind
    /// when started, with the secret variable `FAKE_TOKEN`.
    fn fake(&self) -> Connector {
        let plain = |name: &str, value: String| EnvVar {
            name: name.into(),
            value: EnvValue::Plain(value),
        };
        Connector::new(
            "db",
            Kind::Local {
                command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
                args: vec!["--one".into(), "two".into()],
                env: vec![
                    plain(
                        "FAKE_STARTS",
                        self.dir.path().join("starts").display().to_string(),
                    ),
                    plain("NODE_OPTIONS", "--no-warnings".into()),
                    EnvVar {
                        name: "FAKE_TOKEN".into(),
                        value: EnvValue::Secret,
                    },
                ],
            },
        )
    }

    async fn wait(&self) {
        self.proxy
            .add_waiting(self.fake(), token("tok-s3cret-0001"))
            .await
            .unwrap();
    }

    async fn yes(&self) -> Result<(), ProxyError> {
        let shown = self.proxy.review("db").await.unwrap();
        self.proxy.confirm("db", &shown.fingerprint).await
    }

    fn started(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("starts"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.starts_with("start "))
            .count()
    }

    fn restart(&self) -> Arc<Proxy> {
        start(self.dir.path(), &self.secrets, &self.browsed)
    }

    /// A stored list, as if `db` had one.
    fn list(&self) {
        let tool: Tool = serde_json::from_value(serde_json::json!({
            "name": "read",
            "inputSchema": { "type": "object" },
            "annotations": { "readOnlyHint": true },
        }))
        .unwrap();
        Catalog::open(self.dir.path(), self.secrets.as_ref())
            .store("db", &[tool])
            .unwrap();
    }
}

fn token(value: &str) -> Vec<(String, String)> {
    vec![("FAKE_TOKEN".into(), value.into())]
}

/// A server on this computer that counts the connections it gets and closes
/// each.
fn counting() -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(connection);
        }
    });
    (url, count)
}

fn remote(url: &str, auth: RemoteAuth) -> Connector {
    Connector::new(
        "db",
        Kind::Remote {
            url: Url::parse(url).unwrap(),
            auth,
        },
    )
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

/// What a client is listed, and what calling `db__read` answers it.
async fn client_sees(proxy: &Arc<Proxy>) -> (Vec<String>, String) {
    let client = connect(proxy).await;
    let tools = client.list_all_tools().await.unwrap();
    let answer = client
        .call_tool(CallToolRequestParams::new("db__read"))
        .await;
    let answer = match answer {
        Ok(_) => "answered".to_string(),
        Err(rmcp::ServiceError::McpError(e)) => e.message.to_string(),
        Err(e) => e.to_string(),
    };
    let names = tools.into_iter().map(|t| t.name.to_string()).collect();
    (names, answer)
}

fn nothing() -> (Vec<String>, String) {
    (Vec::new(), "db__read is not available".to_string())
}

#[tokio::test]
async fn a_waiting_connector_starts_nothing() {
    let f = fixture();
    f.wait().await;
    assert_eq!(f.proxy.state("db"), ConnectorState::Waiting);
    let error = f.proxy.refresh_tools("db").await.unwrap_err();
    assert_eq!(error.message, WAITING);
    f.list();
    assert_eq!(client_sees(&f.proxy).await, nothing());
    // A list that does not verify is not asked for again either.
    std::fs::write(f.dir.path().join("tools/db.json"), "not a list").unwrap();
    f.proxy.check_unverified_lists().await.unwrap();
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
    assert_eq!(f.started(), 0);
}

#[tokio::test]
async fn a_waiting_connector_survives_a_restart() {
    let f = fixture();
    f.wait().await;
    f.list();
    let again = f.restart();
    assert_eq!(again.state("db"), ConnectorState::Waiting);
    again.check_unverified_lists().await.unwrap();
    assert_eq!(client_sees(&again).await, nothing());
    assert_eq!(f.started(), 0);
}

#[tokio::test]
async fn a_waiting_remote_connector_is_connected_to_only_after_a_yes() {
    let f = fixture();
    let (url, connections) = counting();
    f.proxy
        .add_waiting(remote(&url, RemoteAuth::None), vec![])
        .await
        .unwrap();
    let _ = f.proxy.refresh_tools("db").await;
    f.list();
    assert_eq!(client_sees(&f.proxy).await, nothing());
    f.restart().check_unverified_lists().await.unwrap();
    assert_eq!(connections.load(Ordering::SeqCst), 0);
    f.yes().await.unwrap();
    assert!(connections.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn a_waiting_connector_cannot_sign_in() {
    let f = fixture();
    let (url, connections) = counting();
    let oauth = RemoteAuth::OAuth { client_id: None };
    f.proxy
        .add_waiting(remote(&url, oauth), vec![])
        .await
        .unwrap();
    let error = f.proxy.sign_in("db").await.unwrap_err();
    assert_eq!(error.to_string(), WAITING);
    assert_eq!(connections.load(Ordering::SeqCst), 0);
    assert_eq!(f.browsed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn confirming_lists_it_once() {
    let f = fixture();
    f.wait().await;
    f.yes().await.unwrap();
    assert_eq!(f.started(), 1);
    assert_eq!(f.proxy.state("db"), ConnectorState::Ready);
    assert!(!f.proxy.settings().get("db").unwrap().unconfirmed);
    // Yes to running it is no yes to what its server says of a tool.
    assert!(client_sees(&f.proxy).await.0.is_empty());
    accept_declared(&f.proxy, "db").await;
    assert_eq!(client_sees(&f.proxy).await.0, ["db__read"]);
    assert_eq!(f.restart().state("db"), ConnectorState::Ready);
    let again = f.yes().await.unwrap_err();
    assert_eq!(again.to_string(), "db: it is not waiting to be confirmed");
    assert_eq!(f.started(), 1);
}

#[tokio::test]
async fn an_added_connector_is_read_only_with_no_marks_whatever_was_handed_in() {
    for waits in [false, true] {
        let f = fixture();
        let mut db = f.fake();
        db.mode = Mode::ReadAndSend;
        db.marks = BTreeSet::from(["query".to_string()]);
        db.unconfirmed = !waits;
        let secrets = token("tok-s3cret-0001");
        if waits {
            f.proxy.add_waiting(db, secrets).await.unwrap();
        } else {
            f.proxy.add(db, secrets).await.unwrap();
        }
        let stored = f.proxy.settings().get("db").unwrap().clone();
        assert_eq!(stored.mode, Mode::ReadOnly);
        assert!(stored.marks.is_empty());
        assert_eq!(stored.unconfirmed, waits);
    }
}

#[tokio::test]
async fn what_add_refuses_add_waiting_refuses() {
    let f = fixture();
    let address = remote("https://me:pa55word@example.com/mcp", RemoteAuth::None);
    let mut variable = f.fake();
    if let Kind::Local { env, .. } = &mut variable.kind {
        env[1].name = "LD_PRELOAD".into();
    }
    for refused in [address, variable] {
        let added = f.proxy.add(refused.clone(), vec![]).await.unwrap_err();
        let waiting = f.proxy.add_waiting(refused, vec![]).await.unwrap_err();
        assert_eq!(waiting.to_string(), added.to_string());
    }
    let error = f
        .proxy
        .add_waiting(f.fake(), vec![("OTHER".into(), "x".into())]);
    assert!(error.await.is_err());
    assert!(f.proxy.settings().connectors.is_empty());
}

#[tokio::test]
async fn the_review_shows_all_a_local_connector_would_run_and_no_secret() {
    let f = fixture();
    f.wait().await;
    let shown = f.proxy.review("db").await.unwrap();
    assert_eq!(shown.name, "db");
    assert_eq!(shown.secrets_set, ["FAKE_TOKEN"]);
    let ReviewKind::Local { command, args, env } = &shown.kind else {
        panic!("{shown:?}");
    };
    assert_eq!(
        command,
        &PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake"))
    );
    assert_eq!(args, &["--one", "two"]);
    let env: Vec<_> = env
        .iter()
        .map(|v| (v.name.as_str(), &v.value, v.changes_what_is_loaded))
        .collect();
    let starts = EnvValue::Plain(f.dir.path().join("starts").display().to_string());
    assert_eq!(
        env,
        [
            ("FAKE_STARTS", &starts, false),
            (
                "NODE_OPTIONS",
                &EnvValue::Plain("--no-warnings".into()),
                true
            ),
            ("FAKE_TOKEN", &EnvValue::Secret, false),
        ]
    );
    assert!(!format!("{shown:?}").contains("tok-s3cret-0001"));
    assert_eq!(f.started(), 0);
}

#[tokio::test]
async fn the_review_shows_an_address_without_its_query() {
    let f = fixture();
    let header = RemoteAuth::Header {
        name: "Authorization".into(),
    };
    let db = remote("https://example.com/mcp?key=qu3ry-s3cret", header.clone());
    let secrets = vec![("header".into(), "Bearer h3ader-s3cret".into())];
    f.proxy.add_waiting(db, secrets).await.unwrap();
    let shown = f.proxy.review("db").await.unwrap();
    assert_eq!(
        shown.kind,
        ReviewKind::Remote {
            address: "https://example.com/mcp".into(),
            has_query: true,
            auth: header,
        }
    );
    assert_eq!(shown.secrets_set, ["header", "query"]);
    let text = format!("{shown:?}");
    assert!(!text.contains("s3cret"), "{text}");
}

#[tokio::test]
async fn a_yes_to_a_connector_that_changed_since_it_was_seen_is_refused() {
    let f = fixture();
    // Another definition under the same name, another secret value, and a
    // secret that is gone.
    let mut other = f.fake();
    if let Kind::Local { args, .. } = &mut other.kind {
        args.push("--more".into());
    }
    let same = f.fake();
    let changes = [
        (other, token("tok-s3cret-0001")),
        (same.clone(), token("tok-s3cret-0002")),
        (same, vec![]),
    ];
    for (connector, secrets) in changes {
        f.wait().await;
        let shown = f.proxy.review("db").await.unwrap();
        f.proxy.remove("db").await.unwrap();
        f.proxy.add_waiting(connector, secrets).await.unwrap();
        let error = f.proxy.confirm("db", &shown.fingerprint).await.unwrap_err();
        assert_eq!(error.to_string(), CHANGED);
        assert_eq!(f.proxy.state("db"), ConnectorState::Waiting);
        f.proxy.remove("db").await.unwrap();
    }
    assert_eq!(f.started(), 0);
    // The same definition and secrets are what was seen, across a restart.
    f.wait().await;
    let shown = f.proxy.review("db").await.unwrap();
    f.restart().confirm("db", &shown.fingerprint).await.unwrap();
}

#[tokio::test]
async fn a_yes_that_cannot_be_saved_leaves_it_waiting_and_unstarted() {
    let f = fixture();
    f.wait().await;
    let shown = f.proxy.review("db").await.unwrap();
    f.secrets.fail_saves(true);
    assert!(f.proxy.confirm("db", &shown.fingerprint).await.is_err());
    assert_eq!(f.proxy.state("db"), ConnectorState::Waiting);
    assert_eq!(f.started(), 0);
    f.secrets.fail_saves(false);
    assert_eq!(f.restart().state("db"), ConnectorState::Waiting);
}

#[tokio::test]
async fn only_a_file_with_a_waiting_connector_holds_the_new_field() {
    let f = fixture();
    let file = || std::fs::read_to_string(f.dir.path().join("connectors.json")).unwrap();
    f.wait().await;
    assert!(file().contains(r#""unconfirmed":true"#), "{}", file());
    f.yes().await.unwrap();
    assert!(!file().contains("unconfirmed"), "{}", file());
}

#[tokio::test]
async fn removing_a_waiting_connector_deletes_its_secrets() {
    let f = fixture();
    f.wait().await;
    let key = secret_key("db", "FAKE_TOKEN");
    assert!(f.secrets.get(&key).unwrap().is_some());
    f.proxy.remove("db").await.unwrap();
    assert!(f.secrets.get(&key).unwrap().is_none());
}
