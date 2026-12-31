//! The app reads the session service's version and restarts the service: the real `kyra-sessiond`
//! on a throwaway `KYRA_HOME`, or a stand-in this test starts itself.
#![cfg(unix)]

use kyra_desktop_lib::daemon::{DaemonClient, DaemonUnreachable};
use kyra_protocol::{read_frame, write_frame, Message, Request, SERVICE_VERSION};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::{self, sleep};
use std::time::Duration;

mod common;
use common::fake_daemon::FakeDaemon;
use common::program::write_program;
use common::{alive, sessiond_bin, sleep_spec, wait_for, Cleanup};

const STAND_IN: &str = "helper_stand_in_service";
/// How the stand-in takes SIGTERM: `ignore` it, or `linger`: stop accepting, exit a moment later.
const ON_TERM: &str = "KYRA_TEST_ON_TERM";

fn counting(client: DaemonClient) -> (DaemonClient, Arc<AtomicUsize>) {
    let reported = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&reported);
    let client = client.with_on_respawn(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    (client, reported)
}

/// A service binary that notes every start in `starts`, then runs the real one.
fn recording_bin(dir: &Path) -> (PathBuf, PathBuf) {
    let bin = dir.join("recording-sessiond");
    let starts = dir.join("starts");
    write_program(
        &bin,
        &format!(
            "#!/bin/sh\necho started >> '{}'\nexec '{}' \"$@\"\n",
            starts.display(),
            sessiond_bin().display()
        ),
    );
    (bin, starts)
}

fn starts(log: &Path) -> usize {
    std::fs::read_to_string(log).map_or(0, |text| text.lines().count())
}

static TERMINATED: AtomicBool = AtomicBool::new(false);

extern "C" fn note_term(_: libc::c_int) {
    TERMINATED.store(true, Ordering::SeqCst);
}

/// Re-run by `stand_in` as a separate process, so there is a pid to signal that is not the test's.
#[test]
#[ignore = "helper process: a service that does not end at once on SIGTERM"]
fn helper_stand_in_service() {
    // Run by hand with `--ignored`, there is no home to serve.
    let Some(home) = std::env::var_os("KYRA_TEST_HOME").map(PathBuf::from) else {
        return;
    };
    let ignore = std::env::var(ON_TERM).expect("mode") == "ignore";
    let handler = if ignore {
        libc::SIG_IGN
    } else {
        note_term as extern "C" fn(libc::c_int) as libc::sighandler_t
    };
    // SAFETY: the handler only stores an atomic.
    unsafe { libc::signal(libc::SIGTERM, handler) };
    let listener = UnixListener::bind(home.join("sessiond.sock")).expect("bind");
    listener.set_nonblocking(true).expect("nonblocking");
    while !TERMINATED.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).expect("blocking");
                if read_frame::<_, Request>(&mut stream).is_ok() {
                    let _ = write_frame(&mut stream, &Message::Sessions(vec![]));
                }
            }
            Err(_) => sleep(Duration::from_millis(5)),
        }
    }
    drop(listener);
    sleep(Duration::from_millis(700));
}

/// Starts the stand-in on `cleanup.home` and returns its pid once it listens.
fn stand_in(cleanup: &mut Cleanup, on_term: &str) -> u32 {
    std::fs::create_dir(&cleanup.home).expect("home");
    let mut child = Command::new(std::env::current_exe().expect("exe"))
        .args(["--ignored", "--exact", STAND_IN])
        .env("KYRA_TEST_HOME", &cleanup.home)
        .env(ON_TERM, on_term)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("stand-in");
    let pid = child.id();
    cleanup.pids.push(pid);
    // Reaped as soon as it exits: a zombie would still look alive.
    thread::spawn(move || {
        let _ = child.wait();
    });
    let socket = cleanup.home.join("sessiond.sock");
    wait_for("the stand-in to listen", || {
        UnixStream::connect(&socket).is_ok()
    });
    pid
}

#[test]
fn a_service_that_does_not_know_the_request_counts_as_0() {
    let fake = FakeDaemon::start();
    // What a service built before `Version` existed answers.
    fake.set_version_reply(Message::Error {
        code: "bad_request".into(),
        message: "unknown variant `Version`".into(),
    });
    let client = DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent"))
        .expect("connect to the fake");
    assert_eq!(client.service_version().expect("version"), 0);
}

#[test]
fn any_other_reply_to_the_version_is_an_error() {
    let fake = FakeDaemon::start();
    let client = DaemonClient::connect_or_spawn(&fake.home, Path::new("/nonexistent"))
        .expect("connect to the fake");
    for reply in [
        Message::Ok,
        Message::Error {
            code: "io_error".into(),
            message: "disk".into(),
        },
    ] {
        fake.set_version_reply(reply.clone());
        assert!(client.service_version().is_err(), "{reply:?}");
    }
}

#[test]
fn a_service_answers_its_number() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    cleanup.pids.extend(client.spawned_pid());
    assert_eq!(client.service_version().expect("version"), SERVICE_VERSION);
}

#[test]
fn restart_starts_another_service_and_reports_it() {
    let mut cleanup = Cleanup::new();
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("spawn");
    let (client, reported) = counting(client);
    let first = client.spawned_pid().expect("first pid");
    cleanup.pids.push(first);
    client
        .request(Request::Create(sleep_spec()))
        .expect("create");

    client.restart().expect("restart");

    let second = client.spawned_pid().expect("second pid");
    cleanup.pids.push(second);
    assert_ne!(first, second);
    assert!(!alive(first));
    cleanup.pids.retain(|&pid| pid != first);
    assert_eq!(client.serving_pid(), i32::try_from(second).ok());
    assert_eq!(reported.load(Ordering::SeqCst), 1);
    assert_eq!(
        client.request(Request::List).expect("list"),
        Message::Sessions(vec![]),
        "the terminals went with the old service"
    );
    let previous = std::fs::read_to_string(cleanup.home.join("sessions.prev.json"))
        .expect("the old service's list is kept");
    assert!(previous.contains("sleep"), "{previous}");
}

#[test]
fn a_service_still_running_after_the_signal_stops_the_restart_and_nothing_starts() {
    let mut cleanup = Cleanup::new();
    let pid = stand_in(&mut cleanup, "ignore");
    let (bin, log) = recording_bin(cleanup.home.parent().expect("parent"));
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &bin).expect("connect");
    let (client, reported) = counting(client);

    let error = client.restart().expect_err("it ignores the signal");

    assert!(format!("{error:#}").contains("did not stop"), "{error:#}");
    assert!(alive(pid));
    assert_eq!(starts(&log), 0);
    assert_eq!(reported.load(Ordering::SeqCst), 0);
    assert_eq!(client.serving_pid(), i32::try_from(pid).ok());
}

#[test]
fn a_request_arriving_mid_restart_starts_no_second_service() {
    let mut cleanup = Cleanup::new();
    let old = stand_in(&mut cleanup, "linger");
    let (bin, log) = recording_bin(cleanup.home.parent().expect("parent"));
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &bin).expect("connect");
    let (client, reported) = counting(client);
    let client = Arc::new(client);

    let restarting = {
        let client = Arc::clone(&client);
        thread::spawn(move || client.restart())
    };
    let socket = cleanup.home.join("sessiond.sock");
    wait_for("the old service to stop accepting", || {
        UnixStream::connect(&socket).is_err()
    });
    let reply = client.request(Request::List);

    restarting.join().expect("thread").expect("restart");
    cleanup.pids.retain(|&pid| pid != old);
    assert_eq!(reply.expect("list"), Message::Sessions(vec![]));
    assert!(!alive(old));
    assert_eq!(starts(&log), 1);
    assert_eq!(reported.load(Ordering::SeqCst), 1);
}

#[test]
fn restart_signals_nothing_when_another_service_took_its_place() {
    let mut cleanup = Cleanup::new();
    let (bin, log) = recording_bin(cleanup.home.parent().expect("parent"));
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &bin).expect("spawn");
    let (client, reported) = counting(client);
    let first = client.spawned_pid().expect("first pid");
    // SAFETY: SIGKILL to a service this test started.
    unsafe { libc::kill(first as i32, libc::SIGKILL) };
    wait_for("the first service to die", || !alive(first));
    let other = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin()).expect("other");
    let second = other.spawned_pid().expect("second pid");
    cleanup.pids.push(second);

    let error = client.restart().expect_err("not the service it knew");

    assert!(format!("{error:#}").contains("another"), "{error:#}");
    assert!(error.downcast_ref::<DaemonUnreachable>().is_none());
    assert!(alive(second));
    assert_eq!(starts(&log), 1);
    assert_eq!(reported.load(Ordering::SeqCst), 1);
    assert_eq!(client.serving_pid(), i32::try_from(second).ok());
}

#[test]
fn two_restarts_racing_start_exactly_one_new_service() {
    let mut cleanup = Cleanup::new();
    let old = stand_in(&mut cleanup, "linger");
    let (bin, log) = recording_bin(cleanup.home.parent().expect("parent"));
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &bin).expect("connect");
    let (client, reported) = counting(client);
    let client = Arc::new(client);
    let restart = || {
        let client = Arc::clone(&client);
        thread::spawn(move || client.restart())
    };

    let first = restart();
    let socket = cleanup.home.join("sessiond.sock");
    wait_for("the old service to stop accepting", || {
        UnixStream::connect(&socket).is_err()
    });
    // Asked while the first one is still under way.
    let second = restart();

    first.join().expect("thread").expect("first");
    second.join().expect("thread").expect("second");
    cleanup.pids.retain(|&pid| pid != old);
    assert_eq!(starts(&log), 1);
    assert_eq!(reported.load(Ordering::SeqCst), 1);
}

#[test]
fn cleanup_ends_a_service_nobody_listed() {
    let cleanup = Cleanup::new();
    let pid = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin())
        .expect("spawn")
        .spawned_pid()
        .expect("started by us");

    drop(cleanup);

    let start = std::time::Instant::now();
    while alive(pid) && start.elapsed() < Duration::from_secs(5) {
        sleep(Duration::from_millis(20));
    }
    let left = alive(pid);
    if left {
        // SAFETY: SIGKILL to the service this test started.
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    }
    assert!(!left, "the service outlived the test's cleanup");
}

/// A service binary whose first start fails; the later ones run the real one. `starts` counts them.
fn failing_once_bin(dir: &Path) -> (PathBuf, PathBuf) {
    let bin = dir.join("flaky-sessiond");
    let starts = dir.join("starts");
    write_program(
        &bin,
        &format!(
            "#!/bin/sh\necho started >> '{log}'\n[ \"$(wc -l < '{log}')\" -eq 1 ] && exit 1\nexec '{real}' \"$@\"\n",
            log = starts.display(),
            real = sessiond_bin().display()
        ),
    );
    (bin, starts)
}

/// A client whose restart has just stopped the service and failed to start another.
fn after_a_failed_restart(cleanup: &mut Cleanup) -> (DaemonClient, Arc<AtomicUsize>, PathBuf) {
    let old = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin())
        .expect("spawn")
        .spawned_pid()
        .expect("started by us");
    let (bin, log) = failing_once_bin(cleanup.home.parent().expect("parent"));
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &bin).expect("connect");
    let (client, reported) = counting(client);

    let error = client.restart().expect_err("the new one does not start");

    assert!(error.downcast_ref::<DaemonUnreachable>().is_some());
    assert!(
        error
            .to_string()
            .starts_with("the session service was stopped and could not be started again: "),
        "{error:#}"
    );
    assert!(error.to_string().contains("never answered"), "the cause");
    assert!(!alive(old));
    assert_eq!(client.serving_pid(), None);
    assert_eq!(client.spawned_pid(), None);
    assert_eq!(reported.load(Ordering::SeqCst), 1, "the terminals ended");
    (client, reported, log)
}

#[test]
fn a_restart_whose_new_service_fails_to_start_can_be_pressed_again() {
    let mut cleanup = Cleanup::new();
    let (client, reported, log) = after_a_failed_restart(&mut cleanup);

    client.restart().expect("second restart");

    let new = client.spawned_pid().expect("started by us");
    assert_eq!(client.serving_pid(), i32::try_from(new).ok());
    assert!(alive(new));
    assert_eq!(starts(&log), 2);
    assert_eq!(reported.load(Ordering::SeqCst), 2);
}

#[test]
fn a_restart_of_a_service_that_had_died_does_not_say_it_was_stopped() {
    let mut cleanup = Cleanup::new();
    let old = DaemonClient::connect_or_spawn(&cleanup.home, &sessiond_bin())
        .expect("spawn")
        .spawned_pid()
        .expect("started by us");
    cleanup.pids.push(old);
    let (bin, _) = failing_once_bin(cleanup.home.parent().expect("parent"));
    let client = DaemonClient::connect_or_spawn(&cleanup.home, &bin).expect("connect");
    // SAFETY: SIGKILL to a service this test started.
    unsafe { libc::kill(old as i32, libc::SIGKILL) };
    wait_for("the service to die", || !alive(old));
    cleanup.pids.retain(|&pid| pid != old);

    let error = client.restart().expect_err("the new one does not start");

    assert!(error.downcast_ref::<DaemonUnreachable>().is_some());
    let said = error.to_string();
    assert!(
        said.starts_with("the session service could not be started: "),
        "{error:#}"
    );
    assert!(said.contains("never answered"), "the cause: {said}");
    assert!(!said.contains("was stopped"), "{said}");
}

#[test]
fn a_request_after_a_failed_restart_starts_a_service() {
    let mut cleanup = Cleanup::new();
    let (client, reported, log) = after_a_failed_restart(&mut cleanup);

    assert_eq!(
        client.request(Request::List).expect("list"),
        Message::Sessions(vec![])
    );

    assert!(client.spawned());
    assert_eq!(starts(&log), 2);
    assert_eq!(reported.load(Ordering::SeqCst), 2);
}
