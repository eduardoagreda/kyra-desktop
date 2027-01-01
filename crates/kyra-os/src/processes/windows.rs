//! The table of processes from Toolhelp, and what each one is from the process itself.

use super::ProcessEntry;
use crate::win;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::null_mut;
use std::time::Duration;
use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation,
};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, FILETIME, HANDLE, UNICODE_STRING, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX, PROCESS_MEMORY_COUNTERS_EX2,
};
use windows_sys::Win32::System::Threading::{
    GetProcessId, GetProcessTimes, IsWow64Process, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_VM_READ,
};

/// How long one that refuses to be ended gets to be gone, as one that is ending does.
const ENDING: Duration = Duration::from_millis(200);

/// The process `pid`, opened for `access` and to be asked about itself. The system rounds a number down to one it
/// gave, so a number it did not give is refused: there is no process of that number.
pub(crate) fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    let process = win::process(pid, access | PROCESS_QUERY_LIMITED_INFORMATION)?;
    // SAFETY: an open handle.
    if unsafe { GetProcessId(process.as_raw_handle()) } != pid {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(process)
}

/// Whether `error`, which [`open`] gave, says that no process has the number.
pub(crate) fn is_gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
        || error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32)
}

/// When `process` began, in units of 100 ns since 1601.
pub(crate) fn began_of(process: HANDLE) -> Option<u64> {
    times_of(process).map(|(began, _)| began)
}

/// When `process`, which has ended, did so, in the units of [`began_of`].
pub(crate) fn ended_of(process: HANDLE) -> Option<u64> {
    times_of(process).map(|(_, ended)| ended)
}

fn times_of(process: HANDLE) -> Option<(u64, u64)> {
    // SAFETY: all zeroes is a `FILETIME`.
    let [mut began, mut ended, mut kernel, mut user]: [FILETIME; 4] = unsafe { std::mem::zeroed() };
    // SAFETY: an open handle and four places that outlive the call.
    let done =
        unsafe { GetProcessTimes(process, &mut began, &mut ended, &mut kernel, &mut user) } != 0;
    let whole =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    done.then(|| (whole(began), whole(ended)))
}

pub(crate) fn began(pid: u32) -> Option<u64> {
    began_of(open(pid, 0).ok()?.as_raw_handle())
}

/// Whether `process`, opened with `PROCESS_SYNCHRONIZE`, has not ended.
pub(crate) fn running(process: HANDLE) -> bool {
    // SAFETY: an open handle; nothing is waited for.
    unsafe { WaitForSingleObject(process, 0) == WAIT_TIMEOUT }
}

/// Ends `process`, opened to be ended and to be waited for. The system refuses one that has ended or is ending: that
/// one is not an error once it is gone.
pub(crate) fn end_process(process: HANDLE) -> io::Result<()> {
    // SAFETY: an open handle that allows it.
    if unsafe { TerminateProcess(process, 1) } != 0 {
        return Ok(());
    }
    let refused = io::Error::last_os_error();
    // SAFETY: an open handle that allows it.
    match unsafe { WaitForSingleObject(process, ENDING.as_millis() as u32) } {
        WAIT_OBJECT_0 => Ok(()),
        _ => Err(refused),
    }
}

pub(super) fn exists(pid: u32) -> bool {
    match open(pid, PROCESS_SYNCHRONIZE) {
        Ok(process) => running(process.as_raw_handle()),
        // One that is there and not ours to open.
        Err(error) => error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32),
    }
}

/// Every process the system lists, read once. `began` is 0 for one that is not ours to ask.
pub(super) fn process_table() -> Vec<ProcessEntry> {
    entries(rows())
}

pub(super) fn table_of(pids: &[u32]) -> Vec<ProcessEntry> {
    entries(super::with_parents(&rows(), pids))
}

/// The number of every process the system lists and that of its parent, read once: none is opened.
fn rows() -> Vec<(u32, u32)> {
    // SAFETY: a plain call; the handle it gives is new.
    let Ok(snapshot) = (unsafe { win::owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) })
    else {
        return vec![];
    };
    // SAFETY: all zeroes is a `PROCESSENTRY32W`.
    let mut row: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    row.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut rows = Vec::new();
    // SAFETY: an open snapshot, and a row that says its size and outlives the calls.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut row) };
    while more != 0 {
        rows.push((row.th32ProcessID, row.th32ParentProcessID));
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut row) };
    }
    rows
}

fn entries(rows: Vec<(u32, u32)>) -> Vec<ProcessEntry> {
    rows.into_iter()
        .map(|(pid, ppid)| ProcessEntry {
            pid,
            ppid,
            pgid: pid,
            began: began(pid).unwrap_or(0),
        })
        .collect()
}

/// The file of the program of `process`.
pub(crate) fn image_of(process: HANDLE) -> Option<PathBuf> {
    // The longest path there is.
    let mut path = vec![0_u16; 32 * 1024];
    let mut length = path.len() as u32;
    // SAFETY: the buffer is as long as said; both outlive the call.
    win::check(unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut length) })
        .ok()?;
    Some(PathBuf::from(OsString::from_wide(&path[..length as usize])))
}

/// The name of the program's file, without `.exe`.
pub(super) fn process_name(pid: u32) -> Option<String> {
    let process = open(pid, 0).ok()?;
    name_of(&image_of(process.as_raw_handle())?)
}

/// Both sides as the system writes them, so that neither capitals nor short names tell them apart.
pub(super) fn programs_in(folder: &Path) -> Vec<(u32, PathBuf)> {
    let given = folder;
    let Ok(folder) = given.canonicalize() else {
        return vec![];
    };
    let program = |pid| {
        let image = image_of(open(pid, 0).ok()?.as_raw_handle())?;
        if !may_be_on_the_disk_of(&image, [given, &folder]) {
            return None;
        }
        let image = image.canonicalize().ok()?;
        (image.parent() == Some(folder.as_path())).then_some((pid, image))
    };
    rows()
        .into_iter()
        .filter_map(|(pid, _)| program(pid))
        .collect()
}

/// What a path's start says of where it is.
#[derive(PartialEq)]
enum Disk {
    Letter(u8),
    Network,
}

fn disk_of(path: &Path) -> Option<Disk> {
    let Component::Prefix(start) = path.components().next()? else {
        return None;
    };
    match start.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            Some(Disk::Letter(letter.to_ascii_lowercase()))
        }
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => Some(Disk::Network),
        _ => None,
    }
}

/// Whether the file `image` may be in a folder, said as it was given and as it is canonical: a letter put over a folder
/// or a share is canonical as another. False only for one clearly elsewhere, which is then not opened, since one on a
/// share that no longer answers would keep the look waiting. In doubt it is true.
fn may_be_on_the_disk_of(image: &Path, folder: [&Path; 2]) -> bool {
    let Some(image) = disk_of(image) else {
        return true;
    };
    folder
        .into_iter()
        .any(|said| match (&image, disk_of(said)) {
            (Disk::Letter(one), Some(Disk::Letter(other))) => *one == other,
            (Disk::Network, Some(Disk::Letter(_))) => false,
            // A share may be what a letter of the program stands for, and what says no disk may be anywhere.
            _ => true,
        })
}

fn name_of(program: &Path) -> Option<String> {
    let exe = program
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    let name = if exe {
        program.file_stem()
    } else {
        program.file_name()
    };
    Some(name?.to_string_lossy().into_owned())
}

pub(super) fn command_line(pid: u32) -> Option<String> {
    let process = open(pid, 0).ok()?;
    // A `UNICODE_STRING` and, after it, the text it points at: at most 64 KiB of it.
    let mut room = vec![0_u64; 8 * 1024 + 2];
    let mut needed = 0;
    // SAFETY: the buffer is as long as said, aligned for a pointer, and outlives the call.
    let status = unsafe {
        NtQueryInformationProcess(
            process.as_raw_handle(),
            ProcessCommandLineInformation,
            room.as_mut_ptr().cast(),
            size_of_val(room.as_slice()) as u32,
            &mut needed,
        )
    };
    if status < 0 {
        return None;
    }
    // SAFETY: the call filled a `UNICODE_STRING` whose text lies in `room`, still alive.
    let text = unsafe {
        let line = &*room.as_ptr().cast::<UNICODE_STRING>();
        if line.Buffer.is_null() {
            return None;
        }
        std::slice::from_raw_parts(line.Buffer, usize::from(line.Length / 2))
    };
    Some(String::from_utf16_lossy(text))
}

pub(super) fn process_cwd(_: u32) -> Option<PathBuf> {
    None
}

/// The folder in the process's own parameters. Only for a process of 64 bits, as this one is: one of 32 keeps it
/// elsewhere. The places read are those Windows has kept since it has had 64 bits, and a read that fails gives
/// nothing.
pub(super) fn own_folder(pid: u32) -> Option<PathBuf> {
    /// Where the block of a process says its parameters are.
    const PARAMETERS: usize = 0x20;
    /// Where the parameters keep the folder, as a `UNICODE_STRING`.
    const FOLDER: usize = 0x38;

    if cfg!(not(target_pointer_width = "64")) {
        return None;
    }
    let process = open(pid, PROCESS_VM_READ).ok()?;
    let process = process.as_raw_handle();
    let mut narrow = 0;
    // SAFETY: an open handle and a place that outlives the call.
    win::check(unsafe { IsWow64Process(process, &mut narrow) }).ok()?;
    if narrow != 0 {
        return None;
    }
    // SAFETY: all zeroes is a `PROCESS_BASIC_INFORMATION`.
    let mut basic: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the buffer is as long as said and outlives the call.
    let status = unsafe {
        NtQueryInformationProcess(
            process,
            ProcessBasicInformation,
            (&raw mut basic).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            null_mut(),
        )
    };
    if status < 0 || basic.PebBaseAddress.is_null() {
        return None;
    }
    let mut parameters = [0_u64; 1];
    read(
        process,
        basic.PebBaseAddress as usize + PARAMETERS,
        &mut parameters,
    )?;
    // The length in bytes, then the address of the text.
    let mut folder = [0_u64; 2];
    read(process, parameters[0] as usize + FOLDER, &mut folder)?;
    let length = usize::from(folder[0] as u16);
    let mut text = vec![0_u16; length / 2];
    read(process, folder[1] as usize, &mut text)?;
    // It ends in a separator, which only the root of a disk needs.
    while text.len() > 3 && text.last() == Some(&u16::from(b'\\')) {
        text.pop();
    }
    (!text.is_empty()).then(|| PathBuf::from(OsString::from_wide(&text)))
}

/// What [`read`] may fill: a number, for which any bytes are a value.
trait Number: Copy {}
impl Number for u16 {}
impl Number for u64 {}

/// Fills `into` from the memory of `process` at `address`; `None` unless all of it was read.
fn read<T: Number>(process: HANDLE, address: usize, into: &mut [T]) -> Option<()> {
    let size = size_of_val(into);
    let mut got = 0;
    // SAFETY: `into` holds `size` writable bytes of numbers; the address is only read by the system, in the other
    // process, which fails the call if it is not memory of it.
    let done = unsafe {
        ReadProcessMemory(
            process,
            address as *const _,
            into.as_mut_ptr().cast(),
            size,
            &mut got,
        )
    };
    (done != 0 && got == size).then_some(())
}

/// The private working set, unless the system left it at zero: one that may fill the longer form without knowing it.
fn private_working_set(counters: &PROCESS_MEMORY_COUNTERS_EX2) -> Option<u64> {
    Some(counters.PrivateWorkingSetSize as u64).filter(|&bytes| bytes > 0)
}

pub(super) fn phys_footprint(pid: u32) -> Option<u64> {
    let process = open(pid, 0).ok()?;
    // SAFETY: all zeroes is a `PROCESS_MEMORY_COUNTERS_EX2`.
    let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
    let ask = |counters: &mut PROCESS_MEMORY_COUNTERS_EX2, size: usize| {
        // SAFETY: `counters` holds at least `size` bytes; the longer form begins as the shorter one.
        unsafe {
            K32GetProcessMemoryInfo(
                process.as_raw_handle(),
                (&raw mut *counters).cast(),
                size as u32,
            ) != 0
        }
    };
    if ask(&mut counters, size_of::<PROCESS_MEMORY_COUNTERS_EX2>()) {
        if let Some(bytes) = private_working_set(&counters) {
            return Some(bytes);
        }
    }
    // A Windows 11 without its updates of 2023 does not say the private working set.
    if ask(&mut counters, size_of::<PROCESS_MEMORY_COUNTERS_EX>()) {
        return Some(counters.PrivateUsage as u64);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::super::{
        command_line, exists, own_folder, phys_footprint, process_name, process_table,
    };
    use super::*;
    use crate::ended::Ended;
    use std::fs;
    use std::process::{Command, Stdio};

    fn ping() -> Command {
        let mut command = Command::new("ping");
        command
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null());
        command
    }

    #[test]
    fn this_process_and_its_child_are_in_the_table() {
        let me = std::process::id();
        let child = Ended(ping().spawn().expect("ping"));
        let table = process_table();
        let row = |pid| *table.iter().find(|e| e.pid == pid).expect("listed");
        let (mine, its) = (row(me), row(child.0.id()));
        assert_eq!((mine.pgid, its.pgid, its.ppid), (me, its.pid, me));
        assert!(mine.began > 0 && its.began >= mine.began);
        assert!(phys_footprint(me).unwrap_or(0) > 0);
    }

    #[test]
    fn the_programs_of_a_folder_are_those_whose_file_is_directly_in_it() {
        let folder = tempfile::tempdir().expect("folder");
        let inner = folder.path().join("Prueba ñ");
        let empty = folder.path().join("empty");
        fs::create_dir(&inner).expect("inner");
        fs::create_dir(&empty).expect("empty");
        let program = inner.join("copy.exe");
        let system = std::env::var_os("SystemRoot").expect("SystemRoot");
        fs::copy(Path::new(&system).join(r"System32\ping.exe"), &program).expect("copy");
        let child = Ended(
            Command::new(&program)
                .args(["-n", "60", "127.0.0.1"])
                .stdout(Stdio::null())
                .spawn()
                .expect("run"),
        );
        let of = |folder: &Path| -> Vec<u32> {
            programs_in(folder)
                .into_iter()
                .map(|(pid, _)| pid)
                .collect()
        };
        // The system says the names with its own capitals.
        let shouted = inner.to_string_lossy().to_uppercase();
        assert_eq!(of(&inner), [child.0.id()]);
        assert_eq!(of(Path::new(&shouted)), [child.0.id()]);
        assert_eq!(of(folder.path()), Vec::<u32>::new());
        assert_eq!(of(&empty), Vec::<u32>::new());
        assert_eq!(of(&folder.path().join("none")), Vec::<u32>::new());
    }

    #[test]
    fn only_a_program_clearly_on_another_disk_is_left_unopened() {
        let may = |image: &str, given: &str, canonical: &str| {
            may_be_on_the_disk_of(Path::new(image), [Path::new(given), Path::new(canonical)])
        };
        let local = (r"c:\k", r"\\?\C:\k");
        assert!(may(r"C:\k\a.exe", local.0, local.1));
        assert!(may(r"\\?\C:\k\a.exe", local.0, local.1));
        assert!(!may(r"D:\k\a.exe", local.0, local.1));
        assert!(!may(r"\\server\share\a.exe", local.0, local.1));
        // A letter put over a folder, and one over a share.
        assert!(may(r"C:\k\a.exe", r"X:\k", r"\\?\C:\k"));
        let mapped = (r"Z:\k", r"\\?\UNC\server\share\k");
        assert!(may(r"Z:\k\a.exe", mapped.0, mapped.1));
        assert!(may(r"\\server\share\k\a.exe", mapped.0, mapped.1));
        let shared = (r"\\server\share\k", r"\\?\UNC\server\share\k");
        assert!(may(r"Z:\k\a.exe", shared.0, shared.1));
        assert!(may(r"\\?\Volume{0}\a.exe", local.0, local.1));
    }

    #[test]
    fn a_private_working_set_of_zero_is_not_taken() {
        // SAFETY: all zeroes is a `PROCESS_MEMORY_COUNTERS_EX2`.
        let mut counters: PROCESS_MEMORY_COUNTERS_EX2 = unsafe { std::mem::zeroed() };
        assert_eq!(private_working_set(&counters), None);
        counters.PrivateWorkingSetSize = 7;
        assert_eq!(private_working_set(&counters), Some(7));
    }

    #[test]
    fn a_process_is_told_by_its_name_and_its_command_line() {
        let child = Ended(ping().spawn().expect("ping"));
        let pid = child.0.id();
        let name = process_name(pid).expect("name");
        assert!(name.eq_ignore_ascii_case("ping"), "{name}");
        let line = command_line(pid).expect("line");
        assert!(line.ends_with("-n 60 127.0.0.1"), "{line}");
    }

    #[test]
    fn only_exe_is_taken_from_a_name() {
        for (path, name) in [
            (r"C:\a\claude.EXE", "claude"),
            (r"C:\a\node.v2.exe", "node.v2"),
            (r"C:\a\run.cmd", "run.cmd"),
        ] {
            assert_eq!(name_of(Path::new(path)).as_deref(), Some(name));
        }
    }

    #[test]
    fn an_agents_folder_is_read_and_a_lanes_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("José Pérez");
        fs::create_dir(&folder).expect("folder");
        let child = Ended(ping().current_dir(&folder).spawn().expect("ping"));
        let said = own_folder(child.0.id()).expect("its folder");
        assert_eq!(
            fs::canonicalize(said).expect("said"),
            fs::canonicalize(&folder).expect("folder")
        );
        assert_eq!(super::super::process_cwd(child.0.id()), None);
    }

    #[test]
    fn one_that_ended_is_gone_though_it_is_held() {
        let mut child = Ended(ping().spawn().expect("ping"));
        let pid = child.0.id();
        assert!(exists(pid));
        // A number the system rounds down to this one.
        assert!(!exists(pid + 1));
        child.0.kill().expect("kill");
        child.0.wait().expect("wait");
        assert!(!exists(pid));
    }
}
