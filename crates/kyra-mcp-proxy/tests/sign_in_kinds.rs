//! Why a sign-in failed, told by its kind and never by what the server said.

use std::sync::Arc;
use std::time::Duration;

#[path = "support/fake_remote.rs"]
mod fake_remote;

use fake_remote::{Check, FakeRemote};
use futures::future::BoxFuture;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ConnectorState, ProblemKind, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use url::Url;

/// What the fake server says that the host must never be told.
const SAID: &str = "s3cret-said-by-the-server";

struct Refusing;

impl Approver for Refusing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Refuse })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

fn follow(url: Url) {
    tokio::spawn(async move { reqwest::get(url).await });
}

/// A browser of a person who agrees.
fn agreeing() -> Browser {
    Arc::new(|url: &Url| {
        follow(url.clone());
        Ok(())
    })
}

/// A browser the server sends straight back with the error `code`.
fn sent_back_with(code: &'static str) -> Browser {
    Arc::new(move |url: &Url| {
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        let mut back = Url::parse(&query["redirect_uri"]).unwrap();
        back.query_pairs_mut()
            .append_pair("error", code)
            .append_pair("error_description", SAID)
            .append_pair("state", &query["state"]);
        follow(back);
        Ok(())
    })
}

/// Signs the OAuth connector at `url` in, which must fail with `kind`, leave
/// the sign-in as it was and not repeat the server.
async fn fails_at(url: &str, browser: Browser, kind: ProblemKind) {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::new());
    let mut settings = Settings::default();
    let url = Url::parse(url).unwrap();
    let auth = RemoteAuth::OAuth { client_id: None };
    let api = Connector::new("api", Kind::Remote { url, auth });
    settings.add(api).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(Refusing),
        browser,
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let options = ProxyOptions {
        start_timeout: Duration::from_secs(2),
        ..ProxyOptions::default()
    };
    let proxy = Proxy::start(host, options).unwrap().0;

    let signing = tokio::time::timeout(Duration::from_secs(5), proxy.sign_in_kinded("api"));
    let failed = signing.await.expect("the sign-in hangs").unwrap_err();

    assert_eq!(failed.kind, kind, "{failed}");
    let told = failed.to_string();
    assert!(!told.contains(SAID), "{told}");
    let stored = secrets.get(&secret_key("api", "oauth")).unwrap();
    assert_eq!(stored, None);
    assert_eq!(proxy.state("api"), ConnectorState::NeedsSignIn);
}

async fn fails(server: &FakeRemote, browser: Browser, kind: ProblemKind) {
    fails_at(&server.url, browser, kind).await;
}

/// An address on this computer where nothing listens: a port no test can be
/// given, unlike one just let go, which another test may take meanwhile.
fn nothing_there() -> String {
    "http://127.0.0.1:1/mcp".to_string()
}

fn oauth_error(code: &str) -> String {
    format!(r#"{{"error":"{code}","error_description":"{SAID}"}}"#)
}

#[tokio::test]
async fn an_authorization_the_server_denies_is_refused_credentials() {
    let server = FakeRemote::start(Check::OAuth).await;
    let browser = sent_back_with("access_denied");
    fails(&server, browser, ProblemKind::CredentialsRefused).await;
}

#[tokio::test]
async fn a_token_refused_with_an_oauth_error_is_refused_credentials() {
    for code in ["invalid_grant", "invalid_client"] {
        let server = FakeRemote::start(Check::OAuth).await;
        server.answer_token(400, &oauth_error(code));
        fails(&server, agreeing(), ProblemKind::CredentialsRefused).await;
    }
}

#[tokio::test]
async fn a_registration_answered_401_or_403_is_refused_credentials() {
    for status in [401, 403] {
        let server = FakeRemote::start(Check::OAuth).await;
        server.answer_registration(status, SAID);
        fails(&server, agreeing(), ProblemKind::CredentialsRefused).await;
    }
}

#[tokio::test]
async fn a_server_nothing_listens_at_is_unreachable() {
    let kind = ProblemKind::ServerUnreachable;
    fails_at(&nothing_there(), agreeing(), kind).await;
}

#[tokio::test]
async fn a_token_endpoint_nothing_listens_at_is_unreachable() {
    let server = FakeRemote::start(Check::OAuth).await;
    server.token_at(&nothing_there());
    fails(&server, agreeing(), ProblemKind::ServerUnreachable).await;
}

#[tokio::test]
async fn a_server_that_never_answers_did_not_answer() {
    let server = FakeRemote::start(Check::OAuth).await;
    server.stall_discovery();
    fails(&server, agreeing(), ProblemKind::ServerDidNotAnswer).await;
}

#[tokio::test]
async fn an_answer_without_a_token_is_a_failed_token_exchange() {
    let other = oauth_error("invalid_request");
    let not_a_token = format!(r#"{{"said":"{SAID}"}}"#);
    for (status, body) in [(400, &other), (200, &not_a_token), (500, &not_a_token)] {
        let server = FakeRemote::start(Check::OAuth).await;
        server.answer_token(status, body);
        fails(&server, agreeing(), ProblemKind::TokenExchangeFailed).await;
    }
}

#[tokio::test]
async fn a_browser_that_does_not_open_is_told_apart() {
    let server = FakeRemote::start(Check::OAuth).await;
    let browser: Browser = Arc::new(|_: &Url| Err("no browser here".into()));
    fails(&server, browser, ProblemKind::BrowserNotOpened).await;
}

#[tokio::test]
async fn any_other_outcome_is_still_a_failed_sign_in() {
    let server = FakeRemote::start(Check::OAuth).await;
    let browser = sent_back_with("server_error");
    fails(&server, browser, ProblemKind::SignInFailed).await;
}
