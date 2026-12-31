//! `WinVerifyTrust` over a handle that lets nobody else change the file, and the name of who signed it.

use super::Error;
use crate::win;
use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::Command;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{GENERIC_READ, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::Cryptography::{
    CertGetNameStringW, CERT_CONTEXT, CERT_NAME_RDN_TYPE, CERT_X500_NAME_STR,
};
use windows_sys::Win32::Security::WinTrust::{
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO, WTD_CHOICE_FILE,
    WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, OPEN_EXISTING,
};

pub(super) fn run(path: &Path, signer: &str, args: &[&str]) -> Result<u32, Error> {
    let held = hold(path)?;
    let found = signer_of(path, &held)?;
    if found != signer {
        return Err(Error::Untrusted(format!("it is signed by {found}")));
    }
    let ended = Command::new(path).args(args).status()?;
    drop(held);
    // Windows always has one.
    Ok(ended.code().unwrap_or(-1) as u32)
}

pub(super) fn signer(path: &Path) -> Result<String, Error> {
    signer_of(path, &hold(path)?)
}

/// The file at the whole path `path`, open so that until it is closed nobody can write it, rename it or delete it. It
/// is refused when somebody has it open to write already. A link is taken as itself, and holds no signature.
fn hold(path: &Path) -> io::Result<File> {
    // Anything else would be looked for where programs are.
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let name = win::wide(path)?;
    // SAFETY: `name` ends in NUL and lives through the call; the handle is new.
    unsafe {
        win::owned(CreateFileW(
            name.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        ))
    }
    .map(File::from)
}

/// Who signed what `file` holds, when Windows finds the signature good: the digest of the file, the chain up to a root
/// the computer trusts, and that nothing of the chain was revoked.
fn signer_of(path: &Path, file: &File) -> Result<String, Error> {
    let name = win::wide(path)?;
    let mut checked = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: file.as_raw_handle(),
        pgKnownSubject: null_mut(),
    };
    // SAFETY: all zeroes is a `WINTRUST_DATA` that asks for nothing.
    let mut asked: WINTRUST_DATA = unsafe { std::mem::zeroed() };
    asked.cbStruct = size_of::<WINTRUST_DATA>() as u32;
    asked.dwUIChoice = WTD_UI_NONE;
    asked.fdwRevocationChecks = WTD_REVOKE_WHOLECHAIN;
    asked.dwProvFlags = WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT;
    asked.dwUnionChoice = WTD_CHOICE_FILE;
    asked.Anonymous.pFile = &mut checked;
    asked.dwStateAction = WTD_STATEACTION_VERIFY;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let data: *mut WINTRUST_DATA = &mut asked;
    // SAFETY: `data` and what it points at, `checked`, `name` and the open `file`, live until the state is closed
    // below. No window is named, since none is to be shown.
    let verdict = unsafe { WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, data.cast()) };
    let signer = if verdict == 0 {
        // SAFETY: the state of a verification that succeeded, not closed yet.
        unsafe { name_of_signer((*data).hWVTStateData) }
    } else {
        Err(Error::Untrusted(format!(
            "Windows answers 0x{:08x} to its signature",
            verdict as u32
        )))
    };
    // SAFETY: as above; this frees what the verification kept, whatever it answered.
    unsafe {
        (*data).dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(INVALID_HANDLE_VALUE, &mut action, data.cast());
    }
    signer
}

/// # Safety
/// `state` is the state of a verification that succeeded and is not closed.
unsafe fn name_of_signer(state: *mut core::ffi::c_void) -> Result<String, Error> {
    let nameless = || Error::Untrusted("its signer could not be read".into());
    // SAFETY: an open state, as the caller says; what the helpers give lives as long as it, and each is checked
    // before it is read. The first of the chain is the certificate that signed.
    let certificate: *const CERT_CONTEXT = unsafe {
        let data = WTHelperProvDataFromStateData(state);
        if data.is_null() {
            return Err(nameless());
        }
        let signer = WTHelperGetProvSignerFromChain(data, 0, 0, 0);
        if signer.is_null() || (*signer).csCertChain == 0 || (*signer).pasCertChain.is_null() {
            return Err(nameless());
        }
        (*(*signer).pasCertChain).pCert
    };
    if certificate.is_null() {
        return Err(nameless());
    }
    let written = CERT_X500_NAME_STR;
    let ask = |into: *mut u16, room: u32| {
        // SAFETY: a certificate of the open state; `written` and `into`, of `room` units, outlive the call.
        unsafe {
            CertGetNameStringW(
                certificate,
                CERT_NAME_RDN_TYPE,
                0,
                (&written as *const u32).cast(),
                into,
                room,
            )
        }
    };
    // With the NUL.
    let length = ask(null_mut(), 0);
    let mut name = vec![0_u16; length as usize];
    let length = ask(name.as_mut_ptr(), length);
    if length <= 1 {
        return Err(nameless());
    }
    Ok(String::from_utf16_lossy(&name[..length as usize - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// PowerShell 7, which the computer of the tests has: a program with its signature inside, of Microsoft's.
    fn signed_program() -> PathBuf {
        PathBuf::from(std::env::var_os("ProgramFiles").expect("ProgramFiles"))
            .join(r"PowerShell\7\pwsh.exe")
    }

    const END_WITH_7: [&str; 4] = ["-NoProfile", "-NonInteractive", "-Command", "exit 7"];

    fn untrusted(done: Result<u32, Error>) -> String {
        match done {
            Err(Error::Untrusted(why)) => why,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn a_program_of_the_signer_asked_for_runs_and_its_code_is_given() {
        let program = signed_program();
        let signer = signer(&program).expect("signed");
        assert!(signer.contains("CN=Microsoft Corporation"), "{signer}");
        assert_eq!(run(&program, &signer, &END_WITH_7).expect("run"), 7);
    }

    #[test]
    fn a_program_of_another_signer_is_not_run_and_a_part_of_the_name_is_not_enough() {
        for asked in ["CN=Somebody Else", "CN=Microsoft Corporation", ""] {
            let why = untrusted(run(&signed_program(), asked, &END_WITH_7));
            assert!(why.starts_with("it is signed by "), "{asked}: {why}");
        }
    }

    #[test]
    fn a_program_changed_by_one_byte_is_not_run() {
        let dir = tempfile::tempdir().expect("tempdir");
        let signer = signer(&signed_program()).expect("signed");
        let mut bytes = fs::read(signed_program()).expect("read");
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        let changed = dir.path().join("changed.exe");
        fs::write(&changed, bytes).expect("write");
        let why = untrusted(run(&changed, &signer, &END_WITH_7));
        assert!(why.starts_with("Windows answers 0x"), "{why}");
    }

    #[test]
    fn a_program_with_no_signature_is_not_run() {
        let unsigned = std::env::current_exe().expect("this test");
        untrusted(run(&unsigned, "CN=Anyone", &[]));
    }

    #[test]
    fn a_held_file_cannot_be_written_renamed_or_deleted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("held.exe");
        fs::write(&path, "one").expect("write");
        let held = hold(&path).expect("held");
        assert!(fs::write(&path, "two").is_err());
        assert!(fs::rename(&path, dir.path().join("other.exe")).is_err());
        assert!(fs::remove_file(&path).is_err());
        assert!(fs::rename(dir.path(), dir.path().with_extension("gone")).is_err());
        drop(held);
        assert_eq!(fs::read(&path).expect("read"), b"one");
        fs::remove_file(&path).expect("free again");
    }

    #[test]
    fn a_file_somebody_writes_is_not_held_nor_one_named_in_part() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("open.exe");
        let writing = File::create(&path).expect("open");
        assert!(hold(&path).is_err());
        drop(writing);
        hold(&path).expect("free");
        assert!(hold(Path::new("cmd.exe")).is_err());
    }
}
