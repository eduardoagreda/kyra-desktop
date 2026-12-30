//! Keystrokes travel on one long-lived, ordered connection per attached session.

use kyra_desktop_lib::daemon::{Attachments, DaemonClient, Unconfirmed};
use kyra_desktop_lib::lifecycle;
use kyra_protocol::{Message, Request, SpawnSpec};
use std::path::Path;
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::Duration;

mod common;
use common::fake_daemon::{FakeDaemon, OnInput};
use common::{sessiond_bin, sleep_spec, wait_for, Cleanup, DEADLINE};

const ID: &str = "s1";

/// A fork in a parallel test holds copies of the fake's sockets until exec, so a connection the fake
/// closed can still take a write. Tests that fork and tests that need a closed peer take turns.
static FORKS: Mutex<()> = Mutex::new(());

/// A client on the fake plus an attachment for `ID`; `connect_or_spawn` never spawns here.
fn attached(fake: &FakeDaemon) -> (DaemonClient, Attachments) {
    let client =
        DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent/kyra-sessiond"))
            .expect("connect to the fake");
    let attachments = Attachments::default();
    attachments
        .attach(&client, ID.into(), |_| true)
        .expect("attach");
    (client, attachments)
}

fn payload(i: usize) -> Vec<u8> {
    format!("{i:03};").into_bytes()
}

#[test]
fn two_hundred_inputs_share_one_connection_in_issue_order() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let channel = attachments.input_channel(&client, ID).expect("channel");
    let sent: Vec<Vec<u8>> = (0..200).map(payload).collect();
    let pending: Vec<_> = sent
        .iter()
        .map(|data| channel.enqueue(data.clone()).expect("enqueue"))
        .collect();
    for reply in pending {
        reply.wait().expect("input acknowledged");
    }
    assert_eq!(fake.inputs(), sent);
    assert_eq!(fake.input_connections().len(), 1);
}

#[test]
fn inputs_reach_a_real_session_in_issue_order() {
    let _turn = FORKS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let out = cleanup.home.parent().expect("parent").join("out");
    let spec = SpawnSpec {
        command: vec![
            "sh".into(),
            "-c".into(),
            format!("cat > '{}'", out.display()),
        ],
        ..sleep_spec()
    };
    let id = match client.request(Request::Create(spec)).expect("create") {
        Message::Created(info) => info.id,
        other => panic!("expected Created, got {other:?}"),
    };
    let attachments = Attachments::default();
    attachments
        .attach(&client, id.clone(), |_| true)
        .expect("attach");
    let channel = attachments.input_channel(&client, &id).expect("channel");
    let lines: Vec<String> = (0..200).map(|i| format!("{i:03}\n")).collect();
    let pending: Vec<_> = lines
        .iter()
        .map(|line| channel.enqueue(line.clone().into_bytes()).expect("enqueue"))
        .collect();
    for reply in pending {
        reply.wait().expect("input acknowledged");
    }
    let expected = lines.concat();
    wait_for("cat to write every line", || {
        std::fs::read_to_string(&out).is_ok_and(|text| text.len() >= expected.len())
    });
    assert_eq!(std::fs::read_to_string(&out).expect("out"), expected);
}

/// Sends one input so the channel's connection exists, and returns that connection's id.
fn input_connection(fake: &FakeDaemon, client: &DaemonClient, attachments: &Attachments) -> usize {
    attachments
        .input(client, ID, b"x".to_vec())
        .expect("first input");
    fake.connection_of(|request| matches!(request, Request::Input { .. }))
        .expect("an input connection")
}

#[test]
fn detaching_closes_the_input_connection() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let conn = input_connection(&fake, &client, &attachments);
    assert!(!fake.closed(conn));
    attachments.detach(ID);
    wait_for("the input connection to close", || fake.closed(conn));
}

#[test]
fn killing_closes_the_input_connection() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let conn = input_connection(&fake, &client, &attachments);
    attachments.kill(&client, ID.into()).expect("kill");
    wait_for("the input connection to close", || fake.closed(conn));
}

#[test]
fn an_ended_attach_stream_closes_the_input_connection() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let conn = input_connection(&fake, &client, &attachments);
    // `attach` returns once its frame is sent, which the fake may read after the first input.
    let attach = || fake.connection_of(|request| matches!(request, Request::Attach { .. }));
    wait_for("the attach to reach the fake", || attach().is_some());
    let attach = attach().expect("the attach connection");
    fake.close(attach);
    wait_for("the input connection to close", || fake.closed(conn));
    assert!(!attachments.contains(ID));
}

#[test]
fn app_exit_closes_every_input_connection() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let conn = input_connection(&fake, &client, &attachments);
    lifecycle::on_app_exit(&attachments);
    wait_for("the input connection to close", || fake.closed(conn));
}

#[test]
fn a_broken_input_connection_is_reopened_once() {
    let _turn = FORKS.lock().unwrap_or_else(PoisonError::into_inner);
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    fake.set_on_input(OnInput::ReplyThenClose);
    let conn = input_connection(&fake, &client, &attachments);
    wait_for("the fake to drop the connection", || fake.closed(conn));
    fake.set_on_input(OnInput::Reply);
    attachments
        .input(&client, ID, b"y".to_vec())
        .expect("input after the drop");
    assert_eq!(fake.inputs(), vec![b"x".to_vec(), b"y".to_vec()]);
    assert_eq!(fake.input_connections().len(), 2);
}

#[test]
fn an_input_the_daemon_may_have_read_is_never_sent_twice() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    fake.set_on_input(OnInput::CloseWithoutReply);
    assert!(attachments
        .input(&client, ID, b"rm -rf\r".to_vec())
        .is_err());
    assert_eq!(fake.inputs().len(), 1);
}

#[test]
fn when_the_daemon_is_gone_the_input_error_surfaces() {
    let _turn = FORKS.lock().unwrap_or_else(PoisonError::into_inner);
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let conn = input_connection(&fake, &client, &attachments);
    fake.stop_listening();
    fake.close(conn);
    wait_for("the input connection to close", || fake.closed(conn));
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(attachments.input(&client, ID, b"z".to_vec()).is_err());
    });
    assert!(rx.recv_timeout(DEADLINE).expect("input returns"));
    assert_eq!(fake.inputs().len(), 1, "only the first input arrived");
}

#[test]
fn input_for_a_session_that_is_not_attached_is_an_error() {
    let fake = FakeDaemon::start();
    let client =
        DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent/kyra-sessiond"))
            .expect("connect to the fake");
    let attachments = Attachments::default();
    let error = attachments
        .input(&client, ID, b"x".to_vec())
        .expect_err("not attached");
    assert!(format!("{error:#}").contains("not attached"), "{error:#}");
    assert_eq!(fake.input_connections().len(), 0);
}

#[test]
fn a_write_reaches_a_session_that_is_not_attached() {
    let fake = FakeDaemon::start();
    let client =
        DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent/kyra-sessiond"))
            .expect("connect to the fake");
    let attachments = Attachments::default();
    attachments
        .write(&client, ID, b"save".to_vec())
        .expect("write");
    assert_eq!(fake.inputs(), [b"save".to_vec()]);
    assert!(!attachments.contains(ID), "a write attaches nothing");
}

#[test]
fn a_write_to_an_attached_session_goes_behind_what_was_typed() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    attachments
        .input(&client, ID, b"typed".to_vec())
        .expect("input");
    attachments
        .write(&client, ID, b"save".to_vec())
        .expect("write");
    assert_eq!(fake.inputs(), [b"typed".to_vec(), b"save".to_vec()]);
    assert_eq!(fake.input_connections().len(), 1);
}

/// A round seldom detaches between the two halves of a write. With this many, a write that looks twice at whether the
/// session is attached fails in close to half of the runs; with 200, in one of five.
const ROUNDS: usize = 2000;

/// The person changes lanes while the agents are written to: at each round the writes go on until the session is
/// detached, so that it is detached in the middle of one.
#[test]
fn a_write_is_not_lost_when_the_session_is_detached_meanwhile() {
    let fake = FakeDaemon::start();
    let (client, attachments) = attached(&fake);
    let mut sent = Vec::new();
    for _ in 0..ROUNDS {
        attachments
            .attach(&client, ID.into(), |_| true)
            .expect("attach");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_micros(200));
                attachments.detach(ID);
            });
            while attachments.contains(ID) {
                let data = payload(sent.len());
                attachments
                    .write(&client, ID, data.clone())
                    .expect("written");
                sent.push(data);
            }
        });
    }
    assert_eq!(fake.inputs(), sent);
}

#[test]
fn an_input_confirmed_late_is_not_failed_and_later_inputs_keep_its_connection_and_order() {
    let fake = FakeDaemon::start();
    let client =
        DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent/kyra-sessiond"))
            .expect("connect to the fake")
            .with_input_timeout(Duration::from_millis(500));
    let attachments = Attachments::default();
    attachments
        .attach(&client, ID.into(), |_| true)
        .expect("attach");
    let channel = attachments.input_channel(&client, ID).expect("channel");
    // A paste into a busy shell: the daemon confirms it only after the caller stopped waiting.
    fake.delay_next_input_reply(Duration::from_millis(900));
    let late = channel
        .enqueue(b"paste".to_vec())
        .expect("enqueue")
        .wait()
        .expect_err("the caller stops waiting");
    assert!(
        late.downcast_ref::<Unconfirmed>().is_some(),
        "reported as unconfirmed, not as a failed send: {late:#}"
    );
    let rest: Vec<Vec<u8>> = (0..50).map(payload).collect();
    let pending: Vec<_> = rest
        .iter()
        .map(|data| channel.enqueue(data.clone()).expect("enqueue"))
        .collect();
    for reply in pending {
        reply.wait().expect("input acknowledged");
    }
    let mut sent = vec![b"paste".to_vec()];
    sent.extend(rest);
    assert_eq!(fake.inputs(), sent);
    assert_eq!(fake.input_connections().len(), 1);
}

#[test]
fn a_stuck_daemon_surfaces_unconfirmed_on_one_connection_and_detach_still_closes_it() {
    let fake = FakeDaemon::start();
    let client =
        DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent/kyra-sessiond"))
            .expect("connect to the fake")
            .with_input_timeout(Duration::from_millis(200));
    let attachments = Attachments::default();
    attachments
        .attach(&client, ID.into(), |_| true)
        .expect("attach");
    fake.set_on_input(OnInput::NeverReply);
    for data in [b"a".to_vec(), b"b".to_vec()] {
        let error = attachments
            .input(&client, ID, data)
            .expect_err("never confirmed");
        assert!(error.downcast_ref::<Unconfirmed>().is_some(), "{error:#}");
    }
    let conns = fake.input_connections();
    assert_eq!(
        conns.len(),
        1,
        "a stuck daemon never gets a second input connection"
    );
    attachments.detach(ID);
    wait_for("the stuck input connection to close", || {
        fake.closed(conns[0])
    });
}

#[test]
fn a_bracketed_utf8_paste_reaches_a_real_session_byte_for_byte() {
    let _turn = FORKS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    let out = cleanup.home.parent().expect("parent").join("out");
    // Raw mode: the line discipline must not edit what a paste carries.
    let spec = SpawnSpec {
        command: vec![
            "sh".into(),
            "-c".into(),
            format!("stty raw -echo; cat > '{}'", out.display()),
        ],
        ..sleep_spec()
    };
    let id = match client.request(Request::Create(spec)).expect("create") {
        Message::Created(info) => info.id,
        other => panic!("expected Created, got {other:?}"),
    };
    let attachments = Attachments::default();
    attachments
        .attach(&client, id.clone(), |_| true)
        .expect("attach");
    let channel = attachments.input_channel(&client, &id).expect("channel");
    let paste = "\u{1b}[200~Hola Claude, cómo estás? 🐺\u{1b}[201~"
        .as_bytes()
        .to_vec();
    channel.send(paste.clone()).expect("input acknowledged");
    wait_for("cat to write the paste", || {
        std::fs::read(&out).is_ok_and(|bytes| bytes.len() >= paste.len())
    });
    assert_eq!(std::fs::read(&out).expect("out"), paste);
}
