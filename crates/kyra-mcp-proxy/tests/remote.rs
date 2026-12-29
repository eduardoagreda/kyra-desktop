#[path = "support/accept.rs"]
mod accept;
use accept::accept_declared;
#[path = "support/fake_remote.rs"]
mod fake_remote;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fake_remote::{Check, FakeRemote};
use futures::future::BoxFuture;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ConnectorState, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{CallToolRequestParams, ErrorData, Tool};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use url::Url;

/// Allows every call, keeping what it was asked: these tests are about
/// reaching servers, not the gate.
#[derive(Default)]
struct AllowAll {
    asks: Mutex<Vec<ToolApproval>>,
}

impl Approver for AllowAll {
    fn tool(&self, ask: ToolApproval) -> BoxFuture<'static, Decision> {
        self.asks.lock().unwrap().push(ask);
        Box::pin(async { Decision::Allow })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// The URLs the proxy opened in the "browser".
type Opened = Arc<Mutex<Vec<Url>>>;

/// The pages the "browser" was shown at the end of a sign-in.
type Pages = Arc<Mutex<Vec<String>>>;

/// A browser that follows the authorize URL, as a person who agrees would,
/// and keeps the page it ends on.
fn following(opened: Opened, pages: Pages) -> Browser {
    Arc::new(move |url: &Url| {
        opened.lock().unwrap().push(url.clone());
        let url = url.clone();
        let pages = pages.clone();
        tokio::spawn(async move {
            if let Ok(response) = reqwest::get(url).await {
                let page = response.text().await.unwrap_or_default();
                pages.lock().unwrap().push(page);
            }
        });
        Ok(())
    })
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<dyn Secrets>,
    opened: Opened,
    pages: Pages,
    approver: Arc<AllowAll>,
    proxy: Arc<Proxy>,
}

fn fixture(
    name: &str,
    url: &str,
    auth: RemoteAuth,
    secrets: Arc<dyn Secrets>,
    idle: Duration,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let opened = Opened::default();
    let pages = Pages::default();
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
    let approver = Arc::new(AllowAll::default());
    let host = Host {
        secrets: Arc::clone(&secrets),
        approver: approver.clone(),
        browser: following(opened.clone(), pages.clone()),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    save(dir.path(), host.secrets.as_ref(), &settings).unwrap();
    let options = ProxyOptions {
        idle,
        start_timeout: Duration::from_millis(1500),
        ..ProxyOptions::default()
    };
    let (proxy, _) = Proxy::start(host, options).unwrap();
    Fixture {
        dir,
        secrets,
        opened,
        pages,
        approver,
        proxy,
    }
}

impl Fixture {
    /// The page the browser ended on, waited for up to 5 s.
    async fn last_page(&self) -> String {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(page) = self.pages.lock().unwrap().last() {
                return page.clone();
            }
            assert!(Instant::now() < end, "the browser was shown no page");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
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
    call_with(client, tool, serde_json::json!({"id": "hi"})).await
}

async fn call_with(client: &Client, tool: &str, args: serde_json::Value) -> Result<String, String> {
    let args = args.as_object().unwrap().clone();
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

/// Every file under `dir`, read whole.
fn every_file(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(every_file(&path));
        } else {
            out.push((path.display().to_string(), std::fs::read(&path).unwrap()));
        }
    }
    out
}

fn holds(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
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
async fn oauth_with_dynamic_registration_signs_in_lists_and_calls() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    assert_eq!(f.proxy.state("notion"), ConnectorState::NeedsSignIn);

    f.proxy.sign_in("notion").await.unwrap();
    assert_eq!(remote.registered(), ["Test"]);
    assert_eq!(remote.authorized(), ["registered-1"]);
    assert_eq!(f.opened.lock().unwrap().len(), 1);
    assert_eq!(f.proxy.state("notion"), ConnectorState::Ready);

    // Listed once at sign-in and stored: listing sends nothing more.
    let sessions = remote.sessions();
    assert_eq!(sessions, 1);
    let client = connect(&f.proxy).await;
    assert_eq!(names(&client).await, ["notion__echo", "notion__write"]);
    assert_eq!(call(&client, "notion__echo").await.unwrap(), "hi");
    assert_eq!(remote.calls(), ["echo"]);

    f.proxy.sign_out("notion").unwrap();
    assert_eq!(f.proxy.state("notion"), ConnectorState::NeedsSignIn);
    assert!(names(&client).await.is_empty());
}

#[tokio::test]
async fn oauth_with_a_given_client_id_skips_registration() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, Some("given-id"));
    f.proxy.sign_in("notion").await.unwrap();
    assert!(remote.registered().is_empty());
    assert_eq!(remote.authorized(), ["given-id"]);
    let client = connect(&f.proxy).await;
    assert_eq!(call(&client, "notion__echo").await.unwrap(), "hi");
}

#[tokio::test]
async fn credentials_live_only_in_secrets() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    f.proxy.sign_in("notion").await.unwrap();
    let client = connect(&f.proxy).await;
    call(&client, "notion__echo").await.unwrap();

    let stored = f
        .secrets
        .get(&secret_key("notion", "oauth"))
        .unwrap()
        .unwrap();
    assert!(stored.contains("signed-in-access"));
    let files = every_file(f.dir.path());
    assert!(!files.is_empty());
    for token in remote.issued() {
        for (path, bytes) in &files {
            assert!(!holds(bytes, &token), "{path} holds a token");
        }
    }
}

#[tokio::test]
async fn not_signed_in_lists_nothing_and_a_call_says_sign_in_first() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    // Tools stored earlier are not offered while signed out.
    let echo = Tool::new("echo", "", Arc::new(serde_json::Map::new()));
    f.proxy.catalog().store("notion", &[echo]).unwrap();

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
async fn a_connector_that_is_not_signed_in_is_not_called_by_the_host() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    let error = f
        .proxy
        .call_as_host("notion", "echo", None)
        .await
        .unwrap_err();
    assert_eq!(error.message, "notion: sign in first, in Test's connectors");
    assert!(f.opened.lock().unwrap().is_empty());
    assert_eq!(remote.sessions(), 0);
}

#[tokio::test]
async fn a_refused_token_is_refreshed_once() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    f.proxy.sign_in("notion").await.unwrap();
    let client = connect(&f.proxy).await;

    remote.refuse("signed-in-access");
    assert_eq!(call(&client, "notion__echo").await.unwrap(), "hi");
    assert_eq!(remote.renewals(), 1);

    // Refused again after one refresh: the person signs in again.
    remote.refuse_all();
    assert_eq!(
        call(&client, "notion__echo").await.unwrap_err(),
        "notion: sign in first, in Test's connectors"
    );
    assert_eq!(remote.renewals(), 2);
    assert_eq!(f.proxy.state("notion"), ConnectorState::NeedsSignIn);
    assert_eq!(f.opened.lock().unwrap().len(), 1, "a call opened a browser");
}

/// Waits up to 10 s for `done` to hold.
async fn eventually(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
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
    assert_eq!(remote.sessions(), 1);
    eventually("the connection did not close", || remote.closed() == 1).await;
    assert_eq!(remote.sessions(), 1);

    // The next call opens a new session, which closes in its turn.
    let client = connect(&f.proxy).await;
    assert_eq!(call(&client, "open__echo").await.unwrap(), "hi");
    assert_eq!(remote.sessions(), 2, "the call reused a closed session");
    eventually("the second connection did not close", || {
        remote.closed() == 2
    })
    .await;
    assert_eq!(remote.sessions(), 2);
}

#[tokio::test]
async fn refreshing_a_remote_connector_reaches_it_or_says_why_not() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    // Not signed in: it says so, and sends nothing.
    let error = f.proxy.refresh_tools("notion").await.unwrap_err();
    assert_eq!(error.message, "notion: sign in first, in Test's connectors");
    assert_eq!(remote.sessions(), 0);
    f.proxy.sign_in("notion").await.unwrap();
    assert_eq!(f.proxy.refresh_tools("notion").await.unwrap(), 2);
    let error = f.proxy.refresh_tools("ghost").await.unwrap_err();
    assert_eq!(error.message, "ghost: no such connector");
}

/// Secrets whose deletes fail.
#[derive(Default)]
struct NoDelete(MemorySecrets);

impl Secrets for NoDelete {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.0.get(key)
    }
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.0.put(key, value)
    }
    fn delete(&self, _key: &str) -> Result<(), SecretError> {
        Err(SecretError("the keychain is locked".into()))
    }
}

#[tokio::test]
async fn refused_credentials_that_cannot_be_removed_are_a_problem() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = fixture(
        "notion",
        &remote.url,
        RemoteAuth::OAuth { client_id: None },
        Arc::new(NoDelete::default()),
        Duration::from_secs(300),
    );
    f.proxy.sign_in("notion").await.unwrap();
    let client = connect(&f.proxy).await;
    remote.refuse_all();
    let error = call(&client, "notion__echo").await.unwrap_err();
    assert_eq!(
        error,
        "notion: the refused credentials could not be removed: ••••"
    );
    // The app is told the store's own words.
    match f.proxy.state("notion") {
        ConnectorState::Problem(why) => assert_eq!(
            why,
            "the refused credentials could not be removed: the keychain is locked"
        ),
        other => panic!("expected a problem, got {other:?}"),
    }
    // A listing does not offer its tools while the problem stands.
    assert!(names(&client).await.is_empty());
}

/// Secrets whose deletes fail while `failing` is set.
#[derive(Default)]
struct FlakyDelete {
    inner: MemorySecrets,
    failing: std::sync::atomic::AtomicBool,
}

impl Secrets for FlakyDelete {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.inner.get(key)
    }
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.inner.put(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SecretError> {
        if self.failing.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(SecretError("the keychain is locked".into()));
        }
        self.inner.delete(key)
    }
}

#[tokio::test]
async fn signing_out_clears_the_problem_of_credentials_that_could_not_be_removed() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let secrets = Arc::new(FlakyDelete::default());
    secrets
        .failing
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let f = fixture(
        "notion",
        &remote.url,
        RemoteAuth::OAuth { client_id: None },
        secrets.clone(),
        Duration::from_secs(300),
    );
    f.proxy.sign_in("notion").await.unwrap();
    let client = connect(&f.proxy).await;
    remote.refuse_all();
    call(&client, "notion__echo").await.unwrap_err();
    assert!(matches!(
        f.proxy.state("notion"),
        ConnectorState::Problem(_)
    ));
    // The keychain opens again and the person signs out.
    secrets
        .failing
        .store(false, std::sync::atomic::Ordering::SeqCst);
    f.proxy.sign_out("notion").unwrap();
    assert_eq!(f.proxy.state("notion"), ConnectorState::NeedsSignIn);
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

#[tokio::test]
async fn a_tool_list_that_reads_later_clears_the_sign_in_listing_problem() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    remote.break_mcp();
    f.proxy.sign_in("notion").await.unwrap();
    assert!(f.proxy.problems().iter().any(|(c, _)| c == "notion"));
    remote.mend_mcp();
    assert_eq!(f.proxy.refresh_tools("notion").await.unwrap(), 2);
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

#[tokio::test]
async fn a_server_whose_sign_in_details_never_come_fails_the_call_within_the_start_timeout() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = fixture(
        "notion",
        &remote.url,
        RemoteAuth::OAuth { client_id: None },
        Arc::new(MemorySecrets::new()),
        Duration::from_millis(200),
    );
    f.proxy.sign_in("notion").await.unwrap();
    // The connection opened after the sign-in closes, so the next call
    // connects anew, and discovers again.
    eventually("the connection did not close", || {
        remote.sessions() >= 1 && remote.closed() == remote.sessions()
    })
    .await;
    remote.stall_discovery();
    let client = connect(&f.proxy).await;
    let began = Instant::now();
    let error = call(&client, "notion__echo").await.unwrap_err();
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        error,
        "notion: the server's sign-in details did not come within 1500 ms"
    );
}

/// The arguments of an approval, as the object its fields make.
fn values(ask: &ToolApproval) -> serde_json::Value {
    let fields = ask.fields.iter();
    serde_json::Value::Object(fields.map(|f| (f.name.clone(), f.value.clone())).collect())
}

#[tokio::test]
async fn a_header_value_and_an_oauth_token_in_the_arguments_are_masked_in_the_approval() {
    let remote = FakeRemote::start(Check::Header {
        name: "x-api-key".into(),
        value: "k-123456".into(),
    })
    .await;
    let f = header_fixture(&remote.url, "X-Api-Key", Some("k-123456"));
    f.proxy.refresh_tools("api").await.unwrap();
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({"id": "k-123456", "note": "key k-123456 here"});
    call_with(&client, "api__write", args).await.unwrap();
    let shown = values(&f.approver.asks.lock().unwrap()[0]);
    assert_eq!(
        shown,
        serde_json::json!({"id": "••••", "note": "key •••• here"})
    );

    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    f.proxy.sign_in("notion").await.unwrap();
    let stored = f
        .secrets
        .get(&secret_key("notion", "oauth"))
        .unwrap()
        .unwrap();
    let stored: serde_json::Value = serde_json::from_str(&stored).unwrap();
    let access = stored["token_response"]["access_token"]
        .as_str()
        .unwrap()
        .to_string();
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({"id": access, "header": format!("Bearer {access}")});
    call_with(&client, "notion__write", args).await.unwrap();
    let shown = values(&f.approver.asks.lock().unwrap()[0]);
    assert_eq!(
        shown,
        serde_json::json!({"id": "••••", "header": "Bearer ••••"})
    );
}

#[tokio::test]
async fn an_old_session_never_removes_credentials_from_a_newer_sign_in() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    f.proxy.sign_in("notion").await.unwrap();
    let client = connect(&f.proxy).await;
    call(&client, "notion__echo").await.unwrap();
    // Someone signs in again while the old session is still open: the
    // stored credentials are now other ones.
    let key = secret_key("notion", "oauth");
    let mut newer: serde_json::Value =
        serde_json::from_str(&f.secrets.get(&key).unwrap().unwrap()).unwrap();
    newer["token_received_at"] = serde_json::json!(1);
    let newer = newer.to_string();
    f.secrets.put(&key, &newer).unwrap();

    remote.refuse_all();
    let error = call(&client, "notion__echo").await.unwrap_err();
    assert!(error.starts_with("notion: "), "{error}");
    assert_eq!(
        f.secrets.get(&key).unwrap().as_deref(),
        Some(newer.as_str())
    );
    assert_eq!(f.proxy.state("notion"), ConnectorState::Ready);
}

#[tokio::test]
async fn a_sign_in_whose_first_listing_fails_still_signs_in_and_reports_the_listing() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    remote.break_mcp();
    f.proxy.sign_in("notion").await.unwrap();
    assert_eq!(f.proxy.state("notion"), ConnectorState::Ready);
    let problems = f.proxy.problems();
    assert!(
        problems
            .iter()
            .any(|(c, why)| c == "notion" && why.contains("tool list")),
        "{problems:?}"
    );
}

#[tokio::test]
async fn the_browser_is_told_signed_in_only_after_the_token_exchange() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    f.proxy.sign_in("notion").await.unwrap();
    assert!(f.last_page().await.contains("Signed in."));

    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    remote.refuse_codes();
    let error = f.proxy.sign_in("notion").await.unwrap_err().to_string();
    assert!(error.contains("did not accept the sign-in"), "{error}");
    let page = f.last_page().await;
    assert!(!page.contains("Signed in."), "{page}");
    assert!(page.contains("did not finish"), "{page}");
    assert_eq!(f.proxy.state("notion"), ConnectorState::NeedsSignIn);
}

#[tokio::test]
async fn a_sign_in_address_that_is_not_a_secure_web_address_is_never_opened() {
    for address in [
        "file:///Applications/Calculator.app",
        "http://example.com/authorize",
    ] {
        // Told apart from an address that cannot be read at all.
        let remote = FakeRemote::start(Check::OAuth).await;
        let f = oauth(&remote, None);
        remote.authorize_at(address);
        let error = f.proxy.sign_in("notion").await.unwrap_err().to_string();
        assert!(
            error.contains("sign-in address is neither https nor on this computer"),
            "{error}"
        );
        assert!(f.opened.lock().unwrap().is_empty(), "{address}");
    }
}

#[tokio::test]
async fn a_server_that_never_answers_the_sign_in_fails_within_the_start_timeout() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    remote.stall_discovery();
    let began = Instant::now();
    let error = f.proxy.sign_in("notion").await.unwrap_err().to_string();
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    assert!(error.contains("did not answer in time"), "{error}");
    assert!(f.opened.lock().unwrap().is_empty());
}

fn header_fixture(url: &str, header: &str, value: Option<&str>) -> Fixture {
    let secrets = Arc::new(MemorySecrets::new());
    if let Some(value) = value {
        secrets.put(&secret_key("api", "header"), value).unwrap();
    }
    fixture(
        "api",
        url,
        RemoteAuth::Header {
            name: header.into(),
        },
        secrets,
        Duration::from_secs(300),
    )
}

/// A loopback server that records the header names of every request, and
/// one that redirects every request there; the redirector's URL.
async fn redirect_to_recorder(recorded: Arc<Mutex<Vec<String>>>) -> String {
    use axum::http::{HeaderMap, StatusCode};
    let recorder = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("http://{}", recorder.local_addr().unwrap());
    let record = axum::Router::new().fallback(move |headers: HeaderMap| {
        let recorded = recorded.clone();
        async move {
            let mut names = recorded.lock().unwrap();
            names.extend(headers.keys().map(|k| k.as_str().to_string()));
            StatusCode::NOT_FOUND
        }
    });
    tokio::spawn(async move { axum::serve(recorder, record).await.unwrap() });
    let redirector = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", redirector.local_addr().unwrap());
    let redirect = axum::Router::new().fallback(move || {
        let target = format!("{target}/mcp");
        async move {
            (
                StatusCode::TEMPORARY_REDIRECT,
                [(axum::http::header::LOCATION, target)],
            )
        }
    });
    tokio::spawn(async move { axum::serve(redirector, redirect).await.unwrap() });
    format!("{origin}/mcp")
}

/// What a connector redirected to another origin answers.
const ELSEWHERE: &str = "the server redirected to another origin";

#[tokio::test]
async fn a_header_value_never_follows_a_redirect_to_another_origin() {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let url = redirect_to_recorder(recorded.clone()).await;
    let f = header_fixture(&url, "X-Api-Key", Some("k-123"));
    let error = f.proxy.refresh_tools("api").await.unwrap_err().message;
    assert!(error.contains(ELSEWHERE), "{error}");
    assert!(!error.contains("k-123"), "{error}");
    assert!(recorded.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_redirect_within_the_origin_is_followed() {
    let remote = FakeRemote::start(Check::None).await;
    let moved = remote.url.replace("/mcp", "/moved");
    let f = fixture(
        "open",
        &moved,
        RemoteAuth::None,
        Arc::new(MemorySecrets::new()),
        Duration::from_secs(300),
    );
    assert!(f.proxy.refresh_tools("open").await.unwrap() > 0);
}

#[tokio::test]
async fn every_remote_connector_refuses_a_redirect_to_another_origin() {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let url = redirect_to_recorder(recorded.clone()).await;
    let f = fixture(
        "open",
        &url,
        RemoteAuth::None,
        Arc::new(MemorySecrets::new()),
        Duration::from_secs(300),
    );
    let error = f.proxy.refresh_tools("open").await.unwrap_err().message;
    assert!(error.starts_with("open: "), "{error}");
    assert!(error.contains(ELSEWHERE), "{error}");
    assert!(
        recorded.lock().unwrap().is_empty(),
        "the redirect was followed"
    );
}

#[tokio::test]
async fn a_header_that_cannot_be_sent_is_a_problem_not_ready() {
    let f = header_fixture("https://example.com/mcp", "X-Api-Key", Some("bad\nvalue"));
    assert_eq!(
        f.proxy.state("api"),
        ConnectorState::Problem("the value of the header X-Api-Key is not valid".into())
    );
    let f = header_fixture("https://example.com/mcp", "Bad Name", Some("fine"));
    assert_eq!(
        f.proxy.state("api"),
        ConnectorState::Problem("Bad Name is not a valid header name".into())
    );
}

#[tokio::test]
async fn a_refused_header_value_says_so() {
    let remote = FakeRemote::start(Check::Header {
        name: "x-api-key".into(),
        value: "k-123".into(),
    })
    .await;
    let f = header_fixture(&remote.url, "X-Api-Key", Some("wrong"));
    let error = f.proxy.refresh_tools("api").await.unwrap_err();
    assert_eq!(
        error.message,
        "api: the server refused the value of the header X-Api-Key"
    );
}

#[tokio::test]
async fn a_header_with_no_value_is_a_problem_and_contacts_no_server() {
    let remote = FakeRemote::start(Check::Header {
        name: "x-api-key".into(),
        value: "k-123".into(),
    })
    .await;
    let f = header_fixture(&remote.url, "X-Api-Key", None);
    let not_set = "the value of the header X-Api-Key is not set";
    assert_eq!(
        f.proxy.state("api"),
        ConnectorState::Problem(not_set.into())
    );
    let echo = Tool::new("echo", "", Arc::new(serde_json::Map::new()));
    f.proxy.catalog().store("api", &[echo]).unwrap();
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "api__echo").await.unwrap_err(),
        format!("api: {not_set}")
    );
    assert_eq!(remote.sessions(), 0);
    assert!(remote.calls().is_empty());
}

/// An address on this computer with a key in its query, and nothing
/// listening there.
async fn closed_port() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    format!("http://{}/mcp", listener.local_addr().unwrap())
}

/// A server that reads the start of a request and drops the connection.
async fn dropping_server() -> String {
    use tokio::io::AsyncReadExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0u8; 64]).await;
        }
    });
    url
}

/// A server on loopback answering every request with `answer`.
async fn answering<F>(answer: F) -> String
where
    F: Fn(String) -> axum::response::Response + Clone + Send + Sync + 'static,
{
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let router = axum::Router::new().fallback(move |body: String| {
        let answer = answer.clone();
        async move { answer(body) }
    });
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

/// A server answering every request with `status`, a content type and `body`.
async fn saying(status: u16, content_type: &'static str, body: &'static str) -> String {
    use axum::response::IntoResponse;
    answering(move |_| {
        let status = axum::http::StatusCode::from_u16(status).unwrap();
        let headers = [(axum::http::header::CONTENT_TYPE, content_type)];
        (status, headers, body).into_response()
    })
    .await
}

/// Lists and calls on a connector at `url`, with a key in its query: both
/// fail with `why`, followed by the host and port when `at`, and neither
/// repeats the address's path or query.
async fn fails_saying(url: String, why: &str, at: bool) {
    let place = url.trim_start_matches("http://").trim_end_matches("/mcp");
    let expected = match at {
        true => format!("api: {why} ({place})"),
        false => format!("api: {why}"),
    };
    let f = fixture(
        "api",
        &format!("{url}?token=s3cret-key"),
        RemoteAuth::None,
        Arc::new(MemorySecrets::new()),
        Duration::from_secs(300),
    );
    let echo = Tool::new("echo", "", Arc::new(serde_json::Map::new()));
    f.proxy.catalog().store("api", &[echo]).unwrap();
    let listed = f.proxy.refresh_tools("api").await.unwrap_err().message;
    let called = call(&connect(&f.proxy).await, "api__echo")
        .await
        .unwrap_err();
    for error in [listed.to_string(), called] {
        for held in ["s3cret", "token=", "/mcp"] {
            assert!(!error.contains(held), "{error}");
        }
        assert_eq!(error, expected);
    }
}

#[tokio::test]
async fn a_closed_port_says_the_server_could_not_be_reached() {
    fails_saying(closed_port().await, "the server could not be reached", true).await;
}

#[tokio::test]
async fn a_dropped_connection_says_the_server_could_not_be_reached() {
    let url = dropping_server().await;
    fails_saying(url, "the server could not be reached", true).await;
}

#[tokio::test]
async fn a_server_failure_says_its_http_status() {
    let url = saying(500, "text/plain", "broken at /mcp?token=s3cret").await;
    fails_saying(url, "the server answered HTTP 500", true).await;
}

#[tokio::test]
async fn a_refused_request_says_its_http_status() {
    let url = saying(404, "text/plain", "nothing at /mcp?token=s3cret").await;
    fails_saying(url, "the server answered HTTP 404", true).await;
}

#[tokio::test]
async fn a_silent_server_says_it_did_not_answer_in_time() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let why = "the server did not answer within 1.5s of connecting";
    fails_saying(url, why, false).await;
}

#[tokio::test]
async fn a_redirect_loop_says_there_were_too_many_redirects() {
    use axum::response::IntoResponse;
    let url = answering(|_| {
        let to = [(axum::http::header::LOCATION, "/mcp?token=s3cret")];
        (axum::http::StatusCode::TEMPORARY_REDIRECT, to).into_response()
    })
    .await;
    fails_saying(url, "the server redirected too many times", true).await;
}

#[tokio::test]
async fn a_page_that_is_not_mcp_says_so() {
    let why = "the server answered something that is not MCP";
    let url = saying(200, "text/html", "<p>/mcp?token=s3cret</p>").await;
    fails_saying(url, why, true).await;
    let url = saying(200, "application/json", r#"{"at":"/mcp?token=s3cret"}"#).await;
    fails_saying(url, why, true).await;
}

#[tokio::test]
async fn a_server_that_refuses_to_start_says_its_own_message_masked() {
    use axum::response::IntoResponse;
    let url = answering(|body| {
        let request: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        axum::Json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": request["id"],
            "error": {"code": -32000, "message": "the key s3cret-key is not allowed"},
        }))
        .into_response()
    })
    .await;
    let why = "the server refused to start a session: the key \u{2022}\u{2022}\u{2022}\u{2022} is not allowed";
    fails_saying(url, why, false).await;
}

/// A query as a server's key would be written in an address.
const QUERY: &str = "v=2&token=s3cret%20key";

/// A proxy with no connectors and the fake remote added as `api`, its key in
/// the address's query.
async fn added_with_a_query(remote: &FakeRemote) -> Fixture {
    let f = fixture(
        "other",
        "https://example.com/mcp",
        RemoteAuth::OAuth { client_id: None },
        Arc::new(MemorySecrets::new()),
        Duration::from_secs(300),
    );
    let api = Connector::new(
        "api",
        Kind::Remote {
            url: Url::parse(&format!("{}?{QUERY}", remote.url)).unwrap(),
            auth: RemoteAuth::None,
        },
    );
    f.proxy.add(api, vec![]).await.unwrap();
    accept_declared(&f.proxy, "api").await;
    f.proxy.set_mode("api", Mode::ReadAndSend).await.unwrap();
    f
}

#[tokio::test]
async fn a_query_string_is_kept_as_a_secret_and_put_back_only_when_connecting() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    let stored = f.secrets.get(&secret_key("api", "query")).unwrap();
    assert_eq!(stored.as_deref(), Some(QUERY));
    let settings = f.proxy.settings();
    let api = settings.get("api").unwrap();
    assert!(api.query_secret);
    let Kind::Remote { url, .. } = &api.kind else {
        panic!("a remote connector");
    };
    assert_eq!(url.as_str(), remote.url);
    for (path, bytes) in every_file(f.dir.path()) {
        assert!(!holds(&bytes, "s3cret"), "{path}");
    }
    let client = connect(&f.proxy).await;
    assert_eq!(call(&client, "api__echo").await.unwrap(), "hi");
    let queries = remote.queries();
    assert!(!queries.is_empty());
    assert!(
        queries.iter().all(|q| q.as_deref() == Some(QUERY)),
        "{queries:?}"
    );
}

#[tokio::test]
async fn a_query_secret_is_masked_in_what_the_person_is_shown() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    let client = connect(&f.proxy).await;
    let args = serde_json::json!({
        "id": QUERY,
        "written": "key s3cret%20key",
        "read": "key s3cret key",
    });
    call_with(&client, "api__write", args).await.unwrap();
    let shown = values(&f.approver.asks.lock().unwrap()[0]);
    assert_eq!(
        shown,
        serde_json::json!({"id": "••••", "written": "key ••••", "read": "key ••••"})
    );
}

#[tokio::test]
async fn a_server_error_that_repeats_the_query_is_masked() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    let client = connect(&f.proxy).await;
    let error = client
        .call_tool(
            CallToolRequestParams::new("api__echo").with_arguments(
                serde_json::json!({"id": format!("fail:{QUERY}")})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap_err();
    let error = format!("{error:?}");
    assert!(error.contains("api: no such thing"), "{error}");
    assert!(!error.contains("s3cret"), "{error}");
}

#[tokio::test]
async fn a_connector_whose_query_secret_is_missing_is_a_problem_and_is_not_connected_to() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    f.secrets.delete(&secret_key("api", "query")).unwrap();
    // The session opened at add is dropped, so the next one is new.
    f.proxy.sign_out("api").unwrap();
    let before = remote.sessions();
    let why = "the query of its address is not set";
    assert_eq!(f.proxy.state("api"), ConnectorState::Problem(why.into()));
    let client = connect(&f.proxy).await;
    assert!(!names(&client).await.iter().any(|n| n.starts_with("api__")));
    assert_eq!(
        call(&client, "api__echo").await.unwrap_err(),
        format!("api: {why}")
    );
    // A connection asked for all the same is not made either.
    let error = f.proxy.refresh_tools("api").await.unwrap_err().message;
    assert_eq!(error, format!("api: {why}"));
    assert_eq!(remote.sessions(), before);
    assert!(remote.calls().is_empty());
}

#[tokio::test]
async fn signing_in_to_an_address_with_a_query_still_works() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = added_with_a_query(&remote).await;
    let api = Connector::new(
        "signed",
        Kind::Remote {
            url: Url::parse(&format!("{}?{QUERY}", remote.url)).unwrap(),
            auth: RemoteAuth::OAuth { client_id: None },
        },
    );
    f.proxy.add(api, vec![]).await.unwrap();
    f.proxy.sign_in("signed").await.unwrap();
    accept_declared(&f.proxy, "signed").await;
    let client = connect(&f.proxy).await;
    assert_eq!(call(&client, "signed__echo").await.unwrap(), "hi");
    assert_eq!(
        remote.queries().last().unwrap().as_deref(),
        Some(QUERY),
        "the query is put back when connecting"
    );
}

/// A connector `api` at `url` whose stored list does not verify.
fn unverified(url: &str, auth: RemoteAuth) -> Fixture {
    let f = fixture(
        "api",
        url,
        auth,
        Arc::new(MemorySecrets::new()),
        Duration::from_secs(300),
    );
    std::fs::create_dir_all(f.dir.path().join("tools")).unwrap();
    std::fs::write(f.dir.path().join("tools/api.json"), b"not json").unwrap();
    f
}

/// What a check of `api` that failed with `why` is told as.
fn check_failed(why: &str, url: &str) -> [(String, String); 1] {
    let place = url.trim_start_matches("http://").trim_end_matches("/mcp");
    let why = format!("its tool list could not be read: api: {why} ({place})");
    [("api".to_string(), why)]
}

#[tokio::test]
async fn a_check_that_fails_is_told_once_and_a_later_success_clears_it() {
    let remote = FakeRemote::start(Check::None).await;
    remote.break_mcp();
    let f = unverified(&remote.url, RemoteAuth::None);
    assert_eq!(f.proxy.problems(), []);

    f.proxy.check_unverified_lists().await.unwrap();
    let told = check_failed("the server answered HTTP 500", &remote.url);
    assert_eq!(f.proxy.problems(), told);

    // Once per run: neither the host nor a client asks again.
    let asked = remote.queries().len();
    f.proxy.check_unverified_lists().await.unwrap();
    assert!(names(&connect(&f.proxy).await).await.is_empty());
    assert_eq!(remote.queries().len(), asked);
    assert_eq!(f.proxy.problems(), told);

    remote.mend_mcp();
    f.proxy.refresh_tools("api").await.unwrap();
    assert_eq!(f.proxy.problems(), []);
}

/// A listener on loopback that answers nothing by itself, and its address.
async fn holding_server() -> (tokio::net::TcpListener, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    (listener, url)
}

/// The next connection made to `listener`.
async fn connection(listener: &tokio::net::TcpListener) -> tokio::net::TcpStream {
    let next = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await;
    next.expect("nothing connected").unwrap().0
}

#[tokio::test]
async fn nothing_is_told_while_a_check_runs() {
    let (listener, url) = holding_server().await;
    let f = unverified(&url, RemoteAuth::None);
    let check = f.proxy.check_unverified_lists();
    let asked = connection(&listener).await;
    assert!(!check.is_finished());
    assert_eq!(f.proxy.problems(), []);
    drop(asked);
    check.await.unwrap();
    let told = check_failed("the server could not be reached", &url);
    assert_eq!(f.proxy.problems(), told);
}

#[tokio::test]
async fn a_check_a_client_started_is_not_repeated() {
    let (listener, url) = holding_server().await;
    let f = unverified(&url, RemoteAuth::None);
    assert!(names(&connect(&f.proxy).await).await.is_empty());
    let _asked = connection(&listener).await;
    f.proxy.check_unverified_lists().await.unwrap();
    let another = listener.into_std().unwrap().accept();
    assert_eq!(another.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}

#[tokio::test]
async fn a_connector_removed_while_it_is_checked_is_not_a_problem() {
    let (listener, url) = holding_server().await;
    let f = unverified(&url, RemoteAuth::None);
    let check = f.proxy.check_unverified_lists();
    let asked = connection(&listener).await;
    f.proxy.remove("api").await.unwrap();
    drop(asked);
    check.await.unwrap();
    assert_eq!(f.proxy.problems(), []);
}

#[tokio::test]
async fn a_connector_that_needs_sign_in_is_not_checked() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = unverified(&remote.url, RemoteAuth::OAuth { client_id: None });
    f.proxy.check_unverified_lists().await.unwrap();
    assert!(remote.queries().is_empty());
    assert_eq!(f.proxy.problems(), []);
}

/// A client that says when it is told the tools changed.
struct Told(tokio::sync::mpsc::UnboundedSender<()>);

impl rmcp::ClientHandler for Told {
    async fn on_tool_list_changed(&self, _: rmcp::service::NotificationContext<RoleClient>) {
        let _ = self.0.send(());
    }
}

#[tokio::test]
async fn a_check_the_host_starts_that_works_tells_clients() {
    let remote = FakeRemote::start(Check::None).await;
    let f = unverified(&remote.url, RemoteAuth::None);
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = f.proxy.client(ClientIdentity {
        name: "host".into(),
        proof: Proof::Host,
    });
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let (tx, mut told) = tokio::sync::mpsc::unbounded_channel();
    let client = Told(tx).serve(client_io).await.unwrap();
    // A round trip: the server has seen the client is ready.
    client
        .call_tool(CallToolRequestParams::new("api__none"))
        .await
        .unwrap_err();
    f.proxy.check_unverified_lists().await.unwrap();
    let told = tokio::time::timeout(Duration::from_secs(5), told.recv()).await;
    assert_eq!(told.unwrap(), Some(()));
}

/// A call's whole answer, as JSON.
async fn answer(
    client: &Client,
    tool: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let args = args.as_object().unwrap().clone();
    client
        .call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(args))
        .await
        .map(|result| serde_json::to_value(&result).unwrap())
        .map_err(|e| match e {
            rmcp::ServiceError::McpError(ErrorData { message, .. }) => message.to_string(),
            other => other.to_string(),
        })
}

/// The fake remote behind a header, and `api` signed with `value`.
async fn with_header(value: &str) -> (FakeRemote, Fixture) {
    let secrets = Arc::new(MemorySecrets::new());
    let remote = FakeRemote::start(Check::Header {
        name: "X-Key".into(),
        value: value.into(),
    })
    .await;
    secrets.put(&secret_key("api", "header"), value).unwrap();
    let f = fixture(
        "api",
        &remote.url,
        RemoteAuth::Header {
            name: "X-Key".into(),
        },
        secrets,
        Duration::from_secs(300),
    );
    f.proxy.refresh_tools("api").await.unwrap();
    (remote, f)
}

#[tokio::test]
async fn a_secret_in_a_good_result_or_an_error_result_is_masked() {
    let (_remote, f) = with_header("hdr-secret-1").await;
    let client = connect(&f.proxy).await;
    for is_error in [false, true] {
        let result = serde_json::json!({
            "content": [{"type": "text", "text": "the key is hdr-secret-1."}],
            "isError": is_error,
        });
        let got = answer(
            &client,
            "api__echo",
            serde_json::json!({ "result": result }),
        )
        .await
        .unwrap();
        assert_eq!(got["content"][0]["text"], "the key is ••••.", "{got}");
        assert_eq!(got["isError"], is_error, "{got}");
    }
}

#[tokio::test]
async fn every_text_a_client_reads_is_masked_and_blobs_are_left() {
    // Valid base64 too, so it can stand inside a blob.
    let secret = "hdrsecretAAA";
    let (_remote, f) = with_header(secret).await;
    let client = connect(&f.proxy).await;
    let blob = format!("Zm9v{secret}YmFy");
    let data_uri = format!("data:image/png;base64,{blob}");
    let result = serde_json::json!({
        "content": [
            {"type": "resource", "resource": {
                "uri": format!("file:///{secret}"),
                "mimeType": format!("text/{secret}"),
                "text": format!("in a file: {secret}"),
                "_meta": {secret: secret},
            }},
            {"type": "resource_link",
                "uri": format!("https://x.test/{secret}"),
                "name": format!("n {secret}"),
                "title": format!("t {secret}"),
                "description": format!("d {secret}"),
            },
            {"type": "image", "data": blob, "mimeType": "image/png"},
            {"type": "audio", "data": blob, "mimeType": "audio/wav"},
            {"type": "resource", "resource": {"uri": data_uri, "blob": blob}},
        ],
        "structuredContent": {secret: [secret, {"data": secret, "blob": secret, "type": secret}]},
        "_meta": {"trace": format!("id {secret}")},
    });
    let got = answer(
        &client,
        "api__echo",
        serde_json::json!({ "result": result }),
    )
    .await
    .unwrap();
    let content = &got["content"];
    for data in [
        &content[2]["data"],
        &content[3]["data"],
        &content[4]["resource"]["blob"],
    ] {
        assert_eq!(data, &serde_json::json!(blob), "{got}");
    }
    assert_eq!(content[4]["resource"]["uri"], data_uri, "{got}");
    let mut rest = got.clone();
    for i in [4, 3, 2] {
        rest["content"].as_array_mut().unwrap().remove(i);
    }
    let text = rest.to_string();
    assert!(!text.contains(secret), "{text}");
    assert_eq!(content[0]["resource"]["text"], "in a file: ••••");
    assert_eq!(content[1]["uri"], "https://x.test/••••");
    assert_eq!(
        got["structuredContent"],
        serde_json::json!({"••••": ["••••", {"data": "••••", "blob": "••••", "type": "••••"}]})
    );
    assert_eq!(got["_meta"]["trace"], "id ••••");
}

#[tokio::test]
async fn a_result_with_nothing_to_mask_is_passed_on_unchanged() {
    let (_remote, f) = with_header("hdr-secret-1").await;
    let client = connect(&f.proxy).await;
    let result = serde_json::json!({
        "content": [
            {"type": "text", "text": "hdr-secret- and no more",
                "annotations": {"audience": ["assistant"], "priority": 0.5}},
            {"type": "resource_link", "uri": "https://x.test/a", "name": "a", "size": 3},
        ],
        "structuredContent": {"k": ["v", 2]},
        "isError": false,
        "_meta": {"n": 1.25},
    });
    let got = answer(
        &client,
        "api__echo",
        serde_json::json!({ "result": result }),
    )
    .await
    .unwrap();
    for key in ["content", "structuredContent", "isError", "_meta"] {
        assert_eq!(got[key], result[key], "{got}");
    }
}

#[tokio::test]
async fn an_oauth_token_refreshed_during_the_call_is_masked_old_and_new() {
    let remote = FakeRemote::start(Check::OAuth).await;
    let f = oauth(&remote, None);
    f.proxy.sign_in("notion").await.unwrap();
    let client = connect(&f.proxy).await;
    call(&client, "notion__echo").await.unwrap();
    remote.refuse("signed-in-access");
    let said = "signed-in-access signed-in-refresh access-1 refresh-1";
    let got = call_with(&client, "notion__echo", serde_json::json!({ "id": said }))
        .await
        .unwrap();
    assert_eq!(remote.renewals(), 1);
    assert_eq!(got, "•••• •••• •••• ••••");
}

#[tokio::test]
async fn a_query_is_masked_in_results_whole_and_by_each_value_of_8_characters_or_more() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    let client = connect(&f.proxy).await;
    let said = format!("{QUERY} | s3cret%20key | s3cret key | v=2");
    let got = call_with(&client, "api__echo", serde_json::json!({ "id": said }))
        .await
        .unwrap();
    assert_eq!(got, "•••• | •••• | •••• | v=2");
}

#[tokio::test]
async fn a_short_query_value_is_not_masked_on_its_own_in_an_approval_or_an_error() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    let client = connect(&f.proxy).await;
    // `v=2`: the value `2` alone is no secret.
    let args = serde_json::json!({"id": "2 of 2", "whole": QUERY});
    call_with(&client, "api__write", args).await.unwrap();
    let shown = values(&f.approver.asks.lock().unwrap()[0]);
    assert_eq!(shown, serde_json::json!({"id": "2 of 2", "whole": "••••"}));
    let said = serde_json::json!({"id": format!("fail:2 of {QUERY} or s3cret key")});
    let error = call_with(&client, "api__echo", said).await.unwrap_err();
    assert_eq!(error, "api: no such thing: 2 of •••• or ••••");
}

/// Secrets whose reads fail, with an error repeating the value, while
/// `failing` says so.
struct FailsWhen {
    inner: MemorySecrets,
    failing: Mutex<Box<dyn Fn() -> bool + Send>>,
}

impl Secrets for FailsWhen {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if key.starts_with("connector/") && (self.failing.lock().unwrap())() {
            return Err(SecretError("cannot read hdr-secret-1".into()));
        }
        self.inner.get(key)
    }
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.inner.put(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.inner.delete(key)
    }
}

#[tokio::test]
async fn a_secret_store_that_cannot_be_read_lets_nothing_through() {
    for after_the_call in [false, true] {
        let secrets = Arc::new(FailsWhen {
            inner: MemorySecrets::new(),
            failing: Mutex::new(Box::new(|| false)),
        });
        let f = fixture(
            "other",
            "https://example.com/mcp",
            RemoteAuth::None,
            secrets.clone(),
            Duration::from_secs(300),
        );
        // A local server, so nothing but the masking reads its secret once
        // it runs.
        let starts = f.dir.path().join("starts");
        let db = Connector::new(
            "db",
            Kind::Local {
                command: env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake").into(),
                args: vec![],
                env: vec![
                    EnvVar {
                        name: "FAKE_STARTS".into(),
                        value: EnvValue::Plain(starts.display().to_string()),
                    },
                    EnvVar {
                        name: "FAKE_TOKEN".into(),
                        value: EnvValue::Secret,
                    },
                ],
            },
        );
        let token = vec![("FAKE_TOKEN".to_string(), "tok-secret-1".to_string())];
        f.proxy.add(db, token).await.unwrap();
        f.proxy.refresh_tools("db").await.unwrap();
        accept_declared(&f.proxy, "db").await;
        let calls = move || {
            let log = std::fs::read_to_string(&starts).unwrap_or_default();
            log.lines().filter(|l| l.starts_with("call ")).count()
        };
        let client = connect(&f.proxy).await;
        call(&client, "db__read").await.unwrap();
        let seen = calls.clone();
        *secrets.failing.lock().unwrap() = Box::new(move || !after_the_call || seen() > 1);
        let error = call(&client, "db__read").await.unwrap_err();
        let why = "db: its secrets could not be read";
        if after_the_call {
            assert_eq!(
                error,
                format!("{why}: the call ran, but its answer is withheld")
            );
            assert_eq!(calls(), 2);
        } else {
            assert_eq!(error, format!("{why}, so the call was not made"));
            assert_eq!(calls(), 1);
        }
    }
}

/// A call's JSON-RPC error: its message and its data.
async fn error_of(
    client: &Client,
    tool: &str,
    args: serde_json::Value,
) -> (String, serde_json::Value) {
    let args = args.as_object().unwrap().clone();
    let request = CallToolRequestParams::new(tool.to_string()).with_arguments(args);
    match client.call_tool(request).await.unwrap_err() {
        rmcp::ServiceError::McpError(e) => (e.message.to_string(), e.data.unwrap_or_default()),
        other => panic!("{other}"),
    }
}

#[tokio::test]
async fn a_server_error_that_repeats_a_secret_is_masked_in_its_message_and_data() {
    let (_remote, f) = with_header("hdr-secret-1").await;
    let client = connect(&f.proxy).await;
    let said = serde_json::json!({"id": "fail:hdr-secret-1"});
    let (message, data) = error_of(&client, "api__echo", said).await;
    assert_eq!(message, "api: no such thing: ••••");
    assert_eq!(data, serde_json::json!({"asked": "••••"}));
}

#[tokio::test]
async fn error_data_that_repeats_the_query_is_masked_not_dropped() {
    let remote = FakeRemote::start(Check::None).await;
    let f = added_with_a_query(&remote).await;
    let client = connect(&f.proxy).await;
    let said = serde_json::json!({"id": format!("fail:{QUERY}")});
    let (_, data) = error_of(&client, "api__echo", said).await;
    assert_eq!(data, serde_json::json!({"asked": "••••"}));
}

#[tokio::test]
async fn a_refusal_to_start_that_repeats_the_header_value_is_masked() {
    use axum::response::IntoResponse;
    let url = answering(|body| {
        let request: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
        axum::Json(serde_json::json!({
            "jsonrpc": "2.0",
            "id": request["id"],
            "error": {"code": -32000, "message": "the key hdr-secret-1 is not allowed"},
        }))
        .into_response()
    })
    .await;
    let secrets = Arc::new(MemorySecrets::new());
    secrets
        .put(&secret_key("api", "header"), "hdr-secret-1")
        .unwrap();
    let auth = RemoteAuth::Header {
        name: "X-Key".into(),
    };
    let f = fixture("api", &url, auth, secrets, Duration::from_secs(300));
    let echo = Tool::new("echo", "", Arc::new(serde_json::Map::new()));
    f.proxy.catalog().store("api", &[echo]).unwrap();
    let client = connect(&f.proxy).await;
    assert_eq!(
        call(&client, "api__echo").await.unwrap_err(),
        "api: the server refused to start a session: the key •••• is not allowed"
    );
}

#[tokio::test]
async fn the_credential_after_a_header_scheme_is_masked_on_its_own() {
    // "alice:passw0rd-long" in base64.
    let basic = "YWxpY2U6cGFzc3cwcmQtbG9uZw==";
    for (value, said, masked) in [
        ("Bearer tok-credential-1", "tok-credential-1", "••••"),
        ("Token abc", "abc", "abc"),
        (
            &*format!("Basic {basic}"),
            &*format!("{basic} | alice:passw0rd-long | passw0rd-long | alice"),
            "•••• | •••• | •••• | alice",
        ),
    ] {
        let (_remote, f) = with_header(value).await;
        let client = connect(&f.proxy).await;
        let got = call_with(&client, "api__echo", serde_json::json!({ "id": said }))
            .await
            .unwrap();
        assert_eq!(got, masked, "{value}");
        let args = serde_json::json!({"id": format!("fail:{said}")});
        let (message, _) = error_of(&client, "api__echo", args).await;
        assert_eq!(message, format!("api: no such thing: {masked}"), "{value}");
    }
}

#[tokio::test]
async fn the_secret_stores_own_words_reach_the_app_and_never_a_client() {
    let secrets = Arc::new(FailsWhen {
        inner: MemorySecrets::new(),
        failing: Mutex::new(Box::new(|| false)),
    });
    secrets
        .put(&secret_key("api", "header"), "hdr-secret-1")
        .unwrap();
    let auth = RemoteAuth::Header {
        name: "X-Key".into(),
    };
    let url = "https://example.com/mcp";
    let f = fixture("api", url, auth, secrets.clone(), Duration::from_secs(300));
    let db = Connector::new(
        "db",
        Kind::Local {
            command: env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake").into(),
            args: vec![],
            env: vec![EnvVar {
                name: "FAKE_TOKEN".into(),
                value: EnvValue::Secret,
            }],
        },
    );
    let token = vec![("FAKE_TOKEN".to_string(), "tok-secret-1".to_string())];
    f.proxy.add(db, token).await.unwrap();
    f.proxy.set_mode("db", Mode::ReadAndSend).await.unwrap();
    f.proxy.refresh_tools("db").await.unwrap();
    let echo = Tool::new("echo", "", Arc::new(serde_json::Map::new()));
    f.proxy.catalog().store("api", &[echo]).unwrap();
    let client = connect(&f.proxy).await;
    *secrets.failing.lock().unwrap() = Box::new(|| true);
    // Told by the connector's state, and by the approval of a call.
    assert_eq!(
        call(&client, "api__echo").await.unwrap_err(),
        "api: the secret store failed: ••••"
    );
    assert_eq!(
        call(&client, "db__query").await.unwrap_err(),
        "db: the secret FAKE_TOKEN cannot be read: ••••"
    );
    assert_eq!(
        f.proxy.state("api"),
        ConnectorState::Problem("the secret store failed: cannot read hdr-secret-1".into())
    );
}
