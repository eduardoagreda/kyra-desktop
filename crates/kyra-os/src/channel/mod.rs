//! A connection between two programs of this user, on an address in the file system.

use std::io::{self, Read, Write};
use std::path::Path;
use std::time::Duration;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod unix;

#[cfg(target_os = "linux")]
use linux::peer_pid;
#[cfg(target_os = "macos")]
use macos::peer_pid;

/// One end of a connection; its clones share it.
#[derive(Debug)]
pub struct Stream(unix::Socket);

impl Stream {
    /// Connects to whoever listens on `address`.
    pub fn connect(address: &Path) -> io::Result<Stream> {
        unix::connect(address).map(Stream)
    }

    /// Another handle on the same connection.
    pub fn try_clone(&self) -> io::Result<Stream> {
        self.0.try_clone().map(Stream)
    }

    /// How long one read may take; `None` for as long as it needs.
    pub fn set_read_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(limit)
    }

    /// How long one write may take; `None` for as long as it needs.
    pub fn set_write_timeout(&self, limit: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(limit)
    }

    /// Both directions, for every clone; unblocks a read or a write under way.
    pub fn close(&self) -> io::Result<()> {
        unix::close(&self.0)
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
pub struct Listener(unix::Accepting);

impl Listener {
    /// Listens on `address`, for its owner alone. What a dead listener left there is taken away first: the caller
    /// makes sure that none is alive.
    pub fn bind(address: &Path) -> Result<Listener, BindError> {
        unix::bind(address).map(Listener)
    }

    /// Waits for the next connection.
    pub fn accept(&self) -> io::Result<Stream> {
        unix::accept(&self.0).map(Stream)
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
    unix::is_peer_gone(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::soon;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    /// Short, for an address has a limit of bytes.
    fn folder() -> tempfile::TempDir {
        tempfile::tempdir_in("/tmp").expect("tempdir")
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

    #[test]
    fn a_leftover_address_is_taken() {
        let dir = folder();
        let address = dir.path().join("s");
        std::fs::write(&address, b"left").expect("leftover");
        Listener::bind(&address).expect("bind");
    }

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
}
