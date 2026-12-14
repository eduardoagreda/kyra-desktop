//! Accept loop and per-connection request handling.

use super::{Instance, IpcError};
use crate::sessions::{Registry, RegistryError};
use kyra_protocol::{read_frame, write_frame, Bytes, FrameError, Message, Request};
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

/// macOS `sun_path` holds 104 bytes including the NUL.
const MAX_SOCKET_PATH: usize = 103;
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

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
                    eprintln!("kyra-sessiond: cannot start connection thread: {error}");
                }
            }
            Err(error) => {
                eprintln!("kyra-sessiond: accept failed: {error}");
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
}

impl Connection {
    fn run(stream: UnixStream, registry: &Arc<Registry>) {
        let writer = match stream.try_clone() {
            Ok(writer) => writer,
            Err(error) => return eprintln!("kyra-sessiond: cannot clone connection: {error}"),
        };
        let conn = Connection {
            writer: Arc::new(Mutex::new(writer)),
        };
        let mut reader = stream;
        loop {
            let outcome = match read_frame::<_, Request>(&mut reader) {
                Ok(request) => conn.handle(request, registry),
                Err(FrameError::Eof) => return,
                Err(FrameError::Json(error)) => conn.send(&Message::Error {
                    code: "bad_request".into(),
                    message: error.to_string(),
                }),
                Err(error) => return eprintln!("kyra-sessiond: closing connection: {error}"),
            };
            if outcome.is_err() {
                return;
            }
        }
    }

    fn send(&self, message: &Message) -> io::Result<()> {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        write_frame(&mut *writer, message)
    }

    fn handle(&self, request: Request, registry: &Arc<Registry>) -> io::Result<()> {
        let reply = match request {
            Request::Create(spec) => registry.create(spec).map(Message::Created),
            Request::List => Ok(Message::Sessions(registry.list())),
            Request::Attach { id } => return self.attach(&id, registry),
            Request::Input {
                id,
                data: Bytes(data),
            } => registry.write_input(&id, &data).map(|()| Message::Ok),
            Request::Resize { id, cols, rows } => {
                registry.resize(&id, cols, rows).map(|()| Message::Ok)
            }
            Request::Kill { id } => registry.kill(&id).map(|()| Message::Ok),
        };
        self.send(&reply.unwrap_or_else(|error| error_message(&error)))
    }

    /// Replays first, then forwards the live stream from its own thread so requests keep flowing.
    fn attach(&self, id: &str, registry: &Arc<Registry>) -> io::Result<()> {
        let (replay, live) = match registry.attach(id) {
            Ok(attached) => attached,
            Err(error) => return self.send(&error_message(&error)),
        };
        self.send(&Message::Replay {
            id: id.to_string(),
            data: Bytes(replay),
        })?;
        let conn = self.clone();
        let spawned = thread::Builder::new()
            .name("kyra-attach".into())
            .spawn(move || conn.forward(&live));
        spawned.map(drop)
    }

    fn forward(&self, live: &Receiver<Message>) {
        for message in live {
            let last = matches!(message, Message::Exited { .. });
            if self.send(&message).is_err() || last {
                return;
            }
        }
    }
}

fn error_message(error: &RegistryError) -> Message {
    let code = match error {
        RegistryError::UnknownSession(_) => "unknown_session",
        RegistryError::Spawn(_) => "spawn_failed",
        RegistryError::Io(_) => "io_error",
        RegistryError::Kill(_) => "kill_failed",
        RegistryError::Resize(_) => "resize_failed",
    };
    Message::Error {
        code: code.into(),
        message: error.to_string(),
    }
}
