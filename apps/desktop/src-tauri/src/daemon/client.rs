//! Unix-socket client for the session daemon: connect-or-spawn, requests, attach streams.

use super::InputChannel;
use anyhow::{bail, Context, Result};
use kyra_protocol::{read_frame, write_frame, FrameError, Message, Request, SessionId};
use serde::Serialize;
use std::fs::{DirBuilder, OpenOptions};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

const SPAWN_DEADLINE: Duration = Duration::from_secs(3);
const SPAWN_POLL: Duration = Duration::from_millis(20);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_DEADLINE: Duration = Duration::from_secs(5);

/// What an attach stream delivers to its callback.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "event", content = "data")]
pub enum AttachEvent {
    /// A daemon message: `Replay`* then one `ReplayEnd`, then live `Output`/`Exited`.
    Message(Message),
    /// Last event of a stream: any frame error, EOF or daemon `Error` reply. The UI must reattach.
    Ended { reason: String },
}

type OnRespawn = Box<dyn Fn() + Send + Sync>;

/// Handle on one daemon socket; every request and attach uses its own connection, input its own channel.
pub struct DaemonClient {
    socket: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    spawned_pid: Mutex<Option<u32>>,
    /// Pid of the process that answered last; a daemon this client did not start may be the one.
    serving: Mutex<Option<libc::pid_t>>,
    /// Held while a dead daemon is being replaced, so racing requests start one, not one each.
    respawn: Mutex<()>,
    on_respawn: Option<OnRespawn>,
    input_timeout: Duration,
}

impl DaemonClient {
    /// Connects to the daemon in `home`, spawning `bin serve` detached (own session) when none answers.
    pub fn connect_or_spawn(home: &Path, bin: &Path) -> Result<Self> {
        let socket = home.join("sessiond.sock");
        let (spawned_pid, serving) = match probe(&socket) {
            Ok(serving) => (None, serving),
            Err(_) => {
                let started = start_daemon(home, bin, &socket)?;
                (started.ours().then_some(started.pid), started.serving)
            }
        };
        Ok(Self {
            socket,
            home: home.to_path_buf(),
            bin: bin.to_path_buf(),
            spawned_pid: Mutex::new(spawned_pid),
            serving: Mutex::new(serving),
            respawn: Mutex::new(()),
            on_respawn: None,
            input_timeout: REQUEST_TIMEOUT,
        })
    }

    /// `f` runs each time a request finds the daemon gone and this client starts a new one.
    pub fn with_on_respawn(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_respawn = Some(Box::new(f));
        self
    }

    /// How long a caller waits for the daemon to confirm one input (default: the request timeout).
    pub fn with_input_timeout(mut self, timeout: Duration) -> Self {
        self.input_timeout = timeout;
        self
    }

    /// True only when this client started the daemon it talks to.
    pub fn spawned(&self) -> bool {
        self.spawned_pid().is_some()
    }

    /// Pid of the latest daemon this client started, if it did.
    pub fn spawned_pid(&self) -> Option<u32> {
        *relock(&self.spawned_pid)
    }

    /// Pid of the process that answered the last liveness check, when the system can tell.
    pub fn serving_pid(&self) -> Option<libc::pid_t> {
        *relock(&self.serving)
    }

    /// Sends one request on a fresh connection and returns the daemon's single reply. A request that
    /// cannot connect was never sent, so it is sent once more after starting a new daemon.
    pub fn request(&self, req: Request) -> Result<Message> {
        match round_trip(&self.socket, &req) {
            Err(error) if error.is::<NotConnected>() => {
                self.revive()?;
                round_trip(&self.socket, &req).map_err(|error| {
                    match error.downcast::<NotConnected>() {
                        Ok(cause) => {
                            anyhow::Error::from(DaemonUnreachable).context(cause.to_string())
                        }
                        Err(other) => other,
                    }
                })
            }
            other => other,
        }
    }

    /// Another service answers now: `spawned` is its pid when this client started it.
    fn replaced(&self, serving: Option<libc::pid_t>, spawned: Option<u32>) {
        *relock(&self.serving) = serving;
        *relock(&self.spawned_pid) = spawned;
        if let Some(on_respawn) = &self.on_respawn {
            on_respawn();
        }
    }

    /// Starts a new daemon unless one answers by the time this caller holds the gate. The restart is
    /// reported only when the service answering is not the one that answered before: a start that lost
    /// the lock to it changed nothing.
    fn revive(&self) -> Result<()> {
        let _gate = relock(&self.respawn);
        if let Ok(serving) = probe(&self.socket) {
            // Without a pid there is no telling, and racing requests would each report it.
            if serving.is_some() && serving != self.serving_pid() {
                self.replaced(serving, None);
            }
            return Ok(());
        }
        let started = start_daemon(&self.home, &self.bin, &self.socket).map_err(|cause| {
            anyhow::Error::from(DaemonUnreachable).context(format!("{cause:#}"))
        })?;
        // Without a pid on either side nothing can be compared, so it counts as a restart.
        if started.ours() {
            self.replaced(started.serving, Some(started.pid));
        } else if started.serving != self.serving_pid() {
            self.replaced(started.serving, None);
        }
        Ok(())
    }

    /// The running service's version; 0 for one built before it could say.
    pub fn service_version(&self) -> Result<u32> {
        match self.request(Request::Version)? {
            Message::Version { service } => Ok(service),
            // How a service answers a request it does not know.
            Message::Error { code, .. } if code == "bad_request" => Ok(0),
            Message::Error { code, message } => bail!("daemon error {code}: {message}"),
            other => bail!("unexpected daemon reply: {other:?}"),
        }
    }

    /// Ends the running service, and with it every terminal, then starts this client's own. When
    /// nothing listens there is nothing to end, and it only starts one.
    pub fn restart(&self) -> Result<()> {
        // The service this call was asked to end, read before waiting for the gate.
        let asked = self.serving_pid();
        // Held throughout: a request that cannot connect meanwhile waits here and starts nothing.
        let _gate = relock(&self.respawn);
        let known = self.serving_pid();
        if known != asked && known.is_some() {
            // It is gone already: ending its successor would take that one's terminals.
            return Ok(());
        }
        let serving = match probe(&self.socket) {
            // A service that died, or one an earlier restart could not replace.
            Err(error) if error.is::<NotConnected>() => return self.start_successor(false),
            answer => {
                answer.context("the session service did not answer, so nothing was stopped")?
            }
        };
        let pid = known
            .filter(|&pid| pid > 1)
            .context("cannot tell which process the session service is, so nothing was stopped")?;
        // A pid is used again after its process ends: signal it only while it still answers.
        if serving != Some(pid) {
            if serving.is_some() {
                self.replaced(serving, None);
            }
            bail!("another session service answers now, so nothing was stopped");
        }
        terminate(pid)?;
        self.start_successor(true)
    }

    /// Starts a service where the one before is gone, its terminals with it, and reports that either
    /// way. `stopped` is whether this call ended the one before. The caller holds `respawn`.
    fn start_successor(&self, stopped: bool) -> Result<()> {
        match start_daemon(&self.home, &self.bin, &self.socket) {
            Ok(started) => {
                self.replaced(started.serving, started.ours().then_some(started.pid));
                Ok(())
            }
            Err(cause) => {
                // No pid is left to compare with or to signal.
                self.replaced(None, None);
                let what = if stopped {
                    "the session service was stopped and could not be started again"
                } else {
                    "the session service could not be started"
                };
                Err(anyhow::Error::from(DaemonUnreachable).context(format!("{what}: {cause:#}")))
            }
        }
    }

    /// The ordered input channel for `id`; its connection opens on the first input it carries.
    pub fn open_input(&self, id: SessionId) -> Result<InputChannel> {
        InputChannel::open(self.socket.clone(), id, self.input_timeout)
    }

    /// Like `request`, for calls whose only good reply is `Ok`; a daemon `Error` becomes an error.
    pub fn request_ok(&self, req: Request) -> Result<()> {
        match self.request(req)? {
            Message::Ok => Ok(()),
            Message::Error { code, message } => bail!("daemon error {code}: {message}"),
            other => bail!("unexpected daemon reply: {other:?}"),
        }
    }

    /// Attaches on its own connection; `on_event` runs on a reader thread until the stream ends.
    /// Dropping the handle closes the connection, after which no `Ended` event is delivered.
    pub fn attach(
        &self,
        id: SessionId,
        on_event: impl Fn(AttachEvent) + Send + 'static,
    ) -> Result<AttachHandle> {
        let mut stream = UnixStream::connect(&self.socket)
            .with_context(|| format!("cannot connect to {}", self.socket.display()))?;
        write_frame(&mut stream, &Request::Attach { id }).context("cannot send the attach")?;
        let closer = stream
            .try_clone()
            .context("cannot clone the attach stream")?;
        let closed = Arc::new(AtomicBool::new(false));
        let reader_closed = Arc::clone(&closed);
        std::thread::Builder::new()
            .name("kyra-attach".into())
            .spawn(move || {
                let reason = pump(&mut stream, &on_event);
                if !reader_closed.load(Ordering::SeqCst) {
                    on_event(AttachEvent::Ended { reason });
                }
            })
            .context("cannot start the attach reader")?;
        Ok(AttachHandle { closer, closed })
    }
}

/// The daemon is gone and a new one could not be started; its text is meant for the user as is.
#[derive(Debug)]
pub struct DaemonUnreachable;

impl std::fmt::Display for DaemonUnreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Kyra's session service stopped and could not be started again."
        )
    }
}

impl std::error::Error for DaemonUnreachable {}

/// Nothing accepted the connection, so the request was never sent.
#[derive(Debug)]
struct NotConnected(std::io::Error);

impl std::fmt::Display for NotConnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the session service is not answering: {}", self.0)
    }
}

impl std::error::Error for NotConnected {}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A daemon this client started, and the process that answered once the socket was up.
struct Started {
    pid: u32,
    serving: Option<libc::pid_t>,
}

impl Started {
    /// A second daemon that lost the lock exits, and the first keeps answering: then these differ.
    /// With no pid from the system there is nothing to tell, so the start counts as ours.
    fn ours(&self) -> bool {
        self.serving
            .is_none_or(|serving| libc::pid_t::try_from(self.pid) == Ok(serving))
    }
}

/// Spawns `bin serve` and waits until it answers on `socket`.
fn start_daemon(home: &Path, bin: &Path, socket: &Path) -> Result<Started> {
    let pid = spawn_daemon(home, bin)?;
    let start = Instant::now();
    loop {
        match probe(socket) {
            Ok(serving) => return Ok(Started { pid, serving }),
            Err(error) if start.elapsed() >= SPAWN_DEADLINE => {
                return Err(error).with_context(|| {
                    format!(
                        "daemon started by {} never answered on {}",
                        bin.display(),
                        socket.display()
                    )
                })
            }
            Err(_) => sleep(SPAWN_POLL),
        }
    }
}

/// Sends SIGTERM to the service `pid` and waits for the process to be gone: while it lives it may
/// still hold the socket or the instance lock.
fn terminate(pid: libc::pid_t) -> Result<()> {
    // SAFETY: plain syscall on the process that just answered on this client's socket.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == -1 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(error).context("cannot stop the session service");
        }
    }
    let start = Instant::now();
    // SAFETY: signal 0 only probes for existence.
    while unsafe { libc::kill(pid, 0) } == 0 {
        if start.elapsed() >= STOP_DEADLINE {
            bail!("the session service did not stop, so no other was started");
        }
        sleep(SPAWN_POLL);
    }
    Ok(())
}

/// A connection for request/reply traffic: both directions time out after `REQUEST_TIMEOUT`.
pub(super) fn connect(socket: &Path) -> Result<UnixStream> {
    let stream = UnixStream::connect(socket).map_err(NotConnected)?;
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    Ok(stream)
}

/// Sends one request on a fresh connection and returns the daemon's single reply.
fn round_trip(socket: &Path, req: &Request) -> Result<Message> {
    let mut stream = connect(socket)?;
    write_frame(&mut stream, req).context("cannot send the request")?;
    read_frame(&mut stream).context("cannot read the reply")
}

/// Alive means it answered a real request: a bare connect-and-close shows up in the daemon as a
/// client that hung up before setup.
fn probe(socket: &Path) -> Result<Option<libc::pid_t>> {
    let mut stream = connect(socket)?;
    let serving = peer_pid(&stream);
    write_frame(&mut stream, &Request::List).context("cannot send the request")?;
    read_frame::<_, Message>(&mut stream).context("cannot read the reply")?;
    Ok(serving)
}

/// Pid of the process that listens on the other end of `stream`, if the system says.
#[cfg(target_os = "macos")]
fn peer_pid(stream: &UnixStream) -> Option<libc::pid_t> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: `pid` and `len` outlive the call and `len` is the size of `pid`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            std::ptr::addr_of_mut!(pid).cast(),
            &mut len,
        )
    };
    (rc == 0 && pid > 0).then_some(pid)
}

#[cfg(target_os = "linux")]
fn peer_pid(stream: &UnixStream) -> Option<libc::pid_t> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` outlive the call and `len` is the size of `cred`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::addr_of_mut!(cred).cast(),
            &mut len,
        )
    };
    (rc == 0 && cred.pid > 0).then_some(cred.pid)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn peer_pid(_stream: &UnixStream) -> Option<libc::pid_t> {
    None
}

/// Forwards frames until the stream ends and returns why it ended.
fn pump(stream: &mut UnixStream, on_event: &impl Fn(AttachEvent)) -> String {
    loop {
        match read_frame::<_, Message>(stream) {
            Ok(Message::Error { code, message }) => {
                on_event(AttachEvent::Message(Message::Error {
                    code: code.clone(),
                    message: message.clone(),
                }));
                return format!("daemon error {code}: {message}");
            }
            Ok(message) => on_event(AttachEvent::Message(message)),
            Err(FrameError::Eof) => return "the daemon closed the stream".into(),
            Err(error) => return error.to_string(),
        }
    }
}

/// Closes its attach connection when dropped.
pub struct AttachHandle {
    closer: UnixStream,
    closed: Arc<AtomicBool>,
}

impl Drop for AttachHandle {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
        // Fails only when the peer already closed the socket, which is the state we want.
        let _ = self.closer.shutdown(Shutdown::Both);
    }
}

/// Starts `bin serve` in its own session so it outlives this process; stdio goes to `sessiond.log`.
fn spawn_daemon(home: &Path, bin: &Path) -> Result<u32> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)
        .with_context(|| format!("cannot create {}", home.display()))?;
    let log_path = home.join("sessiond.log");
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
        .with_context(|| format!("cannot open {}", log_path.display()))?;
    let log_err = log.try_clone().context("cannot clone the daemon log")?;
    let mut command = Command::new(bin);
    command
        .arg("serve")
        .env("KYRA_HOME", home)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err);
    // SAFETY: the closure only calls async-signal-safe `setsid` between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("cannot start {}", bin.display()))?;
    let pid = child.id();
    // Reap the child when it exits (e.g. a second daemon losing the lock) so it never lingers as a zombie.
    std::thread::Builder::new()
        .name("kyra-reap".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .context("cannot start the daemon reaper")?;
    if pid == 0 {
        bail!("spawned daemon reported pid 0");
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Racing requests reach `revive` one after another: the first one reports, the rest find it done.
    #[test]
    fn a_service_replaced_before_the_gate_is_reported_once() {
        let home = tempfile::tempdir().expect("home");
        let listener = UnixListener::bind(home.path().join("sessiond.sock")).expect("bind");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("stream");
                let _ = read_frame::<_, Request>(&mut stream);
                let _ = write_frame(&mut stream, &Message::Sessions(vec![]));
            }
        });
        let reported = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&reported);
        let client = DaemonClient::connect_or_spawn(home.path(), Path::new("/nonexistent"))
            .expect("connect")
            .with_on_respawn(move || {
                count.fetch_add(1, Ordering::SeqCst);
            });
        let answering = client.serving_pid();
        client.revive().expect("the same service");
        assert_eq!(reported.load(Ordering::SeqCst), 0);

        // The one this client knew, and had started, is gone.
        *relock(&client.serving) = Some(1);
        *relock(&client.spawned_pid) = Some(1);
        client.revive().expect("someone else's service");
        client.revive().expect("the same service again");
        assert_eq!(reported.load(Ordering::SeqCst), 1);
        assert_eq!(client.serving_pid(), answering);
        assert_eq!(client.spawned_pid(), None);
    }

    #[test]
    fn restart_without_a_known_pid_stops_nothing() {
        let home = tempfile::tempdir().expect("home");
        let listener = UnixListener::bind(home.path().join("sessiond.sock")).expect("bind");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("stream");
                let _ = read_frame::<_, Request>(&mut stream);
                let _ = write_frame(&mut stream, &Message::Sessions(vec![]));
            }
        });
        let reported = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&reported);
        let client = DaemonClient::connect_or_spawn(home.path(), Path::new("/nonexistent"))
            .expect("connect")
            .with_on_respawn(move || {
                count.fetch_add(1, Ordering::SeqCst);
            });
        // What a system that cannot tell who answers leaves behind.
        *relock(&client.serving) = None;

        let error = client.restart().expect_err("no pid to signal");

        assert!(error.to_string().contains("which process"), "{error:#}");
        assert_eq!(reported.load(Ordering::SeqCst), 0);
    }
}
