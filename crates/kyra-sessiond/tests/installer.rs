//! `kyra-sessiond installer` against a service that runs, as the installer of Windows meets it.
#![cfg(windows)]

use kyra_os::channel::Stream;
use kyra_protocol::{read_frame, write_frame, Message, Request};
use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Ended however the test ends.
struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn answers(socket: &Path) -> bool {
    Stream::connect(socket).is_ok_and(|mut stream| {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .is_ok()
            && write_frame(&mut stream, &Request::List).is_ok()
            && read_frame::<_, Message>(&mut stream).is_ok()
    })
}

#[test]
fn the_service_of_a_folder_is_asked_to_end_and_saves() {
    let root = tempfile::tempdir().expect("root");
    let (folder, home) = (root.path().join("Kyra á"), root.path().join("casa ñ"));
    fs::create_dir(&folder).expect("folder");
    let program = folder.join("kyra-sessiond.exe");
    let own = env!("CARGO_BIN_EXE_kyra-sessiond");
    fs::copy(own, &program).expect("copy");
    let mut service = Service(
        Command::new(&program)
            .arg("serve")
            .env("KYRA_HOME", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("serve"),
    );
    let socket = home.join("sessiond.sock");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !answers(&socket) {
        assert!(Instant::now() < deadline, "the service did not answer");
        sleep(Duration::from_millis(50));
    }
    // Written again by the service as it is asked to end.
    let snapshot = home.join("sessions.json");
    let _ = fs::remove_file(&snapshot);
    let installer = |word: &str| {
        let status = Command::new(own)
            .args(["installer", word])
            .arg(&folder)
            .status()
            .expect("installer");
        status.code()
    };
    assert_eq!(installer("running"), Some(3));
    assert_eq!(installer("end"), Some(0));
    // 0 is its own way out; one ended by force says 1.
    assert_eq!(service.0.wait().expect("wait").code(), Some(0));
    assert!(snapshot.exists(), "it saved");
    assert_eq!(installer("running"), Some(0));
    // Run from the folder itself, it does not take itself for Kyra's service.
    let itself = Command::new(&program)
        .args(["installer", "running"])
        .arg(&folder)
        .status()
        .expect("installer");
    assert_eq!(itself.code(), Some(0));
}
