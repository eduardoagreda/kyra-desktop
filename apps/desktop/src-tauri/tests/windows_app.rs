//! Run by the Windows workflow beside a Kyra it started: the service that Kyra started answers.
#![cfg(windows)]

use kyra_desktop_lib::daemon::kyra_home;
use kyra_os::channel::Stream;
use kyra_protocol::{read_frame, write_frame, Message, Request};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

fn list(socket: &Path) -> Result<Message, String> {
    let mut stream = Stream::connect(socket).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| error.to_string())?;
    write_frame(&mut stream, &Request::List).map_err(|error| error.to_string())?;
    read_frame(&mut stream).map_err(|error| error.to_string())
}

#[test]
#[ignore = "needs a Kyra running in KYRA_HOME: see .github/workflows/windows-build.yml"]
fn the_service_of_the_kyra_that_runs_answers_list() {
    // Never the person's own.
    assert!(std::env::var_os("KYRA_HOME").is_some(), "set KYRA_HOME");
    let socket = kyra_home().expect("home").join("sessiond.sock");
    // What the workflow has left of its limit, which began when the app was started.
    let left = std::env::var("KYRA_TEST_LEFT_MS").expect("set KYRA_TEST_LEFT_MS");
    let deadline = Duration::from_millis(left.parse().expect("milliseconds"));
    let start = Instant::now();
    loop {
        match list(&socket) {
            Ok(reply) => return assert_eq!(reply, Message::Sessions(vec![])),
            Err(error) if start.elapsed() >= deadline => panic!("no answer: {error}"),
            Err(_) => sleep(Duration::from_millis(200)),
        }
    }
}
