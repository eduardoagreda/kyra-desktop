//! The app is asked as its close button does it; the service, as `ending` asks it.

use super::Program;
use crate::ending;
use crate::processes::windows::{image_of, open, running};
use crate::win;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    TerminateProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

pub(super) fn ask(pid: u32, program: Program) -> io::Result<()> {
    match program {
        Program::App => close_windows(pid),
        Program::Service => ending::ask(pid),
    }
}

/// Ends `pid` without asking, if its program is still one of `folder`: its number may have been given again.
pub(super) fn kill(pid: u32, folder: &Path) -> io::Result<()> {
    let process = open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE)?;
    let process = process.as_raw_handle();
    let folder = folder.canonicalize()?;
    let image = image_of(process).and_then(|image| image.canonicalize().ok());
    if image.as_deref().and_then(Path::parent) != Some(folder.as_path()) {
        return Ok(());
    }
    // SAFETY: an open handle that allows it.
    if unsafe { TerminateProcess(process, 1) } == 0 {
        let error = io::Error::last_os_error();
        if running(process) {
            return Err(error);
        }
    }
    Ok(())
}

/// What [`close_one`] looks for, and how many it has asked.
struct Closing {
    pid: u32,
    asked: u32,
}

/// Asks each window of `pid` that is seen to close, as its button does.
fn close_windows(pid: u32) -> io::Result<()> {
    let mut closing = Closing { pid, asked: 0 };
    // SAFETY: the call runs `close_one` on this thread only, with the address of a value that outlives it.
    win::check(unsafe { EnumWindows(Some(close_one), (&raw mut closing) as LPARAM) })?;
    if closing.asked == 0 {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(())
}

unsafe extern "system" fn close_one(window: HWND, closing: LPARAM) -> i32 {
    // SAFETY: `close_windows` gives the address of its `Closing`, which nothing else touches meanwhile.
    let closing = unsafe { &mut *(closing as *mut Closing) };
    let mut owner = 0;
    // SAFETY: a window the system just listed, and a place that outlives the call.
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    // SAFETY: as above; one gone meanwhile answers that it is not seen.
    if owner == closing.pid && unsafe { IsWindowVisible(window) } != 0 {
        // SAFETY: a message with no pointers, left for the window.
        closing.asked += u32::from(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } != 0);
    }
    1
}
