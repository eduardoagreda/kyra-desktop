//! What the daemon keeps on disk; never imported by `sessions/`.

mod snapshot;

pub use snapshot::{preserve_previous, read_snapshot, snapshot_path, write_snapshot};
