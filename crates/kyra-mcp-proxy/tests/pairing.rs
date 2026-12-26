//! Pairing: a program the person has not allowed sees no tools. It is asked
//! about once per connection and, once allowed, remembered by its proof.

#[path = "support/faulty.rs"]
mod faulty;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use kyra_mcp_proxy::catalog::Catalog;
use kyra_mcp_proxy::gate::Mode;
use kyra_mcp_proxy::host::*;
use kyra_mcp_proxy::proxy::{Proxy, ProxyOptions};
use kyra_mcp_proxy::settings::*;
use rmcp::model::{
    CallToolRequestParams, ClientRequest, ErrorData, ListToolsRequest, ServerResult, Tool,
    ToolAnnotations,
};
use rmcp::service::{NotificationContext, PeerRequestOptions, RequestHandle, RunningService};
use rmcp::{ClientHandler, RoleClient, ServiceExt};
use tokio::sync::{mpsc, Semaphore};

use faulty::Faulty;

/// Records every pairing ask and answers with the scripted decisions, in
/// order, after `delay` and, when held, once a permit lets one through.
#[derive(Default)]
struct Scripted {
    asked: Mutex<Vec<ClientIdentity>>,
    decisions: Mutex<VecDeque<Decision>>,
    delay: Duration,
    held: Option<Arc<Semaphore>>,
}

impl Scripted {
    fn answering(decisions: &[Decision]) -> Arc<Self> {
        Self::slowly(decisions, Duration::ZERO)
    }

    fn slowly(decisions: &[Decision], delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            asked: Mutex::default(),
            decisions: Mutex::new(decisions.iter().copied().collect()),
            delay,
            held: None,
        })
    }

    /// Answers one question for each permit added to what is returned.
    fn holding(decisions: &[Decision]) -> (Arc<Self>, Arc<Semaphore>) {
        let held = Arc::new(Semaphore::new(0));
        let approver = Arc::new(Self {
            asked: Mutex::default(),
            decisions: Mutex::new(decisions.iter().copied().collect()),
            delay: Duration::ZERO,
            held: Some(held.clone()),
        });
        (approver, held)
    }

    fn asked(&self) -> Vec<ClientIdentity> {
        self.asked.lock().unwrap().clone()
    }
}

impl Approver for Scripted {
    fn tool(&self, _: ToolApproval) -> BoxFuture<'static, Decision> {
        panic!("these tests call no tool that asks")
    }
    fn pairing(&self, who: ClientIdentity) -> BoxFuture<'static, Decision> {
        self.asked.lock().unwrap().push(who);
        let decision = self
            .decisions
            .lock()
            .unwrap()
            .pop_front()
            .expect("a pairing nobody scripted");
        let delay = self.delay;
        let held = self.held.clone();
        Box::pin(async move {
            if let Some(held) = held {
                held.acquire().await.unwrap().forget();
            }
            tokio::time::sleep(delay).await;
            decision
        })
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    secrets: Arc<Faulty>,
    proxy: Arc<Proxy>,
}

fn host(dir: &Path, secrets: &Arc<Faulty>, approver: Arc<Scripted>) -> Host {
    Host {
        secrets: secrets.clone(),
        approver,
        browser: Arc::new(|_| Ok(())),
        dir: dir.to_path_buf(),
        extra: None,
        name_limit: 48,
        app_name: "Test".into(),
    }
}

/// Connector `db` with its tool `read` stored; its program is never started.
fn fixture(approver: Arc<Scripted>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let secrets = Arc::new(Faulty::default());
    let mut connector = Connector::new(
        "db",
        Kind::Local {
            command: PathBuf::from("/nonexistent/kyra-mcp-proxy-test"),
            args: vec![],
            env: vec![],
        },
    );
    connector.mode = Mode::ReadOnly;
    let mut settings = Settings::default();
    settings.add(connector).unwrap();
    save(dir.path(), secrets.as_ref(), &settings).unwrap();
    let read = Tool::new("read", "", Arc::new(serde_json::Map::new()))
        .with_annotations(ToolAnnotations::new().read_only(true));
    Catalog::open(dir.path(), secrets.as_ref())
        .store("db", &[read])
        .unwrap();
    let (proxy, _) = Proxy::start(
        host(dir.path(), &secrets, approver),
        ProxyOptions::default(),
    )
    .unwrap();
    Fixture {
        dir,
        secrets,
        proxy,
    }
}

impl Fixture {
    /// The same files, read by a new proxy that asks `approver`.
    fn restart(&self, approver: Arc<Scripted>) -> Arc<Proxy> {
        let host = host(self.dir.path(), &self.secrets, approver);
        Proxy::start(host, ProxyOptions::default()).unwrap().0
    }
}

fn signed(name: &str) -> ClientIdentity {
    ClientIdentity {
        name: name.into(),
        proof: Proof::Signed {
            requirement: format!("identifier \"{name}\""),
        },
    }
}

fn unsigned(name: &str, sha256: &str) -> ClientIdentity {
    ClientIdentity {
        name: name.into(),
        proof: Proof::Unsigned {
            path: PathBuf::from(format!("/usr/local/bin/{name}")),
            sha256: sha256.into(),
        },
    }
}

type Client = RunningService<RoleClient, ()>;

async fn connect(proxy: &Arc<Proxy>, who: ClientIdentity) -> Client {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(who);
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    ().serve(client_io).await.unwrap()
}

async fn names(client: &Client) -> Vec<String> {
    let tools = client.list_all_tools().await.unwrap();
    tools.into_iter().map(|t| t.name.to_string()).collect()
}

/// The error a call answers. A paired program reaches the gate, which
/// answers that the unknown tool `db__none` is not available.
async fn call_error(client: &Client, tool: &str) -> String {
    match client
        .call_tool(CallToolRequestParams::new(tool.to_string()))
        .await
        .unwrap_err()
    {
        rmcp::ServiceError::McpError(ErrorData { message, .. }) => message.to_string(),
        other => other.to_string(),
    }
}

#[tokio::test]
async fn a_new_program_is_asked_once_and_remembered() {
    let approver = Scripted::answering(&[Decision::Allow]);
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(
        call_error(&client, "db__none").await,
        "db__none is not available"
    );
    assert_eq!(approver.asked(), [signed("Editor")]);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
    // Another connection, and the same program renamed, need no new pairing.
    let other = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&other).await, ["db__read"]);
    let mut renamed = signed("Editor");
    renamed.name = "Editor 2".into();
    assert_eq!(names(&connect(&f.proxy, renamed).await).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 1);
    // A program that only copies the name does not pass.
    let mut copy = signed("Other");
    copy.name = "Editor".into();
    let none = Scripted::answering(&[Decision::Refuse]);
    let restarted = f.restart(none.clone());
    assert!(names(&connect(&restarted, copy).await).await.is_empty());
    // The pairing is in the signed settings file.
    let after = connect(&restarted, signed("Editor")).await;
    assert_eq!(names(&after).await, ["db__read"]);
    assert_eq!(none.asked().len(), 1);
}

/// Hears when the proxy says the tools changed.
struct Listener(mpsc::UnboundedSender<()>);

impl ClientHandler for Listener {
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        let _ = self.0.send(());
    }
}

type Listening = (
    RunningService<RoleClient, Listener>,
    mpsc::UnboundedReceiver<()>,
);

async fn connect_listening(proxy: &Arc<Proxy>, who: ClientIdentity) -> Listening {
    let (server_io, client_io) = tokio::io::duplex(65536);
    let handler = proxy.client(who);
    tokio::spawn(async move {
        if let Ok(service) = handler.serve(server_io).await {
            let _ = service.waiting().await;
        }
    });
    let (sender, heard) = mpsc::unbounded_channel();
    (Listener(sender).serve(client_io).await.unwrap(), heard)
}

async fn told(heard: &mut mpsc::UnboundedReceiver<()>) {
    tokio::time::timeout(Duration::from_secs(5), heard.recv())
        .await
        .expect("told to list again")
        .unwrap();
}

/// Asks for the tools without waiting for them. On return the proxy has the
/// request: it has since answered another one of this connection.
async fn asking(client: &Client) -> RequestHandle<RoleClient> {
    let request = ClientRequest::ListToolsRequest(ListToolsRequest::default());
    let handle = client
        .send_cancellable_request(request, PeerRequestOptions::no_options())
        .await
        .unwrap();
    client
        .send_request(ClientRequest::PingRequest(Default::default()))
        .await
        .unwrap();
    handle
}

async fn answered(handle: RequestHandle<RoleClient>) -> Vec<String> {
    let response = tokio::time::timeout(Duration::from_secs(5), handle.await_response())
        .await
        .expect("an answer")
        .unwrap();
    match response {
        ServerResult::ListToolsResult(list) => {
            list.tools.into_iter().map(|t| t.name.to_string()).collect()
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_refused_program_sees_no_tools() {
    let approver = Scripted::answering(&[Decision::Refuse, Decision::Unavailable]);
    let f = fixture(approver.clone());
    let refused = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&refused).await.is_empty());
    assert_eq!(
        call_error(&refused, "db__read").await,
        "Editor is not paired with Test."
    );
    assert!(names(&refused).await.is_empty());
    assert_eq!(approver.asked().len(), 1, "asked once per connection");
    // With the app closed nobody can be asked: the error says what to do.
    let closed = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(
        call_error(&closed, "db__read").await,
        "Open Test to pair Editor."
    );
    assert!(names(&closed).await.is_empty());
    assert_eq!(approver.asked().len(), 2);
    assert!(f.proxy.settings().paired.is_empty());
}

#[tokio::test]
async fn the_host_itself_needs_no_pairing() {
    let approver = Scripted::answering(&[]);
    let f = fixture(approver.clone());
    let host = ClientIdentity {
        name: "host".into(),
        proof: Proof::Host,
    };
    let client = connect(&f.proxy, host).await;
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(
        call_error(&client, "db__none").await,
        "db__none is not available"
    );
    assert!(approver.asked().is_empty());
    assert!(f.proxy.settings().paired.is_empty());
}

#[tokio::test]
async fn an_unsigned_program_whose_file_changed_is_asked_again() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Allow]);
    let f = fixture(approver.clone());
    let first = connect(&f.proxy, unsigned("script", "aaaa")).await;
    assert_eq!(names(&first).await, ["db__read"]);
    let changed = connect(&f.proxy, unsigned("script", "bbbb")).await;
    assert_eq!(names(&changed).await, ["db__read"]);
    assert_eq!(
        approver.asked(),
        [unsigned("script", "aaaa"), unsigned("script", "bbbb")]
    );
    // The file's new contents replace its old pairing.
    assert_eq!(f.proxy.settings().paired, [unsigned("script", "bbbb")]);
}

#[tokio::test]
async fn a_pairing_that_cannot_be_saved_is_shown_to_the_app() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Allow]);
    let f = fixture(approver.clone());
    f.secrets.fail_saves(true);
    let first = connect(&f.proxy, signed("Editor")).await;
    // The person allowed it: this connection goes through all the same.
    assert_eq!(names(&first).await, ["db__read"]);
    f.secrets.fail_saves(false);
    assert!(f.proxy.settings().paired.is_empty());
    let problems = f.proxy.problems();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].0, "Editor");
    assert!(
        problems[0]
            .1
            .starts_with("the pairing of Editor could not be saved: "),
        "{problems:?}"
    );
    // The next connection asks again; saved this time, the problem is gone.
    let second = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&second).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 2);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

/// Signed as `identifier` by the same team as every other.
fn of_team(name: &str, identifier: &str) -> ClientIdentity {
    ClientIdentity {
        name: name.into(),
        proof: Proof::Signed {
            requirement: format!(
                "identifier \"{identifier}\" and anchor apple generic and certificate leaf[subject.OU] = \"TEAM123\""
            ),
        },
    }
}

#[tokio::test]
async fn a_pairing_names_one_program_not_its_whole_team() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    let editor = connect(&f.proxy, of_team("Editor", "com.example.editor")).await;
    assert_eq!(names(&editor).await, ["db__read"]);
    // Another program by the same team is asked about on its own.
    let other = connect(&f.proxy, of_team("Editor", "com.example.other")).await;
    assert!(names(&other).await.is_empty());
    assert_eq!(approver.asked().len(), 2);
}

#[tokio::test]
async fn requests_at_once_on_one_connection_ask_once() {
    let approver = Scripted::slowly(&[Decision::Allow], Duration::from_millis(200));
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, signed("Editor")).await;
    let (a, b, c) = tokio::join!(
        names(&client),
        names(&client),
        call_error(&client, "db__none")
    );
    assert_eq!(
        (a, b),
        (vec!["db__read".to_string()], vec!["db__read".to_string()])
    );
    assert_eq!(c, "db__none is not available");
    assert_eq!(approver.asked().len(), 1);
}

#[tokio::test]
async fn a_failed_pairing_belongs_to_its_program_not_its_name() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    f.secrets.fail_saves(true);
    let first = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&first).await, ["db__read"]);
    f.secrets.fail_saves(false);
    // Another program giving the same name, saved, leaves the problem.
    let mut namesake = signed("Other");
    namesake.name = "Editor".into();
    assert_eq!(
        names(&connect(&f.proxy, namesake).await).await,
        ["db__read"]
    );
    assert_eq!(f.proxy.problems().len(), 1, "{:?}", f.proxy.problems());
    // Refused this time: the person has settled it, the problem goes.
    let again = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&again).await.is_empty());
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

#[tokio::test]
async fn unpairing_a_program_whose_pairing_was_not_saved_ends_it() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    f.secrets.fail_saves(true);
    let client = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&client).await, ["db__read"]);
    f.secrets.fail_saves(false);
    // The app finds the proof of what problems() names, to unpair it.
    assert_eq!(f.proxy.unsaved_pairings(), [signed("Editor")]);
    f.proxy.unpair(&signed("Editor").proof).await.unwrap();
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
    assert!(f.proxy.unsaved_pairings().is_empty());
    // Its open connection is asked again, and refused.
    assert!(names(&client).await.is_empty());
    assert_eq!(approver.asked().len(), 2);
}

#[tokio::test]
async fn unpairing_a_program_that_was_never_paired_asks_nobody_again() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    f.secrets.fail_saves(true);
    let client = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&client).await, ["db__read"]);
    f.secrets.fail_saves(false);
    f.proxy.unpair(&signed("Stranger").proof).await.unwrap();
    // Allowed and not saved, it is still let through on this connection.
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 1);
}

#[tokio::test]
async fn an_unpairing_that_cannot_be_saved_keeps_the_pairing() {
    let approver = Scripted::answering(&[Decision::Allow]);
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&client).await, ["db__read"]);
    f.secrets.fail_saves(true);
    let error = f.proxy.unpair(&signed("Editor").proof).await.unwrap_err();
    f.secrets.fail_saves(false);
    assert!(!error.to_string().is_empty());
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
    let restarted = f.restart(Scripted::answering(&[]));
    assert_eq!(restarted.settings().paired, [signed("Editor")]);
    // Nothing changed, so the connection is not asked again.
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 1);
}

fn unverified(name: &str) -> ClientIdentity {
    ClientIdentity {
        name: name.into(),
        proof: Proof::Unverified {
            detail: format!("node /Users/someone/{name}.js"),
        },
    }
}

#[tokio::test]
async fn an_unverified_program_is_asked_on_every_connection() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    let first = connect(&f.proxy, unverified("script")).await;
    assert_eq!(names(&first).await, ["db__read"]);
    // Once per connection, like any other program.
    assert_eq!(names(&first).await, ["db__read"]);
    assert_eq!(approver.asked(), [unverified("script")]);
    // Allowed, it is never remembered: the next connection asks again.
    let second = connect(&f.proxy, unverified("script")).await;
    assert_eq!(names(&second).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 2);
    assert!(f.proxy.settings().paired.is_empty());
    let restarted = f.restart(Scripted::answering(&[]));
    assert!(restarted.settings().paired.is_empty());
    // A refusal is not remembered either, and nothing is a problem.
    let third = connect(&f.proxy, unverified("script")).await;
    assert!(names(&third).await.is_empty());
    let fourth_asks = Scripted::answering(&[Decision::Allow]);
    let fourth = connect(&f.restart(fourth_asks.clone()), unverified("script")).await;
    assert_eq!(names(&fourth).await, ["db__read"]);
    assert_eq!(fourth_asks.asked().len(), 1);
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

#[tokio::test]
async fn an_unverified_program_never_matches_a_paired_one() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Refuse, Decision::Refuse]);
    let f = fixture(approver.clone());
    let paired = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&paired).await, ["db__read"]);
    // The same name, or a detail that copies a paired proof, does not pass.
    let mut copy = unverified("Editor");
    copy.name = "Editor".into();
    assert!(names(&connect(&f.proxy, copy).await).await.is_empty());
    let Proof::Signed { requirement } = signed("Editor").proof else {
        unreachable!()
    };
    let lookalike = ClientIdentity {
        name: "Editor".into(),
        proof: Proof::Unverified {
            detail: requirement,
        },
    };
    assert!(names(&connect(&f.proxy, lookalike).await).await.is_empty());
    assert_eq!(approver.asked().len(), 3);
    // Unpairing one changes nothing, and asks nobody again.
    f.proxy.unpair(&unverified("Editor").proof).await.unwrap();
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
    assert_eq!(names(&paired).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 3);
}

#[tokio::test]
async fn unpairing_a_changed_unsigned_program_settles_its_unsaved_pairing() {
    let approver = Scripted::answering(&[Decision::Allow]);
    let f = fixture(approver.clone());
    f.secrets.fail_saves(true);
    let client = connect(&f.proxy, unsigned("script", "aaaa")).await;
    assert_eq!(names(&client).await, ["db__read"]);
    f.secrets.fail_saves(false);
    // The same program, by its path, whatever its file holds now.
    f.proxy
        .unpair(&unsigned("script", "bbbb").proof)
        .await
        .unwrap();
    assert!(f.proxy.problems().is_empty(), "{:?}", f.proxy.problems());
}

#[tokio::test]
async fn a_pairing_nobody_answered_waits_for_the_host_to_ask_again() {
    let approver = Scripted::answering(&[Decision::Unavailable, Decision::Allow]);
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&client).await.is_empty());
    assert_eq!(
        call_error(&client, "db__read").await,
        "Open Test to pair Editor."
    );
    assert!(names(&client).await.is_empty());
    assert_eq!(approver.asked(), [signed("Editor")]);
    assert_eq!(f.proxy.unanswered_pairings(), [signed("Editor")]);
    assert!(f.proxy.settings().paired.is_empty());
    f.proxy.someone_can_be_asked();
    assert_eq!(names(&client).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 2);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
}

#[tokio::test]
async fn programs_nobody_answered_are_listed_until_they_are_answered() {
    let approver = Scripted::answering(&[
        Decision::Unavailable,
        Decision::Unavailable,
        Decision::Unavailable,
        Decision::Allow,
        Decision::Refuse,
    ]);
    let f = fixture(approver.clone());
    assert!(f.proxy.unanswered_pairings().is_empty());
    let editor = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&editor).await.is_empty());
    assert_eq!(f.proxy.unanswered_pairings(), [signed("Editor")]);
    let other = connect(&f.proxy, signed("Other")).await;
    assert!(names(&other).await.is_empty());
    // Two connections of one program are one entry, where it first was.
    let again = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&again).await.is_empty());
    assert_eq!(
        f.proxy.unanswered_pairings(),
        [signed("Editor"), signed("Other")]
    );
    assert_eq!(approver.asked().len(), 3);
    assert!(f.proxy.settings().paired.is_empty());
    f.proxy.someone_can_be_asked();
    assert_eq!(names(&editor).await, ["db__read"]);
    assert_eq!(f.proxy.unanswered_pairings(), [signed("Other")]);
    // A refusal is an answer too.
    assert!(names(&other).await.is_empty());
    assert!(f.proxy.unanswered_pairings().is_empty());
    // Paired now, its other connection passes without a question.
    assert_eq!(names(&again).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 5);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
}

#[tokio::test]
async fn a_connection_that_ended_is_not_listed_as_waiting() {
    let approver = Scripted::answering(&[Decision::Unavailable]);
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&client).await.is_empty());
    assert_eq!(f.proxy.unanswered_pairings(), [signed("Editor")]);
    client.cancel().await.unwrap();
    // The proxy's side of the connection ends a moment after the client's.
    tokio::time::timeout(Duration::from_secs(5), async {
        while !f.proxy.unanswered_pairings().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("no longer listed");
    assert_eq!(approver.asked().len(), 1);
    assert!(f.proxy.settings().paired.is_empty());
}

#[tokio::test]
async fn a_new_connection_asks_though_an_earlier_one_was_not_answered() {
    let approver = Scripted::answering(&[Decision::Unavailable, Decision::Allow]);
    let f = fixture(approver.clone());
    let first = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&first).await.is_empty());
    let second = connect(&f.proxy, signed("Editor")).await;
    assert_eq!(names(&second).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 2);
    assert!(f.proxy.unanswered_pairings().is_empty());
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
}

#[tokio::test]
async fn an_unverified_program_nobody_answered_is_listed_too() {
    let approver = Scripted::answering(&[Decision::Unavailable, Decision::Allow]);
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, unverified("script")).await;
    assert!(names(&client).await.is_empty());
    assert_eq!(
        call_error(&client, "db__read").await,
        "Open Test to pair script."
    );
    assert_eq!(f.proxy.unanswered_pairings(), [unverified("script")]);
    assert_eq!(approver.asked().len(), 1);
    f.proxy.someone_can_be_asked();
    assert_eq!(names(&client).await, ["db__read"]);
    assert!(f.proxy.unanswered_pairings().is_empty());
    assert_eq!(approver.asked().len(), 2);
    assert!(f.proxy.settings().paired.is_empty());
}

#[tokio::test]
async fn a_refusal_by_the_person_is_still_remembered() {
    let approver = Scripted::answering(&[Decision::Refuse]);
    let f = fixture(approver.clone());
    let client = connect(&f.proxy, signed("Editor")).await;
    assert!(names(&client).await.is_empty());
    f.proxy.someone_can_be_asked();
    assert!(names(&client).await.is_empty());
    assert_eq!(
        call_error(&client, "db__read").await,
        "Editor is not paired with Test."
    );
    assert_eq!(approver.asked().len(), 1);
    assert!(f.proxy.settings().paired.is_empty());
}

#[tokio::test]
async fn clients_are_told_to_list_again_when_someone_can_be_asked() {
    let approver = Scripted::answering(&[Decision::Unavailable, Decision::Unavailable]);
    let f = fixture(approver.clone());
    let (editor, mut editor_heard) = connect_listening(&f.proxy, signed("Editor")).await;
    let (other, mut other_heard) = connect_listening(&f.proxy, signed("Other")).await;
    assert!(editor.list_all_tools().await.unwrap().is_empty());
    assert!(other.list_all_tools().await.unwrap().is_empty());
    assert!(editor_heard.try_recv().is_err());
    assert!(other_heard.try_recv().is_err());
    f.proxy.someone_can_be_asked();
    told(&mut editor_heard).await;
    told(&mut other_heard).await;
    // Telling them asks nobody: their next request does.
    assert_eq!(approver.asked().len(), 2);
}

#[tokio::test]
async fn a_paired_client_is_not_told_when_someone_can_be_asked() {
    let approver = Scripted::answering(&[Decision::Allow, Decision::Unavailable]);
    let f = fixture(approver.clone());
    let (paired, mut paired_heard) = connect_listening(&f.proxy, signed("Paired")).await;
    assert_eq!(paired.list_all_tools().await.unwrap().len(), 1);
    let (editor, mut editor_heard) = connect_listening(&f.proxy, signed("Editor")).await;
    assert!(editor.list_all_tools().await.unwrap().is_empty());
    f.proxy.someone_can_be_asked();
    told(&mut editor_heard).await;
    // Nothing changed for a program that waits for no answer: no notice
    // comes, however long the task that would send it takes.
    assert_eq!(paired.list_all_tools().await.unwrap().len(), 1);
    let quiet = tokio::time::timeout(Duration::from_millis(300), paired_heard.recv()).await;
    assert!(quiet.is_err(), "a paired client was told");
    assert_eq!(approver.asked().len(), 2);
}

/// The notice may come while the question still waits: it is not lost.
#[tokio::test]
async fn a_notice_during_a_question_nobody_then_answers_still_tells_the_client() {
    let (approver, held) = Scripted::holding(&[Decision::Unavailable, Decision::Allow]);
    let f = fixture(approver.clone());
    let (client, mut heard) = connect_listening(&f.proxy, signed("Editor")).await;
    let peer = client.peer().clone();
    let listing = tokio::spawn(async move { peer.list_all_tools().await.unwrap() });
    tokio::time::timeout(Duration::from_secs(5), async {
        while approver.asked().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the pairing is asked");
    assert!(f.proxy.unanswered_pairings().is_empty());
    f.proxy.someone_can_be_asked();
    held.add_permits(1);
    assert!(listing.await.unwrap().is_empty());
    assert_eq!(f.proxy.unanswered_pairings(), [signed("Editor")]);
    told(&mut heard).await;
    held.add_permits(1);
    assert_eq!(client.list_all_tools().await.unwrap().len(), 1);
    assert_eq!(approver.asked().len(), 2);
}

#[tokio::test]
async fn a_client_told_to_list_again_gets_its_tools_after_allow() {
    let approver = Scripted::answering(&[Decision::Unavailable, Decision::Allow]);
    let f = fixture(approver.clone());
    let (client, mut heard) = connect_listening(&f.proxy, signed("Editor")).await;
    assert!(client.list_all_tools().await.unwrap().is_empty());
    f.proxy.someone_can_be_asked();
    told(&mut heard).await;
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "db__read");
    assert_eq!(approver.asked().len(), 2);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
}

#[tokio::test]
async fn connections_of_one_program_share_one_pairing_question() {
    let (approver, held) = Scripted::holding(&[Decision::Allow]);
    let f = fixture(approver.clone());
    let first = connect(&f.proxy, signed("Editor")).await;
    let second = connect(&f.proxy, signed("Editor")).await;
    let a = asking(&first).await;
    let b = asking(&second).await;
    // The proxy has both requests; the question may not be put yet.
    tokio::time::timeout(Duration::from_secs(5), async {
        while approver.asked().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the pairing is asked");
    assert_eq!(approver.asked(), [signed("Editor")]);
    held.add_permits(1);
    assert_eq!(answered(a).await, ["db__read"]);
    assert_eq!(answered(b).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 1);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
}

/// An unsigned program is paired by its file's hash too: the answer for one
/// file never lets another in.
#[tokio::test]
async fn a_changed_unsigned_file_does_not_share_the_question_of_the_old_one() {
    let (approver, held) = Scripted::holding(&[Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    let old = connect(&f.proxy, unsigned("script", "aaaa")).await;
    let new = connect(&f.proxy, unsigned("script", "bbbb")).await;
    let a = asking(&old).await;
    let b = asking(&new).await;
    assert_eq!(approver.asked().len(), 2);
    held.add_permits(2);
    assert_eq!(answered(a).await, ["db__read"]);
    assert!(answered(b).await.is_empty());
}

#[tokio::test]
async fn unverified_connections_are_asked_one_by_one() {
    let (approver, held) = Scripted::holding(&[Decision::Allow, Decision::Refuse]);
    let f = fixture(approver.clone());
    let first = connect(&f.proxy, unverified("script")).await;
    let second = connect(&f.proxy, unverified("script")).await;
    let a = asking(&first).await;
    let b = asking(&second).await;
    assert_eq!(approver.asked().len(), 2);
    held.add_permits(2);
    assert_eq!(answered(a).await, ["db__read"]);
    assert!(answered(b).await.is_empty());
    assert!(f.proxy.settings().paired.is_empty());
}

#[tokio::test]
async fn a_connection_that_leaves_does_not_strand_the_others() {
    let (approver, held) = Scripted::holding(&[Decision::Allow]);
    let f = fixture(approver.clone());
    let first = connect(&f.proxy, signed("Editor")).await;
    let second = connect(&f.proxy, signed("Editor")).await;
    let _gone = asking(&first).await;
    let b = asking(&second).await;
    first.cancel().await.unwrap();
    held.add_permits(1);
    assert_eq!(answered(b).await, ["db__read"]);
    assert_eq!(approver.asked().len(), 1);
    assert_eq!(f.proxy.settings().paired, [signed("Editor")]);
}
