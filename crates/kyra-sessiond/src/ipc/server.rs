//! Accept loop and per-connection request handling.

use super::{Instance, IpcError};
use crate::sessions::{Registry, RegistryError};
use kyra_protocol::{
    read_frame, write_frame, Bytes, FrameError, Message, Request, SessionId, REPLAY_CHUNK,
    SERVICE_VERSION,
};
use std::fs;
use std::io;
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// macOS `sun_path` holds 104 bytes including the NUL.
const MAX_SOCKET_PATH: usize = 103;
const ACCEPT_RETRY: Duration = Duration::from_millis(50);
/// A client that accepts no bytes for this long is cut off instead of pinning a thread forever.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Binds the socket (owner-only) and serves connections until an accept-loop-fatal error.
/// The instance lock proves no live owner, so a leftover socket file is removed first.
pub fn serve(instance: &Instance, registry: Arc<Registry>) -> Result<(), IpcError> {
    let path = instance.socket_path();
    if path.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(IpcError::SocketPathTooLong {
            path,
            max: MAX_SOCKET_PATH,
        });
    }
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(IpcError::io(format!("remove stale {}", path.display()), e)),
    }
    let listener = UnixListener::bind(&path)
        .map_err(|e| IpcError::io(format!("bind {}", path.display()), e))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
        .map_err(|e| IpcError::io(format!("chmod {}", path.display()), e))?;

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let registry = Arc::clone(&registry);
                let spawned = thread::Builder::new()
                    .name("kyra-conn".into())
                    .spawn(move || Connection::run(stream, &registry));
                if let Err(error) = spawned {
                    crate::daemon_log!("cannot start connection thread: {error}");
                }
            }
            Err(error) => {
                crate::daemon_log!("accept failed: {error}");
                thread::sleep(ACCEPT_RETRY);
            }
        }
    }
    Ok(())
}

/// The write half, shared by the request loop and the attach forwarders; one frame at a time.
#[derive(Clone)]
struct Connection {
    writer: Arc<Mutex<UnixStream>>,
    /// Closes the socket without taking the writer lock, which a stuck write may hold.
    closer: Arc<UnixStream>,
    attached: Arc<Mutex<Vec<(SessionId, u64)>>>,
}

impl Connection {
    fn run(stream: UnixStream, registry: &Arc<Registry>) {
        let conn = match Connection::new(&stream) {
            Ok(conn) => conn,
            Err(error) if peer_gone(&error) => return,
            Err(error) => return crate::daemon_log!("cannot set up connection: {error}"),
        };
        let mut reader = stream;
        conn.serve_requests(&mut reader, registry);
        conn.detach_all(registry);
    }

    fn new(stream: &UnixStream) -> io::Result<Self> {
        let writer = stream.try_clone()?;
        writer.set_write_timeout(Some(WRITE_TIMEOUT))?;
        Ok(Connection {
            writer: Arc::new(Mutex::new(writer)),
            closer: Arc::new(stream.try_clone()?),
            attached: Arc::new(Mutex::new(Vec::new())),
        })
    }

    fn serve_requests(&self, reader: &mut UnixStream, registry: &Arc<Registry>) {
        loop {
            let outcome = match read_frame::<_, Request>(reader) {
                Ok(request) => self.handle(request, registry),
                Err(FrameError::Eof) => return,
                Err(FrameError::Json(error)) => self.send(&Message::Error {
                    code: "bad_request".into(),
                    message: error.to_string(),
                }),
                Err(error) => return crate::daemon_log!("closing connection: {error}"),
            };
            if outcome.is_err() {
                return;
            }
        }
    }

    /// Unsubscribes every attachment so idle forwarders end with the connection.
    fn detach_all(&self, registry: &Registry) {
        let attached =
            std::mem::take(&mut *self.attached.lock().unwrap_or_else(PoisonError::into_inner));
        for (id, token) in attached {
            registry.detach(&id, token);
        }
    }

    fn send(&self, message: &Message) -> io::Result<()> {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        write_frame(&mut *writer, message)
    }

    fn handle(&self, request: Request, registry: &Arc<Registry>) -> io::Result<()> {
        let reply = match request {
            Request::Create(spec) => registry.create(spec).map(Message::Created),
            Request::List => Ok(Message::Sessions(registry.list_located())),
            Request::Attach { id } => return self.attach(&id, registry),
            Request::Input {
                id,
                data: Bytes(data),
            } => registry.write_input(&id, &data).map(|()| Message::Ok),
            Request::Resize { id, cols, rows } => {
                registry.resize(&id, cols, rows).map(|()| Message::Ok)
            }
            Request::Kill { id } => registry.kill(&id).map(|()| Message::Ok),
            Request::Forget { id } => registry.forget(&id).map(|()| Message::Ok),
            Request::Seen { id, change } => registry.see(&id, change).map(|()| Message::Ok),
            Request::AgentSummary => Ok(Message::Agents(registry.agents())),
            Request::StopAgent { id } => registry.stop_agent(&id).map(|()| Message::Ok),
            Request::Version => Ok(Message::Version {
                service: SERVICE_VERSION,
            }),
        };
        self.send(&reply.unwrap_or_else(|error| error_message(&error)))
    }

    /// Replays in `REPLAY_CHUNK` frames plus `ReplayEnd`, then forwards the live stream from its own
    /// thread so requests keep flowing.
    fn attach(&self, id: &str, registry: &Arc<Registry>) -> io::Result<()> {
        let attachment = match registry.attach(id) {
            Ok(attachment) => attachment,
            Err(error) => return self.send(&error_message(&error)),
        };
        // Recorded before any send so a failed send still unsubscribes on close.
        self.attached
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id.to_string(), attachment.token));
        for chunk in attachment.replay.chunks(REPLAY_CHUNK) {
            self.send(&Message::Replay {
                id: id.to_string(),
                data: Bytes(chunk.to_vec()),
            })?;
        }
        self.send(&Message::ReplayEnd { id: id.to_string() })?;
        let conn = self.clone();
        let live = attachment.live;
        thread::Builder::new()
            .name("kyra-attach".into())
            .spawn(move || conn.forward(&live))
            .map(drop)
    }

    /// Ends with the client's `Exited`, or closes the socket when the stream was cut (a lagging
    /// subscriber was dropped, or a write failed) so the client reconnects and re-replays.
    fn forward(&self, live: &Receiver<Message>) {
        for message in live {
            let last = matches!(message, Message::Exited { .. });
            if self.send(&message).is_err() {
                break;
            }
            if last {
                return;
            }
        }
        let _ = self.closer.shutdown(Shutdown::Both);
    }
}

/// Setup on a socket whose client already hung up fails this way (macOS gives EINVAL): nothing to report.
fn peer_gone(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EINVAL | libc::ENOTCONN | libc::EPIPE)
    )
}

fn error_message(error: &RegistryError) -> Message {
    let code = match error {
        RegistryError::UnknownSession(_) => "unknown_session",
        RegistryError::Spawn(_) => "spawn_failed",
        RegistryError::Io(_) => "io_error",
        RegistryError::Kill(_) => "kill_failed",
        RegistryError::Resize(_) => "resize_failed",
        RegistryError::StillRunning(_) => "still_running",
        RegistryError::BadCwd(_) => "bad_cwd",
        RegistryError::NoAgent(_) => "no_agent",
    };
    Message::Error {
        code: code.into(),
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_hung_up_peer_counts_as_gone() {
        let gone = [libc::EINVAL, libc::ENOTCONN, libc::EPIPE];
        let kept = [libc::EMFILE, libc::ENOBUFS, libc::EBADF];
        let classify = |codes: &[i32]| {
            codes
                .iter()
                .filter(|&&code| peer_gone(&io::Error::from_raw_os_error(code)))
                .count()
        };
        assert_eq!(classify(&gone), 3);
        assert_eq!(classify(&kept), 0);
        assert!(!peer_gone(&io::Error::other("no errno")));
    }
}
