//! A connector removed and added again is another one: what was begun for the
//! first, a sign-in or a connection, neither stores nor reads anything of the
//! second.

#[path = "support/accept.rs"]
mod accept;
use accept::accept_declared;
#[path = "support/fake_remote.rs"]
mod fake_remote;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::future::BoxFuture;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::CallToolRequestParams;
use rmcp::ServiceExt;
use tokio::sync::mpsc;
use url::Url;

use fake_remote::{Check, FakeRemote};

/// What `waited` answers, or a failure if it never does.
async fn within<T>(waited: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), waited)
        .await
        .expect("it never happened")
}

struct Refusing;

impl Approver for Refusing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Refuse })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// A proxy whose browser hands each address it is asked to open to the test.
fn proxy(dir: &Path, secrets: &Arc<MemorySecrets>) -> (Arc<Proxy>, mpsc::UnboundedReceiver<Url>) {
    let (opened, pages) = mpsc::unbounded_channel();
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(Refusing),
        browser: Arc::new(move |url: &Url| {
            let _ = opened.send(url.clone());
            Ok(())
        }),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    (proxy, pages)
}

fn oauth(url: &str) -> Connector {
    Connector::new(
        "db",
        Kind::Remote {
            url: Url::parse(url).unwrap(),
            auth: RemoteAuth::OAuth { client_id: None },
        },
    )
}

/// How the connector that was signing in is replaced.
#[derive(Debug, Clone, Copy)]
enum Then {
    Waits,
    Added,
    Gone,
}

#[tokio::test]
async fn a_sign_in_stores_nothing_for_a_connector_that_took_its_place() {
    for then in [Then::Waits, Then::Added, Then::Gone] {
        let first = FakeRemote::start(Check::OAuth).await;
        let second = FakeRemote::start(Check::OAuth).await;
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecrets::new());
        let (proxy, mut pages) = proxy(dir.path(), &secrets);
        proxy.add(oauth(&first.url), vec![]).await.unwrap();
        let signing = tokio::spawn({
            let proxy = Arc::clone(&proxy);
            async move { proxy.sign_in("db").await }
        });
        let page = within(pages.recv()).await.unwrap();
        proxy.remove("db").await.unwrap();
        // Even with equal settings it is another one.
        match then {
            Then::Waits => proxy.add_waiting(oauth(&second.url), vec![]).await.unwrap(),
            Then::Added => proxy.add(oauth(&first.url), vec![]).await.unwrap(),
            Then::Gone => {}
        }
        within(async { reqwest::get(page).await.unwrap().text().await.unwrap() }).await;
        let error = within(signing).await.unwrap().unwrap_err().to_string();
        assert_eq!(
            error, "db: it was removed or added again while signing in, so nothing was stored",
            "{then:?}"
        );
        let stored = secrets.get(&secret_key("db", "oauth")).unwrap();
        assert_eq!(stored, None, "{then:?}");
        assert_eq!(first.sessions() + second.sessions(), 0, "{then:?}");
    }
}

/// The process ids of the servers that noted their start in `file`.
#[cfg(unix)]
fn starts(file: &Path) -> Vec<i32> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("start ")?.parse().ok())
        .collect()
}

#[cfg(unix)]
fn begun(file: &Path) -> bool {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .contains("call ")
}

/// A read whose server dies is tried once more. Not once its connector was
/// replaced: that would start the old program with the new one's secret.
#[cfg(unix)]
#[tokio::test]
async fn an_old_connection_that_retries_reads_no_secret_of_the_new_connector() {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::new());
    let (proxy, _) = proxy(dir.path(), &secrets);
    let log = dir.path().join("old.starts");
    let fake = |log: PathBuf| {
        Connector::new(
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
        )
    };
    let token = |value: &str| vec![("FAKE_TOKEN".to_string(), value.to_string())];
    proxy
        .add(fake(log.clone()), token("old-secret-1"))
        .await
        .unwrap();
    accept_declared(&proxy, "db").await;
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
    let client = ().serve(client_io).await.unwrap();
    let never = dir.path().join("never");
    let arguments = serde_json::json!({ "wait_for": never });
    let request = CallToolRequestParams::new("db__read")
        .with_arguments(arguments.as_object().unwrap().clone());
    let calling = tokio::spawn(async move { client.call_tool(request).await });
    // The gate: the call is in the server's hands.
    within(async {
        while !begun(&log) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    proxy.remove("db").await.unwrap();
    proxy
        .add(fake(dir.path().join("new.starts")), token("new-secret-2"))
        .await
        .unwrap();
    let pid = starts(&log)[0];
    // SAFETY: a signal to the fake server this test started.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);
    assert!(within(calling).await.unwrap().is_err());
    assert_eq!(starts(&log), [pid]);
}
