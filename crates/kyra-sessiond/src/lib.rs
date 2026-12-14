//! Session daemon core: terminal sessions that outlive the app.

pub mod ipc;
pub mod paths;
pub mod persistence;
mod pty;
pub mod sessions;
