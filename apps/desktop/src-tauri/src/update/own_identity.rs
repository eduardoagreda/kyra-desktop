//! The signing identity Kyra makes on a Mac whose Kyra has none of an Apple account: a self-signed certificate
//! in a keychain of Kyra's own, which is among the keychains macOS searches only while Kyra signs with it.
//!
//! The keychain's password is kept beside it, readable by the person's user alone. It is given to `security`
//! as an argument, so while one of its commands runs it can be seen in the list of processes; alone it opens
//! nothing, since the keychain is in a folder of the person's user only. It is never put in an error or a log.

use super::UpdateError;
use crate::daemon::kyra_home;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// The name of the certificate: an app signed by it was signed by a Kyra, on this Mac or another.
pub(super) const CERTIFICATE_NAME: &str = "Kyra Local Signing";

const KEYCHAIN: &str = "signing.keychain-db";
const PASSWORD: &str = "password";
/// Written last: a folder without it is half made.
const CERTIFICATE: &str = "certificate.pem";
/// Where the key and the PKCS12 are, only while the identity is made.
const MAKING: &str = "making";

/// The system's LibreSSL: another openssl writes a PKCS12 that `security import` refuses.
const OPENSSL: &str = "/usr/bin/openssl";
const SECURITY: &str = "/usr/bin/security";

#[derive(Debug)]
pub struct OwnIdentity {
    pub keychain: PathBuf,
    /// The SHA-1 of the certificate, in uppercase hex.
    pub sha1: String,
    pub made_now: bool,
}

/// Where the identity lives. Apart from the folder of an update, which is deleted when the update ends.
pub fn signing_dir() -> Result<PathBuf, UpdateError> {
    let home = kyra_home().map_err(|error| UpdateError::Sign(format!("{error:#}")))?;
    Ok(home.join("signing"))
}

/// Kyra's identity in `dir`: the one that is there, or a new one when the keychain, its password or its
/// certificate is missing, the certificate has expired, or what is there cannot sign. A check that could not
/// be run is an error, and what is there is left as it is.
pub fn own_identity(dir: &Path) -> Result<OwnIdentity, UpdateError> {
    match existing(dir)? {
        Some(identity) => {
            // A make that was ended after the certificate was in place left the key behind.
            let _ = fs::remove_dir_all(dir.join(MAKING));
            Ok(identity)
        }
        None => make(dir),
    }
}

/// The identity that is in `dir`, if it can sign: its pieces are there, the certificate has not expired, the
/// password opens the keychain, and the keychain holds the certificate with its key. Writes nothing; the
/// keychain is left open. `Err` when a check could not be run, which says nothing about the identity.
pub(super) fn existing(dir: &Path) -> Result<Option<OwnIdentity>, UpdateError> {
    let keychain = dir.join(KEYCHAIN);
    let certificate = dir.join(CERTIFICATE);
    if !keychain.is_file() || !dir.join(PASSWORD).is_file() || !certificate.is_file() {
        return Ok(None);
    }
    let mut unexpired = command(OPENSSL);
    unexpired
        .args(["x509", "-noout", "-checkend", "0", "-in"])
        .arg(&certificate);
    if answer(unexpired, "openssl x509")?.is_none() {
        return Ok(None);
    }
    let Some(sha1) = answer(fingerprint(&certificate), "openssl x509")?
        .as_ref()
        .and_then(parse_fingerprint)
    else {
        return Ok(None);
    };
    let password =
        fs::read_to_string(dir.join(PASSWORD)).map_err(failed("reading the password"))?;
    let mut open = command(SECURITY);
    open.args(["unlock-keychain", "-p", &password])
        .arg(&keychain);
    if answer(open, "security unlock-keychain")?.is_none() {
        return Ok(None);
    }
    // Without `-v`: a certificate nobody was asked to trust is not among the valid ones, and signs all the same.
    let mut held = command(SECURITY);
    held.args(["find-identity", "-p", "codesigning"])
        .arg(&keychain);
    let holds = answer(held, "security find-identity")?
        .is_some_and(|listed| String::from_utf8_lossy(&listed.stdout).contains(&sha1));
    Ok(holds.then_some(OwnIdentity {
        keychain,
        sha1,
        made_now: false,
    }))
}

/// What `command` answered: `None` when it ran and said no. `Err` when it could not be run or was ended,
/// which is no answer.
fn answer(mut command: Command, what: &str) -> Result<Option<Output>, UpdateError> {
    let output = command.output().map_err(failed(what))?;
    match output.status.code() {
        Some(0) => Ok(Some(output)),
        Some(_) => Ok(None),
        None => Err(UpdateError::Sign(format!(
            "{what} was ended ({})",
            output.status
        ))),
    }
}

/// The SHA-1 of the certificate in `dir`, whatever else is there.
pub(super) fn certificate_of(dir: &Path) -> Option<String> {
    certificate_sha1(&dir.join(CERTIFICATE)).ok()
}

/// Opens the keychain of `dir`, which is locked again after the Mac restarts.
pub(super) fn unlock(dir: &Path) -> Result<(), UpdateError> {
    let password =
        fs::read_to_string(dir.join(PASSWORD)).map_err(failed("reading the password"))?;
    security("unlock-keychain", &["-p", &password], dir.join(KEYCHAIN))
}

/// How long a Kyra waits for another one that signs with the same folder.
const SIGNING_WAIT: Duration = Duration::from_secs(120);

/// One at a time in this process: the list is read, changed and put back.
static LISTED: Mutex<()> = Mutex::new(());

/// The keychains macOS searches for the person, and where what nothing can answer for is told.
trait SearchList {
    /// In their order.
    fn read(&self) -> Result<Vec<PathBuf>, UpdateError>;
    fn set(&self, keychains: &[PathBuf]) -> Result<(), UpdateError>;
    fn tell(&self, said: &str) {
        eprintln!("kyra: {said}");
    }
}

/// The list of this Mac, as `security` reads and writes it.
struct TheMacs;

impl SearchList for TheMacs {
    fn read(&self) -> Result<Vec<PathBuf>, UpdateError> {
        let mut list = command(SECURITY);
        list.args(["list-keychains", "-d", "user"]);
        parse_list(&succeed(list, "security list-keychains")?.stdout)
    }

    fn set(&self, keychains: &[PathBuf]) -> Result<(), UpdateError> {
        let mut set = command(SECURITY);
        set.args(["list-keychains", "-d", "user", "-s"])
            .args(keychains);
        succeed(set, "security list-keychains -s").map(drop)
    }
}

/// What `security list-keychains` printed: a path between quotes on each line. A line that is anything else
/// is an error: what is read here is written back as the whole list, and a keychain passed over would leave it.
fn parse_list(printed: &[u8]) -> Result<Vec<PathBuf>, UpdateError> {
    let unread =
        || UpdateError::Sign("security list-keychains printed a line that cannot be read".into());
    std::str::from_utf8(printed)
        .map_err(|_| unread())?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            line.strip_prefix('"')
                .and_then(|line| line.strip_suffix('"'))
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
                .ok_or_else(unread)
        })
        .collect()
}

/// Whether two paths name one file, through any link.
fn same_file(one: &Path, other: &Path) -> bool {
    match (one.canonicalize(), other.canonicalize()) {
        (Ok(one), Ok(other)) => one == other,
        _ => one == other,
    }
}

/// Takes the keychain out of the list when it goes, however the work ended.
struct Listed<'a> {
    list: &'a dyn SearchList,
    keychain: &'a Path,
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        // The list as it is now, so that what another program listed meanwhile stays. One that cannot be read
        // is not written.
        let taken_out = self.list.read().and_then(|now| {
            let without: Vec<PathBuf> = now
                .into_iter()
                .filter(|listed| !same_file(listed, self.keychain))
                .collect();
            self.list.set(&without)
        });
        if let Err(error) = taken_out {
            self.list.tell(&format!(
                "Kyra's keychain stays among the ones macOS searches until the next signing: {error}"
            ));
        }
    }
}

/// Runs `work` with `keychain` among the keychains macOS searches for the person, and leaves the list as it
/// was without it: `codesign` signs only with an identity of a keychain that is searched. A keychain that a
/// Kyra that was ended left in the list stays there until the next signing, which takes it out too.
///
/// macOS has no way to change the list in one step. Another Kyra of the same folder is waited for, and one that
/// does not end in [`SIGNING_WAIT`] is [`UpdateError::Busy`]; what another program writes between the reading
/// and the writing of the list is lost.
pub(super) fn while_listed<T>(
    keychain: &Path,
    work: impl FnOnce() -> Result<T, UpdateError>,
) -> Result<T, UpdateError> {
    while_listed_in(&TheMacs, keychain, SIGNING_WAIT, work)
}

/// [`while_listed`], on `list`.
fn while_listed_in<T>(
    list: &dyn SearchList,
    keychain: &Path,
    wait: Duration,
    work: impl FnOnce() -> Result<T, UpdateError>,
) -> Result<T, UpdateError> {
    // The folder of the keychain is what is locked: it needs no file of its own.
    let folder = keychain
        .parent()
        .ok_or_else(|| UpdateError::Sign("the keychain is in no folder".into()))?;
    // Before the lock of this process, which whoever signs with another folder needs too.
    let _other_kyras = lock_within(folder, wait)?;
    let _one = LISTED.lock().unwrap_or_else(PoisonError::into_inner);
    let mut with: Vec<PathBuf> = list
        .read()?
        .into_iter()
        .filter(|listed| !same_file(listed, keychain))
        .collect();
    with.push(keychain.to_owned());
    // Declared after the locks, so that it goes while they are held.
    let _back = Listed { list, keychain };
    list.set(&with)?;
    work()
}

/// The lock of `folder`, against every other holder of it; given up after `wait`.
fn lock_within(folder: &Path, wait: Duration) -> Result<File, UpdateError> {
    let cannot = failed("locking the signing folder");
    let folder = File::open(folder).map_err(&cannot)?;
    let until = Instant::now() + wait;
    loop {
        match folder.try_lock() {
            Ok(()) => return Ok(folder),
            Err(TryLockError::Error(error)) => return Err(cannot(error)),
            Err(TryLockError::WouldBlock) if Instant::now() < until => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => return Err(UpdateError::Busy),
        }
    }
}

/// A program of the system, by its absolute path, with nothing of the environment that could change what it
/// does.
pub(super) fn command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.env_clear().env("PATH", "/usr/bin:/bin");
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    command
}

/// Runs `command`; a failure says `what` and what the program said, never its arguments.
pub(super) fn succeed(mut command: Command, what: &str) -> Result<Output, UpdateError> {
    let output = command.output().map_err(failed(what))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        return Err(UpdateError::Sign(format!(
            "{what} failed ({}): {}",
            output.status,
            said.trim()
        )));
    }
    Ok(output)
}

fn failed<'a>(what: &'a str) -> impl Fn(std::io::Error) -> UpdateError + 'a {
    move |error| UpdateError::Sign(format!("{what}: {error}"))
}

fn security(subcommand: &str, args: &[&str], last: impl AsRef<OsStr>) -> Result<(), UpdateError> {
    let mut run = command(SECURITY);
    run.arg(subcommand).args(args).arg(last);
    succeed(run, &format!("security {subcommand}")).map(drop)
}

fn fingerprint(certificate: &Path) -> Command {
    let mut run = command(OPENSSL);
    run.args(["x509", "-noout", "-fingerprint", "-sha1", "-in"])
        .arg(certificate);
    run
}

/// The SHA-1 in `SHA1 Fingerprint=AB:CD:…`, in uppercase hex.
fn parse_fingerprint(output: &Output) -> Option<String> {
    let text = String::from_utf8_lossy(&output.stdout);
    let sha1: String = text
        .split_once('=')
        .map_or("", |(_, hex)| hex)
        .chars()
        .filter(char::is_ascii_hexdigit)
        .collect();
    (sha1.len() == 40).then(|| sha1.to_ascii_uppercase())
}

fn certificate_sha1(certificate: &Path) -> Result<String, UpdateError> {
    let output = succeed(fingerprint(certificate), "openssl x509")?;
    parse_fingerprint(&output)
        .ok_or_else(|| UpdateError::Sign("openssl gave no fingerprint".into()))
}

/// The folder of the key while it is made, removed however that ends.
struct Making(PathBuf);

impl Drop for Making {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn folder(path: &Path) -> Result<(), UpdateError> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
        .map_err(failed("making the signing folder"))
}

/// A file only the person's user can read, from its first byte.
fn private_file(path: &Path, content: &str) -> Result<(), UpdateError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(content.as_bytes()))
        .map_err(failed("writing a file of the signing folder"))
}

fn random_password() -> Result<String, UpdateError> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .map_err(failed("reading random bytes"))?;
    Ok(bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

fn make(dir: &Path) -> Result<OwnIdentity, UpdateError> {
    folder(dir)?;
    // What a half-made or outlived identity left. A piece that cannot be removed fails what writes it next.
    for piece in [KEYCHAIN, PASSWORD, CERTIFICATE] {
        let _ = fs::remove_file(dir.join(piece));
    }
    let making = Making(dir.join(MAKING));
    let _ = fs::remove_dir_all(&making.0);
    folder(&making.0)?;

    let password = random_password()?;
    private_file(&dir.join(PASSWORD), &password)?;

    let request = making.0.join("request.cnf");
    let key = making.0.join("key.pem");
    let certificate = making.0.join("certificate.pem");
    let package = making.0.join("identity.p12");
    private_file(
        &request,
        &format!(
            "[req]\ndistinguished_name = dn\nx509_extensions = ext\nprompt = no\n\
             [dn]\nCN = {CERTIFICATE_NAME}\n\
             [ext]\nkeyUsage = critical,digitalSignature\nextendedKeyUsage = critical,codeSigning\n"
        ),
    )?;
    let mut request_certificate = command(OPENSSL);
    request_certificate
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes"])
        // Twenty years.
        .args(["-days", "7305", "-config"])
        .arg(&request)
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&certificate);
    succeed(request_certificate, "openssl req")?;
    let mut pack = command(OPENSSL);
    pack.args(["pkcs12", "-export", "-inkey"])
        .arg(&key)
        .arg("-in")
        .arg(&certificate)
        .arg("-out")
        .arg(&package)
        // Read from the file, so that openssl is not given it as an argument.
        .arg("-passout")
        .arg(format!("file:{}", dir.join(PASSWORD).display()));
    succeed(pack, "openssl pkcs12")?;

    let keychain = dir.join(KEYCHAIN);
    security("create-keychain", &["-p", &password], &keychain)?;
    // With no options: it does not lock by itself after a time or when the Mac sleeps.
    security("set-keychain-settings", &[], &keychain)?;
    let mut import = command(SECURITY);
    import
        .arg("import")
        .arg(&package)
        .arg("-k")
        .arg(&keychain)
        .args(["-P", &password, "-T", "/usr/bin/codesign"]);
    succeed(import, "security import")?;
    security(
        "set-key-partition-list",
        &["-S", "apple-tool:,apple:", "-s", "-k", &password],
        &keychain,
    )?;

    let sha1 = certificate_sha1(&certificate)?;
    fs::rename(&certificate, dir.join(CERTIFICATE))
        .map_err(failed("putting the certificate in place"))?;
    Ok(OwnIdentity {
        keychain,
        sha1,
        made_now: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A list of the test's own: the one of the Mac is changed by no test here.
    #[derive(Default)]
    struct Fake {
        now: RefCell<Vec<PathBuf>>,
        /// Reading fails once the list was set.
        unreadable_after_a_set: bool,
        /// Only the first set works.
        sets_once: bool,
        sets: Cell<usize>,
        told: RefCell<Vec<String>>,
    }

    impl Fake {
        fn holding(names: &[&str]) -> Self {
            Self {
                now: RefCell::new(names.iter().map(PathBuf::from).collect()),
                ..Self::default()
            }
        }

        fn lists(&self, keychain: &Path) -> bool {
            self.now.borrow().iter().any(|listed| listed == keychain)
        }

        fn now(&self) -> Vec<PathBuf> {
            self.now.borrow().clone()
        }
    }

    impl SearchList for Fake {
        fn read(&self) -> Result<Vec<PathBuf>, UpdateError> {
            if self.unreadable_after_a_set && self.sets.get() > 0 {
                return Err(UpdateError::Sign("unreadable".into()));
            }
            Ok(self.now())
        }

        fn set(&self, keychains: &[PathBuf]) -> Result<(), UpdateError> {
            if self.sets_once && self.sets.get() > 0 {
                return Err(UpdateError::Sign("refused".into()));
            }
            self.sets.set(self.sets.get() + 1);
            *self.now.borrow_mut() = keychains.to_vec();
            Ok(())
        }

        fn tell(&self, said: &str) {
            self.told.borrow_mut().push(said.to_owned());
        }
    }

    /// A keychain's path in a folder of the test's own. Nothing has to be there.
    fn keychain() -> (tempfile::TempDir, PathBuf) {
        let scratch = tempfile::tempdir().expect("scratch");
        let keychain = scratch.path().join("listed.keychain-db");
        (scratch, keychain)
    }

    #[test]
    fn a_keychain_is_searched_only_while_the_work_runs() {
        let (_scratch, keychain) = keychain();
        let list = Fake::holding(&["/a", "/b"]);
        let before = list.now();

        let seen = while_listed_in(&list, &keychain, SIGNING_WAIT, || Ok(list.lists(&keychain)))
            .expect("worked");

        assert!(seen, "the work finds it in the list");
        assert_eq!(list.now(), before);
        assert!(list.told.borrow().is_empty());
    }

    #[test]
    fn work_that_fails_leaves_the_list_as_it_was() {
        let (_scratch, keychain) = keychain();
        let list = Fake::holding(&["/a"]);

        let failed: Result<(), _> = while_listed_in(&list, &keychain, SIGNING_WAIT, || {
            Err(UpdateError::NoIdentity)
        });

        assert!(matches!(failed, Err(UpdateError::NoIdentity)));
        assert_eq!(list.now(), [PathBuf::from("/a")]);
    }

    #[test]
    fn a_keychain_another_program_listed_meanwhile_stays_in_the_list() {
        let (_scratch, keychain) = keychain();
        let list = Fake::holding(&["/a"]);

        while_listed_in(&list, &keychain, SIGNING_WAIT, || {
            list.now.borrow_mut().push("/other".into());
            Ok(())
        })
        .expect("worked");

        assert_eq!(list.now(), ["/a", "/other"].map(PathBuf::from));
    }

    #[test]
    fn a_keychain_left_in_the_list_by_a_kyra_that_was_ended_is_taken_out() {
        let (_scratch, keychain) = keychain();
        let list = Fake::holding(&["/a"]);
        list.now.borrow_mut().push(keychain.clone());

        while_listed_in(&list, &keychain, SIGNING_WAIT, || Ok(())).expect("worked");

        assert_eq!(list.now(), [PathBuf::from("/a")]);
    }

    #[test]
    fn a_list_with_a_line_that_cannot_be_read_is_not_taken_for_a_list() {
        let read = parse_list(b"    \"/a b\"\n    \"/c\"\n").expect("two lines");
        assert_eq!(read, ["/a b", "/c"].map(PathBuf::from));
        assert!(parse_list(b"").expect("an empty list").is_empty());
        for printed in [
            &b"    \"/a\"\n    /b\n"[..],
            b"    \"/a\"\n    \"/b\n    c\"\n",
            b"    \"/a\"\n    \"/b\xff\"\n",
            b"    \"\n",
            b"    \"\"\n",
        ] {
            assert!(
                matches!(parse_list(printed), Err(UpdateError::Sign(_))),
                "{}",
                String::from_utf8_lossy(printed)
            );
        }
    }

    #[test]
    fn a_keychain_that_cannot_be_taken_out_is_told_and_the_work_stands() {
        let (_scratch, keychain) = keychain();
        let list = Fake {
            sets_once: true,
            ..Fake::holding(&["/a"])
        };

        while_listed_in(&list, &keychain, SIGNING_WAIT, || Ok(())).expect("the work stands");

        let told = list.told.borrow();
        assert!(
            matches!(&told[..], [said] if said.contains("refused")),
            "{told:?}"
        );
    }

    #[test]
    fn a_list_that_cannot_be_read_again_is_not_written() {
        let (_scratch, keychain) = keychain();
        let list = Fake {
            unreadable_after_a_set: true,
            ..Fake::holding(&["/a"])
        };

        while_listed_in(&list, &keychain, SIGNING_WAIT, || {
            list.now.borrow_mut().push("/other".into());
            Ok(())
        })
        .expect("the work stands");

        assert_eq!(list.sets.get(), 1, "only the set before the work");
        assert!(list.lists(Path::new("/other")));
        let told = list.told.borrow();
        assert!(
            matches!(&told[..], [said] if said.contains("unreadable")),
            "{told:?}"
        );
    }

    #[test]
    fn a_kyra_waits_while_another_of_the_same_folder_changes_the_list() {
        let (scratch, keychain) = keychain();
        let held = File::open(scratch.path()).expect("the folder");
        held.lock().expect("locked, as by another Kyra");
        let (ran, told) = std::sync::mpsc::channel();

        let other = std::thread::spawn(move || {
            while_listed_in(&Fake::default(), &keychain, SIGNING_WAIT, || {
                ran.send(()).expect("heard");
                Ok(())
            })
        });

        let early = told.recv_timeout(std::time::Duration::from_millis(500));
        drop(held);
        other.join().expect("ended").expect("worked");
        assert!(early.is_err(), "it ran while the list was held");
        told.try_recv().expect("it ran afterwards");
    }

    #[test]
    fn a_kyra_gives_up_on_another_that_does_not_let_go_of_the_list() {
        let (scratch, keychain) = keychain();
        let held = File::open(scratch.path()).expect("the folder");
        held.lock().expect("locked, as by another Kyra");
        let (ended, told) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let list = Fake::holding(&["/a"]);
            let result: Result<(), _> =
                while_listed_in(&list, &keychain, Duration::from_millis(200), || {
                    panic!("the work ran while the list was held")
                });
            ended.send((result, list.sets.get())).expect("heard");
        });

        let (result, sets) = told
            .recv_timeout(Duration::from_secs(10))
            .expect("it gave up");
        drop(held);
        assert!(matches!(result, Err(UpdateError::Busy)), "{result:?}");
        assert_eq!(sets, 0, "the list was not written");
    }

    #[test]
    fn waiting_for_another_kyra_does_not_stall_the_signing_of_another_folder() {
        let (scratch, waiting) = keychain();
        let held = File::open(scratch.path()).expect("the folder");
        held.lock().expect("locked, as by another Kyra");
        let waiter = std::thread::spawn(move || {
            while_listed_in(&Fake::default(), &waiting, SIGNING_WAIT, || Ok(()))
        });
        // Long enough for it to be waiting.
        std::thread::sleep(Duration::from_millis(300));
        let (_other_scratch, other) = keychain();
        let (ran, told) = std::sync::mpsc::channel();

        let second = std::thread::spawn(move || {
            while_listed_in(&Fake::default(), &other, SIGNING_WAIT, || {
                ran.send(()).expect("heard");
                Ok(())
            })
        });

        let went = told.recv_timeout(Duration::from_secs(5));
        drop(held);
        waiter.join().expect("ended").expect("worked");
        second.join().expect("ended").expect("worked");
        assert!(
            went.is_ok(),
            "it was held back by the wait for another folder"
        );
    }

    #[test]
    fn a_folder_that_cannot_be_locked_is_an_error_and_the_list_is_not_touched() {
        let (scratch, _) = keychain();
        let list = Fake::holding(&["/a"]);

        let result: Result<(), _> = while_listed_in(
            &list,
            &scratch.path().join("missing/listed.keychain-db"),
            SIGNING_WAIT,
            || Ok(()),
        );

        assert!(matches!(result, Err(UpdateError::Sign(_))), "{result:?}");
        assert_eq!(list.sets.get(), 0);
    }

    #[test]
    fn what_the_macs_own_list_prints_is_read() {
        // Only read: the list is changed by no test here.
        for keychain in TheMacs.read().expect("the list of this Mac") {
            assert!(keychain.is_absolute(), "{}", keychain.display());
        }
    }

    #[test]
    fn a_check_that_could_not_be_run_is_no_answer() {
        assert!(matches!(
            answer(command("/usr/bin/true"), "true"),
            Ok(Some(_))
        ));
        assert!(matches!(
            answer(command("/usr/bin/false"), "false"),
            Ok(None)
        ));
        assert!(matches!(
            answer(
                command("/nonexistent/program"),
                "a program that is not there"
            ),
            Err(UpdateError::Sign(_))
        ));
    }
}
