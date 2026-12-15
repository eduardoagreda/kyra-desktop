//! What a terminal's branch changed, read from the installed git. No Tauri types here; commands wrap it.

pub mod changes;
pub mod git;

pub use changes::{Base, ChangeKind, ChangedFile, Changes};
pub use git::Git;
