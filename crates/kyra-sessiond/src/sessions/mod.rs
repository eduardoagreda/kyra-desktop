//! What a terminal session is; knows nothing of sockets or disk.

pub(crate) mod agent;
mod registry;
mod scrollback;
mod session;
pub(crate) mod status;

pub use agent::{agent_among, front_among, Member, STOP_GRACE};
pub use registry::{ChangeListener, Registry, RegistryError};
pub use scrollback::{Scrollback, MAX_BYTES, MAX_LINES};
pub use session::{Attachment, OnExit, OnOutput, Session};
