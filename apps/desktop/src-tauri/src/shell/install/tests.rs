use super::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Cursor;
use tempfile::TempDir;

const ASSET: &str =
    "https://github.com/git-for-windows/git/releases/download/v2.56.1.windows.2/Git-2.56.1.2-64-bit.exe";
const CDN: &str =
    "https://release-assets.githubusercontent.com/github-production-release-asset/1?x=y";
const INSTALLER: &[u8] = b"MZ the installer";

enum Says {
    Redirect(&'static str),
    Body(Vec<u8>),
    /// A body that breaks off with this error.
    Breaks(io::ErrorKind),
    Fails,
}

struct Broken(io::ErrorKind);

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(self.0.into())
    }
}

/// A web of the addresses a test says, which notes each one it is asked for.
struct Fake {
    pages: HashMap<String, Says>,
    asked: RefCell<Vec<String>>,
}

impl Web for Fake {
    fn get(&self, url: &str, _: Duration) -> Result<Answer, Reason> {
        self.asked.borrow_mut().push(url.into());
        match self.pages.get(url) {
            Some(Says::Redirect(to)) => Ok(Answer::Redirect(to.to_string())),
            Some(Says::Body(bytes)) => Ok(Answer::Body(Box::new(Cursor::new(bytes.clone())))),
            Some(Says::Breaks(kind)) => Ok(Answer::Body(Box::new(Broken(*kind)))),
            Some(Says::Fails) | None => Err(Reason::Network),
        }
    }
}

fn release(assets: &[(&str, u64, &str)]) -> Vec<u8> {
    let assets: Vec<_> = assets
        .iter()
        .map(|(name, size, url)| {
            serde_json::json!({ "name": name, "size": size, "browser_download_url": url })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({ "assets": assets })).expect("json")
}

impl Fake {
    fn good() -> Fake {
        let size = INSTALLER.len() as u64;
        let listed = release(&[
            ("Git-2.56.1.2-arm64.exe", 9, "https://github.com/x"),
            (
                "PortableGit-2.56.1.2-64-bit.7z.exe",
                9,
                "https://github.com/x",
            ),
            ("Git-2.56.1.2-64-bit.exe", size, ASSET),
        ]);
        let mut fake = Fake {
            pages: HashMap::new(),
            asked: RefCell::default(),
        };
        fake.says(LATEST, Says::Body(listed));
        fake.says(ASSET, Says::Redirect(CDN));
        fake.says(CDN, Says::Body(INSTALLER.to_vec()));
        fake
    }

    fn says(&mut self, url: &str, says: Says) {
        self.pages.insert(url.into(), says);
    }
}

/// How the installer of a test ends.
#[derive(Clone, Copy)]
enum Ends {
    With(u32),
    Untrusted,
    Os(i32),
}

/// What was run: the path, the signer, the arguments and what the file held.
type Ran = (PathBuf, String, Vec<String>, Vec<u8>);

struct Computer {
    there: Cell<bool>,
    ends: Ends,
    /// Whether an install that ends with 0 leaves Git Bash.
    leaves_git: bool,
    ran: RefCell<Vec<Ran>>,
}

impl Computer {
    fn ending(ends: Ends) -> Computer {
        Computer {
            there: Cell::new(false),
            ends,
            leaves_git: true,
            ran: RefCell::default(),
        }
    }
}

impl System for Computer {
    fn found(&self) -> bool {
        self.there.get()
    }

    fn run(&self, installer: &Path, signer: &str, args: &[&str]) -> Result<u32, signed::Error> {
        self.ran.borrow_mut().push((
            installer.into(),
            signer.into(),
            args.iter().map(|arg| arg.to_string()).collect(),
            fs::read(installer).expect("the installer"),
        ));
        match self.ends {
            Ends::With(code) => {
                self.there.set(code == 0 && self.leaves_git);
                Ok(code)
            }
            Ends::Untrusted => Err(signed::Error::Untrusted("another".into())),
            Ends::Os(number) => Err(io::Error::from_raw_os_error(number).into()),
        }
    }
}

fn home() -> TempDir {
    tempfile::tempdir().expect("tempdir")
}

fn installing(web: &Fake, computer: &Computer, home: &Path) -> Vec<State> {
    let mut told = Vec::new();
    install(web, computer, home, &mut |state| told.push(state));
    told
}

fn failed(told: &[State]) -> Reason {
    match told.last() {
        Some(State::Failed { reason }) => *reason,
        other => panic!("did not fail: {other:?} of {told:?}"),
    }
}

fn nothing_left(home: &Path) {
    assert!(!home.join(FOLDER).exists(), "the installer was left");
}

#[test]
fn the_latest_installer_is_downloaded_run_and_deleted() {
    let (web, computer, home) = (Fake::good(), Computer::ending(Ends::With(0)), home());
    let told = installing(&web, &computer, home.path());
    let total = INSTALLER.len() as u64;
    assert_eq!(
        told,
        [
            State::Looking,
            State::Downloading { done: 0, total },
            State::Downloading { done: total, total },
            State::Installing,
            State::Ready,
        ]
    );
    assert_eq!(*web.asked.borrow(), [LATEST, ASSET, CDN]);
    let ran = computer.ran.borrow();
    let (path, signer, args, held) = &ran[0];
    assert_eq!((ran.len(), signer.as_str()), (1, SIGNER));
    assert_eq!(args, &["/VERYSILENT", "/NORESTART", "/SP-"]);
    assert_eq!(held, INSTALLER);
    assert_eq!(path.parent(), Some(home.path().join(FOLDER).as_path()));
    assert!(path.extension().is_some_and(|end| end == "exe"), "{path:?}");
    nothing_left(home.path());
}

#[test]
fn each_install_names_its_file_so_that_nobody_can_guess_it() {
    let home = home();
    let names: Vec<_> = (0..2)
        .map(|_| {
            let computer = Computer::ending(Ends::With(0));
            installing(&Fake::good(), &computer, home.path());
            let ran = computer.ran.borrow();
            ran[0].0.file_name().expect("name").to_owned()
        })
        .collect();
    assert_ne!(names[0], names[1]);
    assert!(names[0].len() > 32, "{names:?}");
}

#[test]
fn with_git_bash_there_already_nothing_is_asked_or_run() {
    let (web, computer, home) = (Fake::good(), Computer::ending(Ends::With(0)), home());
    computer.there.set(true);
    assert_eq!(
        installing(&web, &computer, home.path()),
        [State::Looking, State::Ready]
    );
    assert!(web.asked.borrow().is_empty());
    assert!(computer.ran.borrow().is_empty());
}

#[test]
fn nothing_is_taken_from_a_place_that_is_not_githubs() {
    for bad in [
        "http://github.com/git-for-windows/git/releases/download/v1/Git-1.0-64-bit.exe",
        "https://example.com/Git-1.0-64-bit.exe",
        "https://github.com.example.com/Git-1.0-64-bit.exe",
        "https://someone@github.com/Git-1.0-64-bit.exe",
        "https://github.com:8443/Git-1.0-64-bit.exe",
        "https://api.github.com/Git-1.0-64-bit.exe",
        "/Git-1.0-64-bit.exe",
    ] {
        let mut web = Fake::good();
        web.says(ASSET, Says::Redirect(bad));
        web.says(bad, Says::Body(INSTALLER.to_vec()));
        let (computer, home) = (Computer::ending(Ends::With(0)), home());
        let told = installing(&web, &computer, home.path());
        assert_eq!(failed(&told), Reason::File, "{bad}");
        assert_eq!(*web.asked.borrow(), [LATEST, ASSET], "{bad}");
        assert!(computer.ran.borrow().is_empty(), "{bad}");
        nothing_left(home.path());
    }
}

#[test]
fn the_release_is_redirected_only_within_the_api() {
    let mut web = Fake::good();
    web.says(LATEST, Says::Redirect("https://github.com/x"));
    let computer = Computer::ending(Ends::With(0));
    let told = installing(&web, &computer, home().path());
    assert_eq!(failed(&told), Reason::File);
    assert_eq!(*web.asked.borrow(), [LATEST]);
}

#[test]
fn a_release_that_redirects_without_end_is_given_up() {
    let mut web = Fake::good();
    web.says(CDN, Says::Redirect(CDN));
    let computer = Computer::ending(Ends::With(0));
    let told = installing(&web, &computer, home().path());
    assert_eq!(failed(&told), Reason::Network);
    assert_eq!(web.asked.borrow().len(), 2 + REDIRECTS);
}

#[test]
fn only_an_installer_named_exactly_and_of_a_likely_size_is_downloaded() {
    let elsewhere = "https://github.com/someone/else/releases/download/v1/Git-2.0.0-64-bit.exe";
    for (name, size, url) in [
        ("Git-64-bit.exe", 9, ASSET),
        ("Git--64-bit.exe", 9, ASSET),
        ("Git-2-64-bit.exe", 9, ASSET),
        ("Git-2..1-64-bit.exe", 9, ASSET),
        ("Git-2.57.0-rc1-64-bit.exe", 9, ASSET),
        ("Git-2.56.1-64-bit.exe.txt", 9, ASSET),
        ("MinGit-2.56.1-64-bit.exe", 9, ASSET),
        ("Git-2.56.1-64-bit.exe", 0, ASSET),
        ("Git-2.56.1-64-bit.exe", MAX_INSTALLER + 1, ASSET),
        ("Git-2.56.1-64-bit.exe", 9, elsewhere),
    ] {
        let mut web = Fake::good();
        web.says(LATEST, Says::Body(release(&[(name, size, url)])));
        let computer = Computer::ending(Ends::With(0));
        let told = installing(&web, &computer, home().path());
        assert_eq!(failed(&told), Reason::File, "{name} {size} {url}");
        assert_eq!(*web.asked.borrow(), [LATEST], "{name}");
        assert!(computer.ran.borrow().is_empty(), "{name}");
    }
}

#[test]
fn an_answer_that_is_no_release_is_not_what_it_should_be() {
    for body in [
        b"<html>".to_vec(),
        release(&[]),
        vec![b' '; MAX_RELEASE as usize + 1],
    ] {
        let mut web = Fake::good();
        web.says(LATEST, Says::Body(body));
        let told = installing(&web, &Computer::ending(Ends::With(0)), home().path());
        assert_eq!(failed(&told), Reason::File);
    }
}

#[test]
fn a_file_longer_than_said_is_not_run_nor_one_cut_short() {
    let mut longer = INSTALLER.to_vec();
    longer.push(0);
    for (body, reason) in [
        (Says::Body(longer), Reason::File),
        (Says::Body(INSTALLER[1..].to_vec()), Reason::Network),
        (
            Says::Breaks(io::ErrorKind::ConnectionReset),
            Reason::Network,
        ),
        (Says::Fails, Reason::Network),
    ] {
        let mut web = Fake::good();
        web.says(CDN, body);
        let (computer, home) = (Computer::ending(Ends::With(0)), home());
        let told = installing(&web, &computer, home.path());
        assert_eq!(failed(&told), reason);
        assert!(computer.ran.borrow().is_empty());
        nothing_left(home.path());
    }
}

#[test]
fn without_internet_it_says_so() {
    let mut web = Fake::good();
    web.says(LATEST, Says::Fails);
    let home = home();
    let told = installing(&web, &Computer::ending(Ends::With(0)), home.path());
    assert_eq!(
        told,
        [
            State::Looking,
            State::Failed {
                reason: Reason::Network
            }
        ]
    );
    nothing_left(home.path());
}

#[test]
fn each_ending_of_the_installer_is_told_for_what_it_is_and_the_file_goes() {
    for (ends, reason) in [
        (Ends::Untrusted, Reason::File),
        (Ends::With(2), Reason::Refused),
        (Ends::Os(1223), Reason::Refused),
        (Ends::Os(740), Reason::Refused),
        (Ends::Os(5), Reason::Installer),
        (Ends::With(1), Reason::Installer),
        (Ends::With(5), Reason::Installer),
        (Ends::With(8), Reason::Installer),
    ] {
        let home = home();
        let told = installing(&Fake::good(), &Computer::ending(ends), home.path());
        assert_eq!(failed(&told), reason);
        nothing_left(home.path());
    }
}

#[test]
fn an_installer_that_ends_well_and_leaves_no_git_bash_failed() {
    let mut computer = Computer::ending(Ends::With(0));
    computer.leaves_git = false;
    let told = installing(&Fake::good(), &computer, home().path());
    assert_eq!(failed(&told), Reason::Installer);
}

#[test]
fn a_disk_with_no_room_is_said() {
    assert_eq!(unwritten(io::ErrorKind::StorageFull.into()), Reason::Space);
    assert_eq!(
        unwritten(io::ErrorKind::QuotaExceeded.into()),
        Reason::Space
    );
    assert_eq!(
        unwritten(io::ErrorKind::PermissionDenied.into()),
        Reason::Installer
    );
}

#[test]
fn one_install_at_a_time() {
    let home = home();
    let held = Lock::acquire(&home.path().join(LOCK))
        .expect("lock")
        .expect("free");
    fs::create_dir(home.path().join(FOLDER)).expect("folder of the other");
    let (web, computer) = (Fake::good(), Computer::ending(Ends::With(0)));
    let told = installing(&web, &computer, home.path());
    assert_eq!(
        told,
        [State::Failed {
            reason: Reason::Busy
        }]
    );
    assert!(web.asked.borrow().is_empty());
    clean(home.path());
    assert!(home.path().join(FOLDER).exists(), "the other's file");
    drop(held);
    clean(home.path());
    nothing_left(home.path());
}

#[test]
fn what_an_earlier_run_left_is_deleted_before_downloading() {
    let home = home();
    let stale = home.path().join(FOLDER).join("Git-setup-old.exe");
    fs::create_dir(home.path().join(FOLDER)).expect("folder");
    fs::write(&stale, "old").expect("stale");
    let mut web = Fake::good();
    web.says(CDN, Says::Fails);
    installing(&web, &Computer::ending(Ends::With(0)), home.path());
    assert!(!stale.exists());
}

#[test]
fn the_window_is_told_in_words_it_knows() {
    let said = |state| serde_json::to_value(state).expect("json");
    assert_eq!(
        said(State::Looking),
        serde_json::json!({ "state": "looking" })
    );
    assert_eq!(
        said(State::Downloading { done: 1, total: 2 }),
        serde_json::json!({ "state": "downloading", "done": 1, "total": 2 })
    );
    assert_eq!(
        said(State::Failed {
            reason: Reason::Refused
        }),
        serde_json::json!({ "state": "failed", "reason": "refused" })
    );
}
