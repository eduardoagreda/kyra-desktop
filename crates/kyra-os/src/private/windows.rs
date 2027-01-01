//! An access list that names this account alone, for folders and files.

use crate::win::{self, Access};
use std::fs::{self, File};
use std::io;
use std::path::Path;
use std::ptr::null_mut;
use std::thread::sleep;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_SUCCESS, GENERIC_WRITE,
};
use windows_sys::Win32::Security::Authorization::{SetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows_sys::Win32::Security::{
    GetSecurityDescriptorDacl, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_WRITE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA,
    OPEN_ALWAYS,
};

/// How long a rename the system refuses is tried again: an antivirus or an indexer holds a file for a moment.
const RENAME_LIMIT: Duration = Duration::from_secs(1);

/// Opens or creates a file, as `how` says; one that is created is of this account alone.
pub(crate) fn open(path: &Path, access: u32, how: u32, flags: u32) -> io::Result<File> {
    let name = win::wide(path)?;
    let own = Access::own()?;
    let attributes = own.attributes();
    // SAFETY: `name` ends in NUL and `attributes` lives, with `own`, through the call; the handle is new.
    unsafe {
        win::owned(CreateFileW(
            name.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &attributes,
            how,
            FILE_ATTRIBUTE_NORMAL | flags,
            null_mut(),
        ))
    }
    .map(File::from)
}

pub(super) fn create_folder(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() || path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_folder(parent)?;
    }
    let name = win::wide(path)?;
    let own = Access::own_folder()?;
    let attributes = own.attributes();
    // SAFETY: `name` ends in NUL and `attributes` lives, with `own`, through the call.
    match win::check(unsafe { CreateDirectoryW(name.as_ptr(), &attributes) }) {
        // Somebody else made it meanwhile.
        Err(_) if path.is_dir() => Ok(()),
        done => done,
    }
}

pub(super) fn create_new(path: &Path) -> io::Result<File> {
    // Without the flag, a link to nothing would be followed, and its target created.
    open(
        path,
        GENERIC_WRITE,
        CREATE_NEW,
        FILE_FLAG_OPEN_REPARSE_POINT,
    )
}

pub(super) fn create_over(path: &Path) -> io::Result<File> {
    let file = open(path, GENERIC_WRITE, OPEN_ALWAYS, 0)?;
    // The access list given on opening only applies to a new file; a stale one may carry a looser one.
    tighten(path)?;
    file.set_len(0)?;
    Ok(file)
}

pub(super) fn open_append(path: &Path) -> io::Result<File> {
    // Without `FILE_WRITE_DATA` the system adds every write at the end.
    open(path, FILE_GENERIC_WRITE & !FILE_WRITE_DATA, OPEN_ALWAYS, 0)
}

pub(super) fn tighten(path: &Path) -> io::Result<()> {
    let name = win::wide(path)?;
    let own = Access::own()?;
    let (mut there, mut by_default, mut list) = (0, 0, null_mut());
    // SAFETY: the descriptor lives with `own`, and the rest outlives the call.
    win::check(unsafe {
        GetSecurityDescriptorDacl(own.descriptor(), &mut there, &mut list, &mut by_default)
    })?;
    // SAFETY: `name` ends in NUL and `list` points into `own`, alive until after the call.
    let code = unsafe {
        SetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            list,
            null_mut(),
        )
    };
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    Ok(())
}

/// A rename over a file somebody has open can be refused: it is tried again for a while. Over a folder, or a file that
/// is read only, it is told at once.
pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let deadline = Instant::now() + RENAME_LIMIT;
    loop {
        let refused = match fs::rename(from, to) {
            Err(error)
                if error.raw_os_error().is_some_and(|code| {
                    [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION].contains(&(code as u32))
                }) =>
            {
                error
            }
            done => return done,
        };
        // No wait changes what a folder and a file that is read only answer.
        let for_good = fs::symlink_metadata(to)
            .is_ok_and(|there| there.is_dir() || there.permissions().readonly());
        if for_good || Instant::now() >= deadline {
            return Err(refused);
        }
        sleep(Duration::from_millis(20));
    }
}

/// Windows has no way to flush a folder by itself; NTFS journals what is created and renamed.
pub(super) fn sync_folder(_path: &Path) -> io::Result<()> {
    Ok(())
}
