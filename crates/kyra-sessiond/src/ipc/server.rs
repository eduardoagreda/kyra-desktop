//! Accept loop and per-connection request handling.

use super::{Instance, IpcError};
use crate::sessions::{Registry, RegistryError};
use kyra_os::channel::{self, BindError, Listener, Stream};
use kyra_protocol::{
    read_frame, write_frame, Bytes, FrameError, Message, Request, SessionId, REPLAY_CHUNK,
    SERVICE_VERSION,
};
use std::io;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

const ACCEPT_RETRY: Duration = Duration::from_millis(50);
/// A client that accepts no bytes for this long is cut off instead of pinning a thread forever.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Binds the socket (owner-only) and serves connections until an accept-loop-fatal error.
/// The instance lock proves no live owner, so a leftover socket file is removed first.
pub fn serve(instance: &Instance, registry: Arc<Registry>) -> Result<(), IpcError> {
    let path = instance.socket_path();
    let listener = match Listener::bind(&path) {
        Ok(listener) => listener,
        Err(BindError::TooLong { max }) => return Err(IpcError::SocketPathTooLong { path, max }),
        Err(BindError::Failed { doing, source }) => {
            return Err(IpcError::io(format!("{doing} {}", path.display()), source))
        }
    };

    loop {
        match listener.accept() {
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
}

/// The write half, shared by the request loop and the attach forwarders; one frame at a time.
#[derive(Clone)]
struct Connection {
    writer: Arc<Mutex<Stream>>,
    /// Closes the socket without taking the writer lock, which a stuck write may hold.
    closer: Arc<Stream>,
    attached: Arc<Mutex<Vec<(SessionId, u64)>>>,
}

impl Connection {
    fn run(stream: Stream, registry: &Arc<Registry>) {
        let conn = match Connection::new(&stream) {
            Ok(conn) => conn,
            Err(error) if channel::is_peer_gone(&error) => return,
            Err(error) => return crate::daemon_log!("cannot set up connection: {error}"),
        };
        let mut reader = stream;
        conn.serve_requests(&mut reader, registry);
        conn.detach_all(registry);
    }

    fn new(stream: &Stream) -> io::Result<Self> {
        let writer = stream.try_clone()?;
        writer.set_write_timeout(Some(WRITE_TIMEOUT))?;
        Ok(Connection {
            writer: Arc::new(Mutex::new(writer)),
            closer: Arc::new(stream.try_clone()?),
            attached: Arc::new(Mutex::new(Vec::new())),
        })
    }

    fn serve_requests(&self, reader: &mut Stream, registry: &Arc<Registry>) {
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
        let _ = self.closer.close();
    }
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
