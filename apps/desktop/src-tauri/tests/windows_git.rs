//! The real install of Git for Windows, for CI alone: the runner's Git is removed first. It downloads the installer
//! from its project and runs it, so it is never run by hand.
#![cfg(windows)]

use kyra_desktop_lib::shell::git_bash;
use kyra_desktop_lib::shell::install::{self, Computer, State, System, ARGS, SIGNER};
use kyra_os::signed;
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

/// Takes the installer the app would run, and runs nothing.
struct Keep {
    at: PathBuf,
    ran: RefCell<bool>,
}

impl System for Keep {
    fn found(&self) -> bool {
        false
    }

    fn run(&self, installer: &Path, _: &str, _: &[&str]) -> Result<u32, signed::Error> {
        fs::copy(installer, &self.at)?;
        *self.ran.borrow_mut() = true;
        Ok(1)
    }
}

fn told(system: &dyn System, home: &Path) -> Vec<State> {
    let mut told = Vec::new();
    install::install_from_internet(system, home, &mut |state| told.push(state));
    told
}

fn assert_not_run(installer: &Path, args: &[&str]) {
    match Computer.run(installer, SIGNER, args) {
        Err(signed::Error::Untrusted(why)) => println!("{}: {why}", installer.display()),
        other => panic!("{} was not refused: {other:?}", installer.display()),
    }
}

#[test]
#[ignore = "installs Git: only CI, which removed it first"]
fn git_is_installed_where_there_was_none() {
    assert_eq!(git_bash(), None, "Git is still here");
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("kyra");

    let keep = Keep {
        at: dir.path().join("Git-setup.exe"),
        ran: RefCell::new(false),
    };
    told(&keep, &home);
    assert!(*keep.ran.borrow(), "no installer was downloaded");
    let signer = signed::signer(&keep.at).expect("the installer is signed");
    println!("signer of Git for Windows: {signer}");
    assert_eq!(signer, SIGNER);

    // The real installer, changed by one byte: were it run, it would install Git.
    let mut bytes = fs::read(&keep.at).expect("installer");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    let changed = dir.path().join("changed.exe");
    fs::write(&changed, bytes).expect("write");
    assert_not_run(&changed, &ARGS);
    assert_eq!(git_bash(), None);

    // A program signed by somebody else: were it run, it would leave a file.
    let other = PathBuf::from(std::env::var_os("KYRA_TEST_OTHER_SIGNED").expect("a program"));
    let trace = dir.path().join("ran");
    let leave = "require('fs').writeFileSync(process.argv[1], '')";
    let trace_text = trace.to_str().expect("utf-8");
    assert_not_run(&other, &["-e", leave, trace_text]);
    assert!(!trace.exists(), "it ran");
    let theirs = signed::signer(&other).expect("signed");
    println!("the other signer: {theirs}");
    assert_eq!(
        signed::run(&other, &theirs, &["-e", leave, trace_text]).expect("run"),
        0
    );
    assert!(trace.exists(), "the trace proves nothing");

    let told = told(&Computer, &home);
    println!("{told:?}");
    let at = |state| told.iter().position(|told| *told == state);
    let installing = at(State::Installing).expect("the installer was run");
    assert!(Some(installing) < at(State::Ready), "{told:?}");
    assert_eq!(told.last(), Some(&State::Ready));
    let bash = git_bash().expect("Git Bash is found");
    println!("{}", bash.display());
    assert!(
        !home.join("git-installer").exists(),
        "the installer was left"
    );
}
