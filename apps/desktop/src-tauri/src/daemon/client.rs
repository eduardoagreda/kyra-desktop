//! Unix-socket client for the session daemon: connect-or-spawn, requests, attach streams.

use super::InputChannel;
use anyhow::{bail, Context, Result};
use kyra_protocol::{read_frame, write_frame, FrameError, Message, Request, SessionId};
use serde::Serialize;
use std::fs::{DirBuilder, OpenOptions};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

const SPAWN_DEADLINE: Duration = Duration::from_secs(3);
const SPAWN_POLL: Duration = Duration::from_millis(20);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// What an attach stream delivers to its callback.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "event", content = "data")]
pub enum AttachEvent {
    /// A daemon message: `Replay`* then one `ReplayEnd`, then live `Output`/`Exited`.
    Message(Message),
    /// Last event of a stream: any frame error, EOF or daemon `Error` reply. The UI must reattach.
    Ended { reason: String },
}

/// Handle on one daemon socket; every request and attach uses its own connection, input its own channel.
pub struct DaemonClient {
    socket: PathBuf,
    spawned_pid: Option<u32>,
    input_timeout: Duration,
}

impl DaemonClient {
    /// Connects to the daemon in `home`, spawning `bin serve` detached (own session) when none answers.
    pub fn connect_or_spawn(home: &Path, bin: &Path) -> Result<Self> {
        let socket = home.join("sessiond.sock");
        if probe(&socket).is_ok() {
            return Ok(Self {
                socket,
                spawned_pid: None,
                input_timeout: REQUEST_TIMEOUT,
            });
        }
        let pid = spawn_daemon(home, bin)?;
        let start = Instant::now();
        loop {
            match probe(&socket) {
                Ok(()) => {
                    return Ok(Self {
                        socket,
                        spawned_pid: Some(pid),
                        input_timeout: REQUEST_TIMEOUT,
                    })
                }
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

    /// How long a caller waits for the daemon to confirm one input (default: the request timeout).
    pub fn with_input_timeout(mut self, timeout: Duration) -> Self {
        self.input_timeout = timeout;
        self
    }

    /// True only when this client's `connect_or_spawn` started the daemon.
    pub fn spawned(&self) -> bool {
        self.spawned_pid.is_some()
    }

    /// Pid of the daemon this client started, if it did.
    pub fn spawned_pid(&self) -> Option<u32> {
        self.spawned_pid
    }

    /// Sends one request on a fresh connection and returns the daemon's single reply.
    pub fn request(&self, req: Request) -> Result<Message> {
        round_trip(&self.socket, &req)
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

/// A connection for request/reply traffic: both directions time out after `REQUEST_TIMEOUT`.
pub(super) fn connect(socket: &Path) -> Result<UnixStream> {
    let stream = UnixStream::connect(socket)
        .with_context(|| format!("cannot connect to {}", socket.display()))?;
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
fn probe(socket: &Path) -> Result<()> {
    round_trip(socket, &Request::List).map(drop)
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
