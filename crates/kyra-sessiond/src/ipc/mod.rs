//! Unix-socket adapter: translates `Request` into registry calls and registry results into `Message`.

mod instance;
mod server;

pub use instance::Instance;
pub use server::serve;

use std::fmt;
use std::io;
use std::path::PathBuf;

#[derive(Debug)]
pub enum IpcError {
    AlreadyRunning(PathBuf),
    SocketPathTooLong { path: PathBuf, max: usize },
    Io { what: String, source: io::Error },
}

impl IpcError {
    fn io(what: impl Into<String>, source: io::Error) -> Self {
        Self::Io {
            what: what.into(),
            source,
        }
    }
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning(lock) => {
                write!(f, "already running (lock held: {})", lock.display())
            }
            Self::SocketPathTooLong { path, max } => {
                write!(
                    f,
                    "socket path too long (limit {max} bytes): {}",
                    path.display()
                )
            }
            Self::Io { what, source } => write!(f, "{what}: {source}"),
        }
    }
}

impl std::error::Error for IpcError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
