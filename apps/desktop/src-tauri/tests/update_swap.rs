//! Unpacking a package beside the installed app, swapping it in and swapping it out. Only temporary folders;
//! nothing is opened.
#![cfg(unix)]
#![cfg(target_os = "macos")]

use kyra_desktop_lib::update::{
    app_of, discard, installed_app, swap, swap_back, unpack, UpdateError,
};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// Every entry under `root`: its mode, and its bytes, or where it points when it is a link.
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
            } else if meta.is_symlink() {
                let target = fs::read_link(&path).expect("a link");
                Some(target.into_os_string().into_encoded_bytes())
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

fn run(program: &str, args: &[&str]) {
    let status = Command::new(program).args(args).status().expect(program);
    assert!(status.success(), "{program} {args:?}");
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a path in UTF-8")
}

/// An entry the system refuses to move or remove, until this is dropped.
struct Fixed(PathBuf);

impl Fixed {
    fn new(path: PathBuf) -> Self {
        run("/usr/bin/chflags", &["uchg", text(&path)]);
        Self(path)
    }
}

impl Drop for Fixed {
    fn drop(&mut self) {
        // Not asserted: a panic while a test unwinds ends the whole test binary.
        chflags(&["nouchg"], &self.0);
    }
}

fn chflags(flags: &[&str], path: &Path) {
    let _ = Command::new("/usr/bin/chflags")
        .args(flags)
        .arg(path)
        .status();
}

/// Lets everything under `0` be removed again when it goes, wherever it was moved to.
struct Unfix(PathBuf);

impl Drop for Unfix {
    fn drop(&mut self) {
        chflags(&["-R", "nouchg"], &self.0);
    }
}

/// A folder shaped like an app, saying `version`.
fn app(folder: &Path, name: &str, version: &str) -> PathBuf {
    let app = folder.join(name);
    let programs = app.join("Contents/MacOS");
    fs::create_dir_all(&programs).expect("folders");
    fs::create_dir_all(app.join("Contents/Resources")).expect("folders");
    fs::write(programs.join("Kyra"), version).expect("program");
    mode(&programs.join("Kyra"), 0o755);
    fs::write(app.join("Contents/Resources/version.txt"), version).expect("resource");
    symlink("../MacOS/Kyra", app.join("Contents/Resources/program")).expect("link");
    app
}

struct Mac {
    scratch: tempfile::TempDir,
    applications: PathBuf,
    installed: PathBuf,
    update: PathBuf,
}

fn mac() -> Mac {
    let scratch = tempfile::tempdir().expect("scratch");
    let applications = scratch.path().join("Applications");
    let update = scratch.path().join("update");
    fs::create_dir(&update).expect("update");
    let installed = app(&applications, "Kyra.app", "1");
    Mac {
        scratch,
        applications,
        installed,
        update,
    }
}

impl Mac {
    fn previous(&self) -> PathBuf {
        self.applications.join("Kyra.app.previous")
    }

    /// The new version, in a folder of its own beside the installed app.
    fn new_app(&self) -> PathBuf {
        app(&self.applications.join("new"), "Kyra.app", "2")
    }

    fn swap(&self, new: &Path) -> Result<PathBuf, UpdateError> {
        swap(new, &self.installed, &self.update)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.applications)
            .expect("applications")
            .map(|e| e.expect("entry").file_name().into_string().expect("utf-8"))
            .collect();
        names.sort();
        names
    }

    /// A package of what `tar` is told to put in it, taken from a folder of its own.
    fn package(&self, args: &[&str]) -> PathBuf {
        let package = self.scratch.path().join("package.tar.gz");
        let source = self.scratch.path().join("source");
        let mut all = vec!["-czf", text(&package), "-C", text(&source)];
        all.extend(args);
        run("/usr/bin/tar", &all);
        package
    }

    fn source(&self) -> PathBuf {
        let source = self.scratch.path().join("source");
        app(&source, "Kyra.app", "2");
        source
    }

    /// What refusing the package says; the folder of the installed app is as it was.
    fn refusal(&self, package: &Path) -> String {
        let before = tree(&self.applications);
        let error = unpack(package, &self.installed).expect_err("refused");
        assert_eq!(tree(&self.applications), before, "{error}");
        match error {
            UpdateError::Unpack(said) => said,
            other => panic!("{other}"),
        }
    }

    /// The package is refused by `rule`, because of the entry `name`.
    fn refuses(&self, package: &Path, rule: &str, name: &str) {
        assert_eq!(self.refusal(package), format!("{rule}: {name}"));
    }

    /// `tar` itself fails on the package, naming `about`.
    fn cannot_read(&self, package: &Path, about: &str) {
        let said = self.refusal(package);
        assert!(!about.is_empty(), "nothing would be checked");
        assert!(
            said.starts_with("tar failed") && said.contains(about),
            "{said}"
        );
    }

    /// A package written header by header: what `tar` itself will not write on request.
    fn made(&self, headers: impl IntoIterator<Item = [u8; 512]>) -> PathBuf {
        let mut bytes = header("Kyra.app/", b'5', "").to_vec();
        bytes.extend(headers.into_iter().flatten());
        bytes.extend([0; 1024]);
        let package = self.scratch.path().join("made.tar");
        fs::write(&package, bytes).expect("an archive");
        run("/usr/bin/gzip", &[text(&package)]);
        self.scratch.path().join("made.tar.gz")
    }
}

#[test]
fn a_package_is_unpacked_into_a_new_folder_beside_the_installed_app() {
    let mac = mac();
    let source = mac.source();
    fs::hard_link(
        source.join("Kyra.app/Contents/MacOS/Kyra"),
        source.join("Kyra.app/Contents/MacOS/again"),
    )
    .expect("hard link");
    // Names that are not ASCII arrive too. The system's tar may store their accents apart, which the disk
    // takes for the same name, so this one is compared by what it holds.
    let accented = Path::new("Contents/Resources/café.txt");
    fs::write(source.join("Kyra.app").join(accented), "accents").expect("a file");
    let package = mac.package(&["Kyra.app"]);
    let installed = tree(&mac.installed);

    let new = unpack(&package, &mac.installed).expect("unpacked");

    assert_eq!(
        fs::read(new.join(accented)).expect("it is there"),
        b"accents"
    );
    fs::remove_file(new.join(accented)).expect("removed");
    fs::remove_file(source.join("Kyra.app").join(accented)).expect("removed");

    assert_eq!(new.file_name().expect("name"), "Kyra.app");
    assert_eq!(
        new.parent().and_then(Path::parent),
        Some(&*mac.applications)
    );
    assert_eq!(tree(&new), tree(&source.join("Kyra.app")));
    assert_eq!(tree(&mac.installed), installed);
    discard(&new);
    assert_eq!(mac.names(), ["Kyra.app"]);
}

#[test]
fn discard_leaves_a_folder_that_unpack_did_not_make() {
    let mac = mac();
    let new = mac.new_app();
    discard(&new);
    assert!(new.is_dir());
}

const OUT_OF_THE_FOLDER: &str = "an entry leaves the folder";
const NOT_IN_THE_APP: &str = "an entry is not in Kyra.app";
const LEAVES_THE_APP: &str = "a link leaves the app, or an entry is not a file";
const NOT_ASCII: &str = "a link leaves the app, or its name is not plain ASCII";

#[test]
fn an_entry_outside_the_folder_or_beside_the_app_is_refused() {
    let mac = mac();
    let source = mac.source();
    fs::write(source.join("extra"), "x").expect("extra");
    let package = mac.package(&["-s", ",^extra,../escaped,", "Kyra.app", "extra"]);
    mac.refuses(&package, OUT_OF_THE_FOLDER, "../escaped");
    let package = mac.package(&["-s", ",^extra,Kyra.app/../escaped,", "Kyra.app", "extra"]);
    mac.refuses(&package, OUT_OF_THE_FOLDER, "Kyra.app/../escaped");
    let absolute = text(&mac.scratch.path().join("escaped")).to_owned();
    let renamed = format!(",^extra,{absolute},");
    let package = mac.package(&["-P", "-s", &renamed, "Kyra.app", "extra"]);
    mac.refuses(&package, OUT_OF_THE_FOLDER, &absolute);
    mac.refuses(
        &mac.package(&["Kyra.app", "extra"]),
        NOT_IN_THE_APP,
        "extra",
    );
    mac.refuses(&mac.package(&["extra"]), NOT_IN_THE_APP, "extra");
    assert!(!mac.scratch.path().join("escaped").exists());
    assert!(!mac.applications.join("escaped").exists());
}

#[test]
fn a_link_that_leaves_the_app_is_refused() {
    for target in ["../../../outside", "/etc/hosts", "../.."] {
        let mac = mac();
        let source = mac.source();
        symlink(target, source.join("Kyra.app/Contents/away")).expect("link");
        mac.refuses(
            &mac.package(&["Kyra.app"]),
            LEAVES_THE_APP,
            "Kyra.app/Contents/away",
        );
    }
    // Each link looks harmless alone: the second goes up from where the first really leads. The disk takes
    // the two ways of writing the first one for the same.
    for through in ["up/..", "UP/.."] {
        let mac = mac();
        let source = mac.source();
        symlink("..", source.join("Kyra.app/Contents/Up")).expect("link");
        symlink(through, source.join("Kyra.app/Contents/out")).expect("link");
        mac.refuses(
            &mac.package(&["Kyra.app"]),
            LEAVES_THE_APP,
            "Kyra.app/Contents/out",
        );
    }
}

/// One header of a tar archive (ustar) with no content: what `tar` itself will not write on request.
fn header(name: &str, kind: u8, target: &str) -> [u8; 512] {
    let mut block = [0; 512];
    let mut put = |at: usize, bytes: &[u8]| block[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, name.as_bytes());
    put(100, b"0000755\0");
    put(108, b"0000000\0");
    put(116, b"0000000\0");
    put(124, b"00000000000\0");
    put(136, b"00000000000\0");
    put(148, b"        ");
    put(156, &[kind]);
    put(157, target.as_bytes());
    put(257, b"ustar\x0000");
    let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

#[test]
fn a_link_that_leaves_through_dots_is_refused() {
    let mac = mac();
    let package = mac.made([header("Kyra.app/././x", b'2', "../..")]);
    mac.refuses(&package, LEAVES_THE_APP, "Kyra.app/././x");
}

#[test]
fn a_link_of_a_name_that_is_not_ascii_is_refused_before_where_it_leads_is_followed() {
    let mac = mac();
    let package = mac.made([
        header("Kyra.app/Contents/", b'5', ""),
        header("Kyra.app/Contents/É", b'2', ".."),
        header("Kyra.app/Contents/out", b'2', "é/../.."),
    ]);
    let said = mac.refusal(&package);
    // The name is the escape `tar` lists it as.
    assert!(
        said.starts_with(&format!("{NOT_ASCII}: Kyra.app/Contents/")) && !said.ends_with("out"),
        "{said}"
    );
}

/// `header` with the name of the owner the archive says: `tar` prints it in its long listing, before the name.
fn owned(name: &str, kind: u8, target: &str, owner: &str) -> [u8; 512] {
    let mut block = header(name, kind, target);
    block[265..265 + owner.len()].copy_from_slice(owner.as_bytes());
    block[148..156].copy_from_slice(b"        ");
    let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

#[test]
fn a_link_that_leaves_is_refused_whatever_the_archive_says_its_owner_is() {
    // The owner's name is the archive's to choose: one that reads as the entry and a target inside the app.
    let cases = [
        (b'2', "../..", "a Kyra.app/x -> Contents"),
        (b'1', "../escaped", "a Kyra.app/x link to Kyra.app"),
    ];
    for (kind, target, owner) in cases {
        let mac = mac();
        let package = mac.made([owned("Kyra.app/x", kind, target, owner)]);
        mac.refuses(&package, LEAVES_THE_APP, "Kyra.app/x");
    }
}

#[test]
fn a_hard_link_that_leaves_the_app_or_a_special_file_is_refused() {
    // A hard link to a file outside, and a pipe: every name is in the app.
    for (kind, target) in [(b'1', "../escaped"), (b'1', "/etc/hosts"), (b'6', "")] {
        let mac = mac();
        let package = mac.made([header("Kyra.app/odd", kind, target)]);
        mac.refuses(&package, LEAVES_THE_APP, "Kyra.app/odd");
    }
}

#[test]
fn a_package_that_cannot_be_read_or_extracted_leaves_no_folder() {
    let mac = mac();
    mac.source();
    let package = mac.package(&["Kyra.app"]);
    let bytes = fs::read(&package).expect("package");
    fs::write(&package, &bytes[..bytes.len() / 2]).expect("cut");
    mac.cannot_read(&package, "runcated");

    // Listed without trouble, and the extraction ends half way: a file is also used as a folder.
    let file = mac.scratch.path().join("file");
    let folder = mac.scratch.path().join("folder");
    fs::create_dir_all(file.join("Kyra.app")).expect("folders");
    fs::write(file.join("Kyra.app/f"), "1").expect("a file");
    fs::create_dir_all(folder.join("Kyra.app/f")).expect("folders");
    fs::write(folder.join("Kyra.app/f/g"), "2").expect("a file");
    let package = mac.scratch.path().join("clash.tar");
    run(
        "/usr/bin/tar",
        &["-cf", text(&package), "-C", text(&file), "Kyra.app/f"],
    );
    run(
        "/usr/bin/tar",
        &["-rf", text(&package), "-C", text(&folder), "Kyra.app/f/g"],
    );
    run("/usr/bin/gzip", &[text(&package)]);
    mac.cannot_read(&mac.scratch.path().join("clash.tar.gz"), "Kyra.app/f/g");
}

#[test]
fn unpacking_beside_an_app_in_a_folder_that_cannot_be_written_is_no_permission() {
    let mac = mac();
    mac.source();
    let package = mac.package(&["Kyra.app"]);
    let before = tree(&mac.applications);
    // Stops the person and root alike.
    let fixed = Fixed::new(mac.applications.clone());

    let result = unpack(&package, &mac.installed);

    drop(fixed);
    assert!(
        matches!(&result, Err(UpdateError::NoPermission(folder)) if *folder == mac.applications),
        "{result:?}"
    );
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn a_swap_and_back_leaves_the_first_app_byte_for_byte() {
    let mac = mac();
    let first = tree(&mac.installed);
    mac.source();
    let new = unpack(&mac.package(&["Kyra.app"]), &mac.installed).expect("unpacked");
    let second = tree(&new);

    let previous = mac.swap(&new).expect("swapped");

    assert_eq!(previous, mac.previous());
    assert_eq!(tree(&mac.installed), second);
    assert_eq!(tree(&previous), first);
    assert_eq!(mac.names(), ["Kyra.app", "Kyra.app.previous"]);

    swap_back(&mac.installed).expect("swapped back");

    assert_eq!(tree(&mac.installed), first);
    assert_eq!(mac.names(), ["Kyra.app"]);
}

#[test]
fn a_leftover_of_an_earlier_update_is_removed_only_when_none_is_pending() {
    let mac = mac();
    app(&mac.applications, "Kyra.app.previous", "0");
    let new = mac.new_app();
    fs::write(mac.update.join("pending.json"), "{}").expect("pending");
    let before = tree(&mac.applications);

    let error = mac.swap(&new).expect_err("pending");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(tree(&mac.applications), before);

    fs::remove_file(mac.update.join("pending.json")).expect("settled");
    let first = tree(&mac.installed);
    mac.swap(&new).expect("swapped");
    assert_eq!(tree(&mac.previous()), first);
}

#[test]
fn a_swap_in_a_folder_that_cannot_be_written_moves_nothing() {
    let mac = mac();
    app(&mac.applications, "Kyra.app.previous", "0");
    let new = mac.new_app();
    let before = tree(&mac.applications);
    let fixed = Fixed::new(mac.applications.clone());

    let result = mac.swap(&new);

    drop(fixed);
    assert!(
        matches!(&result, Err(UpdateError::NoPermission(folder)) if *folder == mac.applications),
        "{result:?}"
    );
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn a_new_version_that_is_not_there_moves_nothing() {
    let mac = mac();
    app(&mac.applications, "Kyra.app.previous", "0");
    let before = tree(&mac.applications);

    let error = mac
        .swap(&mac.applications.join("new/Kyra.app"))
        .expect_err("no app");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn a_leftover_that_cannot_be_removed_stops_the_swap() {
    let mac = mac();
    let leftover = app(&mac.applications, "Kyra.app.previous", "0");
    let new = mac.new_app();
    let installed = tree(&mac.installed);
    let _fixed = Fixed::new(leftover);

    let error = mac.swap(&new).expect_err("it stays");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(tree(&mac.installed), installed);
    assert!(new.is_dir());
}

#[test]
fn a_swap_whose_first_rename_fails_moves_nothing() {
    let mac = mac();
    let new = mac.new_app();
    let before = tree(&mac.applications);
    let _fixed = Fixed::new(mac.installed.clone());

    let result = mac.swap(&new);

    assert!(
        matches!(&result, Err(UpdateError::NoPermission(folder)) if *folder == mac.applications),
        "{result:?}"
    );
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn a_swap_whose_second_rename_fails_puts_the_first_back() {
    let mac = mac();
    let new = mac.new_app();
    let before = tree(&mac.applications);
    // Nothing can be moved out of its folder.
    let folder = new.parent().expect("its folder").to_owned();
    let fixed = Fixed::new(folder);

    let result = mac.swap(&new);

    drop(fixed);
    assert!(matches!(&result, Err(UpdateError::Swap(_))), "{result:?}");
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn a_swap_cut_between_its_renames_is_put_back_and_never_loses_the_earlier_app() {
    let mac = mac();
    let first = tree(&mac.installed);
    let new = mac.new_app();
    fs::rename(&mac.installed, mac.previous()).expect("half a swap");

    let error = mac.swap(&new).expect_err("nothing installed");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(tree(&mac.previous()), first);
    swap_back(&mac.installed).expect("put back");
    assert_eq!(tree(&mac.installed), first);
    assert_eq!(mac.names(), ["Kyra.app", "new"]);
}

#[test]
fn going_back_with_no_earlier_version_changes_nothing() {
    let mac = mac();
    let before = tree(&mac.applications);

    let error = swap_back(&mac.installed).expect_err("nothing to go back to");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn going_back_that_fails_leaves_the_installed_app_in_place() {
    let mac = mac();
    let new = mac.new_app();
    let previous = mac.swap(&new).expect("swapped");
    let before = tree(&mac.applications);
    let _fixed = Fixed::new(previous);

    let result = swap_back(&mac.installed);

    assert!(result.is_err(), "{result:?}");
    assert_eq!(tree(&mac.applications), before);
}

#[test]
fn the_installed_app_is_the_bundle_the_program_is_in() {
    assert_eq!(
        app_of(Path::new("/A folder/Kyra.app/Contents/MacOS/Kyra")).expect("an app"),
        Path::new("/A folder/Kyra.app")
    );
    for outside in [
        "/usr/bin/true",
        "/a/Kyra/Contents/MacOS/Kyra",
        "/a.app/MacOS/Kyra",
    ] {
        let result = app_of(Path::new(outside));
        assert!(matches!(result, Err(UpdateError::Swap(_))), "{outside}");
    }
    // This test is a program in no bundle.
    assert!(matches!(installed_app(), Err(UpdateError::Swap(_))));
}

#[test]
fn folders_that_cannot_be_written_are_removed_with_what_holds_them() {
    let mac = mac();
    let source = mac.source();
    let locked = source.join("Kyra.app/Contents/locked");
    fs::create_dir(&locked).expect("a folder");
    fs::write(locked.join("f"), "1").expect("a file");
    mode(&locked, 0o555);
    let package = mac.package(&["Kyra.app"]);
    mode(&locked, 0o755);

    let new = unpack(&package, &mac.installed).expect("unpacked");
    assert_eq!(
        fs::metadata(new.join("Contents/locked"))
            .expect("there")
            .permissions()
            .mode()
            & 0o777,
        0o555
    );
    discard(&new);
    assert_eq!(mac.names(), ["Kyra.app"]);

    let leftover = app(&mac.applications, "Kyra.app.previous", "0");
    fs::write(leftover.join("Contents/Resources/f"), "1").expect("a file");
    mode(&leftover.join("Contents/Resources"), 0o555);
    mac.swap(&mac.new_app()).expect("swapped");
    assert_eq!(mac.names(), ["Kyra.app", "Kyra.app.previous", "new"]);
    let kept = fs::read(mac.previous().join("Contents/MacOS/Kyra")).expect("the one before");
    assert_eq!(kept, b"1");
}

#[test]
fn a_leftover_removed_half_way_is_not_left_under_the_name_of_the_earlier_app() {
    let mac = mac();
    let leftover = app(&mac.applications, "Kyra.app.previous", "0");
    let new = mac.new_app();
    let installed = tree(&mac.installed);
    let _unfix = Unfix(mac.applications.clone());
    chflags(&["uchg"], &leftover.join("Contents/Resources/version.txt"));

    let error = mac.swap(&new).expect_err("it cannot all be removed");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert!(!mac.previous().exists(), "nothing to go back to by mistake");
    assert_eq!(tree(&mac.installed), installed);
}

#[test]
fn what_an_earlier_going_back_left_does_not_stop_the_next() {
    let mac = mac();
    let first = tree(&mac.installed);
    mac.swap(&mac.new_app()).expect("swapped");
    let left = app(&mac.applications, "Kyra.app.undone", "0");
    let _unfix = Unfix(mac.applications.clone());
    chflags(&["uchg"], &left.join("Contents/Resources/version.txt"));

    swap_back(&mac.installed).expect("swapped back");

    assert_eq!(tree(&mac.installed), first);
}

/// A process that is ended when the test is.
struct Running(Child);

impl Running {
    fn spawn(command: &mut Command) -> Self {
        Self(command.spawn().expect("a program"))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_new_app_that_is_not_there_is_refused_before_anything_is_swept() {
    let mac = mac();
    let folder = format!(".kyra-unpack-{}-1", gone());
    fs::create_dir(mac.applications.join(&folder)).expect("a folder");
    let before = tree(&mac.applications);

    let error = mac
        .swap(&mac.applications.join(&folder).join("Kyra.app"))
        .expect_err("there is no app");

    assert!(matches!(error, UpdateError::Swap(_)), "{error}");
    assert_eq!(tree(&mac.applications), before);
}

/// A process that is no more.
fn gone() -> u32 {
    let mut child = Command::new("/usr/bin/true").spawn().expect("true");
    child.wait().expect("ended");
    child.id()
}

#[test]
fn a_swap_clears_what_updates_that_were_cut_left_beside_the_app() {
    let mac = mac();
    let dead = format!(".kyra-unpack-{}-1", gone());
    let alive = format!(".kyra-unpack-{}-1", std::process::id());
    // Being removed by a Kyra that runs, and by a watcher that runs.
    let kyra = Running::spawn(
        Command::new("/bin/sleep")
            .arg0("/x/Kyra.app/Contents/MacOS/kyra-desktop")
            .arg("30"),
    );
    let script = mac.update.join("watch.sh");
    fs::write(&script, "read line\n").expect("a script");
    let running = Running::spawn(
        Command::new("/bin/sh")
            .arg(&script)
            .arg("installed")
            .stdin(Stdio::piped()),
    );
    let removing = format!(".kyra-discard-{}-1", kyra.0.id());
    let watching = format!(".kyra-discard-{}-17980000001", running.0.id());
    // Its number is another program's now, and one that names no process.
    let other = Running::spawn(Command::new("/bin/sleep").arg("30"));
    let reused = format!(".kyra-discard-{}-1", other.0.id());
    let unnamed = ".kyra-discard-of-old";
    // One the watcher left, named as `watch.sh` names them.
    let watcher = format!(".kyra-discard-{}-1798000000", gone());
    for folder in [
        dead.as_str(),
        alive.as_str(),
        &removing,
        &watching,
        &reused,
        unnamed,
        &watcher,
    ] {
        app(&mac.applications.join(folder), "Kyra.app", "0");
    }
    app(&mac.applications, "Kyra.app.undone", "0");
    let new = mac.new_app();
    fs::write(mac.update.join("pending.json"), "{}").expect("pending");
    let before = mac.names();

    mac.swap(&new).expect("swapped");

    let mut untouched = before.clone();
    untouched.push("Kyra.app.previous".into());
    untouched.sort();
    assert_eq!(
        mac.names(),
        untouched,
        "while one is pending, nothing is cleared"
    );

    fs::remove_file(mac.update.join("pending.json")).expect("settled");
    mac.swap(&mac.new_app()).expect("swapped again");

    let mut left = vec![
        removing,
        watching,
        alive,
        "Kyra.app".into(),
        "Kyra.app.previous".into(),
        "new".into(),
    ];
    left.sort();
    assert_eq!(mac.names(), left);
}

#[test]
fn a_leftover_that_cannot_be_removed_is_not_renamed_again_at_every_swap() {
    let mac = mac();
    let _unfix = Unfix(mac.applications.clone());
    for folder in [
        format!(".kyra-discard-{}-1", gone()),
        format!(".kyra-unpack-{}-1", gone()),
    ] {
        let left = app(&mac.applications.join(folder), "Kyra.app", "0");
        chflags(&["uchg"], &left.join("Contents/Resources/version.txt"));
    }
    let going = |mac: &Mac| -> Vec<String> {
        let mut names = mac.names();
        names.retain(|name| name.starts_with(".kyra-"));
        names
    };

    mac.swap(&mac.new_app()).expect("swapped");
    let after_one = going(&mac);
    mac.swap(&mac.new_app()).expect("swapped again");

    assert_eq!(after_one.len(), 2, "{after_one:?}");
    assert_eq!(going(&mac), after_one);
}

#[test]
fn an_app_unpacked_by_a_process_that_is_no_more_is_still_there_to_be_swapped_in() {
    // However its place is spelled: as the folder of the installed app, or through a link to it.
    for through_a_link in [false, true] {
        let mac = mac();
        let folder = format!(".kyra-unpack-{}-1", gone());
        app(&mac.applications.join(&folder), "Kyra.app", "2");
        let alias = mac.scratch.path().join("alias");
        symlink(&mac.applications, &alias).expect("a link");
        let place = if through_a_link {
            &alias
        } else {
            &mac.applications
        };
        let new = place.join(&folder).join("Kyra.app");

        mac.swap(&new).expect("swapped");

        let program = fs::read(mac.installed.join("Contents/MacOS/Kyra")).expect("the new one");
        assert_eq!(program, b"2", "through a link: {through_a_link}");
        assert_eq!(mac.names(), ["Kyra.app", "Kyra.app.previous"]);
    }
}

#[test]
fn a_package_that_cannot_be_opened_is_refused_and_the_folder_is_as_it_was() {
    let mac = mac();

    let said = mac.refusal(&mac.scratch.path().join("missing.tar.gz"));

    assert!(said.starts_with("cannot open the package: "), "{said}");
}
