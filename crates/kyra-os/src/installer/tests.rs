use super::*;
use std::cell::RefCell;

/// A computer whose programs end when they are asked, killed, or never, and which notes what it was asked.
#[derive(Default)]
struct Fake {
    running: RefCell<Vec<(u32, Program, Ends)>>,
    done: RefCell<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Ends {
    Asked,
    Killed,
    Never,
}

impl Fake {
    fn of(programs: &[(u32, Program, Ends)]) -> Fake {
        Fake {
            running: RefCell::new(programs.to_vec()),
            ..Fake::default()
        }
    }

    fn note(&self, what: String) {
        let mut done = self.done.borrow_mut();
        if done.last() != Some(&what) {
            done.push(what);
        }
    }

    fn end_those(&self, pid: u32, by: Ends) {
        self.running
            .borrow_mut()
            .retain(|&(one, _, ends)| !(one == pid && ends == by));
    }
}

impl System for Fake {
    fn running(&self) -> Vec<(u32, Program)> {
        let running = self.running.borrow();
        running.iter().map(|&(pid, one, _)| (pid, one)).collect()
    }

    fn ask(&self, pid: u32, _: Program) -> io::Result<()> {
        self.note(format!("ask {pid}"));
        self.end_those(pid, Ends::Asked);
        Ok(())
    }

    fn kill(&self, pid: u32) -> io::Result<()> {
        self.note(format!("kill {pid}"));
        self.end_those(pid, Ends::Killed);
        self.end_those(pid, Ends::Asked);
        Ok(())
    }

    fn wait(&self, _: Duration) {
        self.note("wait".into());
    }
}

#[test]
fn the_app_is_asked_and_gone_before_the_service_is_asked() {
    let fake = Fake::of(&[
        (2, Program::Service, Ends::Asked),
        (1, Program::App, Ends::Asked),
    ]);
    assert_eq!(end(&fake), Ok(()));
    assert_eq!(*fake.done.borrow(), ["ask 1", "ask 2"]);
}

#[test]
fn only_what_does_not_end_when_asked_is_ended_by_force_and_after_a_wait() {
    let fake = Fake::of(&[
        (1, Program::App, Ends::Killed),
        (2, Program::Service, Ends::Asked),
    ]);
    assert_eq!(end(&fake), Ok(()));
    assert_eq!(*fake.done.borrow(), ["ask 1", "wait", "kill 1", "ask 2"]);
}

#[test]
fn an_app_that_cannot_be_ended_leaves_the_service_alone() {
    let fake = Fake::of(&[
        (1, Program::App, Ends::Never),
        (2, Program::Service, Ends::Asked),
    ]);
    assert_eq!(end(&fake), Err(Program::App));
    assert_eq!(*fake.done.borrow(), ["ask 1", "wait", "kill 1", "wait"]);
}

#[test]
fn a_service_that_cannot_be_ended_is_said() {
    let fake = Fake::of(&[(2, Program::Service, Ends::Never)]);
    assert_eq!(end(&fake), Err(Program::Service));
}

#[test]
fn only_the_two_programs_of_kyra_are_its_own() {
    let of = |name: &str| Program::of(&Path::new("folder").join(name));
    assert_eq!(of("kyra-desktop.exe"), Some(Program::App));
    assert_eq!(of("KYRA-SessionD.EXE"), Some(Program::Service));
    for other in ["uninstall.exe", "kyra.exe", "kyra-desktop", "git.exe"] {
        assert_eq!(of(other), None, "{other}");
    }
}

#[cfg(windows)]
mod on_windows {
    use super::*;
    use crate::ended::Ended;
    use crate::win::{self, Access};
    use std::fs;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::process::{Command, Stdio};
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SetKernelObjectSecurity,
        DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES, SE_DEBUG_NAME, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_PRIVILEGES,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// With the privilege to debug, which a runner of CI has, this process opens any other whatever its permissions.
    fn without_the_privilege_to_debug() {
        let mut token = std::ptr::null_mut();
        // SAFETY: this process's own handle, and a place that outlives the call.
        win::check(unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token)
        })
        .expect("token");
        // SAFETY: a handle just opened, closed by nobody else.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES::default()],
        };
        // SAFETY: a name of the system's and a place that outlives the call.
        win::check(unsafe {
            LookupPrivilegeValueW(
                std::ptr::null(),
                SE_DEBUG_NAME,
                &mut privileges.Privileges[0].Luid,
            )
        })
        .expect("privilege");
        // SAFETY: an open token that allows it, and one privilege, as counted; with no attributes it is turned off.
        win::check(unsafe {
            AdjustTokenPrivileges(
                token.as_raw_handle(),
                0,
                &privileges,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        })
        .expect("adjust");
    }

    /// A `ping` under a name of Kyra's, running from `folder`.
    fn runs(folder: &Path, name: &str) -> Ended {
        fs::create_dir_all(folder).expect("folder");
        let program = folder.join(name);
        let system = std::env::var_os("SystemRoot").expect("SystemRoot");
        fs::copy(Path::new(&system).join(r"System32\ping.exe"), &program).expect("copy");
        Ended(
            Command::new(program)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .expect("run"),
        )
    }

    #[test]
    fn only_kyras_programs_of_the_folder_are_ended() {
        let home = tempfile::tempdir().expect("home");
        let (own, beside) = (home.path().join("Kyra á"), home.path().join("other"));
        assert!(!runs_from(&own));
        let mut mine = runs(&own, "kyra-sessiond.exe");
        let mut another_name = runs(&own, "tool.exe");
        let mut another_folder = runs(&beside, "kyra-sessiond.exe");
        assert!(runs_from(&own));
        assert_eq!(end_in(&own), Ok(()));
        assert!(!runs_from(&own));
        assert!(mine.0.try_wait().expect("asked").is_some());
        for kept in [&mut another_name, &mut another_folder] {
            assert!(kept.0.try_wait().expect("asked").is_none());
        }
    }

    #[test]
    fn one_that_may_not_be_ended_is_said_and_left_running() {
        let home = tempfile::tempdir().expect("home");
        let mut stays = runs(home.path(), "kyra-sessiond.exe");
        without_the_privilege_to_debug();
        // May be asked about and waited for, by this account, and nothing more.
        let own = win::own_account().expect("account");
        let access = Access::described(&format!("D:P(A;;0x101000;;;{own})")).expect("access");
        // SAFETY: the handle of a child, which allows everything, and a descriptor that outlives the call.
        win::check(unsafe {
            SetKernelObjectSecurity(
                stays.0.as_raw_handle(),
                DACL_SECURITY_INFORMATION,
                access.descriptor(),
            )
        })
        .expect("set");
        assert_eq!(end_in(home.path()), Err(Program::Service));
        assert!(stays.0.try_wait().expect("asked").is_none());
    }
}
