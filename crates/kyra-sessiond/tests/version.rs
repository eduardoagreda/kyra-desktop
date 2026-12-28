//! The service says its version: the real `kyra-sessiond` binary on a throwaway `KYRA_HOME`.

use kyra_protocol::{read_frame, write_frame, Message, Request, SERVICE_VERSION};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

const DEADLINE: Duration = Duration::from_secs(5);

/// Killed when the test ends.
struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn connect(home: &Path) -> UnixStream {
    let start = Instant::now();
    loop {
        match UnixStream::connect(home.join("sessiond.sock")) {
            Ok(stream) => {
                stream.set_read_timeout(Some(DEADLINE)).expect("timeout");
                return stream;
            }
            Err(error) => {
                assert!(start.elapsed() < DEADLINE, "daemon never accepted: {error}");
                sleep(Duration::from_millis(20));
            }
        }
    }
}

#[test]
fn the_service_answers_its_version() {
    // Short path: macOS limits `sun_path` to about 104 bytes.
    let tmp = tempfile::Builder::new()
        .prefix("k")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let home = tmp.path().join("h");
    std::fs::create_dir(&home).expect("home");
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let _daemon = Daemon(
        Command::new(env!("CARGO_BIN_EXE_kyra-sessiond"))
            .arg("serve")
            .env("KYRA_HOME", &home)
            .spawn()
            .expect("spawn daemon"),
    );

    let mut stream = connect(&home);
    write_frame(&mut stream, &Request::Version).expect("send");
    let reply: Message = read_frame(&mut stream).expect("recv");

    assert_eq!(
        reply,
        Message::Version {
            service: SERVICE_VERSION
        }
    );
}
