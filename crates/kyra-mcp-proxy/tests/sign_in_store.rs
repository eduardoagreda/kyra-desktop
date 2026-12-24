//! A sign-in whose secret store fails: what the host is told.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[path = "support/fake_remote.rs"]
mod fake_remote;

use fake_remote::{Check, FakeRemote};
use futures::future::BoxFuture;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{ProblemKind, Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use url::Url;

struct Refusing;

impl Approver for Refusing {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Refuse })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

/// A store whose reads or writes of a sign-in can be made to fail.
#[derive(Default)]
struct Failing {
    inner: MemorySecrets,
    gets: AtomicBool,
    puts: AtomicBool,
}

impl Secrets for Failing {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if self.gets.load(Ordering::SeqCst) && key.ends_with("oauth") {
            return Err(SecretError("the store is locked".into()));
        }
        self.inner.get(key)
    }
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        if self.puts.load(Ordering::SeqCst) && key.ends_with("oauth") {
            return Err(SecretError("the store is full".into()));
        }
        self.inner.put(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.inner.delete(key)
    }
}

type Browser = Arc<dyn Fn(&Url) -> Result<(), String> + Send + Sync>;

/// A proxy over `secrets` with the OAuth connector `api` at `server`.
fn start(
    server: &FakeRemote,
    secrets: Arc<Failing>,
    browser: Browser,
) -> (tempfile::TempDir, Arc<Proxy>) {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = Settings::default();
    let url = Url::parse(&server.url).unwrap();
    let auth = RemoteAuth::OAuth { client_id: None };
    let api = Connector::new("api", Kind::Remote { url, auth });
    settings.add(api).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    let host = Host {
        secrets,
        approver: Arc::new(Refusing),
        browser,
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let proxy = Proxy::start(host, ProxyOptions::default()).unwrap().0;
    (dir, proxy)
}

fn follow(url: Url) {
    tokio::spawn(async move { reqwest::get(url).await });
}

#[tokio::test]
async fn a_store_that_does_not_save_the_sign_in_is_a_secret_store_failure() {
    let server = FakeRemote::start(Check::OAuth).await;
    let secrets = Arc::new(Failing::default());
    secrets.puts.store(true, Ordering::SeqCst);
    let browser = Arc::new(|url: &Url| {
        follow(url.clone());
        Ok(())
    });
    let (_dir, proxy) = start(&server, secrets, browser);
    let failed = proxy.sign_in_kinded("api").await.unwrap_err();
    assert_eq!(failed.kind, ProblemKind::SecretStore, "{failed}");
}

#[tokio::test]
async fn with_the_secrets_unreadable_the_servers_reason_is_withheld() {
    let server = FakeRemote::start(Check::OAuth).await;
    let secrets = Arc::new(Failing::default());
    let store = Arc::clone(&secrets);
    // The store locks while the person is at the browser, which comes back
    // with a reason of the server's.
    let browser = Arc::new(move |url: &Url| {
        store.gets.store(true, Ordering::SeqCst);
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        let mut back = Url::parse(&query["redirect_uri"]).unwrap();
        back.query_pairs_mut()
            .append_pair("error", "said-by-the-server")
            .append_pair("state", &query["state"]);
        follow(back);
        Ok(())
    });
    let (_dir, proxy) = start(&server, secrets, browser);
    let failed = proxy.sign_in_kinded("api").await.unwrap_err();
    let told = failed.to_string();
    assert!(!told.contains("said-by-the-server"), "{told}");
    assert!(told.contains("withheld"), "{told}");
    assert_eq!(failed.kind, ProblemKind::SignInFailed);
}

#[tokio::test]
async fn with_the_secrets_unreadable_the_kind_is_still_told() {
    let server = FakeRemote::start(Check::OAuth).await;
    let secrets = Arc::new(Failing::default());
    let store = Arc::clone(&secrets);
    let browser = Arc::new(move |url: &Url| {
        store.gets.store(true, Ordering::SeqCst);
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        let mut back = Url::parse(&query["redirect_uri"]).unwrap();
        back.query_pairs_mut()
            .append_pair("error", "access_denied")
            .append_pair("state", &query["state"]);
        follow(back);
        Ok(())
    });
    let (_dir, proxy) = start(&server, secrets, browser);
    let signing = proxy.sign_in_kinded("api");
    let signing = tokio::time::timeout(std::time::Duration::from_secs(5), signing);
    let failed = signing.await.expect("the sign-in hangs").unwrap_err();
    let told = failed.to_string();
    assert!(told.contains("withheld"), "{told}");
    assert_eq!(failed.kind, ProblemKind::CredentialsRefused);
}
