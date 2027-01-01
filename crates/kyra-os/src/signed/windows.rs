//! `WinVerifyTrust` over a handle that lets nobody else change the file, and the name of who signed it.

use super::Error;
use crate::win;
use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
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
    CreateFileW, GetFinalPathNameByHandleW, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    FILE_SHARE_READ, OPEN_EXISTING, VOLUME_NAME_DOS,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

pub(super) fn run(path: &Path, signer: &str, args: &[&str]) -> Result<u32, Error> {
    run_held(hold(path)?, signer, args)
}

/// Checks and runs the file `held` is open on, by the path that file has itself.
fn run_held(held: File, signer: &str, args: &[&str]) -> Result<u32, Error> {
    let path = path_of(&held)?;
    // Of a path that does not end so, the one with `.exe` after it would be started if it is there.
    if !path
        .as_os_str()
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".exe")
    {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    }
    let found = signer_of(&path, &held)?;
    if found != signer {
        return Err(Error::Untrusted(format!("it is signed by {found}")));
    }
    // Not Kyra's own folder, where a program also looks for what it loads.
    let ended = Command::new(&path)
        .args(args)
        .current_dir(system_folder()?)
        .status()?;
    drop(held);
    // Windows always has one.
    Ok(ended.code().unwrap_or(-1) as u32)
}

/// Where the file of `held` is, with no link or junction in the way.
fn path_of(held: &File) -> io::Result<PathBuf> {
    let mut name = vec![0_u16; 32 * 1024];
    // SAFETY: an open handle, and room for the units said.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            held.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
        )
    } as usize;
    if length == 0 || length >= name.len() {
        return Err(io::Error::last_os_error());
    }
    let whole = String::from_utf16(&name[..length]).map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(plain(whole).into())
}

/// The path of a drive without `\\?\`, which programs that start themselves again do not all take; only where it names
/// the same file so.
fn plain(whole: String) -> String {
    match whole.strip_prefix(r"\\?\") {
        // As long as Windows takes without it, and left as it is by the system: without the prefix it drops a period
        // or a space a name ends in, and gives some names to devices.
        Some(rest)
            if rest.len() < 260
                && rest.as_bytes().get(1) == Some(&b':')
                && std::path::absolute(rest).is_ok_and(|same| same.as_os_str() == rest) =>
        {
            rest.into()
        }
        _ => whole,
    }
}

fn system_folder() -> io::Result<PathBuf> {
    let mut name = [0_u16; 260];
    // SAFETY: room for the units said.
    let length = unsafe { GetSystemDirectoryW(name.as_mut_ptr(), name.len() as u32) } as usize;
    if length == 0 || length >= name.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(String::from_utf16_lossy(&name[..length]).into())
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
        Err(super::refused(verdict as u32))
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
    fn it_starts_in_the_systems_folder() {
        let program = signed_program();
        let signer = signer(&program).expect("signed");
        let ask = "if ((Get-Location).ProviderPath -ieq [Environment]::SystemDirectory) { exit 7 } exit 1";
        let args = ["-NoProfile", "-NonInteractive", "-Command", ask];
        assert_eq!(run(&program, &signer, &args).expect("run"), 7);
    }

    #[test]
    fn what_runs_is_the_file_held_though_a_junction_above_it_is_turned_elsewhere() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = std::env::var_os("PATH").expect("PATH");
        // Node: a program that runs alone from anywhere, with its signature inside.
        let node = std::env::split_paths(&path)
            .map(|folder| folder.join("node.exe"))
            .find(|node| node.is_file())
            .expect("node");
        let other = std::env::current_exe().expect("this test");
        for (folder, program) in [("checked", &node), ("swapped", &other)] {
            fs::create_dir(dir.path().join(folder)).expect("folder");
            fs::copy(program, dir.path().join(folder).join("run.exe")).expect("copy");
        }
        let link = dir.path().join("link");
        let junction = |to: &str| {
            let made = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .args([&link, &dir.path().join(to)])
                .output()
                .expect("mklink");
            assert!(made.status.success(), "{made:?}");
        };
        junction("checked");
        let signer = signer(&node).expect("signed");
        let held = hold(&link.join("run.exe")).expect("held");
        fs::remove_dir(&link).expect("junction");
        junction("swapped");
        let ended = run_held(held, &signer, &["-e", "process.exit(7)"]);
        fs::remove_dir(&link).expect("junction");
        assert_eq!(ended.expect("run"), 7);
    }

    #[test]
    fn the_prefix_goes_only_when_the_path_names_the_same_file_without_it() {
        let plain = |path: &str| plain(path.to_owned());
        for kept in [r"\\?\C:\a.\run.exe", r"\\?\C:\a\run.exe "] {
            assert_eq!(plain(kept), kept);
        }
        assert_eq!(plain(r"\\?\C:\a\run.exe"), r"C:\a\run.exe");
    }

    #[test]
    fn what_runs_is_the_file_held_though_its_path_without_the_prefix_is_anothers() {
        let dir = tempfile::tempdir().expect("tempdir");
        // Verbatim: so a folder's name may end in a period.
        let whole = fs::canonicalize(dir.path()).expect("whole");
        let path = std::env::var_os("PATH").expect("PATH");
        let node = std::env::split_paths(&path)
            .map(|folder| folder.join("node.exe"))
            .find(|node| node.is_file())
            .expect("node");
        let other = std::env::current_exe().expect("this test");
        for (folder, program) in [("checked.", &node), ("checked", &other)] {
            fs::create_dir(whole.join(folder)).expect("folder");
            fs::copy(program, whole.join(folder).join("run.exe")).expect("copy");
        }
        let signer = signer(&node).expect("signed");
        let held = hold(&whole.join("checked.").join("run.exe")).expect("held");
        let ended = run_held(held, &signer, &["-e", "process.exit(7)"]);
        assert_eq!(ended.expect("run"), 7);
    }

    #[test]
    fn a_program_not_named_exe_is_refused_though_a_neighbour_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let signer = signer(&signed_program()).expect("signed");
        let named = dir.path().join("x.tmp");
        fs::copy(signed_program(), &named).expect("copy");
        // What would be started in its place.
        let other = std::env::current_exe().expect("this test");
        fs::copy(other, dir.path().join("x.tmp.exe")).expect("copy");
        // The name is looked at before the signature: that of the second holds for nobody.
        for asked in [signer.as_str(), "CN=Nobody"] {
            match run(&named, asked, &END_WITH_7) {
                Err(Error::System(why)) => assert_eq!(why.kind(), io::ErrorKind::InvalidInput),
                other => panic!("not refused by its name: {other:?}"),
            }
        }
    }

    #[test]
    fn the_capitals_of_exe_do_not_matter() {
        let dir = tempfile::tempdir().expect("tempdir");
        let program = dir.path().join("UNSIGNED.EXE");
        fs::copy(std::env::current_exe().expect("this test"), &program).expect("copy");
        // Refused for its signature, not for its name.
        untrusted(run(&program, "CN=Anyone", &[]));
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
