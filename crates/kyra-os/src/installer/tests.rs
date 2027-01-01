use super::*;
use std::cell::{Cell, RefCell};

/// A computer whose programs end when they are asked, killed, or never, and which notes what it was asked.
#[derive(Default)]
struct Fake {
    running: RefCell<Vec<(u32, Program, Ends)>>,
    done: RefCell<Vec<String>>,
    /// How long one look at the running programs takes.
    look: Duration,
    /// How many requests fail before one arrives.
    refusals: Cell<u32>,
    /// A program that starts when the service ends.
    starts: Cell<Option<(u32, Program, Ends)>>,
    /// How long has passed: what was waited and what was looked.
    spent: Cell<Duration>,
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
        let mut running = self.running.borrow_mut();
        let ends_now = |&(one, _, ends): &(u32, Program, Ends)| one == pid && ends == by;
        let service = running
            .iter()
            .any(|one| ends_now(one) && one.1 == Program::Service);
        running.retain(|one| !ends_now(one));
        if service {
            running.extend(self.starts.take());
        }
    }
}

impl System for Fake {
    fn running(&self) -> Vec<(u32, Program)> {
        self.spent.set(self.spent.get() + self.look);
        let running = self.running.borrow();
        running.iter().map(|&(pid, one, _)| (pid, one)).collect()
    }

    fn ask(&self, pid: u32, _: Program) -> io::Result<()> {
        self.note(format!("ask {pid}"));
        if let Some(left) = self.refusals.get().checked_sub(1) {
            self.refusals.set(left);
            return Err(io::ErrorKind::NotFound.into());
        }
        self.end_those(pid, Ends::Asked);
        Ok(())
    }

    fn kill(&self, pid: u32) -> io::Result<()> {
        self.note(format!("kill {pid}"));
        self.end_those(pid, Ends::Killed);
        self.end_those(pid, Ends::Asked);
        Ok(())
    }

    fn wait(&self, time: Duration) {
        self.spent.set(self.spent.get() + time);
        self.note("wait".into());
    }

    fn passed(&self) -> Duration {
        self.spent.get()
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
fn a_request_that_failed_is_made_again_until_it_arrives() {
    let fake = Fake::of(&[(1, Program::App, Ends::Asked)]);
    fake.refusals.set(1);
    assert_eq!(end(&fake), Ok(()));
    assert_eq!(*fake.done.borrow(), ["ask 1", "wait", "ask 1"]);
}

#[test]
fn a_program_started_meanwhile_is_said() {
    let fake = Fake::of(&[(2, Program::Service, Ends::Asked)]);
    fake.starts.set(Some((3, Program::App, Ends::Asked)));
    assert_eq!(end(&fake), Err(Program::App));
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

/// The hook of the installer gives up on the ending after 60 s.
#[test]
fn the_whole_ending_takes_less_than_the_installer_gives_it_however_long_a_look_takes() {
    let mut fake = Fake::of(&[
        (1, Program::App, Ends::Killed),
        (2, Program::Service, Ends::Never),
    ]);
    fake.look = Duration::from_secs(2);
    assert_eq!(end(&fake), Err(Program::Service));
    let spent = fake.spent.get();
    assert!(spent <= Duration::from_secs(45), "{spent:?}");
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
    use std::time::Instant;
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SetKernelObjectSecurity,
        DACL_SECURITY_INFORMATION, LUID_AND_ATTRIBUTES, SE_DEBUG_NAME, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_PRIVILEGES,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, PeekMessageW, MSG, PM_REMOVE, WM_CLOSE, WS_EX_TOOLWINDOW,
        WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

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
    fn only_a_window_the_person_sees_is_asked_to_close() {
        let window = |ex_style: u32, style: u32| {
            // SAFETY: a class of the system's and a name that ends in zero; the window lives as long as this thread.
            let window = unsafe {
                CreateWindowExW(
                    ex_style,
                    win::wide("STATIC").expect("name").as_ptr(),
                    std::ptr::null(),
                    style,
                    0,
                    0,
                    10,
                    10,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!window.is_null());
            window
        };
        let asked = |window| {
            let mut message = MSG::default();
            // SAFETY: a window of this thread and a place that outlives the call.
            unsafe { PeekMessageW(&mut message, window, WM_CLOSE, WM_CLOSE, PM_REMOVE) != 0 }
        };
        let seen = window(0, WS_OVERLAPPEDWINDOW | WS_VISIBLE);
        let tool = window(WS_EX_TOOLWINDOW, WS_VISIBLE);
        let hidden = window(0, WS_OVERLAPPEDWINDOW);
        system::close_windows(std::process::id()).expect("asked");
        assert!(asked(seen));
        assert!(!asked(tool), "a window of tools");
        assert!(!asked(hidden), "a window not shown");
    }

    /// Run by the next test, as a program of Kyra's: it shows a window and ends when that is asked to close.
    #[test]
    #[ignore = "a program that another test starts"]
    fn shows_a_window() {
        let folder =
            std::path::PathBuf::from(std::env::var_os("KYRA_TEST_FOLDER").expect("folder"));
        // SAFETY: a class of the system's and a name that ends in zero; the window lives as long as this thread.
        let window = unsafe {
            CreateWindowExW(
                0,
                win::wide("STATIC").expect("name").as_ptr(),
                std::ptr::null(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!window.is_null());
        fs::write(folder.join("ready"), b"").expect("ready");
        let mut message = MSG::default();
        // Ends by itself if nobody asks.
        let until = Instant::now() + Duration::from_secs(20);
        // SAFETY: a window of this thread and a place that outlives the call.
        while unsafe { PeekMessageW(&mut message, window, WM_CLOSE, WM_CLOSE, PM_REMOVE) } == 0
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn an_app_that_is_not_the_folders_is_not_asked() {
        let home = tempfile::tempdir().expect("home");
        let own = home.path().join("own");
        fs::create_dir(&own).expect("folder");
        // This very program, under the app's name, so that it has a window.
        let program = own.join("kyra-desktop.exe");
        fs::copy(std::env::current_exe().expect("this program"), &program).expect("copy");
        let mut app = Ended(
            Command::new(program)
                .args(["--exact", "installer::tests::on_windows::shows_a_window"])
                .arg("--ignored")
                .env("KYRA_TEST_FOLDER", home.path())
                .spawn()
                .expect("run"),
        );
        let until = Instant::now() + Duration::from_secs(10);
        while !home.path().join("ready").exists() {
            assert!(Instant::now() < until, "no window");
            std::thread::sleep(Duration::from_millis(10));
        }
        system::ask(app.0.id(), Program::App, home.path()).expect("left alone");
        std::thread::sleep(Duration::from_secs(1));
        assert!(app.0.try_wait().expect("asked").is_none());
        system::ask(app.0.id(), Program::App, &own).expect("asked");
        let until = Instant::now() + Duration::from_secs(10);
        while app.0.try_wait().expect("asked").is_none() {
            assert!(Instant::now() < until, "it goes on");
            std::thread::sleep(Duration::from_millis(10));
        }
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
    fn one_that_is_gone_is_neither_an_error_to_ask_nor_to_end() {
        let home = tempfile::tempdir().expect("home");
        let gone = runs(home.path(), "kyra-sessiond.exe");
        let pid = gone.0.id();
        // With its handle closed too, nothing has its number.
        drop(gone);
        for program in [Program::App, Program::Service] {
            system::ask(pid, program, home.path()).expect("gone when asked");
        }
        system::kill(pid, home.path()).expect("gone when ended");
    }

    #[test]
    fn a_number_given_again_to_a_program_under_another_name_is_not_ended_by_force() {
        let home = tempfile::tempdir().expect("home");
        let mut other = runs(home.path(), "tool.exe");
        system::kill(other.0.id(), home.path()).expect("left alone");
        std::thread::sleep(Duration::from_secs(1));
        assert!(other.0.try_wait().expect("asked").is_none());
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
