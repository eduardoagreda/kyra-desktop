//! `ShellExecuteW`, which asks the shell of Windows as a double click would.

use crate::win;
use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Above this `ShellExecuteW` did what it was asked; its answer is a number in the shape of a handle.
const DONE: isize = 32;

pub(super) fn open_address(url: &str) -> io::Result<()> {
    let url = win::wide(url)?;
    let verb = win::wide("open")?;
    // Some of what the shell hands an address to asks for COM. A thread that has it in another mode keeps it.
    let mode = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
    // SAFETY: no reserved pointer; undone below on this thread, and only when it succeeded.
    let com = unsafe { CoInitializeEx(null(), mode) };
    // SAFETY: `verb` and `url` end in NUL and outlive the call; no window owns it, and there are no arguments and no
    // folder.
    let answer = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    let error = io::Error::last_os_error();
    if com >= 0 {
        // SAFETY: pairs with the `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
    if answer > DONE {
        Ok(())
    } else {
        Err(error)
    }
}
