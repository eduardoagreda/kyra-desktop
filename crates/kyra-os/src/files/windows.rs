//! A name is text with rules of its own, and it says what can be run.

use std::borrow::Cow;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Storage::FileSystem::{
    FileAttributeTagInfo, FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO,
    FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES,
};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;

/// From 1601, where Windows counts from, to 1970, in its units of 100 ns.
const EPOCH: i128 = 116_444_736_000_000_000;

pub(super) fn open_regular(path: &Path) -> io::Result<File> {
    let refused = |why| io::Error::new(io::ErrorKind::InvalidInput, why);
    let seen = open_itself(path)?;
    let tag = reparse_tag(&seen)?;
    if tag.is_some_and(names_another_place) {
        return Err(refused("it is a link"));
    }
    // A reparse point that names no other place, as a file of OneDrive, is read through what serves it.
    let flags = match tag {
        Some(_) => 0,
        None => FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = File::options().read(true).custom_flags(flags).open(path)?;
    // Or something else was put there in between.
    if identity(&file)? != identity(&seen)? {
        return Err(refused("it changed"));
    }
    Ok(file)
}

/// To read what is at `path` says of itself and no more: a folder too, and a link itself.
fn open_itself(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// The tag of the reparse point `file` is; `None` if it is none.
fn reparse_tag(file: &File) -> io::Result<Option<u32>> {
    // SAFETY: all zeroes is a `FILE_ATTRIBUTE_TAG_INFO`.
    let mut info: FILE_ATTRIBUTE_TAG_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: the structure is as long as said and outlives the call.
    crate::win::check(unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileAttributeTagInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
    })?;
    Ok((info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0).then_some(info.ReparseTag))
}

/// Whether a reparse point of this tag stands for another place, as a symbolic link or a junction does: the
/// name-surrogate bit.
fn names_another_place(tag: u32) -> bool {
    tag & 0x2000_0000 != 0
}

/// What tells a file from every other: its volume and its number in it. On ReFS the number, of 64 bits here, is not
/// guaranteed to be unique, so that one file put in the place of another could go unseen there.
fn identity(file: &File) -> io::Result<(u32, u32, u32)> {
    // SAFETY: all zeroes is a `BY_HANDLE_FILE_INFORMATION`.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: an open handle and a place that outlives the call.
    crate::win::check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

fn nanos(time: i128) -> i128 {
    (time - EPOCH) * 100
}

pub(super) fn modified_nanos(meta: &Metadata) -> i128 {
    nanos(i128::from(meta.last_write_time()))
}

pub(super) fn file_clock_now() -> SystemTime {
    // SAFETY: all zeroes is a `FILETIME`.
    let mut now: FILETIME = unsafe { std::mem::zeroed() };
    // SAFETY: the place outlives the call, which only writes it.
    unsafe { GetSystemTimeAsFileTime(&mut now) };
    let time = i128::from(now.dwHighDateTime) << 32 | i128::from(now.dwLowDateTime);
    // Never before 1970 by the computer's clock, which `changed_since` would take for then anyway.
    UNIX_EPOCH + Duration::from_nanos(nanos(time).try_into().unwrap_or(0))
}

pub(super) fn changed_at(path: &Path) -> io::Result<(i64, i64)> {
    let file = open_itself(path)?;
    // SAFETY: all zeroes is a `FILE_BASIC_INFO`.
    let mut info: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
    // SAFETY: the structure is as long as said and outlives the call.
    crate::win::check(unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
    })?;
    let time = match info.ChangeTime {
        0 => info.LastWriteTime,
        changed => changed,
    };
    let nanos = nanos(i128::from(time));
    Ok((
        nanos.div_euclid(1_000_000_000) as i64,
        nanos.rem_euclid(1_000_000_000) as i64,
    ))
}

pub(super) fn is_program(path: &Path, _: &Metadata) -> bool {
    path.extension().is_some_and(|extension| {
        ["exe", "com", "cmd", "bat"]
            .iter()
            .any(|program| extension.eq_ignore_ascii_case(program))
    })
}

pub(super) fn path_in(root: &Path, entry: &[u8]) -> io::Result<PathBuf> {
    let refused = || io::Error::new(io::ErrorKind::InvalidInput, "Windows cannot hold the name");
    let entry = std::str::from_utf8(entry).map_err(|_| refused())?;
    let mut path = root.to_path_buf();
    // `git` ends the name of a folder with a separator.
    for name in entry.strip_suffix('/').unwrap_or(entry).split('/') {
        if !holds(name) {
            return Err(refused());
        }
        path.push(name);
    }
    Ok(path)
}

/// Whether `name` names one file or folder, the one it says.
fn holds(name: &str) -> bool {
    // A final dot or space is dropped, so `.` and `..` go with them.
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(|c: char| c < ' ' || r#"\/:*?"<>|"#.contains(c))
        && !is_device(name)
        && !is_short(name)
}

/// Whether `name` has the form of the short names Windows gives besides the long ones, as `git~1` for `.git`: a `~`
/// and digits at the end of at most 8 characters before the extension.
fn is_short(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.chars().count() <= 8
        && stem.rsplit_once('~').is_some_and(|(_, digits)| {
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        })
}

/// Whether Windows takes `name` for a device, whatever comes after a dot.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|number| {
        let mut digits = number.chars();
        matches!(digits.next(), Some('0'..='9' | '¹' | '²' | '³')) && digits.next().is_none()
    })
}

pub(super) fn path_from_git(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).replace('/', r"\"))
}

pub(super) fn path_to_git(path: &Path) -> Cow<'_, [u8]> {
    Cow::Owned(path.to_string_lossy().replace('\\', "/").into_bytes())
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::names_another_place;
    use std::fs;
    use std::os::windows::fs::symlink_file;
    use std::process::Command;
    use std::thread;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn names_windows_gives_another_meaning_are_refused() {
        let root = Path::new(r"C:\r");
        for name in [
            "CON",
            "con.txt",
            "a/NUL",
            "Aux ",
            "COM1",
            "lpt9.log",
            "COM¹",
            "LPT³",
            "CONIN$",
            "a:b",
            "a.",
            "a ",
            r"..\x",
            "../x",
            "..",
            ".",
            "/a",
            "a//b",
            "a*",
            "a?",
            "a\"b",
            "a<b",
            "a|b",
            "a\tb",
            "",
            "git~1",
            "GIT~1",
            "a/PROGRA~2/b",
            "NOTES~12.TXT",
        ] {
            let refused = path_in(root, name.as_bytes()).expect_err(name);
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{name}");
        }
        assert!(path_in(root, b"a/\xff").is_err());
    }

    #[test]
    fn an_entry_is_found_below_the_root() {
        let root = Path::new(r"C:\r");
        for (entry, path) in [
            ("a/b c.md", r"C:\r\a\b c.md"),
            ("José/.git", r"C:\r\José\.git"),
            ("dir/", r"C:\r\dir"),
            ("CONSOLE/COM/COM12/a.CON", r"C:\r\CONSOLE\COM\COM12\a.CON"),
            (
                "notes~old/a~1b/longname~1",
                r"C:\r\notes~old\a~1b\longname~1",
            ),
        ] {
            assert_eq!(
                path_in(root, entry.as_bytes()).expect(entry),
                Path::new(path)
            );
        }
    }

    #[test]
    fn git_writes_paths_with_the_other_separator() {
        let path = path_from_git("C:/Users/José/r".as_bytes());
        assert_eq!(path.as_os_str(), r"C:\Users\José\r");
        assert_eq!(&path_to_git(&path)[..], "C:/Users/José/r".as_bytes());
    }

    #[test]
    fn a_program_is_told_by_its_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (name, program) in [
            ("a.exe", true),
            ("a.CMD", true),
            ("a.txt", false),
            ("a", false),
        ] {
            let file = dir.path().join(name);
            fs::write(&file, b"x").expect("file");
            let meta = fs::metadata(&file).expect("metadata");
            assert_eq!(is_program(&file, &meta), program, "{name}");
        }
    }

    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        fs::write(&file, b"x").expect("file");
        let link = dir.path().join("link");
        symlink_file(&file, &link).expect("link");
        open_regular(&file).expect("a regular file");
        let error = open_regular(&link).expect_err("a link");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    // A reparse point of OneDrive or of deduplication cannot be made where the tests run: only their tags are tried.
    #[test]
    fn only_a_reparse_point_that_names_another_place_is_a_link() {
        // A symbolic link and a junction.
        assert!([0xA000_000C, 0xA000_0003].map(names_another_place) == [true; 2]);
        // A file of OneDrive and a deduplicated one.
        assert!([0x9000_001A, 0x8000_0013].map(names_another_place) == [false; 2]);
    }

    #[test]
    fn a_junction_is_not_followed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (folder, junction) = (dir.path().join("folder"), dir.path().join("junction"));
        fs::create_dir(&folder).expect("folder");
        let made = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([&junction, &folder])
            .output()
            .expect("mklink");
        assert!(made.status.success(), "{made:?}");
        let error = open_regular(&junction).expect_err("a link");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_time_is_told_in_nanoseconds_before_1970_too() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file");
        let file = File::create(&path).expect("file");
        let modified = || modified_nanos(&fs::metadata(&path).expect("metadata"));
        file.set_modified(UNIX_EPOCH + Duration::new(1_234_567_890, 123_456_700))
            .expect("after");
        assert_eq!(modified(), 1_234_567_890_123_456_700);
        file.set_modified(UNIX_EPOCH - Duration::from_millis(1500))
            .expect("before");
        assert_eq!(modified(), -1_500_000_000);
    }

    #[test]
    fn a_change_of_permissions_counts_as_a_change() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("file");
        fs::write(&file, b"x").expect("file");
        let modified = || modified_nanos(&fs::metadata(&file).expect("metadata"));
        let (before, changed) = (modified(), changed_at(&file).expect("before"));
        let now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("now");
        assert!(now.as_secs().abs_diff(changed.0 as u64) < 60, "{changed:?}");
        thread::sleep(Duration::from_millis(20));
        let mut permissions = fs::metadata(&file).expect("metadata").permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions.clone()).expect("read only");
        assert!(changed_at(&file).expect("after") > changed);
        assert_eq!(modified(), before);
        // Or the folder could not be removed.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&file, permissions).expect("writable");
    }
}
