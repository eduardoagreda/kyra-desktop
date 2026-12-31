//! The copy of Kyra's state made before an update, and putting it back.
#![cfg(unix)]

use kyra_desktop_lib::commands::preferences::{self, Preferences};
use kyra_desktop_lib::commands::review::ReviewState;
use kyra_desktop_lib::update::{
    keep_state, put_state_back, update_dir_in, Dir, UpdateError, STATE_FILES,
};
use kyra_desktop_lib::{lost, worktree_memory};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Every file and folder under `root`: its mode, and its bytes when it is a file.
fn tree(root: &Path) -> BTreeMap<PathBuf, (u32, Option<Vec<u8>>)> {
    let mut found = BTreeMap::new();
    let mut left = vec![root.to_owned()];
    while let Some(folder) = left.pop() {
        for entry in fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            let meta = fs::symlink_metadata(&path).expect("metadata");
            let bytes = if meta.is_dir() {
                left.push(path.clone());
                None
            } else {
                Some(fs::read(&path).unwrap_or_default())
            };
            let name = path.strip_prefix(root).expect("inside").to_owned();
            found.insert(name, (meta.permissions().mode() & 0o7777, bytes));
        }
    }
    found
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
}

/// A folder where a file was: nothing can copy it, whoever runs the tests.
fn uncopiable(path: &Path) {
    fs::remove_file(path).expect("removed");
    fs::create_dir(path).expect("a folder in its place");
}

/// An entry the system refuses to remove, until this is dropped.
struct Fixed(PathBuf);

impl Fixed {
    fn new(path: PathBuf) -> Self {
        assert!(chflags("uchg", &path));
        Self(path)
    }
}

impl Drop for Fixed {
    fn drop(&mut self) {
        // Not asserted: a panic while a test unwinds ends the whole test binary.
        chflags("nouchg", &self.0);
    }
}

/// Lets everything under `0` be removed again when it goes, wherever it was moved to.
struct Unfix(PathBuf);

impl Drop for Unfix {
    fn drop(&mut self) {
        let _ = Command::new("/usr/bin/chflags")
            .args(["-R", "nouchg"])
            .arg(&self.0)
            .status();
    }
}

fn chflags(flag: &str, path: &Path) -> bool {
    Command::new("/usr/bin/chflags")
        .arg(flag)
        .arg(path)
        .status()
        .is_ok_and(|status| status.success())
}

struct Kyra {
    _scratch: tempfile::TempDir,
    config: PathBuf,
    home: PathBuf,
}

fn kyra() -> Kyra {
    let scratch = tempfile::tempdir().expect("scratch");
    let config = scratch.path().join("config");
    let home = scratch.path().join("home");
    fs::create_dir(&config).expect("config");
    fs::create_dir(&home).expect("home");
    Kyra {
        _scratch: scratch,
        config,
        home,
    }
}

impl Kyra {
    fn path(&self, dir: Dir, name: &str) -> PathBuf {
        match dir {
            Dir::Config => self.config.join(name),
            Dir::Home => self.home.join(name),
        }
    }

    /// The five state files, each with its own bytes and mode.
    fn fill(&self) {
        for (at, (dir, name)) in STATE_FILES.iter().enumerate() {
            let path = self.path(*dir, name);
            fs::write(&path, format!("{name} as it was\n")).expect("a state file");
            mode(&path, if at % 2 == 0 { 0o600 } else { 0o640 });
        }
    }

    fn files(&self) -> BTreeMap<PathBuf, (u32, Option<Vec<u8>>)> {
        let mut all = BTreeMap::new();
        for (dir, name) in STATE_FILES {
            let path = self.path(*dir, name);
            if let Ok(meta) = fs::metadata(&path) {
                let bytes = fs::read(&path).ok();
                all.insert(path, (meta.permissions().mode() & 0o7777, bytes));
            }
        }
        all
    }

    fn kept(&self) -> PathBuf {
        self.home.join("update/state")
    }

    fn aside(&self) -> PathBuf {
        self.home.join("update/state.old")
    }

    /// A keeping ended between its two renames: the copy of before is moved aside, and the new one is still
    /// where it was made.
    fn cut(&self) {
        fs::rename(self.kept(), self.aside()).expect("cut");
        fs::create_dir(self.home.join("update/state.part")).expect("the new one");
    }

    /// A copy that was replaced and not removed, with nothing under `state`.
    fn replaced_and_left(&self) {
        keep_state(&self.config, &self.home).expect("kept");
        fs::rename(self.kept(), self.aside()).expect("left");
    }
}

#[test]
fn the_state_files_are_the_ones_kyra_writes() {
    let kyra = kyra();
    preferences::save(&kyra.config, &Preferences::default()).expect("preferences");
    worktree_memory::save(&kyra.config, &Default::default()).expect("worktrees");
    lost::dismiss(&kyra.config, "an-id").expect("lost");
    let repo = kyra.config.with_file_name("repo");
    let init = Command::new("git")
        .args(["init", "-q"])
        .arg(&repo)
        .status()
        .expect("git");
    assert!(init.success());
    ReviewState::with_store(&kyra.home)
        .changes(repo.to_str().expect("utf-8"))
        .expect("a review");
    let named: Vec<_> = STATE_FILES.to_vec();
    assert_eq!(
        named,
        [
            (Dir::Config, "preferences.json"),
            (Dir::Config, "worktrees.json"),
            (Dir::Config, "lost.json"),
            (Dir::Home, "sessions.json"),
            (Dir::Home, "reviewed.json"),
        ]
    );
    for (dir, name) in STATE_FILES {
        if *name != "sessions.json" {
            assert!(kyra.path(*dir, name).is_file(), "{name}");
        }
    }
    // The session service writes this one, and it is no part of the app: its name is read where it is.
    let service = include_str!("../../../../crates/kyra-sessiond/src/persistence/snapshot.rs");
    let declared = service.lines().any(|line| {
        line.trim_start_matches("pub(crate) ")
            .trim_start_matches("pub ")
            .strip_prefix("const ")
            .is_some_and(|rest| rest.ends_with(": &str = \"sessions.json\";"))
    });
    assert!(declared);
}

#[test]
fn the_state_is_copied_with_its_modes_and_a_missing_file_is_skipped() {
    let kyra = kyra();
    kyra.fill();
    fs::remove_file(kyra.config.join("lost.json")).expect("no lost list");
    let before = kyra.files();

    keep_state(&kyra.config, &kyra.home).expect("kept");

    assert_eq!(kyra.files(), before, "the originals are untouched");
    let kept = tree(&kyra.kept());
    let names: Vec<_> = kept.keys().map(|p| p.to_str().expect("utf-8")).collect();
    assert_eq!(
        names,
        [
            "config",
            "config/preferences.json",
            "config/worktrees.json",
            "home",
            "home/reviewed.json",
            "home/sessions.json",
        ]
    );
    for (name, path) in [
        (
            "config/preferences.json",
            kyra.config.join("preferences.json"),
        ),
        ("home/reviewed.json", kyra.home.join("reviewed.json")),
    ] {
        assert_eq!(kept[Path::new(name)], before[&path], "{name}");
    }
}

#[test]
fn a_state_kept_again_replaces_the_one_of_before() {
    let kyra = kyra();
    kyra.fill();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    fs::remove_file(kyra.home.join("sessions.json")).expect("removed");
    keep_state(&kyra.config, &kyra.home).expect("kept again");
    assert!(!kyra.kept().join("home/sessions.json").exists());
    let update: Vec<_> = fs::read_dir(kyra.home.join("update"))
        .expect("the folder")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(update, ["state"]);
}

#[test]
fn a_copy_that_fails_half_way_leaves_no_copy_and_the_state_as_it_was() {
    let kyra = kyra();
    kyra.fill();
    // The last one of the list: the others are already copied when it fails.
    uncopiable(&kyra.home.join("reviewed.json"));
    let before = tree(&kyra.config);

    let error = keep_state(&kyra.config, &kyra.home).expect_err("it cannot be read");

    assert!(
        matches!(&error, UpdateError::State(why) if why.contains("reviewed.json")),
        "{error}"
    );
    assert_eq!(tree(&kyra.config), before);
    let left: Vec<_> = tree(&kyra.home.join("update")).into_keys().collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn the_state_of_an_update_not_settled_yet_is_not_replaced() {
    let kyra = kyra();
    kyra.fill();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    fs::write(kyra.home.join("update/pending.json"), "{}").expect("pending");
    fs::write(kyra.config.join("preferences.json"), "of the new version").expect("changed");
    let before = tree(&kyra.home.join("update"));

    let error = keep_state(&kyra.config, &kyra.home).expect_err("pending");

    assert!(matches!(error, UpdateError::State(_)), "{error}");
    assert_eq!(tree(&kyra.home.join("update")), before);
}

#[test]
fn put_state_back_restores_the_bytes_and_removes_what_did_not_exist() {
    let kyra = kyra();
    kyra.fill();
    fs::remove_file(kyra.config.join("lost.json")).expect("no lost list");
    let before = kyra.files();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    for (dir, name) in STATE_FILES {
        fs::write(kyra.path(*dir, name), "of the new version").expect("changed");
    }
    fs::remove_file(kyra.config.join("worktrees.json")).expect("removed by the new one");
    fs::write(kyra.config.join("other.json"), "not state").expect("another file");

    put_state_back(&kyra.config, &kyra.home).expect("put back");

    assert_eq!(kyra.files(), before);
    assert!(!kyra.config.join("lost.json").exists());
    let names: Vec<_> = tree(&kyra.config).into_keys().collect();
    assert_eq!(
        names,
        ["other.json", "preferences.json", "worktrees.json"].map(PathBuf::from)
    );
}

#[test]
fn with_no_copy_kept_nothing_is_removed() {
    let kyra = kyra();
    kyra.fill();
    let before = kyra.files();

    let error = put_state_back(&kyra.config, &kyra.home).expect_err("no copy");

    assert!(matches!(error, UpdateError::State(_)), "{error}");
    assert_eq!(kyra.files(), before);
}

#[test]
fn a_copy_that_cannot_be_read_back_changes_nothing() {
    let kyra = kyra();
    kyra.fill();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    for (dir, name) in STATE_FILES {
        fs::write(kyra.path(*dir, name), "of the new version").expect("changed");
    }
    uncopiable(&kyra.kept().join("home/reviewed.json"));
    let config = tree(&kyra.config);
    let files = kyra.files();

    let error = put_state_back(&kyra.config, &kyra.home).expect_err("it cannot be read");

    assert!(
        matches!(&error, UpdateError::State(why) if why.contains("reviewed.json")),
        "{error}"
    );
    assert_eq!(kyra.files(), files);
    assert_eq!(tree(&kyra.config), config, "no temporary file left");
}

#[test]
fn a_file_that_cannot_take_its_place_is_an_error_and_putting_back_can_be_run_again() {
    let kyra = kyra();
    kyra.fill();
    let before = kyra.files();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    for (dir, name) in STATE_FILES {
        fs::write(kyra.path(*dir, name), "of the new version").expect("changed");
    }
    // Nothing can be renamed over a folder that holds something.
    let taken = kyra.home.join("sessions.json");
    fs::remove_file(&taken).expect("removed");
    fs::create_dir_all(taken.join("inside")).expect("a folder in its place");
    let kept = tree(&kyra.kept());

    let error = put_state_back(&kyra.config, &kyra.home).expect_err("it is taken");

    assert!(
        matches!(&error, UpdateError::State(why) if why.contains("sessions.json")),
        "{error}"
    );
    assert_eq!(tree(&kyra.kept()), kept);
    for folder in [&kyra.config, &kyra.home] {
        let left: Vec<_> = tree(folder)
            .into_keys()
            .filter(|path| path.to_str().is_some_and(|p| p.ends_with("update-tmp")))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    fs::remove_dir_all(&taken).expect("freed");
    put_state_back(&kyra.config, &kyra.home).expect("put back");
    assert_eq!(kyra.files(), before);
}

#[test]
fn the_folder_of_an_update_is_the_persons_alone() {
    let kyra = kyra();
    let folder = update_dir_in(&kyra.home).expect("made");
    assert_eq!(folder, kyra.home.join("update"));
    let meta = fs::metadata(&folder).expect("there");
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
}

#[test]
fn an_update_folder_that_others_could_open_is_closed_to_them() {
    let kyra = kyra();
    fs::create_dir(kyra.home.join("update")).expect("there before");
    mode(&kyra.home.join("update"), 0o755);
    let folder = update_dir_in(&kyra.home).expect("tightened");
    let meta = fs::metadata(&folder).expect("there");
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_copy_moved_aside_by_a_keeping_that_was_cut_is_still_put_back() {
    let kyra = kyra();
    kyra.fill();
    let before = kyra.files();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    // Ended between the two renames of the next keeping: nothing under `state`.
    kyra.cut();
    fs::write(kyra.config.join("preferences.json"), "of the new version").expect("changed");

    put_state_back(&kyra.config, &kyra.home).expect("put back");

    assert_eq!(kyra.files(), before);
}

#[test]
fn a_keeping_that_fails_after_one_that_was_cut_leaves_the_earlier_copy() {
    let kyra = kyra();
    kyra.fill();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    let kept = tree(&kyra.kept());
    kyra.cut();
    uncopiable(&kyra.home.join("reviewed.json"));

    keep_state(&kyra.config, &kyra.home).expect_err("it cannot be read");

    assert_eq!(tree(&kyra.kept()), kept);
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "locks a file with chflags, and an update is installed on macOS only"
)]
fn a_half_made_copy_that_cannot_be_removed_is_not_published() {
    let kyra = kyra();
    kyra.fill();
    fs::remove_file(kyra.home.join("sessions.json")).expect("no list of sessions");
    let left = kyra.home.join("update/state.part/home");
    fs::create_dir_all(&left).expect("left by an earlier attempt");
    fs::write(left.join("sessions.json"), "of long ago").expect("a stale file");
    let _fixed = Fixed::new(left.join("sessions.json"));

    let error = keep_state(&kyra.config, &kyra.home).expect_err("it cannot be cleared");

    assert!(
        matches!(&error, UpdateError::State(why) if why.contains("state.part")),
        "{error}"
    );
    assert!(!kyra.kept().exists());
}

#[test]
fn a_copy_that_was_replaced_and_left_is_not_put_back_as_the_state() {
    let kyra = kyra();
    kyra.fill();
    kyra.replaced_and_left();
    fs::write(kyra.config.join("preferences.json"), "of since then").expect("changed");
    let files = kyra.files();

    let error = put_state_back(&kyra.config, &kyra.home).expect_err("there is no copy");

    assert!(matches!(error, UpdateError::State(_)), "{error}");
    assert_eq!(kyra.files(), files);
    assert!(!kyra.kept().exists());
}

#[test]
fn a_copy_that_was_replaced_and_left_does_not_survive_the_next_keeping() {
    let kyra = kyra();
    kyra.fill();
    kyra.replaced_and_left();
    // The keeping fails once the new copy is begun: what is left is what a cut there leaves.
    uncopiable(&kyra.home.join("reviewed.json"));

    keep_state(&kyra.config, &kyra.home).expect_err("it cannot be read");

    assert!(!kyra.aside().exists());
    assert!(!kyra.kept().exists());
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "locks a file with chflags, and an update is installed on macOS only"
)]
fn an_earlier_copy_that_cannot_be_removed_does_not_stop_a_keeping() {
    let kyra = kyra();
    kyra.fill();
    keep_state(&kyra.config, &kyra.home).expect("kept");
    let update = kyra.home.join("update");
    for left in ["state.old", "state.gone"] {
        fs::create_dir(update.join(left)).expect("left by an earlier keeping");
        fs::write(update.join(left).join("stays"), "x").expect("its file");
    }
    let _old = Unfix(kyra.home.clone());
    for left in ["state.old", "state.gone"] {
        assert!(chflags("uchg", &update.join(left).join("stays")));
    }
    fs::write(kyra.config.join("preferences.json"), "of now").expect("changed");

    keep_state(&kyra.config, &kyra.home).expect("kept");
    keep_state(&kyra.config, &kyra.home).expect("and again");

    assert_eq!(
        fs::read(kyra.kept().join("config/preferences.json")).expect("there"),
        b"of now"
    );
    assert!(!kyra.aside().exists());
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "locks a file with chflags, and an update is installed on macOS only"
)]
fn an_earlier_copy_that_cannot_be_moved_out_of_the_way_is_an_error() {
    let kyra = kyra();
    kyra.fill();
    kyra.replaced_and_left();
    let _fixed = Fixed::new(kyra.aside());

    let error = keep_state(&kyra.config, &kyra.home).expect_err("it stays where it is");

    assert!(
        matches!(&error, UpdateError::State(why) if why.contains("state.old")),
        "{error}"
    );
    assert!(!kyra.kept().exists());
}
