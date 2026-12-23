//! A host can hold back the start of local connectors' programs while it
//! makes descriptors none of them may inherit.

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "support/fake_remote.rs"]
mod fake_remote;

use fake_remote::{Check, FakeRemote};
use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ProblemKind, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, Tool};
use rmcp::ServiceExt;
use url::Url;

struct Allowing;

impl Approver for Allowing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Allow })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// The host's guard, held by another thread until this is dropped.
struct Held(
    Option<mpsc::Sender<()>>,
    Option<std::thread::JoinHandle<()>>,
);

impl Held {
    fn take(guard: &Arc<Mutex<()>>) -> Self {
        let (release, released) = mpsc::channel::<()>();
        let (taken, is_taken) = mpsc::channel();
        let guard = Arc::clone(guard);
        let holder = std::thread::spawn(move || {
            let _held = guard.lock().unwrap();
            taken.send(()).unwrap();
            let _ = released.recv();
        });
        is_taken.recv().unwrap();
        Self(Some(release), Some(holder))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.0.take();
        if let Some(holder) = self.1.take() {
            let _ = holder.join();
        }
    }
}

/// Local connector `db` running the fake, each start logged to `starts`.
fn db(dir: &Path) -> Connector {
    let env = vec![EnvVar {
        name: "FAKE_STARTS".into(),
        value: EnvValue::Plain(dir.join("starts").display().to_string()),
    }];
    let command = PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake"));
    let args = vec![];
    let mut connector = Connector::new("db", Kind::Local { command, args, env });
    connector.mode = Mode::ReadAndSend;
    connector
}

struct Fixture {
    dir: tempfile::TempDir,
    guard: Arc<Mutex<()>>,
    proxy: Arc<Proxy>,
}

impl Fixture {
    /// A proxy given a guard, whose settings hold `connectors`.
    fn new(connectors: impl FnOnce(&Path) -> Vec<Connector>, options: ProxyOptions) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Arc::new(MemorySecrets::new());
        let mut settings = Settings::default();
        for connector in connectors(dir.path()) {
            settings.add(connector).unwrap();
        }
        save(dir.path(), secrets.as_ref(), &settings).unwrap();
        let tool = Tool::new("query", "", Arc::new(serde_json::Map::new()));
        Catalog::open(dir.path(), secrets.as_ref())
            .store("db", &[tool])
            .unwrap();
        let host = Host {
            secrets,
            approver: Arc::new(Allowing),
            browser: Arc::new(|url: &Url| {
                let url = url.clone();
                tokio::spawn(async move { reqwest::get(url).await });
                Ok(())
            }),
            dir: dir.path().to_path_buf(),
            extra: None,
            name_limit: 48,
            app_name: "Test".into(),
        };
        let proxy = Proxy::start(host, options).unwrap().0;
        let guard = Arc::new(Mutex::new(()));
        proxy.set_start_guard(Arc::clone(&guard));
        Self { dir, guard, proxy }
    }

    fn one() -> Self {
        Self::new(|dir| vec![db(dir)], ProxyOptions::default())
    }

    fn starts(&self) -> usize {
        let log = std::fs::read_to_string(self.dir.path().join("starts")).unwrap_or_default();
        log.lines().filter(|l| l.starts_with("start ")).count()
    }
}

/// That `work` starts no program while the guard is held, and that it ends,
/// `starts` programs started in all, once it is released.
async fn held_back<T: Send + 'static>(
    f: &Fixture,
    starts: usize,
    work: impl std::future::Future<Output = T> + Send + 'static,
) -> T {
    let before = f.starts();
    let held = Held::take(&f.guard);
    let work = tokio::spawn(work);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(f.starts(), before, "started while the guard was held");
    assert!(!work.is_finished());
    drop(held);
    let answer = work.await.unwrap();
    assert_eq!(f.starts(), starts);
    answer
}

async fn call(proxy: Arc<Proxy>) {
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
    let call = CallToolRequestParams::new("db__query");
    client.call_tool(call).await.unwrap();
}

#[tokio::test]
async fn the_first_start_and_a_restart_after_a_stop_wait_for_the_guard() {
    let options = ProxyOptions {
        idle: Duration::from_millis(100),
        ..ProxyOptions::default()
    };
    let f = Fixture::new(|dir| vec![db(dir)], options);
    held_back(&f, 1, call(f.proxy.clone())).await;
    // Stopped for sitting unused.
    tokio::time::sleep(Duration::from_millis(600)).await;
    held_back(&f, 2, call(f.proxy.clone())).await;
}

#[tokio::test]
async fn a_refresh_waits_for_the_guard() {
    let f = Fixture::one();
    let proxy = f.proxy.clone();
    let listed = held_back(&f, 1, async move { proxy.refresh_tools("db").await }).await;
    assert!(listed.unwrap() > 0);
}

#[tokio::test]
async fn a_relist_of_an_unverified_list_waits_for_the_guard() {
    let f = Fixture::one();
    std::fs::write(f.dir.path().join("tools/db.json"), "changed\n[]").unwrap();
    let proxy = f.proxy.clone();
    let check = async move { proxy.check_unverified_lists().await.unwrap() };
    held_back(&f, 1, check).await;
}

#[tokio::test]
async fn the_listing_after_add_and_after_confirm_waits_for_the_guard() {
    let f = Fixture::new(|_| vec![], ProxyOptions::default());
    let (proxy, connector) = (f.proxy.clone(), db(f.dir.path()));
    let add = async move { proxy.add(connector, vec![]).await };
    held_back(&f, 1, add).await.unwrap();
    f.proxy.remove("db").await.unwrap();
    let connector = db(f.dir.path());
    f.proxy.add_waiting(connector, vec![]).await.unwrap();
    let fingerprint = f.proxy.review("db").await.unwrap().fingerprint;
    let proxy = f.proxy.clone();
    let confirm = async move { proxy.confirm("db", &fingerprint).await };
    held_back(&f, 2, confirm).await.unwrap();
}

#[tokio::test]
async fn a_guard_that_is_not_released_fails_the_start_instead_of_hanging() {
    let options = ProxyOptions {
        start_timeout: Duration::from_millis(500),
        ..ProxyOptions::default()
    };
    let f = Fixture::new(|dir| vec![db(dir)], options);
    let held = Held::take(&f.guard);
    // As a host that breaks the rule would: calling in while holding it.
    let began = Instant::now();
    let failed = f.proxy.refresh_tools_kinded("db").await.unwrap_err();
    assert!(began.elapsed() < Duration::from_secs(5));
    assert_eq!(failed.kind, ProblemKind::ServerDidNotStart);
    assert_eq!(f.starts(), 0);
    let told = format!("{:?}", f.proxy.problems());
    assert!(told.contains("the host held back program starts"), "{told}");
    f.proxy.remove("db").await.unwrap();
    drop(held);
}

#[tokio::test]
async fn one_removed_while_its_start_waits_is_not_started() {
    let f = Fixture::one();
    let held = Held::take(&f.guard);
    let proxy = f.proxy.clone();
    let listing = tokio::spawn(async move { proxy.refresh_tools("db").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let proxy = f.proxy.clone();
    let removing = tokio::spawn(async move { proxy.remove("db").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(held);
    removing.await.unwrap().unwrap();
    assert!(listing.await.unwrap().is_err());
    assert_eq!(f.starts(), 0);
}

#[tokio::test]
async fn a_sign_in_starts_no_program_and_waits_for_no_guard() {
    let server = FakeRemote::start(Check::OAuth).await;
    let api = Connector::new(
        "api",
        Kind::Remote {
            url: Url::parse(&server.url).unwrap(),
            auth: RemoteAuth::OAuth { client_id: None },
        },
    );
    let f = Fixture::new(|_| vec![api], ProxyOptions::default());
    let _held = Held::take(&f.guard);
    f.proxy.sign_in("api").await.unwrap();
    assert_eq!(f.proxy.refresh_tools("api").await.unwrap(), 2);
}
