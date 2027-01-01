//! A named event, and the close of the session of Windows, which a program with no console hears through a window.

use crate::pid::signalable;
use crate::processes::windows::open;
use crate::win::{self, Access};
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::{null, null_mut};
use std::sync::{mpsc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WAIT_OBJECT_0,
    WAIT_TIMEOUT, WPARAM,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateEventW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, WM_CLOSE,
    WM_ENDSESSION, WNDCLASSW,
};

/// The class of the window that hears the session close; its title is the process's number.
const WINDOW_CLASS: &str = "kyra-end";

/// What `on_request` was given, until the first request takes it.
static LAST: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

/// How long one that cannot be reached has to turn out to be ending.
const LEAVING: Duration = Duration::from_millis(200);

/// `Local\` is of one session of Windows, while the pipe is reached from all of them: a service of the same account in
/// another session can be talked to, and not asked to end.
fn event_name(pid: u32) -> io::Result<Vec<u16>> {
    win::wide(format!(r"Local\kyra-end-{pid}"))
}

pub(super) fn ask(pid: u32) -> io::Result<()> {
    signalable(pid).ok_or(io::ErrorKind::InvalidInput)?;
    let name = event_name(pid)?;
    // SAFETY: `name` ends in NUL; the handle is new.
    let event = unsafe { win::owned(OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr())) };
    match event {
        // SAFETY: an event just opened for this.
        Ok(event) => win::check(unsafe { SetEvent(event.as_raw_handle()) }),
        // No event to reach: the process is gone, or it is another account's, or it does not listen.
        Err(_) if is_of_another_account(pid) => Err(io::ErrorKind::PermissionDenied.into()),
        Err(error) if stays(pid) => Err(error),
        Err(_) => Ok(()),
    }
}

/// Whether `pid` is still running after a moment: one that is ending lets go of its event before it is gone.
fn stays(pid: u32) -> bool {
    let until = Instant::now() + LEAVING;
    while is_running(pid) {
        if Instant::now() >= until {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

/// Whether there is a process `pid`, and it is not this account's.
fn is_of_another_account(pid: u32) -> bool {
    let denied = |error: io::Error| error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32);
    let process = match open(pid, 0) {
        Ok(process) => process,
        // One that is there and not ours to open.
        Err(error) => return denied(error),
    };
    match win::account_of(process.as_raw_handle()) {
        Ok(account) => win::own_account().is_ok_and(|own| own != account),
        Err(error) => denied(error),
    }
}

pub(super) fn is_running(pid: u32) -> bool {
    if signalable(pid).is_none() {
        return false;
    }
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    // Not `win::process` alone, which answers for a number the system rounds down to one it gave.
    let Ok(process) = open(pid, access) else {
        return false;
    };
    // A process that ended is still there while somebody keeps a handle on it, and is then signalled.
    // SAFETY: a wait of no time on a handle just opened.
    let alive = unsafe { WaitForSingleObject(process.as_raw_handle(), 0) } == WAIT_TIMEOUT;
    alive
        && win::account_of(process.as_raw_handle())
            .is_ok_and(|account| win::own_account().is_ok_and(|own| own == account))
}

pub(super) fn on_request(last: impl FnOnce() + Send + 'static) -> io::Result<()> {
    let event = own_event()?;
    *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(last));
    listen_to_the_session()?;
    thread::Builder::new()
        .name("kyra-term".into())
        .spawn(move || {
            if !wait(&event) {
                return;
            }
            // The close of the session may have taken the last words already: this is then the second request.
            if LAST
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none()
            {
                std::process::exit(0);
            }
            let first = thread::Builder::new().name("kyra-last".into()).spawn(end);
            // A second request ends the process while the first is stuck, and so does a thread that cannot start.
            if first.is_ok() {
                wait(&event);
            }
            std::process::exit(0);
        })?;
    Ok(())
}

/// The event this process is asked to end with. It clears itself when a wait takes it.
fn own_event() -> io::Result<OwnedHandle> {
    let name = event_name(std::process::id())?;
    let access = Access::own()?;
    let attributes = access.attributes();
    // SAFETY: `name` ends in NUL and `attributes` lives, with `access`, through the call; the handle is new.
    unsafe {
        let handle = CreateEventW(&attributes, 0, 0, name.as_ptr());
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = win::owned(handle)?;
        if taken {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(event)
    }
}

fn wait(event: &OwnedHandle) -> bool {
    // SAFETY: an event the caller owns.
    unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) == WAIT_OBJECT_0 }
}

/// Runs what `on_request` was given and ends the process. Whoever comes while that runs waits for the end.
fn end() {
    let last = LAST.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some(last) = last else {
        loop {
            thread::park();
        }
    };
    // A panic is already reported by the hook; the process still has to end.
    let _ = catch_unwind(AssertUnwindSafe(last));
    std::process::exit(0);
}

/// A window nobody sees, on a thread of its own: Windows tells it that the session closes. It has to be a top-level
/// one, for a window that only takes messages is not told.
fn listen_to_the_session() -> io::Result<()> {
    let (made, window) = mpsc::channel();
    thread::Builder::new()
        .name("kyra-session".into())
        .spawn(move || {
            let created = create_window();
            let there = created.is_ok();
            let _ = made.send(created);
            if there {
                // SAFETY: all zeroes is a message, which `GetMessageW` fills.
                let mut message = unsafe { std::mem::zeroed() };
                // SAFETY: the messages of this thread's windows, into a value of its own.
                while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
                    // SAFETY: the message just received.
                    unsafe { DispatchMessageW(&message) };
                }
            }
        })?;
    window
        .recv()
        .unwrap_or_else(|_| Err(io::ErrorKind::Other.into()))
}

fn create_window() -> io::Result<()> {
    let class = win::wide(WINDOW_CLASS)?;
    let title = win::wide(std::process::id().to_string())?;
    // SAFETY: the module of this program, which outlives the window. `class` and `title` end in NUL and outlive the
    // calls, and `hear` has the signature a window's procedure has.
    unsafe {
        let module = GetModuleHandleW(null());
        let mut kind: WNDCLASSW = std::mem::zeroed();
        kind.lpfnWndProc = Some(hear);
        kind.hInstance = module;
        kind.lpszClassName = class.as_ptr();
        if RegisterClassW(&kind) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

unsafe extern "system" fn hear(window: HWND, message: u32, how: WPARAM, what: LPARAM) -> LRESULT {
    // `how` says whether the session does close. Windows may end the process as soon as this returns, so it does not
    // until the last words are said. A close of the window, as tools send it, asks too: by itself it would take away
    // the window that hears the session.
    if message == WM_CLOSE || (message == WM_ENDSESSION && how != 0) {
        end();
    }
    // Among the rest, it agrees to the close when asked.
    // SAFETY: the arguments Windows gave, passed on.
    unsafe { DefWindowProcW(window, message, how, what) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ended::Ended;
    use std::process::{Command, Stdio};

    #[test]
    fn a_number_the_system_never_gave_is_not_running() {
        let child = Ended(
            Command::new("ping")
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .expect("ping"),
        );
        let pid = child.0.id();
        assert!(is_running(pid));
        // Windows rounds it down to the child's.
        assert!(!is_running(pid + 1));
    }
}
