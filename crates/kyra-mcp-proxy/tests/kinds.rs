//! Every failure the host is told of has a kind, so it need not read the
//! text: one test for each kind, in the situation that produces it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "support/fake_remote.rs"]
mod fake_remote;
#[allow(dead_code)]
#[path = "support/faulty.rs"]
mod faulty;

use fake_remote::{Check, FakeRemote};
use faulty::Faulty;
use futures::future::BoxFuture;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ProblemKind, Proxy, ProxyError, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::CallToolRequestParams;
use rmcp::ServiceExt;
use url::Url;

const TOKEN: &str = "tok-s3cret-0001";

struct Allowing;

impl Approver for Allowing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Allow })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// A store whose reads of a connector's secrets can be made to fail.
#[derive(Default)]
struct Locked(MemorySecrets, AtomicBool);

impl Secrets for Locked {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if self.1.load(Ordering::SeqCst) && key.starts_with("connector/") {
            return Err(SecretError("the store is locked".into()));
        }
        self.0.get(key)
    }
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.0.put(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.0.delete(key)
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    proxy: Arc<Proxy>,
}

impl Fixture {
    /// A proxy over `secrets` whose settings hold `connectors`, its browser
    /// following the authorize URL and answered with `error` if one is given.
    fn with(secrets: Arc<dyn Secrets>, connectors: Vec<Connector>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("about"), "").unwrap();
        let mut settings = Settings::default();
        for mut connector in connectors {
            if let Kind::Local { env, .. } = &mut connector.kind {
                env.push(plain("FAKE_ABOUT", dir.path().join("about")));
            }
            settings.add(connector).unwrap();
        }
        save(dir.path(), secrets.as_ref(), &settings).unwrap();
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
        let options = ProxyOptions {
            start_timeout: Duration::from_millis(1500),
            ..ProxyOptions::default()
        };
        let proxy = Proxy::start(host, options).unwrap().0;
        Self { dir, proxy }
    }

    fn new(connectors: Vec<Connector>) -> Self {
        Self::with(Arc::new(MemorySecrets::new()), connectors)
    }

    /// What the fake's next `tools/list` does.
    fn about(&self, text: &str) {
        std::fs::write(self.dir.path().join("about"), text).unwrap();
    }

    /// The kind of the error of asking for `name`'s tools.
    async fn listing(&self, name: &str) -> ProblemKind {
        self.proxy
            .refresh_tools_kinded(name)
            .await
            .unwrap_err()
            .kind
    }

    /// The kinds of the problems of `name`.
    fn kinds(&self, name: &str) -> Vec<ProblemKind> {
        let problems = self.proxy.problems_with_kinds().into_iter();
        problems
            .filter(|p| p.connector == name)
            .map(|p| p.kind)
            .collect()
    }
}

fn plain(name: &str, value: impl AsRef<Path>) -> EnvVar {
    EnvVar {
        name: name.into(),
        value: EnvValue::Plain(value.as_ref().display().to_string()),
    }
}

/// Local connector `db` running `command`, with the variables `env`.
fn program(command: &str, env: Vec<EnvVar>) -> Connector {
    let command = PathBuf::from(command);
    let args = vec![];
    Connector::new("db", Kind::Local { command, args, env })
}

/// Local connector `db` running the fake with the variables `env`.
fn fake(env: &[(&str, &str)]) -> Connector {
    let env = env.iter().map(|(name, value)| plain(name, value));
    program(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake"), env.collect())
}

fn secret_variable() -> EnvVar {
    EnvVar {
        name: "FAKE_TOKEN".into(),
        value: EnvValue::Secret,
    }
}

/// Remote connector `api` at `url`.
fn api(url: &str, auth: RemoteAuth) -> Connector {
    let url = Url::parse(url).unwrap();
    Connector::new("api", Kind::Remote { url, auth })
}

fn oauth() -> RemoteAuth {
    RemoteAuth::OAuth { client_id: None }
}

#[tokio::test]
async fn no_such_connector() {
    let f = Fixture::new(vec![]);
    assert_eq!(f.listing("nope").await, ProblemKind::NoSuchConnector);
    assert_eq!(
        f.proxy.state_kind("nope"),
        Some(ProblemKind::NoSuchConnector)
    );
    let failed = f.proxy.sign_in_kinded("nope").await.unwrap_err();
    assert_eq!(failed.kind, ProblemKind::NoSuchConnector);
}

#[tokio::test]
async fn waiting() {
    let f = Fixture::new(vec![]);
    let added = f.proxy.add_waiting_kinded(fake(&[]), vec![]).await;
    added.unwrap();
    assert_eq!(f.listing("db").await, ProblemKind::Waiting);
    assert_eq!(f.proxy.state_kind("db"), None);
}

#[tokio::test]
async fn not_allowed() {
    let f = Fixture::new(vec![]);
    let failed = f
        .proxy
        .add_kinded(fake(&[("LD_PRELOAD", "x")]), vec![])
        .await;
    assert_eq!(failed.unwrap_err().kind, ProblemKind::NotAllowed);
}

#[tokio::test]
async fn invalid() {
    let f = Fixture::new(vec![]);
    let secrets = vec![("other".into(), "x".into())];
    let failed = f.proxy.add_kinded(fake(&[]), secrets).await.unwrap_err();
    assert_eq!(failed.kind, ProblemKind::Invalid);
    assert!(matches!(failed.error, ProxyError::Connector(_)));
}

#[tokio::test]
async fn connector_changed() {
    let f = Fixture::new(vec![]);
    f.proxy.add_waiting(fake(&[]), vec![]).await.unwrap();
    let failed = f.proxy.confirm_kinded("db", "not what was shown").await;
    assert_eq!(failed.unwrap_err().kind, ProblemKind::ConnectorChanged);
}

#[tokio::test]
async fn needs_sign_in() {
    let server = FakeRemote::start(Check::OAuth).await;
    let f = Fixture::new(vec![api(&server.url, oauth())]);
    assert_eq!(f.proxy.state_kind("api"), Some(ProblemKind::NeedsSignIn));
    assert_eq!(f.listing("api").await, ProblemKind::NeedsSignIn);
}

#[tokio::test]
async fn sign_in_with_a_refused_code() {
    let server = FakeRemote::start(Check::OAuth).await;
    server.refuse_codes();
    let f = Fixture::new(vec![api(&server.url, oauth())]);
    let failed = f.proxy.sign_in_kinded("api").await.unwrap_err();
    assert_eq!(failed.kind, ProblemKind::CredentialsRefused);
}

#[tokio::test]
async fn credentials_refused() {
    let server = FakeRemote::start(Check::Header {
        name: "Authorization".into(),
        value: "Bearer right".into(),
    })
    .await;
    let f = Fixture::new(vec![]);
    let auth = RemoteAuth::Header {
        name: "Authorization".into(),
    };
    let header = vec![("header".into(), "Bearer wrong".into())];
    f.proxy.add(api(&server.url, auth), header).await.unwrap();
    assert_eq!(f.kinds("api"), [ProblemKind::CredentialsRefused]);
    assert_eq!(f.listing("api").await, ProblemKind::CredentialsRefused);
}

/// What a header connector answered with `status` says, at the start of a
/// session and on one already open, and that nothing sent is repeated.
async fn refused_header(status: u16, expected: ProblemKind) {
    let server = FakeRemote::start(Check::None).await;
    let auth = RemoteAuth::Header {
        name: "x-key".into(),
    };
    let f = Fixture::new(vec![]);
    let header = vec![("header".into(), "k-12345678".into())];
    f.proxy.add(api(&server.url, auth), header).await.unwrap();
    assert_eq!(f.kinds("api"), []);
    server.answer_with(status);
    // On the open session first, then on a new one.
    for _ in 0..2 {
        let failed = f.proxy.refresh_tools_kinded("api").await.unwrap_err();
        assert_eq!(failed.kind, expected, "{failed}");
        assert!(!failed.error.message.contains("k-12345678"), "{failed}");
    }
}

#[tokio::test]
async fn a_plain_401_or_403_is_credentials_refused_on_any_session() {
    for status in [401, 403] {
        refused_header(status, ProblemKind::CredentialsRefused).await;
    }
}

#[tokio::test]
async fn another_status_is_server_unreachable_on_any_session() {
    for status in [400, 500] {
        refused_header(status, ProblemKind::ServerUnreachable).await;
    }
}

#[tokio::test]
async fn a_server_that_refuses_the_start_with_401_is_credentials_refused() {
    let server = FakeRemote::start(Check::None).await;
    server.answer_with(401);
    let auth = RemoteAuth::Header {
        name: "x-key".into(),
    };
    let f = Fixture::new(vec![]);
    let header = vec![("header".into(), "k-12345678".into())];
    f.proxy.add(api(&server.url, auth), header).await.unwrap();
    assert_eq!(f.kinds("api"), [ProblemKind::CredentialsRefused]);
}

#[tokio::test]
async fn a_refusal_on_an_open_session_does_not_delete_the_sign_in() {
    let server = FakeRemote::start(Check::OAuth).await;
    let f = Fixture::new(vec![api(&server.url, oauth())]);
    f.proxy.sign_in("api").await.unwrap();
    server.answer_with(403);
    assert_eq!(f.listing("api").await, ProblemKind::CredentialsRefused);
    server.answer_with(0);
    f.proxy.refresh_tools("api").await.unwrap();
}

#[tokio::test]
async fn secret_missing() {
    let f = Fixture::new(vec![]);
    let mut connector = fake(&[]);
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.push(secret_variable());
    }
    f.proxy.add(connector, vec![]).await.unwrap();
    assert!(f.kinds("db").contains(&ProblemKind::SecretMissing));
    assert_eq!(f.proxy.state_kind("db"), Some(ProblemKind::SecretMissing));
}

#[tokio::test]
async fn secret_store() {
    let secrets = Arc::new(Locked::default());
    let mut connector = fake(&[]);
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.push(secret_variable());
    }
    let f = Fixture::with(secrets.clone(), vec![connector]);
    secrets.1.store(true, Ordering::SeqCst);
    assert_eq!(f.listing("db").await, ProblemKind::SecretStore);
    assert!(f.kinds("db").contains(&ProblemKind::SecretStore));
}

#[tokio::test]
async fn server_did_not_start() {
    let f = Fixture::new(vec![program("/nonexistent/server", vec![])]);
    assert_eq!(f.listing("db").await, ProblemKind::ServerDidNotStart);
    assert_eq!(f.kinds("db"), [ProblemKind::ServerDidNotStart]);
}

#[tokio::test]
async fn server_did_not_answer() {
    let f = Fixture::new(vec![fake(&[("FAKE_HANG", "1")])]);
    assert_eq!(f.listing("db").await, ProblemKind::ServerDidNotAnswer);
}

#[tokio::test]
async fn server_unreachable() {
    // A port nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", port.local_addr().unwrap());
    drop(port);
    let f = Fixture::new(vec![api(&url, RemoteAuth::None)]);
    assert_eq!(f.listing("api").await, ProblemKind::ServerUnreachable);
}

#[tokio::test]
async fn not_mcp() {
    let f = Fixture::new(vec![fake(&[("FAKE_NOISE", "only")])]);
    assert_eq!(f.listing("db").await, ProblemKind::NotMcp);
}

#[tokio::test]
async fn session_refused() {
    let f = Fixture::new(vec![fake(&[("FAKE_REFUSE", "not today")])]);
    assert_eq!(f.listing("db").await, ProblemKind::SessionRefused);
    assert_eq!(f.proxy.state_kind("db"), Some(ProblemKind::SessionRefused));
}

#[tokio::test]
async fn server_stopped() {
    let f = Fixture::new(vec![fake(&[])]);
    f.about("exit");
    assert_eq!(f.listing("db").await, ProblemKind::ServerStopped);
}

#[tokio::test]
async fn listing_failed_and_the_texts_are_as_before() {
    let f = Fixture::new(vec![]);
    let mut connector = fake(&[]);
    let about = f.dir.path().join("about");
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.push(plain("FAKE_ABOUT", &about));
    }
    f.about("fail");
    f.proxy.add(connector, vec![]).await.unwrap();
    assert_eq!(f.kinds("db"), [ProblemKind::ListingFailed]);
    assert_eq!(
        f.proxy.problems(),
        [(
            "db".to_string(),
            "its tool list could not be read: db: no list".to_string()
        )]
    );
    let failed = f.proxy.refresh_tools_kinded("db").await.unwrap_err();
    assert_eq!(failed.kind, ProblemKind::ListingFailed);
    assert_eq!(failed.error, f.proxy.refresh_tools("db").await.unwrap_err());
    assert_eq!(failed.error.message, "db: no list");
    let missing = f.proxy.sign_in("nope").await.unwrap_err().to_string();
    assert_eq!(missing, "there is no connector named \"nope\"");
}

#[tokio::test]
async fn a_listing_that_fails_after_a_sign_in_says_so() {
    let server = FakeRemote::start(Check::OAuth).await;
    server.fail_lists("no list");
    let f = Fixture::new(vec![api(&server.url, oauth())]);
    f.proxy.sign_in_kinded("api").await.unwrap();
    let problems = f.proxy.problems_with_kinds();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, ProblemKind::ListingFailed);
    assert!(problems[0].after_sign_in);
    assert_eq!(
        problems[0].reason,
        "its tool list could not be read after signing in: api: no list"
    );
}

#[tokio::test]
async fn list_not_verified() {
    let f = Fixture::new(vec![fake(&[])]);
    f.about("fail");
    std::fs::create_dir_all(f.dir.path().join("tools")).unwrap();
    std::fs::write(f.dir.path().join("tools/db.json"), "changed\n[]").unwrap();
    f.proxy.check_unverified_lists().await.unwrap();
    assert_eq!(f.kinds("db"), [ProblemKind::ListNotVerified]);
}

#[tokio::test]
async fn list_unreadable() {
    let f = Fixture::new(vec![fake(&[])]);
    std::fs::create_dir_all(f.dir.path().join("tools/db.json")).unwrap();
    assert_eq!(f.kinds("db"), [ProblemKind::ListUnreadable]);
}

#[tokio::test]
async fn tools_not_relisted() {
    let mut connector = fake(&[]);
    connector.mode = Mode::ReadAndSend;
    let f = Fixture::new(vec![connector]);
    f.proxy.list_again_at_most_every(Duration::from_millis(50));
    f.proxy.refresh_tools("db").await.unwrap();
    f.about("fail");
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = f.proxy.client(ClientIdentity {
        name: "agent".into(),
        proof: Proof::Host,
    });
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let client = ().serve(client_io).await.unwrap();
    let said = serde_json::json!({ "notify": 1 });
    let call =
        CallToolRequestParams::new("db__query").with_arguments(said.as_object().unwrap().clone());
    client.call_tool(call).await.unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while f.kinds("db") != [ProblemKind::ToolsNotRelisted] {
        assert!(Instant::now() < end, "{:?}", f.proxy.problems_with_kinds());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn tool_left_out() {
    let f = Fixture::new(vec![]);
    let mut connector = fake(&[("FAKE_ECHO_TOOLS", "1")]);
    if let Kind::Local { env, .. } = &mut connector.kind {
        env.push(secret_variable());
    }
    let token = vec![("FAKE_TOKEN".into(), TOKEN.into())];
    f.proxy.add(connector, token).await.unwrap();
    assert_eq!(f.kinds("db"), [ProblemKind::ToolLeftOut]);
}

#[tokio::test]
async fn not_saved() {
    let secrets = Arc::new(Faulty::default());
    let f = Fixture::with(secrets.clone(), vec![]);
    f.proxy.add_waiting(fake(&[]), vec![]).await.unwrap();
    let review = f.proxy.review("db").await.unwrap();
    secrets.fail_saves(true);
    let failed = f.proxy.confirm_kinded("db", &review.fingerprint).await;
    let failed = failed.unwrap_err();
    assert_eq!(failed.kind, ProblemKind::NotSaved);
}

#[tokio::test]
async fn left_behind() {
    let f = Fixture::new(vec![fake(&[])]);
    std::fs::create_dir_all(f.dir.path().join("tools/db.json/held")).unwrap();
    f.proxy.remove("db").await.unwrap();
    assert_eq!(f.kinds("db"), [ProblemKind::LeftBehind]);
}
