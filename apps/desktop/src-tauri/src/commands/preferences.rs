//! The app's own preferences (not the daemon's): one JSON file in the app config folder, owner-only.

use super::private_file::write_atomic;
use super::session::CommandError;
use crate::shell::{self, ShellChoice};
use crate::update::is_release_version;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use tauri::{AppHandle, Manager, Runtime};

const FILE: &str = "preferences.json";

/// How the review and the terminal share the window.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewLayout {
    /// Code and document side by side, the terminal in a strip below.
    #[default]
    SideBySide,
    /// Terminal, Code and Docs take the whole space in turns.
    OneAtATime,
}

/// Where the tree of a lane's documents is.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum DocTree {
    /// Over the document, when its name is clicked.
    #[default]
    Popover,
    /// Beside the document, always in sight.
    Beside,
    /// In the left column, under the lanes.
    Sidebar,
}

/// How a lane says what it shows: its terminal, its code and its document.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum LaneShows {
    /// Small icons beside the lane's name.
    #[default]
    Icons,
    /// A line of icons with their names.
    Line,
}

/// The language of the interface.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    /// The one the system is set to, when Kyra has it; English otherwise.
    #[default]
    System,
    En,
    Es,
}

/// What Cmd+Q does and how the review is laid out. A missing, unknown or damaged field keeps its default and
/// never costs the others theirs.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    /// Show the quit dialog; false means Cmd+Q applies `stop_agents` and quits at once.
    pub confirm_quit: bool,
    pub stop_agents: bool,
    pub review_layout: ReviewLayout,
    /// The share of the review's width that the document has, beside the code.
    pub docs_share: f64,
    /// The height of the terminal's strip under the review, in px.
    pub terminal_strip_px: u32,
    pub doc_tree: DocTree,
    pub lane_shows: LaneShows,
    /// How opaque the window is, in percent: below 100 the desktop shows through a glass effect.
    pub window_opacity: u8,
    /// The version whose news the author last saw, `x.y.z`; none before the first run.
    pub seen_version: Option<String>,
    pub language: Language,
    /// Whether Kyra asks for its latest release; off, it never asks by itself.
    pub check_updates: bool,
    /// Whether the pre-releases are offered too.
    pub prereleases: bool,
    /// The last version whose dialog was shown and closed, `x.y.z`: it does not open by itself again. That version
    /// stays pending.
    pub announced_version: Option<String>,
    /// What each agent is asked to do before an update; none is the default text.
    pub save_request: Option<String>,
    /// The shell new terminals open in. Only Windows has the choice.
    pub shell: ShellChoice,
    /// The person was told Git Bash is missing and chose to go without it: it is not told again. Only Windows.
    pub git_bash_skipped: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            confirm_quit: true,
            stop_agents: true,
            review_layout: ReviewLayout::default(),
            docs_share: 0.45,
            terminal_strip_px: 144,
            doc_tree: DocTree::default(),
            lane_shows: LaneShows::default(),
            window_opacity: 100,
            seen_version: None,
            language: Language::default(),
            check_updates: true,
            prereleases: false,
            announced_version: None,
            save_request: None,
            shell: ShellChoice::default(),
            git_bash_skipped: false,
        }
    }
}

impl<'de> Deserialize<'de> for Preferences {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let serde_json::Value::Object(map) = serde_json::Value::deserialize(deserializer)? else {
            return Err(D::Error::custom("the preferences are not an object"));
        };
        fn field<T: serde::de::DeserializeOwned>(
            map: &serde_json::Map<String, serde_json::Value>,
            key: &str,
        ) -> Option<T> {
            serde_json::from_value(map.get(key)?.clone()).ok()
        }
        let default = Self::default();
        Ok(Self {
            confirm_quit: field(&map, "confirmQuit").unwrap_or(default.confirm_quit),
            stop_agents: field(&map, "stopAgents").unwrap_or(default.stop_agents),
            review_layout: field(&map, "reviewLayout").unwrap_or(default.review_layout),
            docs_share: field::<f64>(&map, "docsShare")
                .filter(|share| *share > 0.0 && *share < 1.0)
                .unwrap_or(default.docs_share),
            terminal_strip_px: field::<u32>(&map, "terminalStripPx")
                .filter(|px| *px <= MAX_STRIP_PX)
                .unwrap_or(default.terminal_strip_px),
            doc_tree: field(&map, "docTree").unwrap_or(default.doc_tree),
            lane_shows: field(&map, "laneShows").unwrap_or(default.lane_shows),
            window_opacity: field::<u8>(&map, "windowOpacity")
                .filter(|opacity| (MIN_OPACITY..=100).contains(opacity))
                .unwrap_or(default.window_opacity),
            seen_version: field::<String>(&map, "seenVersion").filter(|v| is_version(v)),
            language: field(&map, "language").unwrap_or(default.language),
            check_updates: field(&map, "checkUpdates").unwrap_or(default.check_updates),
            prereleases: field(&map, "prereleases").unwrap_or(default.prereleases),
            announced_version: field::<String>(&map, "announcedVersion")
                .filter(|v| is_release_version(v)),
            save_request: field::<String>(&map, "saveRequest")
                .filter(|text| text.len() <= MAX_REQUEST_BYTES),
            shell: field(&map, "shell").unwrap_or(default.shell),
            git_bash_skipped: field(&map, "gitBashSkipped").unwrap_or(default.git_bash_skipped),
        })
    }
}

/// `x.y.z` with numbers only, as the app's own version is written.
fn is_version(text: &str) -> bool {
    let parts: Vec<&str> = text.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit())
        })
}

/// It is typed into a terminal: a longer one is a damaged field.
const MAX_REQUEST_BYTES: usize = 4096;

/// Below it the text over a busy desktop is hard to read.
pub const MIN_OPACITY: u8 = 30;

/// Beyond any screen: a larger number is a damaged field, not a choice.
const MAX_STRIP_PX: u32 = 10_000;

/// The saved preferences; a missing, unreadable or malformed file gives the defaults.
pub fn load(dir: &Path) -> Preferences {
    fs::read(dir.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes a 0600 temp file, fsyncs it and renames it over the old one, so a crash leaves one whole file.
pub fn save(dir: &Path, preferences: &Preferences) -> Result<()> {
    write_atomic(dir, FILE, &serde_json::to_vec_pretty(preferences)?)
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
    // Before the write: a choice that cannot be saved still holds for this session, as in the window.
    shell::choose(preferences.shell);
    Ok(save(&dir, &preferences)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    /// `write_atomic`'s temp file for `FILE`.
    const TMP: &str = "preferences.json.tmp";

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).expect("metadata").permissions().mode() & 0o777
    }

    #[test]
    fn a_missing_or_malformed_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let defaults = Preferences::default();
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
            review_layout: ReviewLayout::OneAtATime,
            docs_share: 0.6,
            terminal_strip_px: 200,
            doc_tree: DocTree::Sidebar,
            lane_shows: LaneShows::Line,
            window_opacity: 70,
            seen_version: None,
            language: Language::Es,
            check_updates: false,
            prereleases: true,
            announced_version: Some("0.4.0".into()),
            save_request: Some("Write it down.".into()),
            shell: ShellChoice::PowerShell,
            git_bash_skipped: true,
        };
        save(dir.path(), &chosen).expect("save");
        assert_eq!(load(dir.path()), chosen);
        fs::write(dir.path().join(FILE), r#"{"confirmQuit":false}"#).expect("seed");
        assert_eq!(
            load(dir.path()),
            Preferences {
                confirm_quit: false,
                ..Preferences::default()
            }
        );
    }

    fn load_from(body: &str) -> Preferences {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::write(dir.path().join(FILE), body).expect("seed");
        load(dir.path())
    }

    #[test]
    fn an_old_preferences_file_keeps_its_values_and_gains_the_defaults() {
        let loaded = load_from(r#"{"confirmQuit":false,"stopAgents":false}"#);
        assert_eq!(
            loaded,
            Preferences {
                confirm_quit: false,
                stop_agents: false,
                ..Preferences::default()
            }
        );
        assert_eq!(loaded.review_layout, ReviewLayout::SideBySide);
    }

    #[test]
    fn a_file_written_before_the_seen_version_keeps_every_choice_and_its_opacity() {
        let written_before = r#"{
  "confirmQuit": false,
  "stopAgents": true,
  "reviewLayout": "one-at-a-time",
  "docsShare": 0.6,
  "terminalStripPx": 200,
  "docTree": "sidebar",
  "laneShows": "line",
  "windowOpacity": 45
}"#;
        assert_eq!(
            load_from(written_before),
            Preferences {
                confirm_quit: false,
                stop_agents: true,
                review_layout: ReviewLayout::OneAtATime,
                docs_share: 0.6,
                terminal_strip_px: 200,
                doc_tree: DocTree::Sidebar,
                lane_shows: LaneShows::Line,
                window_opacity: 45,
                seen_version: None,
                language: Language::System,
                check_updates: true,
                prereleases: false,
                announced_version: None,
                save_request: None,
                shell: ShellChoice::GitBash,
                git_bash_skipped: false,
            }
        );
    }

    #[test]
    fn the_request_to_agents_is_the_default_unless_a_text_within_four_kib_was_chosen() {
        assert_eq!(load_from("{}").save_request, None);
        let dir = tempfile::tempdir().expect("tempdir");
        for text in ["", "Write it down.", &"é".repeat(2048)] {
            let chosen = Preferences {
                save_request: Some(text.into()),
                ..Preferences::default()
            };
            save(dir.path(), &chosen).expect("save");
            assert_eq!(load(dir.path()), chosen);
        }
        let written = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(written.contains(r#""saveRequest": "é"#), "{written}");
        let too_long = format!(r#""{}""#, "a".repeat(4097));
        for damaged in ["7", "true", r#"["x"]"#, too_long.as_str()] {
            let loaded = load_from(&format!(
                r#"{{"saveRequest":{damaged},"windowOpacity":70}}"#
            ));
            assert_eq!(
                (loaded.save_request, loaded.window_opacity),
                (None, 70),
                "{damaged}"
            );
        }
    }

    #[test]
    fn the_shell_is_git_bash_unless_powershell_was_chosen() {
        assert_eq!(load_from("{}").shell, ShellChoice::GitBash);
        assert_eq!(
            load_from(r#"{"shell":"powershell"}"#).shell,
            ShellChoice::PowerShell
        );
        let loaded = load_from(r#"{"shell":"zsh","windowOpacity":45}"#);
        assert_eq!(
            (loaded.shell, loaded.window_opacity),
            (ShellChoice::GitBash, 45)
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            shell: ShellChoice::PowerShell,
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""shell": "powershell""#), "{text}");
        assert_eq!(load(dir.path()), chosen);
        save(dir.path(), &Preferences::default()).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""shell": "git-bash""#), "{text}");
    }

    #[test]
    fn git_bash_is_told_as_missing_until_it_was_skipped() {
        assert!(!load_from("{}").git_bash_skipped);
        assert!(load_from(r#"{"gitBashSkipped":true}"#).git_bash_skipped);
        let loaded = load_from(r#"{"gitBashSkipped":"yes","windowOpacity":45}"#);
        assert_eq!(
            (loaded.git_bash_skipped, loaded.window_opacity),
            (false, 45)
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            git_bash_skipped: true,
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""gitBashSkipped": true"#), "{text}");
    }

    #[test]
    fn the_language_follows_the_system_unless_one_was_chosen() {
        assert_eq!(load_from("{}").language, Language::System);
        assert_eq!(load_from(r#"{"language":"es"}"#).language, Language::Es);
        let loaded = load_from(r#"{"language":"fr","windowOpacity":45}"#);
        assert_eq!(
            (loaded.language, loaded.window_opacity),
            (Language::System, 45)
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            language: Language::En,
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""language": "en""#), "{text}");
    }

    #[test]
    fn any_version_a_release_may_carry_is_kept_as_announced() {
        let dir = tempfile::tempdir().expect("tempdir");
        for version in ["0.4.0-rc.1", "0.4.0+build.7", "0.4.0-beta.2+001"] {
            let chosen = Preferences {
                announced_version: Some(version.into()),
                ..Preferences::default()
            };
            save(dir.path(), &chosen).expect("save");
            assert_eq!(load(dir.path()), chosen);
        }
        let too_long = format!("0.4.0+{}", "b".repeat(59));
        for damaged in ["0.4", "latest", "04.0.0", too_long.as_str()] {
            let loaded = load_from(&format!(r#"{{"announcedVersion":"{damaged}"}}"#));
            assert_eq!(loaded.announced_version, None, "{damaged}");
        }
    }

    #[test]
    fn the_version_last_seen_reads_back_and_a_damaged_one_is_none() {
        assert_eq!(load_from("{}").seen_version, None);
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            seen_version: Some("0.3.0".into()),
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""seenVersion": "0.3.0""#), "{text}");
        assert_eq!(load(dir.path()), chosen);
        for damaged in [r#""0.3""#, r#""x.y.z""#, "3", r#""0.3.0-beta""#] {
            let loaded = load_from(&format!(
                r#"{{"seenVersion":{damaged},"windowOpacity":70}}"#
            ));
            assert_eq!(
                (loaded.seen_version, loaded.window_opacity),
                (None, 70),
                "{damaged}"
            );
        }
    }

    #[test]
    fn a_file_without_the_update_fields_checks_for_updates_and_has_announced_none() {
        let loaded = load_from(r#"{"confirmQuit":false,"seenVersion":"0.2.9"}"#);
        assert_eq!(
            loaded,
            Preferences {
                confirm_quit: false,
                seen_version: Some("0.2.9".into()),
                check_updates: true,
                announced_version: None,
                ..Preferences::default()
            }
        );
    }

    #[test]
    fn the_update_choices_read_back_and_a_damaged_one_loses_only_itself() {
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            check_updates: false,
            prereleases: true,
            announced_version: Some("0.3.0".into()),
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""checkUpdates": false"#), "{text}");
        assert!(text.contains(r#""prereleases": true"#), "{text}");
        assert!(text.contains(r#""announcedVersion": "0.3.0""#), "{text}");
        assert_eq!(load(dir.path()), chosen);
        let loaded = load_from(
            r#"{"checkUpdates":"no","prereleases":"yes","announcedVersion":"x","windowOpacity":70}"#,
        );
        assert_eq!(
            (
                loaded.check_updates,
                loaded.prereleases,
                loaded.announced_version,
                loaded.window_opacity
            ),
            (true, false, None, 70)
        );
    }

    #[test]
    fn an_unknown_layout_keeps_the_other_fields() {
        let loaded = load_from(r#"{"confirmQuit":false,"reviewLayout":"x","docsShare":0.6}"#);
        assert!(!loaded.confirm_quit);
        assert_eq!(loaded.review_layout, ReviewLayout::SideBySide);
        assert_eq!(loaded.docs_share, 0.6);
    }

    #[test]
    fn the_tree_of_documents_is_over_the_document_unless_another_place_was_chosen() {
        assert_eq!(load_from("{}").doc_tree, DocTree::Popover);
        assert_eq!(
            load_from(r#"{"docTree":"beside"}"#).doc_tree,
            DocTree::Beside
        );
        let loaded = load_from(r#"{"docTree":"x","docsShare":0.6}"#);
        assert_eq!(
            (loaded.doc_tree, loaded.docs_share),
            (DocTree::Popover, 0.6)
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            doc_tree: DocTree::Sidebar,
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(text.contains(r#""docTree": "sidebar""#), "{text}");
    }

    #[test]
    fn a_lane_says_what_it_shows_with_icons_unless_a_line_was_chosen() {
        assert_eq!(load_from("{}").lane_shows, LaneShows::Icons);
        assert_eq!(
            load_from(r#"{"laneShows":"line"}"#).lane_shows,
            LaneShows::Line
        );
        let loaded = load_from(r#"{"laneShows":"x","docTree":"beside"}"#);
        assert_eq!(
            (loaded.lane_shows, loaded.doc_tree),
            (LaneShows::Icons, DocTree::Beside)
        );
    }

    #[test]
    fn a_damaged_field_loses_only_itself() {
        let loaded = load_from(
            r#"{"confirmQuit":"no","stopAgents":false,"reviewLayout":"one-at-a-time","docsShare":7,"terminalStripPx":-3,"other":1}"#,
        );
        assert_eq!(
            loaded,
            Preferences {
                stop_agents: false,
                review_layout: ReviewLayout::OneAtATime,
                ..Preferences::default()
            }
        );
    }

    #[test]
    fn the_layout_is_written_as_the_frontend_names_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let chosen = Preferences {
            review_layout: ReviewLayout::OneAtATime,
            ..Preferences::default()
        };
        save(dir.path(), &chosen).expect("save");
        let text = fs::read_to_string(dir.path().join(FILE)).expect("read");
        assert!(
            text.contains(r#""reviewLayout": "one-at-a-time""#),
            "{text}"
        );
        assert!(text.contains(r#""terminalStripPx": 144"#), "{text}");
    }

    #[test]
    fn the_write_is_atomic_and_owner_only_even_over_a_loose_stale_temp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = dir.path().join("dev.kyra.desktop");
        fs::create_dir(&config).expect("config");
        fs::write(config.join(TMP), "x".repeat(10_000)).expect("stale tmp");
        #[cfg(unix)]
        fs::set_permissions(config.join(TMP), fs::Permissions::from_mode(0o644)).expect("loosen");
        save(&config, &Preferences::default()).expect("save");
        #[cfg(unix)]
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
        assert_eq!(load(&config), Preferences::default());
        #[cfg(unix)]
        assert_eq!(mode(&config), 0o700);
        #[cfg(unix)]
        assert_eq!(mode(&config.join(FILE)), 0o600);
    }
}
