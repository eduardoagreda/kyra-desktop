//! What a person accepted as read only: which tool, as it was shown.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::{fingerprint, Mode};
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Choice, ConnectorTool, Proxy, ProxyOptions, Suggestion};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{Tool, ToolAnnotations};

mod support {
    pub mod faulty;
}
use support::faulty::Faulty;

#[derive(Default)]
struct Scripted {
    asks: Mutex<Vec<ToolApproval>>,
    decisions: Mutex<VecDeque<Decision>>,
}

impl Approver for Scripted {
    fn tool(&self, ask: ToolApproval) -> BoxFuture<'static, Decision> {
        self.asks.lock().unwrap().push(ask);
        let decision = self.decisions.lock().unwrap().pop_front();
        Box::pin(async move { decision.expect("an ask nobody scripted") })
    }
    fn pairing(&self, _: ClientIdentity) -> BoxFuture<'static, Decision> {
        Box::pin(async { Decision::Unavailable })
    }
}

fn tool(name: &'static str, description: &str, annotations: Option<ToolAnnotations>) -> Tool {
    let tool = Tool::new(
        name,
        description.to_string(),
        Arc::new(serde_json::Map::new()),
    );
    match annotations {
        Some(a) => tool.with_annotations(a),
        None => tool,
    }
}

fn read() -> Tool {
    tool(
        "read",
        "reads",
        Some(ToolAnnotations::new().read_only(true)),
    )
}

fn query() -> Tool {
    tool("query", "asks", None)
}

fn drop_it() -> Tool {
    tool(
        "drop",
        "drops",
        Some(ToolAnnotations::new().destructive(true)),
    )
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Faulty>,
    approver: Arc<Scripted>,
    proxy: Arc<Proxy>,
}

fn host(dir: &Path, secrets: &Arc<Faulty>, approver: &Arc<Scripted>) -> Host {
    Host {
        secrets: secrets.clone(),
        approver: approver.clone(),
        browser: Arc::new(|_| Ok(())),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    }
}

/// A connector whose program is not there, so nothing of it can run.
fn missing(name: &str) -> Connector {
    Connector::new(
        name,
        Kind::Local {
            command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
            args: vec![],
            env: vec![EnvVar {
                name: "TOKEN".into(),
                value: EnvValue::Secret,
            }],
        },
    )
}

const TOKEN: &str = "s3cr3t-value-42";

/// `connector` as already set up, `tools` stored for it.
fn fixture(connector: Connector, tools: &[Tool]) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    let name = connector.name.clone();
    secrets.put(&secret_key(&name, "TOKEN"), TOKEN).unwrap();
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    Catalog::open(dir.path(), secrets.as_ref())
        .store(&name, tools)
        .unwrap();
    start(dir, secrets)
}

fn start(dir: tempfile::TempDir, secrets: Arc<Faulty>) -> Fixture {
    let approver = Arc::new(Scripted::default());
    let (proxy, _) = Proxy::start(
        host(dir.path(), &secrets, &approver),
        ProxyOptions::default(),
    )
    .unwrap();
    Fixture {
        dir,
        secrets,
        approver,
        proxy,
    }
}

fn choice(of: &ConnectorTool, reads: bool) -> Choice {
    Choice {
        tool: of.tool.name.to_string(),
        fingerprint: of.fingerprint.clone(),
        reads,
    }
}

async fn shown(proxy: &Proxy, name: &str) -> ConnectorTool {
    let tools = proxy.tools("db").await.unwrap();
    tools.into_iter().find(|t| t.tool.name == name).unwrap()
}

/// The accepted tools of `db`, as a fresh start reads them.
fn saved(f: &Fixture) -> Option<BTreeMap<String, String>> {
    let Loaded::Read(settings) = load(f.dir.path(), f.secrets.as_ref()).unwrap() else {
        panic!("the settings are read");
    };
    settings.get("db").unwrap().accepted.clone()
}

#[tokio::test]
async fn tools_are_shown_with_what_is_suggested_and_masked() {
    let leaky = tool("leaky", &format!("uses {TOKEN}"), None);
    let f = fixture(missing("db"), &[read(), query(), drop_it(), leaky]);
    let tools = f.proxy.tools("db").await.unwrap();
    let suggested: Vec<_> = tools
        .iter()
        .map(|t| (t.tool.name.as_ref(), t.suggestion))
        .collect();
    assert_eq!(
        suggested,
        [
            ("read", Suggestion::Reads),
            ("query", Suggestion::Writes),
            ("drop", Suggestion::Destructive),
            ("leaky", Suggestion::Writes),
        ]
    );
    assert_eq!(tools[3].tool.description.as_deref(), Some("uses ••••"));
    assert_eq!(tools[3].fingerprint, fingerprint(&tools[3].tool));
}

#[tokio::test]
async fn several_tools_are_decided_at_once_and_saved() {
    let f = fixture(missing("db"), &[read(), query()]);
    let (r, q) = (
        shown(&f.proxy, "read").await,
        shown(&f.proxy, "query").await,
    );
    assert_eq!(q.standing, Standing::NotAccepted);
    f.proxy
        .decide("db", &[choice(&r, true), choice(&q, true)])
        .await
        .unwrap();
    let both = BTreeMap::from([
        ("query".to_string(), q.fingerprint.clone()),
        ("read".to_string(), r.fingerprint.clone()),
    ]);
    assert_eq!(saved(&f), Some(both));
    assert_eq!(shown(&f.proxy, "query").await.standing, Standing::Accepted);
    // Marked: the person's own word, which its server did not say.
    let marks = f.proxy.settings().get("db").unwrap().marks.clone();
    assert_eq!(marks.into_iter().collect::<Vec<_>>(), ["query"]);

    f.proxy.decide("db", &[choice(&q, false)]).await.unwrap();
    assert_eq!(saved(&f).unwrap().into_keys().collect::<Vec<_>>(), ["read"]);
    assert!(f.proxy.settings().get("db").unwrap().marks.is_empty());
}

#[tokio::test]
async fn one_choice_that_cannot_be_taken_leaves_every_one_untaken() {
    let f = fixture(missing("db"), &[read(), query(), drop_it()]);
    let r = shown(&f.proxy, "read").await;
    let q = shown(&f.proxy, "query").await;
    let destructive = shown(&f.proxy, "drop").await;
    let before = saved(&f);

    let stale = Choice {
        fingerprint: "as it was".into(),
        ..choice(&q, true)
    };
    let gone = Choice {
        tool: "gone".into(),
        ..choice(&q, true)
    };
    for (refused, why) in [
        (stale, "db: query changed since it was shown"),
        (gone, "db: it has no tool named gone"),
        (
            choice(&destructive, true),
            "db: drop is destructive, so it is never read only",
        ),
    ] {
        let choices = [choice(&r, true), refused];
        let error = f.proxy.decide("db", &choices).await.unwrap_err();
        assert_eq!(error.to_string(), why);
        assert_eq!(saved(&f), before, "{why}");
    }

    f.secrets.fail_saves(true);
    let error = f.proxy.decide("db", &[choice(&r, true)]).await.unwrap_err();
    assert!(error.to_string().starts_with("db: "), "{error}");
    f.secrets.fail_saves(false);
    assert_eq!(saved(&f), before);
    assert_eq!(
        shown(&f.proxy, "read").await.standing,
        Standing::NotAccepted
    );
}

#[tokio::test]
async fn a_tool_stored_anew_after_it_was_shown_is_not_the_one_decided() {
    let f = fixture(missing("db"), &[query()]);
    let q = shown(&f.proxy, "query").await;
    let changed = tool("query", "writes", None);
    f.proxy.catalog().store("db", &[changed]).unwrap();
    let error = f.proxy.decide("db", &[choice(&q, true)]).await;
    assert_eq!(
        error.unwrap_err().to_string(),
        "db: query changed since it was shown"
    );
}

#[tokio::test]
async fn adding_never_carries_decisions_in_and_removing_takes_them_out() {
    let f = fixture(missing("db"), &[query()]);
    let mut brought = missing("new");
    brought.marks.insert("query".into());
    brought.accepted = Some(BTreeMap::from([("query".into(), fingerprint(&query()))]));

    let decided = |proxy: &Proxy| {
        let c = proxy.settings().get("new").unwrap().clone();
        (c.marks.len(), c.accepted.map(|a| a.len()))
    };
    f.proxy.add(brought.clone(), vec![]).await.unwrap();
    assert_eq!(decided(&f.proxy), (0, Some(0)));
    f.proxy.remove("new").await.unwrap();
    f.proxy.add_waiting(brought, vec![]).await.unwrap();
    assert_eq!(decided(&f.proxy), (0, Some(0)));
    let error = f.proxy.tools("new").await.unwrap_err().to_string();
    assert!(error.contains("waiting"), "{error}");
    let review = f.proxy.review("new").await.unwrap();
    f.proxy.confirm("new", &review.fingerprint).await.unwrap();
    assert_eq!(decided(&f.proxy), (0, Some(0)));
}

#[tokio::test]
async fn unmarking_takes_the_acceptance_too() {
    let mut db = missing("db");
    db.mode = Mode::ReadOnly;
    let f = fixture(db, &[read()]);
    let r = shown(&f.proxy, "read").await;
    f.proxy.decide("db", &[choice(&r, true)]).await.unwrap();
    f.proxy.unmark("db", "read").await.unwrap();
    assert_eq!(saved(&f), Some(BTreeMap::new()));
}
