//! What several pieces ask of Windows: names as it takes them, handles with an owner, accounts and access lists.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_OBJECT_TYPE,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, OpenProcess, OpenProcessToken,
};

/// `text` with the NUL that ends it. A NUL inside would cut it short, so it is refused.
pub(crate) fn wide(text: impl AsRef<OsStr>) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.as_ref().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    Ok(wide)
}

/// The system's error if a call gave `FALSE`.
pub(crate) fn check(done: i32) -> io::Result<()> {
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Takes the handle a call has just made, or the system's error if it made none.
///
/// # Safety
/// `handle` is null, `INVALID_HANDLE_VALUE` or an open handle that nobody else closes.
pub(crate) unsafe fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: an open handle with no other owner, as the caller says.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// A new event that stays set until it is reset, not set yet.
pub(crate) fn event() -> io::Result<OwnedHandle> {
    // SAFETY: no attributes and no name; the handle is new.
    unsafe { owned(CreateEventW(null(), 1, 0, null())) }
}

/// The process `pid`, opened for `access`.
pub(crate) fn process(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: a plain call; the handle it gives is new.
    unsafe { owned(OpenProcess(access, 0, pid)) }
}

/// The security identifier of the account `process` runs as, written `S-1-…`. The handle must allow
/// `PROCESS_QUERY_LIMITED_INFORMATION`.
pub(crate) fn account_of(process: HANDLE) -> io::Result<String> {
    let mut token = null_mut();
    // SAFETY: `token` outlives the call; the handle it gives is new.
    let token = unsafe {
        check(OpenProcessToken(process, TOKEN_QUERY, &mut token))?;
        owned(token)?
    };
    // Room for a `TOKEN_USER` and the identifier it points at, aligned for a pointer.
    let mut user = [0_u64; 32];
    let mut length = 0;
    // SAFETY: the buffer is as long as said and outlives the call.
    check(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut length,
        )
    })?;
    // SAFETY: the call above filled a `TOKEN_USER`, whose identifier lies in `user`, still alive.
    unsafe { sid_text((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// `sid` written `S-1-…`.
///
/// # Safety
/// `sid` points at a security identifier.
unsafe fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text = null_mut();
    // SAFETY: an identifier, as the caller says, and `text` outlives the call.
    check(unsafe { ConvertSidToStringSidW(sid, &mut text) })?;
    // SAFETY: `text` ends in NUL, is read up to it, and is freed once, as the call that made it asks.
    unsafe {
        let length = (0..).take_while(|&at| *text.add(at) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Ok(sid)
    }
}

/// The identifier of the account that owns the object behind `handle`, which has to allow reading that.
pub(crate) fn owner_of(handle: HANDLE, kind: SE_OBJECT_TYPE) -> io::Result<String> {
    let (mut owner, mut descriptor) = (null_mut(), null_mut());
    // SAFETY: the places outlive the call; the descriptor it gives is freed below.
    let code = unsafe {
        GetSecurityInfo(
            handle,
            kind,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut descriptor,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(code as i32));
    }
    // SAFETY: `owner` points into `descriptor`, which is freed once, after the identifier is read.
    unsafe {
        let sid = sid_text(owner);
        LocalFree(descriptor);
        sid
    }
}

/// The identifier of this process's account.
pub(crate) fn own_account() -> io::Result<&'static str> {
    static ACCOUNT: OnceLock<String> = OnceLock::new();
    if let Some(account) = ACCOUNT.get() {
        return Ok(account);
    }
    // SAFETY: the handle of this process needs no closing.
    let account = account_of(unsafe { GetCurrentProcess() })?;
    Ok(ACCOUNT.get_or_init(|| account))
}

/// What this process's account owns and may do everything with, and nobody else anything. It takes nothing from the
/// folder it is made in.
pub(crate) struct Access(PSECURITY_DESCRIPTOR);

impl Access {
    /// For a file or a pipe.
    pub(crate) fn own() -> io::Result<Access> {
        Access::granting("", "GA")
    }

    /// For a folder: what is made in it gets the same.
    pub(crate) fn own_folder() -> io::Result<Access> {
        // Not `GA`, which the system would keep as a second entry, for what is made inside.
        Access::granting("OICI", "FA")
    }

    fn granting(flags: &str, rights: &str) -> io::Result<Access> {
        // The owner is named too: what an elevated process makes would belong to the administrators.
        let own = own_account()?;
        Access::described(&format!("O:{own}D:P(A;{flags};{rights};;;{own})"))
    }

    /// A security descriptor written in the system's own language, SDDL.
    pub(crate) fn described(sddl: &str) -> io::Result<Access> {
        let list = wide(sddl)?;
        let mut descriptor = null_mut();
        // SAFETY: `list` ends in NUL and `descriptor` outlives the call; `drop` frees what it gives.
        check(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                list.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        })?;
        Ok(Access(descriptor))
    }

    pub(crate) fn descriptor(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }

    /// What a call that creates something takes, good while `self` lives. No program inherits the handle.
    pub(crate) fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0,
            bInheritHandle: 0,
        }
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated for this value and is freed once.
        unsafe { LocalFree(self.0) };
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::Path;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    /// The access list as the system writes it, `D:…`.
    fn written(descriptor: PSECURITY_DESCRIPTOR) -> String {
        let mut text = null_mut();
        // SAFETY: `descriptor` is whole and `text` outlives the call; it is read up to its NUL and freed once.
        unsafe {
            check(ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                DACL_SECURITY_INFORMATION,
                &mut text,
                null_mut(),
            ))
            .expect("text");
            let length = (0..).take_while(|&at| *text.add(at) != 0).count();
            let list = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            LocalFree(text.cast());
            list
        }
    }

    pub(crate) fn access_list_of(path: &Path) -> String {
        let name = wide(path).expect("name");
        let mut descriptor = null_mut();
        // SAFETY: `name` ends in NUL; the descriptor the call gives is freed once, after it is read.
        unsafe {
            let code = GetNamedSecurityInfoW(
                name.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            assert_eq!(code, ERROR_SUCCESS, "{}", path.display());
            let list = written(descriptor);
            LocalFree(descriptor);
            list
        }
    }

    pub(crate) fn access_list_of_handle(handle: HANDLE, kind: SE_OBJECT_TYPE) -> String {
        let mut descriptor = null_mut();
        // SAFETY: an open handle; the descriptor the call gives is freed once, after it is read.
        unsafe {
            let code = GetSecurityInfo(
                handle,
                kind,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut descriptor,
            );
            assert_eq!(code, ERROR_SUCCESS);
            let list = written(descriptor);
            LocalFree(descriptor);
            list
        }
    }

    /// One entry, for everything, to this account, and nothing taken from the folder above.
    pub(crate) fn assert_of_this_account_alone(list: &str) {
        // The system writes some accounts by a short name, so this one is asked how it writes it.
        let own = written(Access::own().expect("own").descriptor());
        let account = own
            .trim_end_matches(')')
            .rsplit(';')
            .next()
            .expect("account");
        assert!(list.starts_with("D:P"), "{list}");
        assert_eq!(list.matches('(').count(), 1, "{list}");
        assert!(list.contains(";FA;;;"), "{list}");
        assert!(list.ends_with(&format!(";;;{account})")), "{list}");
    }
}
