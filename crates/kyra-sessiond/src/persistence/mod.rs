//! What the daemon keeps on disk; never imported by `sessions/`.

mod snapshot;

pub use snapshot::{read_snapshot, write_snapshot};
