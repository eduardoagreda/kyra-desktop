//! What a server says when it fails never carries its connector's secrets,
//! whether it is kept as a problem or returned to the host.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[path = "support/fake_remote.rs"]
mod fake_remote;

use fake_remote::{Check, FakeRemote};
use futures::future::BoxFuture;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use url::Url;

const TOKEN: &str = "tok-s3cret-0001";

struct Refusing;

impl Approver for Refusing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Refuse })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// A browser that follows the authorize URL, as a person who agrees would.
fn following() -> Browser {
    Arc::new(|url: &Url| {
        let url = url.clone();
        tokio::spawn(async move { reqwest::get(url).await });
        Ok(())
    })
}

fn proxy(dir: &Path, secrets: Arc<MemorySecrets>, browser: Browser) -> Arc<Proxy> {
    let host = Host {
        secrets,
        approver: Arc::new(Refusing),
        browser,
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let options = ProxyOptions {
        start_timeout: Duration::from_secs(5),
        ..ProxyOptions::default()
    };
    Proxy::start(host, options).unwrap().0
}

/// Local connector `db` running the fake with the secret `FAKE_TOKEN`; what
/// its `tools/list` does is told by the file `about`, and `plain` is added.
fn local(dir: &Path, plain: &[(&str, &str)]) -> Connector {
    let about = dir.join("about").display().to_string();
    let mut env: Vec<EnvVar> = plain
        .iter()
        .chain(&[("FAKE_ABOUT", about.as_str())])
        .map(|(name, value)| EnvVar {
            name: (*name).into(),
            value: EnvValue::Plain((*value).into()),
        })
        .collect();
    env.push(EnvVar {
        name: "FAKE_TOKEN".into(),
        value: EnvValue::Secret,
    });
    Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
            args: vec![],
            env,
        },
    )
}

fn token(value: &str) -> Vec<(String, String)> {
    vec![("FAKE_TOKEN".into(), value.into())]
}

/// A directory whose server fails every listing saying `said`, and a proxy
/// with no connectors.
fn failing(said: &str) -> (tempfile::TempDir, Arc<Proxy>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("about"), format!("fail:{said}")).unwrap();
    let proxy = proxy(
        dir.path(),
        Arc::new(MemorySecrets::new()),
        Arc::new(|_| Ok(())),
    );
    (dir, proxy)
}

fn told(proxy: &Proxy) -> String {
    format!("{:?}", proxy.problems())
}

/// That `text` still says what the server did, with `secret` masked in it.
fn masked(text: &str, secret: &str) {
    assert!(!text.contains(secret), "{text}");
    assert!(text.contains("bad token ••••"), "{text}");
}

#[tokio::test]
async fn a_failed_first_listing_is_told_without_the_secret() {
    let (dir, proxy) = failing("bad token $FAKE_TOKEN");
    proxy
        .add(local(dir.path(), &[]), token(TOKEN))
        .await
        .unwrap();
    masked(&told(&proxy), TOKEN);
}

#[tokio::test]
async fn a_failed_listing_after_confirm_is_told_without_the_secret() {
    let (dir, proxy) = failing("bad token $FAKE_TOKEN");
    proxy
        .add_waiting(local(dir.path(), &[]), token(TOKEN))
        .await
        .unwrap();
    let review = proxy.review("db").await.unwrap();
    proxy.confirm("db", &review.fingerprint).await.unwrap();
    masked(&told(&proxy), TOKEN);
}

#[tokio::test]
async fn a_failed_refresh_returns_an_error_without_the_secret() {
    let (dir, proxy) = failing("bad token $FAKE_TOKEN");
    proxy
        .add(local(dir.path(), &[]), token(TOKEN))
        .await
        .unwrap();
    let error = proxy.refresh_tools("db").await.unwrap_err();
    masked(&error.message, TOKEN);
    // Its data too.
    assert!(!format!("{error:?}").contains(TOKEN), "{error:?}");
    assert!(!error.to_string().contains(TOKEN), "{error}");
}

#[tokio::test]
async fn a_failed_listing_of_an_unverified_list_is_told_without_the_secret() {
    let (dir, proxy) = failing("not now");
    proxy
        .add(local(dir.path(), &[]), token(TOKEN))
        .await
        .unwrap();
    std::fs::write(dir.path().join("about"), "fail:bad token $FAKE_TOKEN").unwrap();
    std::fs::create_dir_all(dir.path().join("tools")).unwrap();
    std::fs::write(dir.path().join("tools/db.json"), "changed\n[]").unwrap();
    proxy.check_unverified_lists().await.unwrap();
    // The new reason takes the place of the first listing's.
    masked(&told(&proxy), TOKEN);
}

#[tokio::test]
async fn a_refused_start_is_told_without_the_secret() {
    let (dir, proxy) = failing("");
    let connector = local(dir.path(), &[("FAKE_REFUSE", "bad token $FAKE_TOKEN")]);
    proxy.add(connector, token(TOKEN)).await.unwrap();
    masked(&told(&proxy), TOKEN);
    let state = format!("{:?}", proxy.state("db"));
    masked(&state, TOKEN);
}

#[tokio::test]
async fn a_secret_shorter_than_8_characters_is_left_in_a_listing_error() {
    let (dir, proxy) = failing("bad token $FAKE_TOKEN");
    proxy
        .add(local(dir.path(), &[]), token("tok-001"))
        .await
        .unwrap();
    let error = proxy.refresh_tools("db").await.unwrap_err();
    assert_eq!(error.message, "db: bad token tok-001");
}

#[tokio::test]
async fn an_error_with_no_secret_in_it_reaches_the_host_as_said() {
    let (dir, proxy) = failing("the database is in maintenance until noon");
    proxy
        .add(local(dir.path(), &[]), token(TOKEN))
        .await
        .unwrap();
    let said = "db: the database is in maintenance until noon";
    assert_eq!(proxy.refresh_tools("db").await.unwrap_err().message, said);
    assert!(told(&proxy).contains(said), "{}", told(&proxy));
}

/// Remote connector `api` at `url`, signing in as `auth` says.
fn remote(url: &str, auth: RemoteAuth) -> Connector {
    let url = Url::parse(url).unwrap();
    Connector::new("api", Kind::Remote { url, auth })
}

#[tokio::test]
async fn a_remote_listing_error_is_told_without_its_header_or_query() {
    let server = FakeRemote::start(Check::None).await;
    server.fail_lists("bad token s3cret-header-01 and s3cret-query-01");
    let dir = tempfile::tempdir().unwrap();
    let proxy = proxy(dir.path(), Arc::new(MemorySecrets::new()), following());
    let auth = RemoteAuth::Header {
        name: "Authorization".into(),
    };
    let url = format!("{}?key=s3cret-query-01", server.url);
    let header = vec![("header".into(), "Bearer s3cret-header-01".into())];
    proxy.add(remote(&url, auth), header).await.unwrap();
    let error = proxy.refresh_tools("api").await.unwrap_err().to_string();
    for text in [told(&proxy), error] {
        assert!(!text.contains("s3cret"), "{text}");
        assert!(text.contains("bad token •••• and ••••"), "{text}");
    }
}

#[tokio::test]
async fn a_failed_listing_after_sign_in_is_told_without_the_tokens() {
    let server = FakeRemote::start(Check::OAuth).await;
    server.fail_lists("bad token $ISSUED");
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::new());
    let mut settings = Settings::default();
    let auth = RemoteAuth::OAuth { client_id: None };
    settings.add(remote(&server.url, auth)).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    let proxy = proxy(dir.path(), secrets, following());
    proxy.sign_in("api").await.unwrap();
    let told = told(&proxy);
    assert!(told.contains("after signing in"), "{told}");
    for token in server.issued() {
        assert!(!told.contains(&token), "{told}");
    }
    assert!(told.contains("bad token ••••"), "{told}");
}

#[tokio::test]
async fn a_refused_sign_in_does_not_repeat_the_query() {
    let server = FakeRemote::start(Check::OAuth).await;
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(MemorySecrets::new());
    let mut settings = Settings::default();
    let auth = RemoteAuth::OAuth { client_id: None };
    let url = format!("{}?key=s3cret-query-01", server.url);
    settings.add(remote(&url, auth)).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    // The server sends the browser back with the query as its error code.
    let browser: Browser = Arc::new(|url: &Url| {
        let of = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
                .unwrap()
        };
        let mut back = Url::parse(&of("redirect_uri")).unwrap();
        back.query_pairs_mut()
            .append_pair("state", &of("state"))
            .append_pair("error", "s3cret-query-01");
        tokio::spawn(async move { reqwest::get(back).await });
        Ok(())
    });
    let proxy = proxy(dir.path(), secrets, browser);
    let error = proxy.sign_in("api").await.unwrap_err().to_string();
    assert_eq!(
        error,
        "api: the sign-in failed: the server refused the sign-in (••••)"
    );
}
