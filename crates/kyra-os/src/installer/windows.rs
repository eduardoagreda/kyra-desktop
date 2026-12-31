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
    EnumWindows, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, GWL_EXSTYLE, GW_OWNER, WM_CLOSE, WS_EX_TOOLWINDOW,
};

pub(super) fn ask(pid: u32, program: Program) -> io::Result<()> {
    match program {
        Program::App => close_windows(pid),
        Program::Service => ending::ask(pid),
    }
}

/// Ends `pid` without asking, if its program is still one of Kyra's in `folder`: its number may have been given again.
pub(super) fn kill(pid: u32, folder: &Path) -> io::Result<()> {
    let process = open(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE)?;
    let process = process.as_raw_handle();
    let folder = folder.canonicalize()?;
    let image = image_of(process).and_then(|image| image.canonicalize().ok());
    let own = image.as_deref().is_some_and(|image| {
        image.parent() == Some(folder.as_path()) && Program::of(image).is_some()
    });
    if !own {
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

/// Asks each window of `pid` that the person sees to close, as its button does.
pub(super) fn close_windows(pid: u32) -> io::Result<()> {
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
    if owner == closing.pid && is_the_persons(window) {
        // SAFETY: a message with no pointers, left for the window.
        closing.asked += u32::from(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } != 0);
    }
    1
}

/// A window with a button of its own to close it. The library that draws the app keeps one that is "visible" and never
/// seen, through which its events pass: closed, the app no longer closes at all.
fn is_the_persons(window: HWND) -> bool {
    // SAFETY: questions about a window the system just listed, with no pointers; one gone meanwhile answers no.
    unsafe {
        IsWindowVisible(window) != 0
            && GetWindow(window, GW_OWNER).is_null()
            && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
    }
}
