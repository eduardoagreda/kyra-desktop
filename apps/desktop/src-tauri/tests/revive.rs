//! A daemon that died is started again by the next request that cannot reach it, exactly once.

use kyra_desktop_lib::daemon::{DaemonClient, DaemonUnreachable};
use kyra_protocol::{Message, Request};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

mod common;
use common::fake_daemon::FakeDaemon;
use common::{alive, sessiond_bin, wait_for, Cleanup};

/// A client on a fresh daemon, counting how many times it starts a new one.
fn counted(cleanup: &mut Cleanup, bin: &std::path::Path) -> (DaemonClient, Arc<AtomicUsize>) {
    let revived = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&revived);
    let client = DaemonClient::connect_or_spawn(&cleanup.home, bin)
        .expect("spawn")
        .with_on_respawn(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
    cleanup.pids.extend(client.spawned_pid());
    (client, revived)
}

fn kill_daemon(pid: u32) {
    // SAFETY: SIGKILL to a daemon this test started.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    wait_for("the daemon to die", || !alive(pid));
}

#[test]
fn a_request_after_the_daemon_died_starts_a_new_one_and_succeeds() {
    let mut cleanup = Cleanup::new();
    let (client, revived) = counted(&mut cleanup, &sessiond_bin());
    let first = client.spawned_pid().expect("first pid");
    kill_daemon(first);
    assert_eq!(
        client.request(Request::List).expect("list"),
        Message::Sessions(vec![])
    );
    let second = client.spawned_pid().expect("second pid");
    cleanup.pids.push(second);
    assert_ne!(first, second);
    assert!(alive(second));
    assert_eq!(revived.load(Ordering::SeqCst), 1);
}

#[test]
fn eight_requests_racing_after_the_daemon_died_start_exactly_one() {
    let mut cleanup = Cleanup::new();
    let (client, revived) = counted(&mut cleanup, &sessiond_bin());
    kill_daemon(client.spawned_pid().expect("pid"));
    let client = Arc::new(client);
    let start = Arc::new(Barrier::new(8));
    let replies: Vec<_> = (0..8)
        .map(|_| {
            let (client, start) = (Arc::clone(&client), Arc::clone(&start));
            thread::spawn(move || {
                start.wait();
                client.request(Request::List)
            })
        })
        .collect();
    let ok = replies
        .into_iter()
        .map(|t| t.join().expect("thread"))
        .filter(|reply| matches!(reply, Ok(Message::Sessions(_))))
        .count();
    cleanup.pids.extend(client.spawned_pid());
    assert_eq!(ok, 8);
    assert_eq!(revived.load(Ordering::SeqCst), 1);
}

#[test]
fn a_daemon_that_cannot_be_started_again_is_reported_as_unreachable() {
    let mut cleanup = Cleanup::new();
    let dir = tempfile::tempdir().expect("bin dir");
    let bin = dir.path().join("kyra-sessiond");
    std::fs::copy(sessiond_bin(), &bin).expect("copy the daemon");
    let (client, revived) = counted(&mut cleanup, &bin);
    kill_daemon(client.spawned_pid().expect("pid"));
    std::fs::remove_file(&bin).expect("remove the daemon");
    let error = client
        .request(Request::List)
        .expect_err("no daemon to reach");
    assert!(
        error.downcast_ref::<DaemonUnreachable>().is_some(),
        "{error:#}"
    );
    assert_eq!(revived.load(Ordering::SeqCst), 0);
}

#[test]
fn a_request_that_was_sent_and_then_failed_is_never_sent_again() {
    use kyra_protocol::{read_frame, write_frame};
    use std::os::unix::net::UnixListener;
    let tmp = common::short_tmp();
    let home = tmp.path().join("h");
    std::fs::create_dir(&home).expect("home");
    let listener = UnixListener::bind(home.join("sessiond.sock")).expect("bind");
    let kills = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&kills);
    // Answers a List (the liveness probe); hangs up on a Kill after reading it, as a daemon dying mid-reply.
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            match read_frame::<_, Request>(&mut stream) {
                Ok(Request::List) => {
                    let _ = write_frame(&mut stream, &Message::Sessions(vec![]));
                }
                Ok(Request::Kill { .. }) => {
                    seen.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        }
    });
    let revived = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&revived);
    let client =
        DaemonClient::connect_or_spawn(&home, std::path::Path::new("/nonexistent/kyra-sessiond"))
            .expect("connect to the fake")
            .with_on_respawn(move || {
                count.fetch_add(1, Ordering::SeqCst);
            });
    let error = client
        .request(Request::Kill { id: "s1".into() })
        .expect_err("no reply");
    assert!(
        error.downcast_ref::<DaemonUnreachable>().is_none(),
        "{error:#}"
    );
    assert_eq!(kills.load(Ordering::SeqCst), 1);
    assert_eq!(revived.load(Ordering::SeqCst), 0);
}

/// A client on a fake service in this process. Its "daemon" binary is a script that records that it
/// ran, runs `then`, and exits: whoever answers next is not the process it started.
fn client_on_a_fake(
    fake: &FakeDaemon,
    dir: &std::path::Path,
    then: &str,
) -> (DaemonClient, Arc<AtomicUsize>) {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("fake-sessiond");
    let marker = dir.join("started");
    std::fs::write(
        &bin,
        format!("#!/bin/sh\ntouch '{}'\n{then}\n", marker.display()),
    )
    .expect("write the script");
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let revived = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&revived);
    let client = DaemonClient::connect_or_spawn(&fake.home, &bin)
        .expect("connect to the fake")
        .with_on_respawn(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
    (client, revived)
}

#[test]
fn a_start_that_lost_the_lock_to_the_same_service_reports_no_restart() {
    let fake = Arc::new(FakeDaemon::start());
    let dir = tempfile::tempdir().expect("dir");
    let (client, revived) = client_on_a_fake(&fake, dir.path(), "");
    assert!(!client.spawned(), "it found the service running");
    // The service stops answering, our start finds it again by the time it looks: same pid.
    fake.stop_listening();
    let (again, marker) = (Arc::clone(&fake), dir.path().join("started"));
    let comes_back = thread::spawn(move || {
        wait_for("the client to start its daemon", || marker.exists());
        again.rebind();
    });
    assert_eq!(
        client.request(Request::List).expect("list"),
        Message::Sessions(vec![])
    );
    comes_back.join().expect("thread");
    assert_eq!(revived.load(Ordering::SeqCst), 0);
    assert!(!client.spawned(), "the service it talks to is not its own");
}

#[test]
fn a_restart_by_someone_else_is_still_reported() {
    let mut cleanup = Cleanup::new();
    let fake = FakeDaemon::start();
    let dir = tempfile::tempdir().expect("dir");
    // The client's own start exits at once; a real daemon, started by someone else, answers instead.
    let then = format!(
        "'{}' serve </dev/null >/dev/null 2>&1 &",
        sessiond_bin().display()
    );
    let (client, revived) = client_on_a_fake(&fake, dir.path(), &then);
    let before = client.serving_pid().expect("the fake's pid");
    fake.stop_listening();
    assert_eq!(
        client.request(Request::List).expect("list"),
        Message::Sessions(vec![])
    );
    let serving = client.serving_pid().expect("the new daemon's pid");
    cleanup.pids.push(serving as u32);
    assert_ne!(serving, before);
    assert_eq!(revived.load(Ordering::SeqCst), 1);
    assert_eq!(client.spawned_pid(), None, "it did not start that daemon");
}
