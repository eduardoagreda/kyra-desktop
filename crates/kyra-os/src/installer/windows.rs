//! The app is asked as its close button does it; the service, as `ending` asks it.

use super::Program;
use crate::ending;
use crate::processes::windows::{end_process, image_of, is_gone, open, running};
use crate::win;
use std::io;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::Path;
use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
    PostMessageW, GWL_EXSTYLE, GW_OWNER, WM_CLOSE, WS_EX_TOOLWINDOW,
};

/// Asks `pid` to end, if its program is still one of Kyra's in `folder`. One that is gone already is not an error.
pub(super) fn ask(pid: u32, program: Program, folder: &Path) -> io::Result<()> {
    // Held through the request, so that its number is given to no other meanwhile.
    let Some(process) = held(pid, PROCESS_SYNCHRONIZE)? else {
        return Ok(());
    };
    if !is_own(process.as_raw_handle(), folder)? {
        return Ok(());
    }
    match program {
        Program::App => close_windows(pid),
        Program::Service => ending::ask(pid),
    }
}

/// Ends `pid` without asking, if its program is still one of Kyra's in `folder`: its number may have been given again.
/// One that is gone already is not an error.
pub(super) fn kill(pid: u32, folder: &Path) -> io::Result<()> {
    let Some(process) = held(pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE)? else {
        return Ok(());
    };
    let process = process.as_raw_handle();
    if !is_own(process, folder)? {
        return Ok(());
    }
    end_process(process)
}

/// The process `pid`, opened for `access`; `None` if it is gone.
fn held(pid: u32, access: u32) -> io::Result<Option<OwnedHandle>> {
    match open(pid, access) {
        Ok(process) => Ok(Some(process)),
        Err(error) if is_gone(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Whether the program of `process` is one of Kyra's in `folder`: its number may have been given again since it was
/// listed. That of one that runs and cannot be read is an error, not somebody else's.
fn is_own(process: HANDLE, folder: &Path) -> io::Result<bool> {
    let folder = folder.canonicalize()?;
    match image_of(process).and_then(|image| image.canonicalize().ok()) {
        Some(image) => {
            Ok(image.parent() == Some(folder.as_path()) && Program::of(&image).is_some())
        }
        None if running(process) => Err(io::Error::other("its program cannot be read")),
        None => Ok(false),
    }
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
