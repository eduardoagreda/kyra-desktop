//! From a checked package to the new app in place: unpacked, signed as the installed one is and swapped, on
//! tiny bundles that are never opened.
#![cfg(unix)]
#![cfg(target_os = "macos")]

use kyra_desktop_lib::update::{
    install_ready, installed_identity, make_ready, Identity, InstallReady, MakeReady, Progress,
    Step, UpdateError, Watcher,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The tests that sign, one at a time: each changes the keychains macOS searches while it does.
static ONE_TEST: Mutex<()> = Mutex::new(());

fn one_test() -> MutexGuard<'static, ()> {
    ONE_TEST.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(program: &str, args: &[&str]) {
    let output = Command::new(program).args(args).output().expect(program);
    assert!(
        output.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

/// A bundle called `Kyra.app` in `folder`, signed ad hoc, whose `version` file says `version`.
fn bundle(folder: &Path, version: &str, with_service: bool) -> PathBuf {
    let app = folder.join("Kyra.app");
    let programs = app.join("Contents/MacOS");
    fs::create_dir_all(&programs).expect("folders");
    fs::copy("/usr/bin/true", programs.join("tiny")).expect("the program");
    if with_service {
        fs::copy("/usr/bin/true", programs.join("kyra-sessiond")).expect("the service");
    }
    fs::create_dir_all(app.join("Contents/Resources")).expect("folders");
    fs::write(app.join("Contents/Resources/version"), version).expect("version");
    fs::write(
        app.join("Contents/Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>tiny</string>
<key>CFBundleIdentifier</key><string>dev.kyra.test.install</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>"#,
    )
    .expect("Info.plist");
    run("/usr/bin/codesign", &["--force", "--sign", "-", text(&app)]);
    app
}

struct Mac {
    scratch: tempfile::TempDir,
    root: PathBuf,
    watcher: Watcher,
    /// Stands for the running Kyra: the watcher waits for it, so it settles nothing while a test looks.
    old: Child,
}

impl Mac {
    fn new() -> Self {
        let scratch = tempfile::tempdir().expect("scratch");
        let root = scratch.path().canonicalize().expect("a real path");
        fs::create_dir_all(root.join("apps")).expect("apps");
        fs::create_dir_all(root.join("config")).expect("config");
        fs::write(root.join("config/preferences.json"), "before").expect("preferences");
        bundle(&root.join("apps"), "old", true);
        let open = root.join("open");
        fs::write(&open, "#!/bin/sh\n").expect("open");
        fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).expect("mode");
        let old = Command::new("sleep").arg("120").spawn().expect("sleep");
        Self {
            scratch,
            root,
            watcher: Watcher { open, seconds: 1 },
            old,
        }
    }

    /// A downloaded package of a `Kyra.app` of version `new`.
    fn package(&self, with_service: bool) -> PathBuf {
        let source = self.scratch.path().join("source");
        bundle(&source, "new", with_service);
        let package = self.root.join("Kyra.app.tar.gz");
        run(
            "/usr/bin/tar",
            &["-czf", text(&package), "-C", text(&source), "Kyra.app"],
        );
        package
    }

    fn make_ready(&self, package: &Path) -> (Result<(), UpdateError>, Vec<Progress>) {
        let mut said = Vec::new();
        let result = make_ready(
            &MakeReady {
                package,
                installed: &self.root.join("apps/Kyra.app"),
                home: &self.root.join("home"),
                signing: &self.root.join("home/signing"),
                from: "1.0.0",
                to: "1.1.0",
            },
            |progress| said.push(progress),
        );
        (result, said)
    }

    fn is_ready(&self) -> bool {
        self.root.join("home/update/ready.json").exists()
    }

    fn install_ready(&self, current: &str) -> Result<bool, UpdateError> {
        install_ready(&InstallReady {
            installed: &self.root.join("apps/Kyra.app"),
            config: &self.root.join("config"),
            home: &self.root.join("home"),
            current,
            old_pid: self.old.id(),
            watcher: &self.watcher,
            at_opening: true,
        })
    }

    /// Both halves, one after the other.
    fn apply(&self, package: &Path) -> (Result<(), UpdateError>, Vec<Progress>) {
        let (made, said) = self.make_ready(package);
        let result = made.and_then(|()| self.install_ready("1.0.0"));
        (result.map(|installed| assert!(installed)), said)
    }

    fn version(&self, app: &str) -> String {
        fs::read_to_string(
            self.root
                .join("apps")
                .join(app)
                .join("Contents/Resources/version"),
        )
        .expect("version")
    }

    fn beside_the_app(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.root.join("apps"))
            .expect("apps")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        // The watcher is left waiting for this one; killed, it opens the fake and settles.
        let _ = self.old.kill();
        let _ = self.old.wait();
        // A watcher holds the lock until it ends: none is left acting on a folder that is removed.
        let ended = freed(&self.root.join("home/update/lock"), Duration::from_secs(30));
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

fn steps(said: &[Progress]) -> Vec<Step> {
    said.iter().map(|progress| progress.step).collect()
}

#[test]
fn a_package_is_unpacked_signed_and_put_where_the_installed_app_is() {
    let _one = one_test();
    let mac = Mac::new();
    let package = mac.package(true);

    let (result, said) = mac.apply(&package);

    result.expect("installed");
    assert_eq!(steps(&said), [Step::Sign, Step::Install]);
    assert_eq!(mac.version("Kyra.app"), "new");
    assert_eq!(mac.version("Kyra.app.previous"), "old");
    assert_eq!(mac.beside_the_app(), ["Kyra.app", "Kyra.app.previous"]);
    assert!(!package.exists(), "the package is of no more use");
    // Signed with Kyra's own identity, as an app that was signed ad hoc is.
    let identity = installed_identity(
        &mac.root.join("apps/Kyra.app"),
        &mac.root.join("home/signing"),
    )
    .expect("identity");
    assert!(matches!(identity, Identity::Own(_)), "{identity:?}");
    let pending: serde_json::Value = serde_json::from_slice(
        &fs::read(mac.root.join("home/update/pending.json")).expect("pending"),
    )
    .expect("json");
    assert_eq!(pending["from"], "1.0.0");
    assert_eq!(pending["to"], "1.1.0");
    assert_eq!(pending["restart_service"], true);
}

#[test]
fn a_step_that_fails_leaves_the_installed_app_and_nothing_unpacked() {
    let _one = one_test();
    let mac = Mac::new();
    let not_a_package = mac.root.join("broken.tar.gz");
    fs::write(&not_a_package, "nothing").expect("written");
    let without_service = mac.package(false);

    let (unpacked, said) = mac.apply(&not_a_package);
    assert!(
        matches!(unpacked, Err(UpdateError::Unpack(_))),
        "{unpacked:?}"
    );
    assert_eq!(steps(&said), [Step::Sign]);

    let (signed, said) = mac.apply(&without_service);
    assert!(matches!(signed, Err(UpdateError::Sign(_))), "{signed:?}");
    assert_eq!(steps(&said), [Step::Sign]);

    assert_eq!(mac.version("Kyra.app"), "old");
    assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
    assert!(!mac.root.join("home/update/pending.json").exists());
    assert!(without_service.exists(), "the package is kept to try again");
}

#[test]
fn a_failure_at_the_swap_or_before_it_leaves_the_installed_app_and_the_preferences() {
    let _one = one_test();
    let mac = Mac::new();
    let package = mac.package(true);
    let installed = mac.root.join("apps/Kyra.app");
    let update = mac.root.join("home/update");
    let preferences = mac.root.join("config/preferences.json");
    let failed = |result: Result<(), UpdateError>, said: Vec<Progress>| {
        assert_eq!(steps(&said), [Step::Sign, Step::Install], "{result:?}");
        assert_eq!(mac.version("Kyra.app"), "old");
        assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
        assert!(!update.join("pending.json").exists());
        assert!(!update.join("pending.next.json").exists());
        assert!(package.exists(), "the package is kept to try again");
        result.expect_err("installed")
    };

    // The rename of the installed app is refused.
    run("/usr/bin/chflags", &["uchg", text(&installed)]);
    let (result, said) = mac.apply(&package);
    run("/usr/bin/chflags", &["nouchg", text(&installed)]);
    let error = failed(result, said);
    assert!(
        matches!(error, UpdateError::Swap(_) | UpdateError::NoPermission(_)),
        "{error:?}"
    );
    assert_eq!(fs::read_to_string(&preferences).expect("read"), "before");

    // The watcher cannot be started: a folder is where its script goes.
    let script = update.join("watch.sh");
    let _ = fs::remove_file(&script);
    fs::create_dir(&script).expect("in the way");
    let (result, said) = mac.apply(&package);
    fs::remove_dir(&script).expect("out of the way");
    let error = failed(result, said);
    assert!(matches!(error, UpdateError::Swap(_)), "{error:?}");
    assert_eq!(fs::read_to_string(&preferences).expect("read"), "before");

    // The state cannot be copied: a folder is where the preferences are.
    fs::remove_file(&preferences).expect("removed");
    fs::create_dir(&preferences).expect("in the way");
    let (result, said) = mac.apply(&package);
    // What stood there is as it was: the empty folder, which only that removes.
    fs::remove_dir(&preferences).expect("still the folder, and empty");
    fs::write(&preferences, "before").expect("preferences");
    let error = failed(result, said);
    assert!(matches!(error, UpdateError::State(_)), "{error:?}");

    // Nothing stayed in the way of an install, which leaves the preferences too.
    let (result, _) = mac.apply(&package);
    result.expect("installed");
    assert_eq!(fs::read_to_string(&preferences).expect("read"), "before");
}

#[test]
fn a_version_made_ready_waits_without_touching_the_installed_app() {
    let _one = one_test();
    let mac = Mac::new();
    let package = mac.package(true);
    assert!(!mac.is_ready());
    assert!(!mac.install_ready("1.0.0").expect("nothing to install"));

    let (made, said) = mac.make_ready(&package);

    made.expect("ready");
    assert_eq!(steps(&said), [Step::Sign, Step::Install]);
    assert_eq!(mac.version("Kyra.app"), "old");
    assert!(!mac.root.join("home/update/pending.json").exists());
    // As a later opening finds it: nothing but the disk says so.
    assert!(mac.is_ready());
    assert!(mac.install_ready("1.0.0").expect("installed"));
    assert_eq!(mac.version("Kyra.app"), "new");
    assert_eq!(mac.beside_the_app(), ["Kyra.app", "Kyra.app.previous"]);
    // Installed once: a version that is undone is not put in place again by the next opening.
    assert!(!mac.is_ready());
}

#[test]
fn a_ready_version_that_is_damaged_or_of_another_kyra_is_removed() {
    let _one = one_test();
    let mac = Mac::new();
    let package = mac.package(true);
    let new_app = || {
        fs::read_dir(mac.root.join("apps"))
            .expect("apps")
            .map(|entry| entry.expect("entry").path())
            .find(|path| !path.ends_with("Kyra.app"))
            .expect("the ready version")
            .join("Kyra.app")
    };

    mac.make_ready(&package).0.expect("ready");
    fs::write(new_app().join("Contents/Resources/version"), "changed").expect("changed");
    assert!(!mac.install_ready("1.0.0").expect("not installed"));
    assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
    // "Later" promised it: the Kyra that opens instead says why it is not there.
    let report = mac.root.join("home/update/undone.json");
    let told = fs::read_to_string(&report).expect("a report");
    assert!(
        told.contains("1.1.0") && told.contains("not-put-in-place"),
        "{told}"
    );
    fs::remove_file(&report).expect("told");

    // Kyra was changed by hand for another version meanwhile.
    mac.make_ready(&package).0.expect("ready");
    assert!(!mac.install_ready("1.2.0").expect("not installed"));
    assert!(!report.exists(), "nothing was promised to this version");
    assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
    assert_eq!(mac.version("Kyra.app"), "old");
}

#[test]
fn a_kyra_ended_while_it_installed_leaves_nothing_behind_and_the_next_one_says_it() {
    let _one = one_test();
    let mac = Mac::new();
    mac.make_ready(&mac.package(true)).0.expect("ready");
    let update = mac.root.join("home/update");
    // How it is while the version is being put in place.
    fs::rename(update.join("ready.json"), update.join("ready.trying.json")).expect("as cut");

    assert!(!mac.install_ready("1.0.0").expect("not installed"));

    assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
    let told = fs::read_to_string(update.join("undone.json")).expect("a report");
    assert!(told.contains("not-put-in-place"), "{told}");
    fs::remove_file(update.join("undone.json")).expect("told");
    assert!(!mac.install_ready("1.0.0").expect("nothing left"));
    assert!(!update.join("undone.json").exists(), "told once");
}

#[test]
fn a_ready_version_whose_record_names_no_signature_is_removed() {
    let _one = one_test();
    let mac = Mac::new();
    mac.make_ready(&mac.package(true)).0.expect("ready");
    let record = mac.root.join("home/update/ready.json");
    let mut said: serde_json::Value =
        serde_json::from_slice(&fs::read(&record).expect("a record")).expect("json");
    said.as_object_mut()
        .expect("an object")
        .remove("seal")
        .expect("a seal");
    fs::write(&record, said.to_string()).expect("as an earlier Kyra wrote it");

    assert!(!mac.install_ready("1.0.0").expect("not installed"));

    assert_eq!(mac.version("Kyra.app"), "old");
    assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
    for name in ["ready.json", "ready.trying.json"] {
        assert!(!record.with_file_name(name).exists(), "{name} stays");
    }
}

#[test]
fn a_ready_version_replaced_by_another_signed_app_is_not_put_in_place() {
    let _one = one_test();
    let mac = Mac::new();
    mac.make_ready(&mac.package(true)).0.expect("ready");
    let new_app = fs::read_dir(mac.root.join("apps"))
        .expect("apps")
        .map(|entry| entry.expect("entry").path())
        .find(|path| !path.ends_with("Kyra.app"))
        .expect("the ready version")
        .join("Kyra.app");
    fs::write(new_app.join("Contents/Resources/version"), "changed").expect("changed");
    run(
        "/usr/bin/codesign",
        &["--force", "--sign", "-", text(&new_app)],
    );

    assert!(!mac.install_ready("1.0.0").expect("not installed"));

    assert_eq!(mac.version("Kyra.app"), "old");
    assert_eq!(mac.beside_the_app(), ["Kyra.app"]);
}

#[test]
fn a_version_made_ready_again_takes_the_place_of_the_one_before() {
    let _one = one_test();
    let mac = Mac::new();
    let package = mac.package(true);

    mac.make_ready(&package).0.expect("ready");
    mac.make_ready(&package).0.expect("ready again");

    assert_eq!(mac.beside_the_app().len(), 2, "{:?}", mac.beside_the_app());
    assert!(mac.is_ready());
}
