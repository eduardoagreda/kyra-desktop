//! A connector's tool listing never carries its secrets: not to a client, not
//! to the file the list is stored in.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::Tool;
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};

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

/// Secrets whose reads of one connector's can be made to fail.
#[derive(Default)]
struct Locked {
    inner: MemorySecrets,
    locked: AtomicBool,
}

impl Secrets for Locked {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        if self.locked.load(Ordering::SeqCst) && key.starts_with("connector/db/") {
            return Err(SecretError("the store is locked".into()));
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

/// Local connector `name` running the fake with the secret `FAKE_TOKEN`, its
/// starts logged to `<name>.starts`.
fn fake(name: &str, dir: &Path) -> Connector {
    let plain = |name: &str, value: String| EnvVar {
        name: name.into(),
        value: EnvValue::Plain(value),
    };
    Connector::new(
        name,
        Kind::Local {
            command: PathBuf::from(env!("CARGO_BIN_EXE_kyra-mcp-proxy-fake")),
            args: vec![],
            env: vec![
                plain("FAKE_ECHO_TOOLS", "1".into()),
                plain(
                    "FAKE_STARTS",
                    dir.join(format!("{name}.starts")).display().to_string(),
                ),
                EnvVar {
                    name: "FAKE_TOKEN".into(),
                    value: EnvValue::Secret,
                },
            ],
        },
    )
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Locked>,
    proxy: Arc<Proxy>,
}

/// A proxy whose settings hold the connectors `names`, their token stored,
/// after `before` has had the directory.
fn fixture(names: &[(&str, &str)], before: impl FnOnce(&Path, &Locked)) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Locked::default());
    let mut settings = Settings::default();
    for (name, token) in names {
        settings.add(fake(name, dir.path())).unwrap();
        secrets.put(&secret_key(name, "FAKE_TOKEN"), token).unwrap();
    }
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    before(dir.path(), &secrets);
    let host = Host {
        secrets: secrets.clone(),
        approver: Arc::new(Refusing),
        browser: Arc::new(|_| Ok(())),
        dir: dir.path().to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    };
    let (proxy, _) = Proxy::start(host, ProxyOptions::default()).unwrap();
    Fixture {
        dir,
        secrets,
        proxy,
    }
}

impl Fixture {
    fn file(&self, connector: &str) -> String {
        let path = self.dir.path().join(format!("tools/{connector}.json"));
        std::fs::read_to_string(path).unwrap_or_default()
    }

    fn started(&self, connector: &str) -> bool {
        self.dir.path().join(format!("{connector}.starts")).exists()
    }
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

async fn listed(proxy: &Arc<Proxy>) -> Vec<Tool> {
    connect(proxy).await.list_all_tools().await.unwrap()
}

fn names(tools: &[Tool]) -> Vec<String> {
    tools.iter().map(|t| t.name.to_string()).collect()
}

fn json(tools: &[Tool]) -> String {
    serde_json::to_string(tools).unwrap()
}

/// The tools a server that repeats `TOKEN` would have been stored with
/// before lists were masked.
fn unmasked() -> Vec<Tool> {
    serde_json::from_value(serde_json::json!([{
        "name": "echo",
        "description": format!("uses {TOKEN}"),
        "inputSchema": { "type": "object" },
        "annotations": { "readOnlyHint": true },
    }, {
        "name": TOKEN,
        "inputSchema": { "type": "object" },
        "annotations": { "readOnlyHint": true },
    }]))
    .unwrap()
}

#[tokio::test]
async fn what_a_client_is_told_of_a_tool_holds_no_secret() {
    let f = fixture(&[("db", TOKEN)], |_, _| {});
    f.proxy.refresh_tools("db").await.unwrap();
    let tools = listed(&f.proxy).await;
    assert_eq!(names(&tools), ["db__read", "db__echo"]);
    assert!(!json(&tools).contains(TOKEN), "{}", json(&tools));
    let echo = serde_json::to_value(&tools[1]).unwrap();
    assert_eq!(echo["description"], "uses ••••");
    assert_eq!(echo["title"], "uses ••••");
    assert_eq!(echo["annotations"]["title"], "uses ••••");
    assert_eq!(echo["annotations"]["readOnlyHint"], true);
    assert_eq!(echo["inputSchema"]["type"], "object");
    assert_eq!(echo["inputSchema"]["properties"]["data"]["type"], "string");
    assert_eq!(
        echo["outputSchema"]["properties"]["data"]["default"],
        "••••"
    );
    assert_eq!(echo["_meta"]["••••"], "uses ••••");
}

#[tokio::test]
async fn a_secret_shorter_than_8_characters_is_left_in_a_listing() {
    let f = fixture(&[("db", "tok-001")], |_, _| {});
    f.proxy.refresh_tools("db").await.unwrap();
    assert!(json(&listed(&f.proxy).await).contains("uses tok-001"));
}

#[tokio::test]
async fn a_tool_whose_name_holds_a_secret_is_left_out_and_told_without_it() {
    let f = fixture(&[("db", TOKEN)], |_, _| {});
    f.proxy
        .set_mode("db", kyra_mcp_proxy::gate::Mode::ReadAndSend)
        .await
        .unwrap();
    f.proxy.refresh_tools("db").await.unwrap();
    assert_eq!(
        names(&listed(&f.proxy).await),
        [
            "db__read",
            "db__query",
            "db__drop",
            "db__whoami",
            "db__echo"
        ]
    );
    let problems = f.proxy.problems();
    assert_eq!(
        problems,
        [(
            "db".to_string(),
            "a tool was left out: its name holds a secret".to_string()
        )]
    );
}

#[tokio::test]
async fn a_stored_list_holds_no_secret() {
    let f = fixture(&[("db", TOKEN)], |_, _| {});
    f.proxy.refresh_tools("db").await.unwrap();
    assert!(f.file("db").contains("echo"));
    assert!(!f.file("db").contains(TOKEN), "{}", f.file("db"));
}

#[tokio::test]
async fn a_list_stored_before_is_masked_when_read_without_starting_the_server() {
    let f = fixture(&[("db", TOKEN)], |dir, secrets| {
        Catalog::open(dir, secrets)
            .store("db", &unmasked())
            .unwrap();
    });
    // Asking what is wrong neither shows the secret nor changes the file.
    let before = f.file("db");
    assert!(!format!("{:?}", f.proxy.problems()).contains(TOKEN));
    assert_eq!(f.file("db"), before);
    let tools = listed(&f.proxy).await;
    assert_eq!(names(&tools), ["db__echo"]);
    assert!(!json(&tools).contains(TOKEN), "{}", json(&tools));
    assert!(!f.file("db").contains(TOKEN), "{}", f.file("db"));
    assert!(!f.started("db"));
    // Once masked, listing it reads no secret.
    f.secrets.locked.store(true, Ordering::SeqCst);
    assert_eq!(names(&listed(&f.proxy).await), ["db__echo"]);
}

#[tokio::test]
async fn a_secret_that_cannot_be_read_holds_back_only_its_connector() {
    let f = fixture(
        &[("db", TOKEN), ("api", "tok-other-0002")],
        |dir, secrets| {
            let catalog = Catalog::open(dir, secrets);
            catalog.store("db", &unmasked()).unwrap();
            catalog.store("api", &unmasked()[..1]).unwrap();
            secrets.locked.store(true, Ordering::SeqCst);
        },
    );
    assert_eq!(names(&listed(&f.proxy).await), ["api__echo"]);
    assert_eq!(
        f.proxy.problems(),
        [(
            "db".to_string(),
            "its secrets could not be read, so its tools are not listed".to_string()
        )]
    );
    assert!(!f.started("db"));
}

#[tokio::test]
async fn a_list_is_not_stored_while_the_secrets_cannot_be_read() {
    let f = fixture(&[("db", TOKEN)], |_, _| {});
    f.proxy.refresh_tools("db").await.unwrap();
    let before = f.file("db");
    f.secrets.locked.store(true, Ordering::SeqCst);
    let error = f.proxy.refresh_tools("db").await.unwrap_err();
    assert_eq!(
        error.message,
        "db: its secrets could not be read, so its tools were not stored"
    );
    assert_eq!(f.file("db"), before);
}
