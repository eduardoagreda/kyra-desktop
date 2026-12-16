//! What a terminal's branch changed, read from the installed git. No Tauri types here; commands wrap it.

pub mod changes;
pub mod file;
pub mod git;
pub mod watch;

pub use changes::{Base, ChangeKind, ChangedFile, Changes};
pub use file::{file_view, inside, FileView, Line, LineKind, WHOLE_FILE_LIMIT};
pub use git::Git;
pub use watch::ReviewWatcher;
