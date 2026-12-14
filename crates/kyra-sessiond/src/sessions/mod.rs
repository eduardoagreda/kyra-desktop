//! What a terminal session is; knows nothing of sockets or disk.

mod registry;
mod scrollback;
mod session;

pub use registry::{ChangeListener, Registry, RegistryError};
pub use scrollback::{Scrollback, MAX_BYTES, MAX_LINES};
pub use session::{Attachment, OnExit, OnOutput, Session};
