//! What several pieces ask of Windows: names as it takes them, handles with an owner, accounts and access lists.

use std::collections::BTreeMap;
use std::ffi::{c_void, OsStr, OsString};
use std::io;
use std::marker::PhantomData;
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
    CreateEventW, DeleteProcThreadAttributeList, GetCurrentProcess,
    InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken, UpdateProcThreadAttribute,
    LPPROC_THREAD_ATTRIBUTE_LIST,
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

/// The list of attributes a new process is made with.
pub(crate) struct Attributes<'a> {
    /// The system's own structure, of a size it says; words, for its alignment.
    room: Vec<usize>,
    /// The list points at what it was given.
    _given: PhantomData<&'a ()>,
}

impl<'a> Attributes<'a> {
    /// A list with room for `count` attributes.
    pub(crate) fn new(count: u32) -> io::Result<Attributes<'a>> {
        let mut size = 0;
        // SAFETY: with no list the call only says the size, and fails saying so.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut size) };
        let mut room = vec![0_usize; size.div_ceil(size_of::<usize>())];
        // SAFETY: `room` is at least as long as the call above asked.
        check(unsafe {
            InitializeProcThreadAttributeList(room.as_mut_ptr().cast(), count, 0, &mut size)
        })?;
        Ok(Attributes {
            room,
            _given: PhantomData,
        })
    }

    /// An attribute that is a list of `items`, such as handles.
    pub(crate) fn naming<T>(&mut self, attribute: u32, items: &'a [T]) -> io::Result<()> {
        // SAFETY: the items are as long as said and live as long as the list.
        unsafe { self.set(attribute, items.as_ptr().cast(), size_of_val(items)) }
    }

    /// # Safety
    /// `value` and `size` are what `attribute` asks, and good as long as the list.
    pub(crate) unsafe fn set(
        &mut self,
        attribute: u32,
        value: *const c_void,
        size: usize,
    ) -> io::Result<()> {
        // SAFETY: an initialized list; the value is as the caller says.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                value,
                size,
                null_mut(),
                null(),
            )
        })
    }

    pub(crate) fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.room.as_mut_ptr().cast()
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: an initialized list, taken apart once.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// The one string a Windows program is given, which it takes apart again by the rules of the C runtime: each argument
/// with a space or a quote goes between quotes, and the backslashes before a quote are doubled.
pub(crate) fn command_line(program: &OsStr, args: &[&str]) -> io::Result<Vec<u16>> {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    // The program's own name is read without escapes, and no file name has a quote.
    let mut line = vec![QUOTE];
    line.extend(program.encode_wide());
    line.push(QUOTE);
    for arg in args {
        line.push(u16::from(b' '));
        let quoted = arg.is_empty() || arg.contains([' ', '\t', '"']);
        if quoted {
            line.push(QUOTE);
        }
        let mut backslashes = 0;
        for unit in arg.encode_utf16() {
            if unit == QUOTE {
                line.extend(std::iter::repeat_n(BACKSLASH, backslashes + 1));
            }
            backslashes = if unit == BACKSLASH {
                backslashes + 1
            } else {
                0
            };
            line.push(unit);
        }
        if quoted {
            line.extend(std::iter::repeat_n(BACKSLASH, backslashes));
            line.push(QUOTE);
        }
    }
    if line.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    line.push(0);
    Ok(line)
}

/// The variables of `current` with those of `added`, as a block of `name=value`, each ended by NUL, and one more NUL.
/// A name is the same whatever its capitals, and the system wants them in order.
pub(crate) fn environment(
    current: impl Iterator<Item = (OsString, OsString)>,
    added: &[(&str, &OsStr)],
) -> io::Result<Vec<u16>> {
    let added = added
        .iter()
        .map(|&(name, value)| (OsString::from(name), value.to_os_string()));
    let mut variables = BTreeMap::new();
    for (name, value) in current.chain(added) {
        let key = name.to_string_lossy().to_uppercase();
        variables.insert(key, (name, value));
    }
    let mut block = Vec::new();
    for (name, value) in variables.into_values() {
        let mut entry = name;
        entry.push("=");
        entry.push(value);
        block.extend(wide(entry)?);
    }
    block.push(0);
    Ok(block)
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
