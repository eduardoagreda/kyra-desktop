//! Terminals lost with a session service that stopped: the app keeps its own list, because the service replaces
//! `sessions.prev.json` on every start. The service's file is only read, never changed.

use crate::commands::private_file::write_atomic;
use anyhow::{Context, Result};
use kyra_protocol::{SessionId, SessionInfo, SessionStatus};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

pub const FILE: &str = "lost.json";
/// Where a damaged file goes, so that the next save does not erase the list for good.
const DAMAGED: &str = "lost.damaged.json";
/// The file the session service keeps of the list it had before its last start.
const PREVIOUS: &str = "sessions.prev.json";
const PREVIOUS_VERSION: u32 = 1;

/// One read-change-write at a time: a listing and a dismissal must not overwrite each other.
static BUSY: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Memory {
    /// Every session found lost so far, oldest first, until the author dismisses it.
    sessions: Vec<SessionInfo>,
    /// Ids the author removed: the previous file may still list them.
    dismissed: Vec<SessionId>,
}

#[derive(Deserialize)]
struct Previous {
    version: u32,
    sessions: Vec<SessionInfo>,
}

/// The saved list. A missing file or a damaged one (set aside) is an empty list; any other read error is an
/// error, so the caller never saves an empty list over a file it could not read.
fn load(dir: &Path) -> Result<Memory> {
    let path = dir.join(FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Memory::default()),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        eprintln!(
            "kyra: {} is damaged, starting empty: {error}",
            path.display()
        );
        if let Err(error) = fs::rename(&path, dir.join(DAMAGED)) {
            eprintln!("kyra: cannot keep {} aside: {error}", path.display());
        }
        Memory::default()
    }))
}

fn save(dir: &Path, memory: &Memory) -> Result<()> {
    write_atomic(dir, FILE, &serde_json::to_vec_pretty(memory)?)
}

/// What the service had running before its last start. A missing or unusable file gives nothing, and is no error.
fn previous(kyra_home: &Path) -> Vec<SessionInfo> {
    let path = kyra_home.join(PREVIOUS);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("kyra: cannot read {}: {error}", path.display());
            }
            return vec![];
        }
    };
    match serde_json::from_slice::<Previous>(&bytes) {
        Ok(previous) if previous.version == PREVIOUS_VERSION => previous.sessions,
        _ => {
            eprintln!("kyra: ignoring {}: not a usable list", path.display());
            vec![]
        }
    }
}

/// The sessions that were running when the service last stopped and that it no longer has (`live`), plus those
/// found on earlier starts, minus the dismissed ones. Saves the list when it grew.
pub fn collect(
    kyra_home: &Path,
    config_dir: &Path,
    live: &[SessionId],
) -> Result<Vec<SessionInfo>> {
    let _busy = BUSY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut memory = load(config_dir)?;
    let mut grew = false;
    for session in previous(kyra_home) {
        let known = memory.sessions.iter().any(|s| s.id == session.id);
        if session.status == SessionStatus::Running
            && !known
            && !memory.dismissed.contains(&session.id)
            && !live.contains(&session.id)
        {
            memory.sessions.push(session);
            grew = true;
        }
    }
    if grew {
        save(config_dir, &memory)?;
    }
    Ok(memory
        .sessions
        .into_iter()
        .filter(|s| !live.contains(&s.id) && !memory.dismissed.contains(&s.id))
        .collect())
}

/// Removes one for good: the service's file may keep listing it, and it does not come back.
pub fn dismiss(config_dir: &Path, id: &str) -> Result<()> {
    let _busy = BUSY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut memory = load(config_dir)?;
    memory.sessions.retain(|s| s.id != id);
    if !memory.dismissed.iter().any(|d| d == id) {
        memory.dismissed.push(id.to_string());
    }
    save(config_dir, &memory)
}
