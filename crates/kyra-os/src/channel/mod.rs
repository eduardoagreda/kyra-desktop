//! A connection between two programs of this user, on an address in the file system.

use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;

#[cfg(target_os = "linux")]
use linux::peer_pid;
#[cfg(target_os = "macos")]
use macos::peer_pid;
#[cfg(windows)]
use windows::peer_pid;

/// One end of a connection; its clones share it.
#[derive(Debug)]
pub struct Stream(system::Socket);

impl Stream {
    /// Connects to whoever listens on `address`. On Windows the address is only what the pipe's name comes from, and
    /// one served by another account is refused with `PermissionDenied`.
    pub fn connect(address: &Path) -> io::Result<Stream> {
        system::connect(address).map(Stream)
    }

    /// Another handle on the same connection.
    pub fn try_clone(&self) -> io::Result<Stream> {
        self.0.try_clone().map(Stream)
    }

    /// How long one read may take; `None` for as long as it needs.
    pub fn set_read_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(limit)
    }

    /// How long one write may take; `None` for as long as it needs. On Windows one that ran out of time may have
    /// arrived in part, and the stream is of no use after it.
    pub fn set_write_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(limit)
    }

    /// Both directions, for every clone; unblocks a read or a write under way.
    pub fn close(&self) -> io::Result<()> {
        system::close(&self.0)
    }

    /// The process on the other end, if the system says.
    pub fn peer_pid(&self) -> Option<u32> {
        peer_pid(&self.0)
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// An address this user alone connects to.
#[derive(Debug)]
pub struct Listener(system::Accepting);

impl Listener {
    /// Listens on `address`, for its owner alone. What a dead listener left there is taken away first: the caller
    /// makes sure that none is alive. On Windows a dead listener leaves nothing, and a name that is taken fails; there
    /// the name is free once the listener and every stream it accepted are closed.
    pub fn bind(address: &Path) -> Result<Listener, BindError> {
        system::bind(address).map(Listener)
    }

    /// Waits for the next connection.
    pub fn accept(&self) -> io::Result<Stream> {
        system::accept(&self.0).map(Stream)
    }
}

/// Why nobody listens on an address.
#[derive(Debug)]
pub enum BindError {
    /// The address is longer than the `max` bytes the system takes.
    TooLong { max: usize },
    /// The step `doing` failed: "remove stale", "bind" or "chmod".
    Failed {
        doing: &'static str,
        source: io::Error,
    },
}

/// Whether a failed connect means that nobody listens there.
pub fn is_nobody_there(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
    )
}

/// Setup on a socket whose client already hung up fails this way (macOS gives EINVAL): nothing to report.
pub fn is_peer_gone(error: &io::Error) -> bool {
    system::is_peer_gone(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::{soon, Ended};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    use std::os::unix::net::UnixListener;
    #[cfg(unix)]
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    #[cfg(unix)]
    /// Short, for an address has a limit of bytes.
    fn folder() -> tempfile::TempDir {
        tempfile::tempdir_in("/tmp").expect("tempdir")
    }

    #[cfg(windows)]
    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    /// The end that connected and the end that accepted.
    fn pair(dir: &tempfile::TempDir) -> (Stream, Stream) {
        let address = dir.path().join("s");
        let listener = Listener::bind(&address).expect("bind");
        let near = Stream::connect(&address).expect("connect");
        (near, listener.accept().expect("accept"))
    }

    #[test]
    fn both_ends_hear_each_other() {
        let dir = folder();
        let (mut near, mut far) = pair(&dir);
        let mut heard = [0; 4];
        near.write_all(b"ping").expect("write");
        far.read_exact(&mut heard).expect("read");
        assert_eq!(&heard, b"ping");
        far.write_all(b"pong").expect("write");
        near.read_exact(&mut heard).expect("read");
        assert_eq!(&heard, b"pong");
    }

    #[test]
    fn a_read_ends_at_its_limit() {
        let dir = folder();
        let (mut near, _far) = pair(&dir);
        near.set_read_timeout(Some(Duration::from_millis(100)))
            .expect("limit");
        let start = Instant::now();
        let error = near.read(&mut [0; 1]).expect_err("nobody writes");
        assert!(
            matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ),
            "{error}"
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn closing_from_another_thread_ends_a_read() {
        let dir = folder();
        let (mut near, _far) = pair(&dir);
        let closer = near.try_clone().expect("clone");
        let (done, read) = mpsc::channel();
        thread::spawn(move || done.send(near.read(&mut [0; 1]).expect("read")));
        // Time for the read to block.
        thread::sleep(Duration::from_millis(100));
        closer.close().expect("close");
        assert_eq!(read.recv_timeout(Duration::from_secs(2)), Ok(0));
    }

    #[test]
    fn the_other_end_says_which_process_it_is() {
        let dir = folder();
        let (near, far) = pair(&dir);
        assert_eq!(near.peer_pid(), Some(std::process::id()));
        assert_eq!(far.peer_pid(), Some(std::process::id()));
    }

    #[cfg(unix)]
    #[test]
    fn a_leftover_address_is_taken() {
        let dir = folder();
        let address = dir.path().join("s");
        std::fs::write(&address, b"left").expect("leftover");
        Listener::bind(&address).expect("bind");
    }

    #[cfg(unix)]
    #[test]
    fn a_leftover_that_cannot_be_removed_is_told() {
        let dir = folder();
        let address = dir.path().join("s");
        std::fs::create_dir(&address).expect("folder");
        let error = Listener::bind(&address).expect_err("a folder is there");
        assert!(
            matches!(
                error,
                BindError::Failed {
                    doing: "remove stale",
                    ..
                }
            ),
            "{error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_its_owner_may_open_it() {
        let dir = folder();
        let address = dir.path().join("s");
        let _listener = Listener::bind(&address).expect("bind");
        let mode = std::fs::metadata(&address)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn an_address_too_long_is_told() {
        let address = PathBuf::from(format!("/tmp/{}", "a".repeat(99)));
        assert_eq!(address.as_os_str().len(), 104);
        let error = Listener::bind(&address).expect_err("too long");
        assert!(
            matches!(error, BindError::TooLong { max: 103 }),
            "{error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn nobody_there_is_told_apart() {
        let dir = folder();
        let address = dir.path().join("s");
        let missing = Stream::connect(&address).expect_err("no file");
        assert!(is_nobody_there(&missing), "{missing}");
        // Closing a listener leaves its file.
        drop(UnixListener::bind(&address).expect("bind"));
        // Until every program another test is starting lets its copy of the listener go, somebody listens.
        let dead = soon(|| Stream::connect(&address).err()).expect("no listener");
        assert!(is_nobody_there(&dead), "{dead}");
        assert!(!is_nobody_there(&io::Error::from_raw_os_error(
            libc::EACCES
        )));
    }

    #[cfg(unix)]
    #[test]
    fn only_a_hung_up_peer_counts_as_gone() {
        let gone = [libc::EINVAL, libc::ENOTCONN, libc::EPIPE];
        let kept = [libc::EMFILE, libc::ENOBUFS, libc::EBADF];
        let classify = |codes: &[i32]| {
            codes
                .iter()
                .filter(|&&code| is_peer_gone(&io::Error::from_raw_os_error(code)))
                .count()
        };
        assert_eq!(classify(&gone), 3);
        assert_eq!(classify(&kept), 0);
        assert!(!is_peer_gone(&io::Error::other("no errno")));
    }

    #[test]
    fn a_read_ends_at_its_limit_and_the_next_one_reads() {
        let dir = folder();
        let (mut near, mut far) = pair(&dir);
        near.set_read_timeout(Some(Duration::from_millis(100)))
            .expect("limit");
        near.read(&mut [0; 4]).expect_err("nobody writes yet");
        far.write_all(b"late").expect("write");
        let mut heard = [0; 4];
        near.read_exact(&mut heard).expect("read");
        assert_eq!(&heard, b"late");
    }

    #[test]
    fn a_write_that_nobody_reads_ends_at_its_limit() {
        let dir = folder();
        let (mut near, _far) = pair(&dir);
        near.set_write_timeout(Some(Duration::from_millis(100)))
            .expect("limit");
        let start = Instant::now();
        let error = near.write_all(&vec![0; 8 << 20]).expect_err("nobody reads");
        assert!(
            matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ),
            "{error}"
        );
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn more_than_a_connection_holds_arrives_whole() {
        let dir = folder();
        let (mut near, mut far) = pair(&dir);
        near.set_write_timeout(Some(Duration::from_secs(5)))
            .expect("limit");
        far.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("limit");
        let sent: Vec<u8> = (0..1_u32 << 20).map(|n| (n % 251) as u8).collect();
        let mut heard = vec![0; sent.len()];
        let reader = thread::spawn(move || far.read_exact(&mut heard).map(|()| heard));
        near.write_all(&sent).expect("write");
        let heard = reader.join().expect("reader").expect("read");
        assert!(heard == sent, "not what was sent");
    }

    #[test]
    fn close_from_another_thread_ends_a_read_under_way() {
        let dir = folder();
        let (mut near, mut far) = pair(&dir);
        let mut reader = near.try_clone().expect("clone");
        near.write_all(b"last").expect("write");
        let (done, read) = mpsc::channel();
        thread::spawn(move || {
            let first = reader.read(&mut [0; 1]).expect("read");
            let after = reader.read(&mut [0; 1]).expect("read after");
            done.send((first, after))
        });
        thread::sleep(Duration::from_millis(100));
        near.close().expect("close");
        assert_eq!(read.recv_timeout(Duration::from_secs(2)), Ok((0, 0)));
        near.write_all(b"more").expect_err("closed");
        // The other end has what was written before, and then the end.
        let mut heard = Vec::new();
        far.set_read_timeout(Some(Duration::from_secs(2)))
            .expect("limit");
        far.read_to_end(&mut heard).expect("to the end");
        assert_eq!(heard, b"last");
    }

    #[test]
    fn a_read_under_way_does_not_hold_a_write() {
        let dir = folder();
        let (near, mut far) = pair(&dir);
        let mut reader = near.try_clone().expect("clone");
        let (done, read) = mpsc::channel();
        thread::spawn(move || {
            let mut heard = [0; 4];
            reader.read_exact(&mut heard).expect("read");
            done.send(heard)
        });
        thread::sleep(Duration::from_millis(100));
        let mut writer = near.try_clone().expect("clone");
        writer.write_all(b"ping").expect("write beside a read");
        let mut heard = [0; 4];
        far.read_exact(&mut heard).expect("read");
        far.write_all(&heard).expect("echo");
        assert_eq!(read.recv_timeout(Duration::from_secs(2)), Ok(*b"ping"));
    }

    #[test]
    fn a_client_that_leaves_at_once_does_not_end_the_listener() {
        let dir = folder();
        let address = dir.path().join("s");
        let listener = Listener::bind(&address).expect("bind");
        drop(Stream::connect(&address).expect("connect"));
        let mut gone = listener.accept().expect("accept one that left");
        assert_eq!(gone.read(&mut [0; 1]).expect("read"), 0);
        drop(gone);
        let mut near = Stream::connect(&address).expect("connect again");
        let mut far = listener.accept().expect("accept again");
        near.write_all(b"here").expect("write");
        let mut heard = [0; 4];
        far.read_exact(&mut heard).expect("read");
        assert_eq!(&heard, b"here");
    }

    /// Run by the next test, as a program of its own.
    #[test]
    #[ignore = "a program that another test starts"]
    fn connects_to_the_address_it_is_given() {
        let address = std::env::var_os("KYRA_TEST_ADDRESS").expect("address");
        let server = std::env::var("KYRA_TEST_SERVER").expect("server");
        let mut stream = Stream::connect(address.as_ref()).expect("connect");
        assert_eq!(stream.peer_pid(), server.parse().ok());
        // Until the test lets go.
        let _ = stream.read(&mut [0; 1]);
    }

    #[test]
    fn the_other_end_is_told_by_its_pid() {
        let dir = folder();
        let address = dir.path().join("s");
        let listener = Listener::bind(&address).expect("bind");
        let mut other = Ended(
            Command::new(std::env::current_exe().expect("this program"))
                .args([
                    "--exact",
                    "channel::tests::connects_to_the_address_it_is_given",
                ])
                .arg("--ignored")
                .env("KYRA_TEST_ADDRESS", &address)
                .env("KYRA_TEST_SERVER", std::process::id().to_string())
                .spawn()
                .expect("spawn"),
        );
        // On a thread of its own: a program that never connects fails the test instead of holding it.
        let (done, accepted) = mpsc::channel();
        thread::spawn(move || done.send(listener.accept()));
        let stream = accepted
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("nobody connected: {:?}", other.0.try_wait()))
            .expect("accept");
        assert_eq!(stream.peer_pid(), Some(other.0.id()));
        stream.close().expect("close");
        assert!(other.0.wait().expect("wait").success());
    }

    #[cfg(windows)]
    #[test]
    fn a_second_listener_on_a_taken_name_is_refused() {
        let dir = folder();
        let address = dir.path().join("s");
        let listener = Listener::bind(&address).expect("bind");
        let refused = |when| {
            let error = Listener::bind(&address).expect_err(when);
            assert!(
                matches!(error, BindError::Failed { doing: "bind", .. }),
                "{when}: {error:?}"
            );
        };
        refused("nobody connected");
        let _near = Stream::connect(&address).expect("connect");
        refused("one connected");
        let _far = listener.accept().expect("accept");
        refused("one accepted");
    }

    /// The app keeps its end of an idle connection, and a service that died has to be replaced all the same.
    #[cfg(windows)]
    #[test]
    fn a_dead_listener_leaves_its_name_while_a_client_keeps_its_end() {
        let dir = folder();
        let address = dir.path().join("s");
        let listener = Listener::bind(&address).expect("bind");
        let _kept = Stream::connect(&address).expect("connect");
        let far = listener.accept().expect("accept");
        drop(far);
        drop(listener);
        let told = Stream::connect(&address).map(drop);
        let listener = Listener::bind(&address)
            .unwrap_or_else(|error| panic!("bind again: {error:?}; a connect was told {told:?}"));
        let dead = told.expect_err("nobody listened");
        assert!(is_nobody_there(&dead), "{dead}");
        let mut near = Stream::connect(&address).expect("connect again");
        let mut far = listener.accept().expect("accept again");
        near.write_all(b"anew").expect("write");
        let mut heard = [0; 4];
        far.read_exact(&mut heard).expect("read");
        assert_eq!(&heard, b"anew");
    }

    #[cfg(windows)]
    #[test]
    fn a_pipe_nobody_made_has_nobody_there() {
        let dir = folder();
        let address = dir.path().join("s");
        let missing = Stream::connect(&address).expect_err("no pipe");
        assert!(is_nobody_there(&missing), "{missing}");
        drop(Listener::bind(&address).expect("bind"));
        let dead = soon(|| Stream::connect(&address).err()).expect("no listener");
        assert!(is_nobody_there(&dead), "{dead}");
    }

    #[cfg(windows)]
    #[test]
    fn a_pipe_with_no_instance_free_is_somebody_there() {
        let dir = folder();
        let address = dir.path().join("s");
        let _listener = Listener::bind(&address).expect("bind");
        // Takes the one instance, as nobody accepts it.
        let _first = Stream::connect(&address).expect("connect");
        let start = Instant::now();
        let error = Stream::connect(&address).expect_err("busy");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(!is_nobody_there(&error));
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
