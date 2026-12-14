//! Talking to `kyra-sessiond`: locating it, starting it, and its socket protocol. No Tauri imports.

mod client;

pub use client::{AttachEvent, AttachHandle, DaemonClient};

use anyhow::{Context, Result};
use std::env;
use std::path::PathBuf;

/// `$KYRA_HOME`, else `~/Library/Application Support/Kyra`; must match the daemon's own resolution.
pub fn kyra_home() -> PathBuf {
    if let Some(home) = env::var_os("KYRA_HOME") {
        return PathBuf::from(home);
    }
    let user_home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    user_home.join("Library/Application Support/Kyra")
}

/// `$KYRA_SESSIOND_BIN`, else the sidecar bundled next to the app executable.
pub fn sessiond_bin() -> Result<PathBuf> {
    if let Some(bin) = env::var_os("KYRA_SESSIOND_BIN") {
        return Ok(PathBuf::from(bin));
    }
    let exe = env::current_exe().context("cannot locate the app executable")?;
    let dir = exe
        .parent()
        .context("app executable has no parent directory")?;
    Ok(dir.join("kyra-sessiond"))
}
