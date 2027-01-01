//! A job that ends with the run, a thread for each pipe.

use super::{Captured, Limits};
use crate::win;
use anyhow::{bail, Context, Result};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::ptr::null;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::{
    OpenThread, ResumeThread, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::System::IO::CancelSynchronousIo;

/// How long a pipe is waited for once everything of the job is ended: only one outside it can still hold it.
const LAST: Duration = Duration::from_millis(200);
/// How long a thread is waited for before it is left behind, so that no run is held for ever.
const GIVE_UP: Duration = Duration::from_secs(2);

/// The end of what the program printed on stderr, all read by the time the run is given back.
pub(super) struct Tail(Vec<u8>);

impl Tail {
    pub(super) fn end(&mut self) -> &[u8] {
        &self.0
    }
}

pub(super) fn capture(
    command: &mut Command,
    what: &str,
    stdin: &[u8],
    limits: Limits,
) -> Result<Captured> {
    let Limits {
        output: limit,
        errors: keep,
        time,
    } = limits;
    let job = job_that_ends_with_us().with_context(|| format!("could not start {what}"))?;
    let (mut child, input, output, errors) =
        spawn(command).with_context(|| format!("could not start {what}"))?;
    let deadline = Instant::now() + time;
    if let Err(error) = enter_and_go(&job, &child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).with_context(|| format!("could not start {what}"));
    }

    let head = Arc::new(Mutex::new(Vec::new()));
    let tail = Arc::new(Mutex::new(Vec::new()));
    let (done, said) = mpsc::channel();
    let unsent = stdin.to_vec();
    let writer = thread::spawn(move || {
        let mut pipe = input;
        // The child may exit without reading everything; that is its answer, not an error.
        let _ = pipe.write_all(&unsent);
    });
    let reader = thread::spawn({
        let head = Arc::clone(&head);
        move || {
            let read = read_to(output, |chunk| {
                let mut head = lock(&head);
                head.extend_from_slice(chunk);
                head.len() <= limit
            });
            let _ = done.send(read);
        }
    });
    let error_reader = thread::spawn({
        let tail = Arc::clone(&tail);
        move || {
            let _ = read_to(errors, |chunk| {
                let mut tail = lock(&tail);
                tail.extend_from_slice(chunk);
                let extra = tail.len().saturating_sub(keep);
                tail.drain(..extra);
                true
            });
        }
    });

    // Its output ends, or passes the limit; then, unless it was cut, it has to exit.
    let ended: io::Result<bool> =
        match said.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(())) => Ok(lock(&head).len() > limit
                || exits_within(&child, deadline.saturating_duration_since(Instant::now()))),
            Ok(Err(error)) => Err(error),
            // It still runs, or it exited and a helper holds its output.
            Err(_) => Ok(false),
        };
    // SAFETY: a job this function owns; ending an empty one is harmless.
    unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
    let status = child.wait();
    for thread in [writer, reader, error_reader] {
        finish(thread);
    }

    if !ended.with_context(|| format!("could not read {what}"))? {
        bail!("{what} timed out after {} ms", time.as_millis());
    }
    let mut head = std::mem::take(&mut *lock(&head));
    let cut = head.len() > limit;
    head.truncate(limit);
    let errors = Tail(std::mem::take(&mut *lock(&tail)));
    Ok(Captured {
        stdout: head,
        cut,
        status: status.with_context(|| format!("could not wait for {what}"))?,
        errors,
    })
}

/// Starts `command` suspended, so that it can start nothing before it is in the job, and gives back this end of each
/// of its pipes. They are those of `io::pipe`, whose read or write can be cancelled: a thread in one of the standard
/// library's `Stdio::piped` cannot be taken out of it.
fn spawn(command: &mut Command) -> io::Result<(Child, PipeWriter, PipeReader, PipeReader)> {
    let (their_input, input) = io::pipe()?;
    let (output, their_output) = io::pipe()?;
    let (errors, their_errors) = io::pipe()?;
    let child = command
        .stdin(their_input)
        .stdout(their_output)
        .stderr(their_errors)
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .spawn();
    // The command keeps the child's ends: with one open here, the output would never end.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok((child?, input, output, errors))
}

fn lock(bytes: &Mutex<Vec<u8>>) -> std::sync::MutexGuard<'_, Vec<u8>> {
    bytes.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Gives `take` what comes out of `pipe`, until it ends or `take` wants no more.
fn read_to(mut pipe: impl Read, mut take: impl FnMut(&[u8]) -> bool) -> io::Result<()> {
    let mut chunk = vec![0; 64 * 1024];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(read) if take(&chunk[..read]) => {}
            Ok(_) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Waits for a thread of a pipe, and takes it out of its read or write if the pipe does not end. One that cannot be
/// taken out is left behind.
fn finish(thread: JoinHandle<()>) {
    let started = Instant::now();
    while !thread.is_finished() {
        if started.elapsed() >= GIVE_UP {
            return;
        }
        if started.elapsed() >= LAST {
            // SAFETY: the handle of a thread not joined yet. Between two calls of the thread it does nothing, and
            // the loop asks again.
            unsafe { CancelSynchronousIo(thread.as_raw_handle()) };
        }
        thread::sleep(Duration::from_millis(1));
    }
    let _ = thread.join();
}

fn exits_within(child: &Child, left: Duration) -> bool {
    let left = u32::try_from(left.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: the handle of a child not collected.
    unsafe { WaitForSingleObject(child.as_raw_handle(), left) == WAIT_OBJECT_0 }
}

/// A job whose processes end when it is let go, however this process ends.
fn job_that_ends_with_us() -> io::Result<OwnedHandle> {
    // SAFETY: no attributes and no name; the handle is new.
    let job = unsafe { win::owned(CreateJobObjectW(null(), null()))? };
    // SAFETY: all zeroes is a `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` with no limits.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the structure is as long as said and outlives the call.
    win::check(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )
    })?;
    Ok(job)
}

/// Puts the suspended `child` in `job` and lets it run.
fn enter_and_go(job: &OwnedHandle, child: &Child) -> io::Result<()> {
    // SAFETY: two handles that live through the call.
    win::check(unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) })?;
    resume(child.id())
}

/// Lets the threads of the suspended process `pid` run. The standard library does not give the one it made, so it is
/// looked for among those of the system.
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: a plain call; the handle it gives is new.
    let snapshot = unsafe { win::owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))? };
    // SAFETY: all zeroes is a `THREADENTRY32`.
    let mut row: THREADENTRY32 = unsafe { std::mem::zeroed() };
    row.dwSize = size_of::<THREADENTRY32>() as u32;
    let mut resumed = false;
    // SAFETY: an open snapshot, and a row that says its size and outlives the calls.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &mut row) };
    while more != 0 {
        if row.th32OwnerProcessID == pid {
            // SAFETY: plain calls; the handle is new, and the thread is of the child this process holds.
            unsafe {
                let thread = win::owned(OpenThread(THREAD_SUSPEND_RESUME, 0, row.th32ThreadID))?;
                if ResumeThread(thread.as_raw_handle()) == u32::MAX {
                    return Err(io::Error::last_os_error());
                }
            }
            resumed = true;
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut row) };
    }
    if resumed {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(ERROR_NO_MORE_FILES as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::super::capture;
    use super::*;
    use crate::processes::windows::open;
    use crate::processes::{descendants, exists, process_table};
    use std::ptr::null_mut;
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows_sys::Win32::Foundation::{
        CloseHandle, DuplicateHandle, DUPLICATE_SAME_ACCESS, HANDLE,
    };
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, PROCESS_BASIC_INFORMATION, PROCESS_DUP_HANDLE, PROCESS_VM_READ,
    };

    fn cmd(script: &str) -> Command {
        let mut command = Command::new("cmd");
        command.args(["/d", "/c", script]);
        command
    }

    fn limits(time: Duration) -> Limits {
        Limits {
            output: 2 * 1024 * 1024,
            errors: 1024,
            time,
        }
    }

    const PLENTY: Duration = Duration::from_secs(10);
    const PING: &str = "ping -n 60 127.0.0.1";

    #[test]
    fn what_it_says_and_how_it_ended() {
        let mut command = cmd("echo out& echo wrong>&2& exit 3");
        let mut run = capture(&mut command, "cmd", &[], limits(PLENTY)).expect("run");
        assert_eq!(run.stdout, b"out\r\n");
        assert!(!run.cut);
        assert_eq!(run.status.code(), Some(3));
        assert_eq!(run.stderr(), b"wrong\r\n");
    }

    #[test]
    fn more_than_the_limit_is_cut_and_told() {
        let started = Instant::now();
        let ten = Limits {
            output: 10,
            ..limits(PLENTY)
        };
        let mut command = cmd(&format!("echo 12345678901234567890& {PING} >nul"));
        let run = capture(&mut command, "cmd", &[], ten).expect("run");
        assert_eq!(run.stdout, b"1234567890");
        assert!(run.cut);
        assert!(started.elapsed() < PLENTY, "the cut ended it");
    }

    #[test]
    fn a_run_past_its_limit_leaves_none_of_its_children() {
        let time = Duration::from_secs(3);
        let started = Instant::now();
        let runner = thread::spawn(move || {
            let mut command = cmd(&format!("start /b {PING} & {PING}"));
            capture(&mut command, "cmd", &[], limits(time))
                .err()
                .expect("too long")
                .to_string()
        });
        let me = std::process::id();
        // Other tests start programs too: only those of this command line are the run's.
        let mine = || -> Vec<u32> {
            let table = process_table();
            let shells = descendants(&table, me);
            shells
                .iter()
                .filter(|e| {
                    crate::processes::command_line(e.pid)
                        .is_some_and(|line| line.contains("start /b"))
                })
                .flat_map(|shell| descendants(&table, shell.pid))
                .map(|e| e.pid)
                .collect()
        };
        let mut children = mine();
        while children.len() < 2 && started.elapsed() < time {
            thread::sleep(Duration::from_millis(20));
            children = mine();
        }
        assert!(children.len() >= 2, "{children:?}");
        assert_eq!(
            runner.join().expect("thread"),
            "cmd timed out after 3000 ms"
        );
        assert!(started.elapsed() < PLENTY, "no thread was left waiting");
        let deadline = Instant::now() + Duration::from_secs(2);
        while children.iter().any(|&pid| exists(pid)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(
            children.iter().all(|&pid| !exists(pid)),
            "nothing stays behind"
        );
    }

    /// Run by the next test, as a program of its own: it closes what it writes to, says its number and stays.
    #[test]
    #[ignore = "a program that another test starts"]
    fn closes_its_output_and_stays() {
        let said = std::env::var_os("KYRA_TEST_SAID").expect("where");
        for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: a handle of this process, which nothing writes to after this.
            win::check(unsafe { CloseHandle(GetStdHandle(which)) }).expect("closed");
        }
        std::fs::write(said, std::process::id().to_string()).expect("said");
        thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn a_program_that_closes_its_output_and_goes_on_ends_at_its_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let said = dir.path().join("pid");
        let mut command = Command::new(std::env::current_exe().expect("this program"));
        command
            .args([
                "--exact",
                "run::windows::tests::closes_its_output_and_stays",
            ])
            .arg("--ignored")
            .env("KYRA_TEST_SAID", &said);
        let time = Duration::from_secs(5);
        let started = Instant::now();
        let error = capture(&mut command, "it", &[], limits(time))
            .err()
            .expect("too long");
        assert_eq!(error.to_string(), "it timed out after 5000 ms");
        assert!(started.elapsed() < 2 * PLENTY);
        let pid = std::fs::read_to_string(said).expect("it closed them");
        let pid: u32 = pid.parse().expect("a number");
        let deadline = Instant::now() + Duration::from_secs(2);
        while exists(pid) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!exists(pid), "nothing stays behind");
    }

    #[test]
    fn a_large_input_and_a_large_output_do_not_block() {
        let input = "a line\r\n".repeat(128 * 1024);
        let mut command = Command::new("findstr");
        command.arg("^");
        let run = capture(&mut command, "findstr", input.as_bytes(), limits(PLENTY)).expect("run");
        assert!(run.stdout == input.as_bytes(), "{} bytes", run.stdout.len());
        assert!(!run.cut);
        assert!(run.status.success());
    }

    #[test]
    fn only_the_end_of_its_errors_is_kept() {
        // More than a pipe holds: it is read while the program runs.
        let mut command =
            cmd("(for /l %i in (1,1,3000) do @echo 0123456789012345678901234567890123456789>&2)& echo END>&2");
        let five = Limits {
            errors: 5,
            ..limits(PLENTY)
        };
        let mut run = capture(&mut command, "cmd", &[], five).expect("run");
        assert!(run.status.success());
        assert_eq!(run.stderr(), b"END\r\n");
    }

    /// The three ends of its pipes that the process `pid` has, made this process's too: a holder outside the job.
    fn hold_the_pipes_of(pid: u32) -> Vec<OwnedHandle> {
        /// Where the block of a process of 64 bits says its parameters are, and where those say its three handles.
        const PARAMETERS: usize = 0x20;
        const STANDARD: usize = 0x20;

        let child = open(pid, PROCESS_DUP_HANDLE | PROCESS_VM_READ).expect("open");
        let child = child.as_raw_handle();
        // SAFETY: all zeroes is a `PROCESS_BASIC_INFORMATION`.
        let mut basic: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: the buffer is as long as said and outlives the call.
        let status = unsafe {
            NtQueryInformationProcess(
                child,
                ProcessBasicInformation,
                (&raw mut basic).cast(),
                size_of::<PROCESS_BASIC_INFORMATION>() as u32,
                null_mut(),
            )
        };
        assert!(status >= 0, "{status}");
        let read = |address: usize, into: &mut [usize]| {
            // SAFETY: `into` holds that many writable bytes; the system refuses an address that is not the child's.
            win::check(unsafe {
                ReadProcessMemory(
                    child,
                    address as *const _,
                    into.as_mut_ptr().cast(),
                    size_of_val(into),
                    null_mut(),
                )
            })
            .expect("read");
        };
        let mut parameters = [0];
        read(basic.PebBaseAddress as usize + PARAMETERS, &mut parameters);
        let mut theirs = [0; 3];
        read(parameters[0] + STANDARD, &mut theirs);
        theirs
            .iter()
            .map(|&handle| {
                let mut ours = null_mut();
                // SAFETY: a handle of the child, into this process; `ours` outlives the call.
                unsafe {
                    win::check(DuplicateHandle(
                        child,
                        handle as HANDLE,
                        GetCurrentProcess(),
                        &mut ours,
                        0,
                        0,
                        DUPLICATE_SAME_ACCESS,
                    ))
                    .expect("duplicate");
                    win::owned(ours).expect("a handle")
                }
            })
            .collect()
    }

    #[test]
    fn a_pipe_held_from_outside_the_job_does_not_hold_the_run() {
        let time = Duration::from_secs(5);
        let (done, ended) = mpsc::channel();
        // A thread of its own: a run that never returns fails the test instead of holding the job of CI.
        thread::spawn(move || {
            let mut command = cmd(&format!("echo kyra-held>nul& {PING} >nul"));
            // More than a pipe holds, to a program that reads none of it.
            let input = vec![b'x'; 1024 * 1024];
            let run = capture(&mut command, "cmd", &input, limits(time));
            let _ = done.send(run.err().map(|error| error.to_string()));
        });
        let started = Instant::now();
        let shell = loop {
            let table = process_table();
            let found = descendants(&table, std::process::id())
                .into_iter()
                .find(|e| {
                    crate::processes::command_line(e.pid)
                        .is_some_and(|line| line.contains("kyra-held"))
                        // With a child, it runs: its parameters are in place.
                        && !descendants(&table, e.pid).is_empty()
                });
            if let Some(found) = found {
                break found.pid;
            }
            assert!(started.elapsed() < time, "the shell did not start");
            thread::sleep(Duration::from_millis(20));
        };
        let held = hold_the_pipes_of(shell);
        let said = ended
            .recv_timeout(Duration::from_secs(20))
            .expect("the run returned");
        assert_eq!(said.as_deref(), Some("cmd timed out after 5000 ms"));
        drop(held);
    }

    #[test]
    fn a_thread_that_cannot_be_taken_out_is_left_behind() {
        let thread = thread::spawn(|| thread::sleep(Duration::from_secs(30)));
        let started = Instant::now();
        finish(thread);
        assert!(started.elapsed() < PLENTY);
    }

    #[test]
    fn a_thread_whose_pipe_stays_open_is_taken_out_of_it() {
        let (read, _write) = io::pipe().expect("pipe");
        let thread = thread::spawn(move || {
            let _ = read_to(read, |_| true);
        });
        let started = Instant::now();
        finish(thread);
        assert!(started.elapsed() < PLENTY);
    }
}
