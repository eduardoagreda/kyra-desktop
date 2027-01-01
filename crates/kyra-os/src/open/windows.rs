//! `ShellExecuteExW`, which asks the shell of Windows as a double click would.

use crate::win;
use std::io;
use std::ptr::null;
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub(super) fn open_address(url: &str) -> io::Result<()> {
    let url = win::wide(url)?;
    let verb = win::wide("open")?;
    // Some of what the shell hands an address to asks for COM. A thread that has it in another mode keeps it.
    let mode = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
    // SAFETY: no reserved pointer; undone below on this thread, and only when it succeeded.
    let com = unsafe { CoInitializeEx(null(), mode) };
    // SAFETY: all zeroes is a `SHELLEXECUTEINFOW` that asks for nothing.
    let mut asked: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    asked.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    // Done before it returns, since COM is closed right after; and an error comes back instead of being a box.
    asked.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    asked.lpVerb = verb.as_ptr();
    asked.lpFile = url.as_ptr();
    asked.nShow = SW_SHOWNORMAL;
    // SAFETY: `verb` and `url` end in NUL and outlive the call; no window owns it, and there are no arguments and no
    // folder.
    let done = win::check(unsafe { ShellExecuteExW(&mut asked) });
    if com >= 0 {
        // SAFETY: pairs with the `CoInitializeEx` above.
        unsafe { CoUninitialize() };
    }
    done
}
