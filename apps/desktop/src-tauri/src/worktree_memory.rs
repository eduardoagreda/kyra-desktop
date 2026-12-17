//! Which worktree each lane reviews, and which worktrees Kyra already knew: one private JSON file next to the
//! preferences.

use crate::commands::private_file::write_atomic;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

pub const FILE: &str = "worktrees.json";
/// Where a damaged file goes, so that the next save does not erase the author's choices for good.
const DAMAGED: &str = "worktrees.damaged.json";

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum By {
    Author,
    Kyra,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub root: String,
    pub by: By,
}

/// A lane whose terminal is in the repo `home` reviews `root`, a checkout of the repo `main_root`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Away {
    pub home: String,
    pub main_root: String,
    pub root: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct WorktreeMemory {
    /// Main root → the worktree roots seen so far.
    pub known: BTreeMap<String, Vec<String>>,
    /// Lane id → main root → what that lane reviews there.
    pub choices: BTreeMap<String, BTreeMap<String, Choice>>,
    /// Lane id → the checkout of another repo it reviews.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub away: BTreeMap<String, Away>,
    /// Lane id → checkout of another repo → what it was at when the author dismissed its notice.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dismissed: BTreeMap<String, BTreeMap<String, String>>,
}

/// The saved memory. A missing file or a damaged one (logged) gives an empty memory; any other read error is an
/// error, so the caller never saves an empty memory over a file it could not read.
pub fn load(dir: &Path) -> Result<WorktreeMemory> {
    let path = dir.join(FILE);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(WorktreeMemory::default())
        }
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
        WorktreeMemory::default()
    }))
}

pub fn save(dir: &Path, memory: &WorktreeMemory) -> Result<()> {
    write_atomic(dir, FILE, &serde_json::to_vec_pretty(memory)?)
}
