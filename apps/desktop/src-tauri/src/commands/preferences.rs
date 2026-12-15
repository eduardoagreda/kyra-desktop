//! The app's own preferences (not the daemon's): one JSON file in the app config folder, owner-only.

use super::session::CommandError;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use tauri::{AppHandle, Manager, Runtime};

const FILE: &str = "preferences.json";
const TMP: &str = "preferences.json.tmp";

/// What Cmd+Q does; a missing field keeps its default.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    /// Show the quit dialog; false means Cmd+Q applies `stop_agents` and quits at once.
    pub confirm_quit: bool,
    pub stop_agents: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            confirm_quit: true,
            stop_agents: true,
        }
    }
}

/// The saved preferences; a missing, unreadable or malformed file gives the defaults.
pub fn load(dir: &Path) -> Preferences {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes a 0600 temp file, fsyncs it and renames it over the old one, so a crash leaves one whole file.
pub fn save(dir: &Path, preferences: &Preferences) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("cannot create {}", dir.display()))?;
    let bytes = serde_json::to_vec_pretty(preferences)?;
    let tmp = dir.join(TMP);
    write_private(&tmp, &bytes).with_context(|| format!("cannot write {}", tmp.display()))?;
    fs::rename(&tmp, dir.join(FILE)).context("cannot replace the preferences file")?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    // `mode` only applies on creation; a stale temp file may carry looser bits.
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[tauri::command]
pub fn preferences_load<R: Runtime>(app: AppHandle<R>) -> Result<Preferences, CommandError> {
    let dir = app
        .path()
        .app_config_dir()
        .context("no app config folder")?;
    Ok(load(&dir))
}

#[tauri::command]
pub fn preferences_save<R: Runtime>(
    app: AppHandle<R>,
    preferences: Preferences,
) -> Result<(), CommandError> {
    let dir = app
        .path()
        .app_config_dir()
        .context("no app config folder")?;
    Ok(save(&dir, &preferences)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[test]
    fn a_missing_or_malformed_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let defaults = Preferences {
            confirm_quit: true,
            stop_agents: true,
        };
        let mut loaded = vec![load(dir.path())];
        for body in ["{not json", "[]", r#"{"confirmQuit":"no"}"#] {
            fs::write(dir.path().join(FILE), body).expect("seed");
            loaded.push(load(dir.path()));
        }
        assert_eq!(loaded.iter().filter(|p| **p == defaults).count(), 4);
    }

    #[test]
    fn a_saved_choice_reads_back_and_a_missing_field_keeps_its_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            confirm_quit: false,
            stop_agents: false,
        };
        save(dir.path(), &chosen).expect("save");
        assert_eq!(load(dir.path()), chosen);
        fs::write(dir.path().join(FILE), r#"{"confirmQuit":false}"#).expect("seed");
        assert_eq!(
            load(dir.path()),
            Preferences {
                confirm_quit: false,
                stop_agents: true
            }
        );
    }

    #[test]
    fn the_write_is_atomic_and_owner_only_even_over_a_loose_stale_temp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("dev.kyra.desktop");
        fs::create_dir(&config).expect("config");
        fs::write(config.join(TMP), "x".repeat(10_000)).expect("stale tmp");
        fs::set_permissions(config.join(TMP), fs::Permissions::from_mode(0o644)).expect("loosen");
        save(&config, &Preferences::default()).expect("save");
        assert_eq!(mode(&config.join(FILE)), 0o600);
        assert!(
            !config.join(TMP).exists(),
            "the temp file was renamed into place"
        );
        let names: Vec<_> = fs::read_dir(&config)
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(FILE)]);
        assert_eq!(load(&config), Preferences::default());
    }

    #[test]
    fn a_missing_config_folder_is_created_owner_only() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("a/b");
        save(&config, &Preferences::default()).expect("save");
        assert_eq!(mode(&config), 0o700);
        assert_eq!(mode(&config.join(FILE)), 0o600);
    }
}
