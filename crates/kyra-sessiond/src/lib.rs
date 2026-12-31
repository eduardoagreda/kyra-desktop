//! Session daemon core: terminal sessions that outlive the app.

pub mod entry;
pub mod installer;
pub mod ipc;
pub mod log;
pub mod paths;
pub mod persistence;
pub mod place;
mod pty;
pub mod sessions;
pub mod shutdown;
