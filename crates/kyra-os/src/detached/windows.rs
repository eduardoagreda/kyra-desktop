//! `CreateProcessW`, naming the handles the program inherits: the standard library passes on every handle that may be
//! inherited.

use crate::win::{self, command_line, environment};
use crate::{failed, private};
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::null;
use windows_sys::Win32::Foundation::{
    SetHandleInformation, ERROR_ACCESS_DENIED, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, WaitForSingleObject, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP,
    CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS, EXTENDED_STARTUPINFO_PRESENT, INFINITE,
    PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

#[derive(Debug)]
pub(super) struct Program {
    process: OwnedHandle,
    pid: u32,
}

impl Program {
    pub(super) fn id(&self) -> u32 {
        self.pid
    }
}

/// `program` is a path: it is not looked for in `PATH`.
pub(super) fn start(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    log: &Path,
) -> io::Result<Program> {
    let log = private::open_append(log).map_err(failed("open"))?;
    let nothing = File::open("NUL").map_err(failed("open"))?;
    spawn(program, args, env, &nothing, &log).map_err(failed("start"))
}

pub(super) fn wait(program: &mut Program) -> io::Result<()> {
    // SAFETY: a handle this value owns.
    match unsafe { WaitForSingleObject(program.process.as_raw_handle(), INFINITE) } {
        WAIT_OBJECT_0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn spawn(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    input: &File,
    output: &File,
) -> io::Result<Program> {
    let application = win::wide(program)?;
    let line = command_line(program.as_os_str(), args)?;
    let environment = environment(std::env::vars_os(), env)?;
    // Only what the list below names is inherited, and it has to be inheritable.
    let inherited: [HANDLE; 2] = [input.as_raw_handle(), output.as_raw_handle()];
    for handle in inherited {
        // SAFETY: a handle one of the two files owns.
        win::check(unsafe {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT)
        })?;
    }
    let mut attributes = win::Attributes::new(1)?;
    attributes.naming(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)?;
    // SAFETY: all zeroes is a `STARTUPINFOEXW` and a `PROCESS_INFORMATION` with nothing in them.
    let (mut startup, mut made): (STARTUPINFOEXW, PROCESS_INFORMATION) =
        unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[1];
    startup.StartupInfo.hStdError = inherited[1];
    startup.lpAttributeList = attributes.list();
    let mut create = |more: u32| {
        // The call may write on it.
        let mut line = line.clone();
        // SAFETY: the strings end in NUL, the environment in two, and `line` may be written to; `attributes`, the
        // array it names and the files outlive the call.
        win::check(unsafe {
            CreateProcessW(
                application.as_ptr(),
                line.as_mut_ptr(),
                null(),
                null(),
                1,
                DETACHED_PROCESS
                    | CREATE_NEW_PROCESS_GROUP
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT
                    | more,
                environment.as_ptr().cast(),
                null(),
                // From the whole of it: the system reads past `StartupInfo`, as the flag above says.
                (&raw const startup).cast(),
                &mut made,
            )
        })
    };
    // Out of the job the caller may be in, which would take the program with it when it ends. One that lets nothing
    // leave refuses, and the program then stays in it.
    create(CREATE_BREAKAWAY_FROM_JOB).or_else(|error| {
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            create(0)
        } else {
            Err(error)
        }
    })?;
    // SAFETY: the call succeeded, so both handles are new and have no other owner.
    let (process, _thread) = unsafe { (win::owned(made.hProcess)?, win::owned(made.hThread)?) };
    Ok(Program {
        process,
        pid: made.dwProcessId,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::Ended;
    use crate::processes::windows::{end_process, open, running};
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    /// The arguments a program reads out of `line`.
    fn taken_apart(line: &[u16]) -> Vec<String> {
        let mut count = 0;
        // SAFETY: `line` ends in NUL; the array and its strings are read while they live, and freed once.
        unsafe {
            let array = CommandLineToArgvW(line.as_ptr(), &mut count);
            assert!(!array.is_null());
            let args = std::slice::from_raw_parts(array, count as usize)
                .iter()
                .map(|&arg| {
                    let length = (0..).take_while(|&at| *arg.add(at) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(arg, length))
                })
                .collect();
            LocalFree(array.cast());
            args
        }
    }

    /// Run by the next test, as a program of its own: once told to, it starts one apart and says its number.
    #[test]
    #[ignore = "a program that another test starts"]
    fn starts_one_apart() {
        let folder = PathBuf::from(std::env::var_os("KYRA_TEST_FOLDER").expect("folder"));
        appears(&folder.join("go"));
        let system = std::env::var_os("SystemRoot").expect("SystemRoot");
        let ping = Path::new(&system).join(r"System32\PING.EXE");
        let args = ["-n", "60", "127.0.0.1"];
        let started = start(&ping, &args, &[], &folder.join("log")).expect("start");
        fs::write(folder.join("new"), started.id().to_string()).expect("said");
        fs::rename(folder.join("new"), folder.join("pid")).expect("said");
        thread::sleep(Duration::from_secs(20));
    }

    fn appears(path: &Path) {
        let until = Instant::now() + Duration::from_secs(10);
        while !path.exists() {
            assert!(Instant::now() < until, "{} never appeared", path.display());
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// What a program in a job that ends with it, and of these other limits, started apart, once the job has ended. It
    /// is held since before that, so that its number is given to no other.
    fn started_from_a_job(limits: u32) -> OwnedHandle {
        let folder = tempfile::tempdir().expect("folder");
        // SAFETY: no attributes and no name; the handle is new.
        let job = unsafe { win::owned(CreateJobObjectW(null(), null())) }.expect("job");
        // SAFETY: all zeroes is a structure with no limits.
        let mut asked: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        asked.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | limits;
        // SAFETY: the structure is as long as said and outlives the call.
        win::check(unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const asked).cast(),
                size_of_val(&asked) as u32,
            )
        })
        .expect("limits");
        let mut helper = Ended(
            Command::new(std::env::current_exe().expect("this program"))
                .args(["--exact", "detached::windows::tests::starts_one_apart"])
                .arg("--ignored")
                .env("KYRA_TEST_FOLDER", folder.path())
                .spawn()
                .expect("helper"),
        );
        // SAFETY: two handles that live through the call.
        win::check(unsafe {
            AssignProcessToJobObject(job.as_raw_handle(), helper.0.as_raw_handle())
        })
        .expect("assign");
        fs::write(folder.path().join("go"), "").expect("go");
        appears(&folder.path().join("pid"));
        let said = fs::read_to_string(folder.path().join("pid")).expect("pid");
        let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
        let started = open(said.parse().expect("a number"), access).expect("it runs");
        drop(job);
        helper.0.wait().expect("it ended with its job");
        started
    }

    #[test]
    fn one_started_apart_leaves_a_job_that_lets_it() {
        let started = started_from_a_job(JOB_OBJECT_LIMIT_BREAKAWAY_OK);
        thread::sleep(Duration::from_millis(500));
        let goes_on = running(started.as_raw_handle());
        let _ = end_process(started.as_raw_handle());
        assert!(goes_on, "it ended with the job");
    }

    #[test]
    fn one_started_apart_starts_in_a_job_that_lets_nothing_leave() {
        // The helper says its number only once it has started. It ends with the job, which it could not leave.
        started_from_a_job(0);
    }

    #[test]
    fn a_program_reads_back_each_argument() {
        let program = r"C:\Program Files\Kyra\kyra.exe";
        let args = [
            "serve",
            "",
            "with space",
            r#"say "yes""#,
            r"C:\Users\José Pérez\",
            r"ends\",
            r#"\""#,
            "tab\there",
        ];
        let line = command_line(OsStr::new(program), &args).expect("line");
        let read = taken_apart(&line);
        assert_eq!(read[0], program);
        assert_eq!(read[1..], args);
    }

    #[test]
    fn an_added_variable_takes_the_place_of_one_with_other_capitals() {
        let current = [("Path", "old"), ("b", "2")].map(|(k, v)| (k.into(), v.into()));
        let block =
            environment(current.into_iter(), &[("PATH", OsStr::new("new"))]).expect("block");
        assert_eq!(String::from_utf16_lossy(&block), "b=2\0PATH=new\0\0");
    }
}
