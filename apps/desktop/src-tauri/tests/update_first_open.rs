//! The install steps after the new app is signed, and what settles them: the watcher and the first opening.
#![cfg(unix)]

use kyra_desktop_lib::update::{
    install, opened, recover, Install, Opened, Undone, UpdateError, Watcher,
};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

/// The script's own cases. Run here so that they are part of `cargo test`.
#[cfg(target_os = "macos")]
#[test]
fn the_watcher_script_passes_its_tests() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/update-watch.test.sh");
    let output = Command::new("sh").arg(script).output().expect("sh");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

struct Mac {
    _scratch: tempfile::TempDir,
    config: PathBuf,
    home: PathBuf,
    installed: PathBuf,
    new_app: PathBuf,
    watcher: Watcher,
    /// What the fake `open` opened, one version a line.
    log: PathBuf,
    /// When there is one, the new version opens well.
    opens: PathBuf,
    /// Stands for the old Kyra: the watcher waits for it.
    old: Child,
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().expect("a folder")).expect("folders");
    fs::write(path, text).expect("written");
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("mode");
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(30), "never: {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn mac() -> Mac {
    let scratch = tempfile::tempdir().expect("scratch");
    let root = scratch.path().canonicalize().expect("a real path");
    let config = root.join("config");
    let home = root.join("home");
    let installed = root.join("apps/Kyra.app");
    let new_app = root.join("apps/.kyra-unpack-1/Kyra.app");
    write(&installed.join("version"), "old");
    write(&new_app.join("version"), "new");
    write(&config.join("preferences.json"), "before");
    mode(&config.join("preferences.json"), 0o640);
    write(&home.join("sessions.json"), "the lanes");
    let log = root.join("opened.log");
    let opens = root.join("new-opens");
    let open = root.join("open");
    // The new version changes the state; one that opens well says so.
    write(
        &open,
        &format!(
            r#"#!/bin/sh
version=$(cat "$1/version")
echo "$version" >>'{log}'
[ "$version" = new ] || exit 0
echo changed >'{config}/preferences.json'
echo of-new >'{config}/lost.json'
[ ! -e '{opens}' ] || : >'{home}/update/opened'
"#,
            log = log.display(),
            config = config.display(),
            opens = opens.display(),
            home = home.display(),
        ),
    );
    mode(&open, 0o755);
    let old = Command::new("sleep").arg("120").spawn().expect("sleep");
    Mac {
        _scratch: scratch,
        config,
        home,
        installed,
        new_app,
        watcher: Watcher { open, seconds: 1 },
        log,
        opens,
        old,
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        self.quit_old();
        // A watcher holds the lock until it ends: none is left acting on a folder that is removed.
        let ended = freed(&self.update("lock"), Duration::from_secs(30));
        // A second panic while one unwinds would end the whole run, and hide the first.
        if !thread::panicking() {
            assert!(ended, "the watcher never ended");
        }
    }
}

/// Whether nothing holds the lock at `path` within `wait`; one that is not there is held by nothing.
fn freed(path: &Path, wait: Duration) -> bool {
    let Ok(lock) = fs::File::open(path) else {
        return true;
    };
    let start = Instant::now();
    while lock.try_lock().is_err() {
        if start.elapsed() >= wait {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

fn inode(path: &Path) -> u64 {
    fs::metadata(path).expect("there").ino()
}

#[test]
fn a_watcher_that_does_not_end_is_not_waited_for_without_end() {
    let scratch = tempfile::tempdir().expect("scratch");
    let path = scratch.path().join("lock");
    let held = fs::File::create(&path).expect("made");
    held.lock().expect("held");

    assert!(!freed(&path, Duration::from_millis(200)));
    held.unlock().expect("let go");
    assert!(freed(&path, Duration::from_millis(200)));
}

impl Mac {
    fn install(&self) -> Result<(), UpdateError> {
        install(&Install {
            new_app: &self.new_app,
            installed: &self.installed,
            config: &self.config,
            home: &self.home,
            from: "1.0.0",
            to: "1.1.0",
            restart_service: true,
            old_pid: self.old.id(),
            watcher: &self.watcher,
        })
    }

    fn quit_old(&mut self) {
        let _ = self.old.kill();
        let _ = self.old.wait();
    }

    fn update(&self, name: &str) -> PathBuf {
        self.home.join("update").join(name)
    }

    fn previous(&self) -> PathBuf {
        self.installed.with_file_name("Kyra.app.previous")
    }

    fn version(&self) -> Option<String> {
        read(&self.installed.join("version"))
    }

    /// Nothing of an update is left, apart from what a new app would replace.
    fn assert_as_it_was(&self) {
        assert_eq!(self.version().as_deref(), Some("old"));
        assert!(!self.previous().exists());
        assert!(!self.update("pending.json").exists());
        assert!(!self.update("pending.next.json").exists());
        assert!(!self.update("state").exists());
        assert_eq!(
            read(&self.config.join("preferences.json")).as_deref(),
            Some("before")
        );
    }
}

#[test]
fn an_install_keeps_the_state_swaps_the_app_and_leaves_a_watcher_waiting() {
    let mut mac = mac();
    fs::write(&mac.opens, "").expect("opens");
    let was = inode(&mac.installed);

    mac.install().expect("installed");

    assert_eq!(mac.version().as_deref(), Some("new"));
    assert_eq!(
        read(&mac.previous().join("version")).as_deref(),
        Some("old")
    );
    assert!(!mac.new_app.parent().expect("its folder").exists());
    let pending: serde_json::Value =
        serde_json::from_str(&read(&mac.update("pending.json")).expect("pending")).expect("json");
    assert_eq!(
        pending,
        serde_json::json!({
            "from": "1.0.0",
            "to": "1.1.0",
            "installed": mac.installed,
            "restart_service": true,
            "new_app": mac.new_app,
            "was": was,
        })
    );
    // `watch.sh` reads it at the end of the record.
    assert!(read(&mac.update("pending.json"))
        .expect("pending")
        .ends_with(&format!(",\"was\":{was}}}")));
    assert_eq!(
        read(&mac.update("state/config/preferences.json")).as_deref(),
        Some("before")
    );
    // What the watcher records before it starts to wait: the script runs.
    until("watching", || mac.update("service.pid").exists());
    thread::sleep(Duration::from_millis(600));
    assert_eq!(read(&mac.log), None, "the old Kyra has not ended");

    mac.quit_old();

    until("settled", || {
        !mac.update("pending.json").exists() && !mac.update("opened").exists()
    });
    assert_eq!(read(&mac.log).as_deref(), Some("new\n"));
    assert_eq!(mac.version().as_deref(), Some("new"));
    assert!(!mac.previous().exists());
    assert!(!mac.update("state").exists());
}

#[test]
fn a_new_version_that_does_not_open_leaves_the_app_and_the_state_as_they_were() {
    let mut mac = mac();
    mac.install().expect("installed");

    mac.quit_old();

    until("undone", || read(&mac.log).as_deref() == Some("new\nold\n"));
    mac.assert_as_it_was();
    assert_eq!(
        fs::metadata(mac.config.join("preferences.json"))
            .expect("preferences")
            .permissions()
            .mode()
            & 0o777,
        0o640
    );
    assert!(!mac.config.join("lost.json").exists());
    assert_eq!(
        read(&mac.home.join("sessions.json")).as_deref(),
        Some("the lanes")
    );
    assert_eq!(
        read(&mac.update("undone.json")).as_deref(),
        Some("{\"version\":\"1.1.0\",\"reason\":\"did-not-open\"}\n")
    );
}

#[test]
fn a_second_install_is_refused() {
    let mac = mac();
    mac.install().expect("installed");
    let second = mac
        .installed
        .with_file_name(".kyra-unpack-2")
        .join("Kyra.app");
    write(&second.join("version"), "newer");
    let pending = read(&mac.update("pending.json"));
    fs::write(mac.config.join("preferences.json"), "since").expect("changed");

    let error = install(&Install {
        new_app: &second,
        installed: &mac.installed,
        config: &mac.config,
        home: &mac.home,
        from: "1.1.0",
        to: "1.2.0",
        restart_service: false,
        old_pid: mac.old.id(),
        watcher: &mac.watcher,
    })
    .expect_err("one is under way");

    assert!(matches!(error, UpdateError::Busy), "{error}");
    assert_eq!(mac.version().as_deref(), Some("new"));
    assert_eq!(
        read(&mac.previous().join("version")).as_deref(),
        Some("old")
    );
    assert_eq!(read(&mac.update("pending.json")), pending);
    assert_eq!(
        read(&mac.update("state/config/preferences.json")).as_deref(),
        Some("before")
    );
    assert!(!second.exists(), "the refused app is removed");
}

#[test]
fn a_swap_that_fails_leaves_nothing_pending_and_can_be_tried_again() {
    let mac = mac();
    fs::remove_dir_all(&mac.new_app).expect("no new app");

    let error = mac.install().expect_err("nothing to put in place");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    mac.assert_as_it_was();
    assert_eq!(read(&mac.log), None);
    // The watcher of the failed one is gone, and holds nothing.
    write(&mac.new_app.join("version"), "new");
    mac.install().expect("installed");
}

#[test]
fn a_state_that_cannot_be_copied_is_named_and_nothing_moves() {
    let mac = mac();
    // A folder where the file goes: no user can copy it, root included.
    fs::remove_file(mac.home.join("sessions.json")).expect("removed");
    fs::create_dir(mac.home.join("sessions.json")).expect("in the way");

    let error = mac.install().expect_err("it cannot be read");

    assert!(
        matches!(&error, UpdateError::State(why) if why.contains("sessions.json")),
        "{error}"
    );
    assert!(error
        .to_string()
        .starts_with("Kyra's state could not be copied"));
    mac.assert_as_it_was();
    assert!(!mac.new_app.exists());
}

#[test]
fn a_version_that_is_not_one_is_refused_before_anything_moves() {
    let mac = mac();

    let error = install(&Install {
        new_app: &mac.new_app,
        installed: &mac.installed,
        config: &mac.config,
        home: &mac.home,
        from: "1.0.0",
        to: "1.1.0\",\"reason\":\"x",
        restart_service: false,
        old_pid: mac.old.id(),
        watcher: &mac.watcher,
    })
    .expect_err("it would break the report");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    mac.assert_as_it_was();
}

#[test]
fn the_log_of_an_earlier_watcher_is_kept() {
    let mac = mac();
    write(&mac.update("watch.log"), "what went wrong before\n");

    mac.install().expect("installed");

    assert!(read(&mac.update("watch.log"))
        .expect("the log")
        .starts_with("what went wrong before\n"));
}

#[test]
fn what_an_update_nothing_watches_left_does_not_block_the_next() {
    let mac = mac();
    write(&mac.update("pending.json"), "{}");
    write(&mac.update("opened"), "");
    write(&mac.update("undone.json"), "{}");
    write(&mac.update("undoing"), "");
    write(&mac.update("restored"), "");
    write(&mac.previous().join("version"), "older");

    mac.install().expect("installed");

    assert_eq!(
        read(&mac.previous().join("version")).as_deref(),
        Some("old")
    );
    assert!(read(&mac.update("pending.json")).is_some_and(|text| text.contains("1.1.0")));
    for stale in ["opened", "undone.json", "undoing", "restored"] {
        assert!(!mac.update(stale).exists(), "{stale}");
    }
}

impl Mac {
    fn opened(&self, current: &str) -> Opened {
        opened(&self.config, &self.home, current, &self.watcher).expect("opened")
    }

    /// What an install leaves when whoever watched it is gone: the new app in place and the earlier one kept.
    fn unwatched(&self, pending: &str) {
        write(&self.installed.join("version"), "new");
        write(&self.previous().join("version"), "old");
        write(&self.update("state/config/preferences.json"), "before");
        fs::create_dir_all(self.update("state/home")).expect("the copy");
        let text = serde_json::json!({
            "from": "1.0.0",
            "to": "1.1.0",
            "installed": self.installed,
            "restart_service": true,
            "was": inode(&self.previous()),
        });
        write(&self.update(pending), &text.to_string());
    }
}

fn undone(reason: &str) -> Option<Undone> {
    Some(Undone {
        version: "1.1.0".into(),
        reason: reason.into(),
    })
}

#[test]
fn the_new_version_says_it_opened_and_the_watcher_keeps_it() {
    let mut mac = mac();
    mac.watcher.seconds = 20;
    mac.install().expect("installed");
    mac.quit_old();
    until("opened", || read(&mac.log).is_some());

    let first = mac.opened("1.1.0");

    assert!(first.restart_service);
    assert_eq!(first.undone, None);
    // A window loaded again restarts nothing.
    assert!(!mac.opened("1.1.0").restart_service);
    until("settled", || {
        !mac.update("pending.json").exists() && !mac.update("opened").exists()
    });
    assert_eq!(mac.version().as_deref(), Some("new"));
    assert!(!mac.previous().exists());
    assert!(!mac.update("state").exists());
}

#[test]
fn an_opening_nothing_watched_settles_the_update() {
    for pending in ["pending.json", "pending.next.json"] {
        let mac = mac();
        mac.unwatched(pending);

        assert!(mac.opened("1.1.0").restart_service, "{pending}");

        until("settled", || {
            !mac.previous().exists()
                && !mac.update("state").exists()
                && !mac.update(pending).exists()
                && !mac.update("opened").exists()
        });
        assert_eq!(mac.version().as_deref(), Some("new"));
        assert_eq!(read(&mac.log), None, "nothing is opened");
    }
}

#[test]
fn an_update_that_never_was_put_in_place_is_said_and_cleared_once() {
    let mac = mac();
    mac.unwatched("pending.next.json");
    write(&mac.installed.join("version"), "old");

    let found = mac.opened("1.0.0");

    assert_eq!(found.undone, undone("not-put-in-place"));
    assert!(!found.restart_service);
    assert!(!mac.update("pending.next.json").exists());
    assert!(!mac.update("state").exists());
    assert_eq!(mac.version().as_deref(), Some("old"));
    assert_eq!(
        read(&mac.config.join("preferences.json")).as_deref(),
        Some("before")
    );
    assert_eq!(mac.opened("1.0.0").undone, None);
}

/// An update cut before the watcher or Kyra named it: `pending.next.json`, with where the new app was unpacked
/// and which app was installed.
fn unnamed(mac: &Mac, was: u64) {
    let text = serde_json::json!({
        "from": "1.0.0",
        "to": "1.1.0",
        "installed": mac.installed,
        "restart_service": true,
        "new_app": mac.new_app,
        "was": was,
    });
    write(&mac.update("pending.next.json"), &text.to_string());
    write(&mac.update("state/config/preferences.json"), "before");
    fs::create_dir_all(mac.update("state/home")).expect("the copy");
    write(&mac.config.join("preferences.json"), "changed since");
}

#[test]
fn a_swap_made_but_never_named_has_its_state_put_back_unless_the_new_app_never_moved() {
    for moved in [true, false] {
        let mac = mac();
        // The earlier app is where the swap leaves it.
        write(&mac.previous().join("version"), "old");
        unnamed(&mac, inode(&mac.previous()));
        if moved {
            fs::remove_dir_all(&mac.new_app).expect("it was moved to the installed place");
            write(&mac.installed.join("version"), "new");
        }

        let found = mac.opened("1.0.0");

        let (reason, preferences_now) = if moved {
            ("did-not-open", "before")
        } else {
            ("not-put-in-place", "changed since")
        };
        assert_eq!(found.undone, undone(reason));
        assert_eq!(preferences(&mac).as_deref(), Some(preferences_now));
    }
}

#[test]
fn an_unpacked_app_that_is_gone_is_not_taken_alone_for_a_swap() {
    // With no earlier app beside the installed one, and with one that an older update left.
    for leftover in [false, true] {
        let mac = mac();
        if leftover {
            write(&mac.previous().join("version"), "older");
        }
        unnamed(&mac, inode(&mac.installed));
        fs::remove_dir_all(&mac.new_app).expect("cleared away");

        let found = mac.opened("1.0.0");

        assert_eq!(found.undone, undone("not-put-in-place"), "{leftover}");
        assert_eq!(preferences(&mac).as_deref(), Some("changed since"));
        // Nothing tells for sure: the copy stays.
        let kept = kept_as(&mac, "state.unrestored-");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(!mac.update("state").exists());
        assert!(!mac.update("pending.next.json").exists());
    }
}

#[test]
fn an_opening_tells_an_undone_update_and_asks_for_the_restart_at_the_next() {
    let mac = mac();
    mac.unwatched("pending.json");
    write(
        &mac.update("undone.json"),
        "{\"version\":\"1.0.5\",\"reason\":\"did-not-open\"}\n",
    );

    let first = mac.opened("1.1.0");

    assert!(first.undone.is_some());
    assert!(!first.restart_service);
    assert!(!mac.update("opened").exists());
    assert!(mac.opened("1.1.0").restart_service);
}

/// A putting back that fails before it places anything: a folder is where a copy would be staged.
fn refuse_putting_back(mac: &Mac) -> PathBuf {
    let in_the_way = mac.config.join("preferences.json.update-tmp");
    fs::create_dir_all(&in_the_way).expect("in the way");
    in_the_way
}

/// A putting back that failed once, with the first copy of the preferences kept, and where its later copies go.
fn kept_once(mac: &Mac) -> (PathBuf, impl Fn(u32) -> PathBuf) {
    taken_out(mac);
    let in_the_way = refuse_putting_back(mac);
    assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));
    // The next start tries again, and keeps what it is about to replace.
    mac.opened("1.0.0");
    let replaced = kept_as(mac, "replaced-").remove(0);
    let nth = move |n: u32| replaced.join(format!("config/preferences.json.{n}"));
    (in_the_way, nth)
}

#[test]
fn a_copy_that_was_cut_and_cannot_be_written_does_not_end_the_later_tries() {
    let mac = mac();
    let (_in_the_way, nth) = kept_once(&mac);
    let part = nth(2).with_file_name("preferences.json.part");
    write(&part, "cut");
    fs::set_permissions(&part, fs::Permissions::from_mode(0o400)).expect("read only");
    write(&mac.config.join("preferences.json"), "since");
    fs::set_permissions(
        mac.config.join("preferences.json"),
        fs::Permissions::from_mode(0o400),
    )
    .expect("read only");

    mac.opened("1.0.0");

    assert_eq!(read(&nth(2)).as_deref(), Some("since"));
    assert_eq!(fs::metadata(nth(2)).expect("kept").mode() & 0o777, 0o400);
    assert!(!part.exists());
}

#[test]
fn with_no_place_left_for_a_copy_nothing_is_replaced() {
    let mac = mac();
    let (in_the_way, nth) = kept_once(&mac);
    for n in 2..=100 {
        fs::create_dir(nth(n)).expect("in the way");
    }
    write(&mac.config.join("preferences.json"), "since");
    fs::remove_dir(in_the_way).expect("out of the way");

    mac.opened("1.0.0");

    assert_eq!(preferences(&mac).as_deref(), Some("since"));
    assert!(!nth(101).exists());
}

#[test]
fn a_putting_back_that_keeps_failing_keeps_one_copy_of_what_it_replaces() {
    let mac = mac();
    taken_out(&mac);
    let in_the_way = refuse_putting_back(&mac);
    assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));
    let copy = || {
        let replaced = kept_as(&mac, "replaced-");
        assert_eq!(replaced.len(), 1, "{replaced:?}");
        read(&replaced[0].join("config/preferences.json"))
    };

    for _ in 0..3 {
        mac.opened("1.0.0");
    }
    assert_eq!(copy().as_deref(), Some("changed by 1.1.0"));
    // What is already as it will be put back does not take the place of what was kept.
    write(&mac.config.join("preferences.json"), "before");
    mac.opened("1.0.0");
    assert_eq!(copy().as_deref(), Some("changed by 1.1.0"));
    // Nothing is copied over what was kept: what the file holds by a later try is kept beside it, once.
    write(&mac.config.join("preferences.json"), "since");
    let only_its_owner = fs::Permissions::from_mode(0o600);
    fs::set_permissions(mac.config.join("preferences.json"), only_its_owner).expect("private");
    let nth = |n: u32| kept_as(&mac, "replaced-")[0].join(format!("config/preferences.json.{n}"));
    for _ in 0..2 {
        mac.opened("1.0.0");
        assert_eq!(copy().as_deref(), Some("changed by 1.1.0"));
        assert_eq!(read(&nth(2)).as_deref(), Some("since"));
    }
    assert!(!nth(3).exists());
    // The copy is no more open to others than the file it was taken from.
    let mode = fs::metadata(nth(2)).expect("kept").mode() & 0o777;
    assert_eq!(mode, 0o600, "{mode:o}");
    // What cannot be read where a copy would go is passed by, not what ends every later try.
    fs::create_dir(nth(3)).expect("in the way");
    write(&mac.config.join("preferences.json"), "later still");
    // A mode that any usual mask of the process narrows when the copy is made.
    let shared = fs::Permissions::from_mode(0o666);
    fs::set_permissions(mac.config.join("preferences.json"), shared).expect("shared");
    mac.opened("1.0.0");
    assert_eq!(read(&nth(4)).as_deref(), Some("later still"));
    let mode = fs::metadata(nth(4)).expect("kept").mode() & 0o777;
    assert_eq!(mode, 0o666, "{mode:o}");
    write(&mac.config.join("preferences.json"), "since");

    fs::remove_dir(in_the_way).expect("out of the way");
    assert_eq!(mac.opened("1.0.0").undone, undone("did-not-open"));
    assert_eq!(preferences(&mac).as_deref(), Some("before"));
    assert_eq!(copy().as_deref(), Some("changed by 1.1.0"));
}

#[test]
fn a_damaged_note_of_where_what_is_replaced_is_kept_is_not_trusted() {
    // Empty, as a cut write leaves it, and names that are no folder of this kind directly in the update folder.
    for damaged in ["", "replaced-", "replaced-1/..", "../elsewhere", "state"] {
        let mac = mac();
        taken_out(&mac);
        let _in_the_way = refuse_putting_back(&mac);
        assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));
        write(&mac.update("replaced.name"), damaged);

        mac.opened("1.0.0");

        let replaced = kept_as(&mac, "replaced-");
        assert_eq!(replaced.len(), 1, "{damaged:?}: {replaced:?}");
        assert_eq!(
            read(&replaced[0].join("config/preferences.json")).as_deref(),
            Some("changed by 1.1.0"),
            "{damaged:?}"
        );
        let noted = read(&mac.update("replaced.name")).expect("noted");
        assert_eq!(replaced[0], mac.update(&noted), "{damaged:?}");
        assert!(!mac.update("config").exists(), "{damaged:?}");
        assert!(!mac.home.join("elsewhere").exists(), "{damaged:?}");
    }
}

#[test]
fn a_record_that_does_not_say_which_app_was_installed_proves_no_swap() {
    let mac = mac();
    write(&mac.previous().join("version"), "old");
    unnamed(&mac, inode(&mac.previous()));
    let record = read(&mac.update("pending.next.json")).expect("pending");
    let mut record: serde_json::Value = serde_json::from_str(&record).expect("json");
    record.as_object_mut().expect("an object").remove("was");
    write(&mac.update("pending.next.json"), &record.to_string());
    fs::remove_dir_all(&mac.new_app).expect("gone");

    assert_eq!(mac.opened("1.0.0").undone, undone("not-put-in-place"));
    assert_eq!(preferences(&mac).as_deref(), Some("changed since"));
    assert_eq!(kept_as(&mac, "state.unrestored-").len(), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn a_copy_that_cannot_be_moved_aside_does_not_leave_the_update_pending() {
    let mac = mac();
    unnamed(&mac, inode(&mac.installed));
    fs::remove_dir_all(&mac.new_app).expect("cleared away");
    let chflags = |flags: &str| {
        Command::new("/usr/bin/chflags")
            .arg(flags)
            .arg(mac.update("state"))
            .status()
            .is_ok_and(|status| status.success())
    };
    // Nothing renames a folder that may not be changed.
    assert!(chflags("uchg"));

    let found = opened(&mac.config, &mac.home, "1.0.0", &mac.watcher);

    assert!(chflags("nouchg"));
    let found = found.expect("opened");
    assert_eq!(found.undone, undone("not-put-in-place"));
    assert!(!mac.update("pending.next.json").exists());
    assert_eq!(
        read(&mac.update("state/config/preferences.json")).as_deref(),
        Some("before")
    );
    assert!(read(&mac.update("watch.log"))
        .expect("the log")
        .contains("cannot keep the copy that was not put back"));
}

#[test]
fn a_state_that_cannot_be_copied_before_a_late_putting_back_is_left_as_it_is() {
    let mac = mac();
    taken_out(&mac);
    let in_the_way = refuse_putting_back(&mac);
    assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));
    fs::remove_dir(in_the_way).expect("out of the way");
    // A folder where the file goes: no user can copy it, root included.
    fs::create_dir_all(mac.home.join("sessions.json.dir")).expect("made");
    fs::remove_file(mac.home.join("sessions.json")).expect("removed");
    fs::rename(
        mac.home.join("sessions.json.dir"),
        mac.home.join("sessions.json"),
    )
    .expect("in the way");

    mac.opened("1.0.0");

    let cause = read(&mac.update("restore-failed")).expect("why is kept");
    assert!(cause.contains("cannot keep sessions.json"), "{cause}");
    assert_eq!(preferences(&mac).as_deref(), Some("changed by 1.1.0"));
    assert!(mac.update("pending.json").exists());
}

#[test]
fn a_log_that_grew_large_is_put_aside_once() {
    let mac = mac();
    let large = "a line\n".repeat(200_000);
    write(&mac.update("watch.log"), &large);

    mac.install().expect("installed");

    assert!(
        fs::metadata(mac.update("watch.log"))
            .expect("the log")
            .len()
            < 1024
    );
    assert_eq!(read(&mac.update("watch.log.old")), Some(large));
}

#[test]
fn a_watcher_that_cannot_be_started_does_not_lose_the_service_restart() {
    let mac = mac();
    mac.unwatched("pending.json");
    fs::create_dir_all(mac.update("watch.sh")).expect("in the way of the script");

    let found = mac.opened("1.1.0");

    assert!(found.restart_service);
    assert!(read(&mac.update("watch.log"))
        .expect("the log")
        .contains("cannot start what watches the update"));
}

#[test]
fn an_earlier_version_leaves_an_update_that_is_watched_alone() {
    let mac = mac();
    mac.install().expect("installed");

    let found = mac.opened("1.0.0");

    assert_eq!(found.undone, None);
    assert!(mac.update("pending.json").exists());
    assert!(mac.update("state").exists());
    assert!(!mac.update("opened").exists());
}

#[test]
fn the_version_put_back_is_told_once() {
    let mac = mac();
    write(
        &mac.update("undone.json"),
        "{\"version\":\"1.1.0\",\"reason\":\"did-not-open\"}\n",
    );

    assert_eq!(mac.opened("1.0.0").undone, undone("did-not-open"));

    assert!(!mac.update("undone.json").exists());
    assert_eq!(mac.opened("1.0.0").undone, None);
}

#[test]
fn a_damaged_report_says_nothing_and_an_opening_with_no_update_makes_nothing() {
    let mac = mac();
    assert_eq!(mac.opened("1.0.0").undone, None);
    assert!(!mac.home.join("update").exists());

    write(&mac.update("undone.json"), "{not json");
    assert_eq!(mac.opened("1.0.0").undone, None);
    assert!(!mac.update("undone.json").exists());
}

#[test]
fn the_earlier_version_never_loses_the_state_of_an_update_that_was_swapped_in() {
    let mac = mac();
    mac.unwatched("pending.json");
    write(&mac.installed.join("version"), "old"); // put back by hand, or a cut undo
    write(&mac.config.join("preferences.json"), "changed by 1.1.0");
    let found = mac.opened("1.0.0");
    let restored = read(&mac.config.join("preferences.json")).as_deref() == Some("before");
    let kept = read(&mac.update("state/config/preferences.json")).as_deref() == Some("before");
    assert!(restored || kept, "the only copy was deleted: {found:?}");
    assert_ne!(found.undone, undone("not-put-in-place"));
}

/// The new version was swapped in and may have run; then the earlier one is what runs, and nothing watches.
fn taken_out(mac: &Mac) {
    mac.unwatched("pending.json");
    write(&mac.installed.join("version"), "old");
    write(&mac.config.join("preferences.json"), "changed by 1.1.0");
}

fn preferences(mac: &Mac) -> Option<String> {
    read(&mac.config.join("preferences.json"))
}

#[test]
fn a_new_version_taken_out_by_hand_has_its_state_put_back() {
    for cut_undo in [false, true] {
        let mac = mac();
        taken_out(&mac);
        if cut_undo {
            write(&mac.update("undoing"), "");
        }

        let found = mac.opened("1.0.0");

        assert_eq!(found.undone, undone("did-not-open"));
        assert_eq!(preferences(&mac).as_deref(), Some("before"));
        assert!(!mac.update("state").exists());
        for left in ["pending.json", "undoing", "restored", "undone.json"] {
            assert!(!mac.update(left).exists(), "{left}");
        }
    }
}

#[test]
fn the_state_is_put_back_before_a_window_reads_it() {
    let mac = mac();
    taken_out(&mac);

    recover(&mac.config, &mac.home, "1.0.0").expect("recovered");

    assert_eq!(preferences(&mac).as_deref(), Some("before"));
    assert_eq!(mac.opened("1.0.0").undone, undone("did-not-open"));
    assert_eq!(mac.opened("1.0.0").undone, None);
}

#[test]
fn a_recovery_leaves_a_watched_update_and_the_new_version_alone() {
    let mac = mac();
    mac.install().expect("installed");
    recover(&mac.config, &mac.home, "1.0.0").expect("watched");
    assert!(mac.update("pending.json").exists());

    let unwatched = self::mac();
    unwatched.unwatched("pending.json");
    recover(&unwatched.config, &unwatched.home, "1.1.0").expect("its own version");
    assert!(unwatched.update("pending.json").exists());
    assert!(unwatched.update("state").exists());
}

#[test]
fn a_state_that_cannot_be_put_back_by_the_earlier_version_is_kept_and_said() {
    let mac = mac();
    taken_out(&mac);
    fs::remove_dir(mac.update("state/home")).expect("half a copy");

    assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));

    assert_eq!(preferences(&mac).as_deref(), Some("changed by 1.1.0"));
    assert_eq!(
        read(&mac.update("state/config/preferences.json")).as_deref(),
        Some("before")
    );
}

#[test]
fn a_state_that_could_not_be_put_back_is_tried_again_and_said_once() {
    let mac = mac();
    taken_out(&mac);
    fs::remove_dir(mac.update("state/home")).expect("half a copy");

    assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));

    let cause = read(&mac.update("restore-failed")).expect("why is kept");
    assert!(cause.contains("no copy of the state was kept"), "{cause}");
    assert!(read(&mac.update("watch.log"))
        .expect("the log")
        .contains(&cause));
    // It fails again, and is not said again.
    assert_eq!(mac.opened("1.0.0").undone, None);
    assert!(mac.update("pending.json").exists());

    fs::create_dir(mac.update("state/home")).expect("the copy is whole again");
    write(&mac.config.join("preferences.json"), "since");

    assert_eq!(mac.opened("1.0.0").undone, undone("did-not-open"));
    assert_eq!(preferences(&mac).as_deref(), Some("before"));
    for left in ["pending.json", "restore-failed", "state", "restored"] {
        assert!(!mac.update(left).exists(), "{left}");
    }
    // What the late putting back replaced is not lost.
    let replaced: Vec<_> = kept_as(&mac, "replaced-");
    assert_eq!(replaced.len(), 1, "{replaced:?}");
    assert_eq!(
        read(&replaced[0].join("config/preferences.json")).as_deref(),
        Some("since")
    );
}

#[test]
fn a_new_version_put_there_again_does_not_remove_a_copy_that_was_not_put_back() {
    let mac = mac();
    taken_out(&mac);
    fs::remove_dir(mac.update("state/home")).expect("half a copy");
    assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));

    let found = mac.opened("1.1.0");

    assert!(!found.restart_service);
    assert!(!mac.update("opened").exists());
    assert!(mac.update("state/config/preferences.json").exists());
}

/// The folders of the update whose names begin with `prefix`.
fn kept_as(mac: &Mac, prefix: &str) -> Vec<PathBuf> {
    fs::read_dir(mac.update(""))
        .expect("the update folder")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
        })
        .collect()
}

#[test]
fn the_next_install_keeps_a_copy_that_could_not_be_put_back() {
    for fails in [true, false] {
        let mac = mac();
        taken_out(&mac);
        fs::remove_dir(mac.update("state/home")).expect("half a copy");
        assert_eq!(mac.opened("1.0.0").undone, undone("state-not-restored"));
        if fails {
            fs::remove_dir_all(&mac.new_app).expect("no new app");
        }

        assert_eq!(mac.install().is_err(), fails);

        let kept = kept_as(&mac, "state.unrestored-");
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(
            read(&kept[0].join("config/preferences.json")).as_deref(),
            Some("before")
        );
        assert!(!mac.update("restore-failed").exists());
    }
}

#[test]
fn a_state_already_put_back_is_not_put_back_again() {
    let mac = mac();
    taken_out(&mac);
    write(&mac.update("undoing"), "");
    write(&mac.update("restored"), "");
    write(&mac.config.join("preferences.json"), "since");
    // Half removed.
    fs::remove_file(mac.update("state/config/preferences.json")).expect("removed");

    assert_eq!(mac.opened("1.0.0").undone, undone("did-not-open"));

    assert_eq!(preferences(&mac).as_deref(), Some("since"));
    assert!(!mac.update("state").exists());
}

#[test]
fn an_older_version_put_over_one_that_had_opened_says_nothing() {
    let mac = mac();
    taken_out(&mac);
    write(&mac.update("opened"), "");

    assert_eq!(mac.opened("1.0.0").undone, None);

    assert_eq!(preferences(&mac).as_deref(), Some("changed by 1.1.0"));
    assert!(!mac.update("pending.json").exists());
}

#[test]
fn a_version_that_draws_while_it_is_undone_restarts_nothing() {
    let mac = mac();
    mac.unwatched("pending.json");
    write(&mac.update("undoing"), "");

    let found = mac.opened("1.1.0");

    assert!(!found.restart_service);
    assert_eq!(found.undone, None);
    assert!(!mac.update("opened").exists());
    assert!(mac.previous().exists());
}
