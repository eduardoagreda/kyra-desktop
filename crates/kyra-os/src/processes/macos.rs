//! The table of processes and what each one is, from macOS's `libproc`.

use super::basename;
#[cfg(target_os = "macos")]
use super::ProcessEntry;
#[cfg(target_os = "macos")]
use std::path::PathBuf;

#[cfg(target_os = "macos")]
pub(super) fn process_cwd(pid: u32) -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;

    let pid = libc::pid_t::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: the buffer is a zeroed `proc_vnodepathinfo` of exactly `size` bytes.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: the kernel filled all `size` bytes.
    let info = unsafe { info.assume_init() };
    let raw = &info.pvi_cdir.vip_path;
    // SAFETY: `vip_path` is one contiguous MAXPATHLEN byte array, split only for old rustc support.
    let bytes = unsafe {
        std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), std::mem::size_of_val(raw))
    };
    let path = CStr::from_bytes_until_nul(bytes).ok()?;
    let path = std::ffi::OsStr::from_bytes(path.to_bytes());
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// The plain program name, as `ps -o comm` shows it: argv[0]'s basename, so a symlinked install reads
/// `claude` rather than its versioned target. Falls back to the executable's path when argv is unreadable.
#[cfg(target_os = "macos")]
pub(super) fn process_name(pid: u32) -> Option<String> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    procargs(pid)
        .and_then(|buf| name_from_procargs(&buf))
        .or_else(|| executable_name(pid))
}

/// The raw `KERN_PROCARGS2` buffer of `pid`.
#[cfg(target_os = "macos")]
fn procargs(pid: libc::pid_t) -> Option<Vec<u8>> {
    let mut argmax: libc::c_int = 0;
    let mut size = std::mem::size_of::<libc::c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    // SAFETY: `argmax` is a writable c_int and `size` holds its size.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&raw mut argmax).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    let mut buf = vec![0u8; usize::try_from(argmax).ok()?];
    let mut size = buf.len();
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // SAFETY: `buf` holds `size` writable bytes; the kernel writes back how many it filled.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    buf.truncate(size);
    Some(buf)
}

/// Basename of the resolved executable path (symlinks followed).
#[cfg(target_os = "macos")]
fn executable_name(pid: libc::pid_t) -> Option<String> {
    let mut buf = vec![0u8; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
    let capacity = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` holds `capacity` writable bytes.
    let written = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), capacity) };
    let written = usize::try_from(written).ok().filter(|&n| n > 0)?;
    buf.truncate(written);
    basename(&buf)
}

/// argv[0]'s basename from a `KERN_PROCARGS2` buffer: `argc`, the exec path, nul padding, then argv.
/// Pure, so the layout is testable without a process; anything short or malformed is `None`.
#[cfg(any(target_os = "macos", test))]
fn name_from_procargs(buf: &[u8]) -> Option<String> {
    let (argc, rest) = buf.split_first_chunk::<4>()?;
    if i32::from_ne_bytes(*argc) < 1 {
        return None;
    }
    let exec_end = rest.iter().position(|&b| b == 0)?;
    let rest = &rest[exec_end..];
    let argv0_start = rest.iter().position(|&b| b != 0)?;
    let rest = &rest[argv0_start..];
    let argv0 = &rest[..rest.iter().position(|&b| b == 0)?];
    basename(argv0)
}

/// Every process the kernel lists, read once; a process that vanishes mid-read is left out.
#[cfg(target_os = "macos")]
pub(super) fn process_table() -> Vec<ProcessEntry> {
    // SAFETY: a null buffer asks only for the number of pids.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return vec![];
    };
    // Headroom for processes started between the two calls.
    let mut pids = vec![0 as libc::pid_t; count + 64];
    let Ok(bytes) = libc::c_int::try_from(pids.len() * std::mem::size_of::<libc::pid_t>()) else {
        return vec![];
    };
    // SAFETY: `pids` holds `bytes` writable bytes; the kernel returns how many pids it wrote.
    let written = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let Ok(written) = usize::try_from(written) else {
        return vec![];
    };
    pids.truncate(written.min(pids.len()));
    pids.into_iter()
        .filter(|&pid| pid > 0)
        .filter_map(process_entry)
        .collect()
}

#[cfg(target_os = "macos")]
fn process_entry(pid: libc::pid_t) -> Option<ProcessEntry> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = libc::c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: the buffer is a zeroed `proc_bsdinfo` of exactly `size` bytes.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // SAFETY: the kernel filled all `size` bytes.
    let info = unsafe { info.assume_init() };
    Some(ProcessEntry {
        pid: u32::try_from(pid).ok()?,
        ppid: info.pbi_ppid,
        pgid: info.pbi_pgid,
        began: 0,
    })
}

/// Physical memory footprint of `pid` in bytes, as Activity Monitor's "Memory" column counts it.
#[cfg(target_os = "macos")]
pub(super) fn phys_footprint(pid: u32) -> Option<u64> {
    let pid = libc::pid_t::try_from(pid).ok()?;
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: the buffer is a zeroed `rusage_info_v2`, the struct `RUSAGE_INFO_V2` fills.
    let read =
        unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, usage.as_mut_ptr().cast()) };
    // SAFETY: on success the kernel filled the struct.
    (read == 0).then(|| unsafe { usage.assume_init() }.ri_phys_footprint)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `argc`, the exec path, its nul padding, then argv; as `KERN_PROCARGS2` lays them out.
    fn procargs(exec: &str, argv: &[&str]) -> Vec<u8> {
        let mut buf = i32::try_from(argv.len()).unwrap().to_ne_bytes().to_vec();
        buf.extend_from_slice(exec.as_bytes());
        buf.extend_from_slice(&[0, 0, 0]);
        for arg in argv {
            buf.extend_from_slice(arg.as_bytes());
            buf.push(0);
        }
        buf
    }

    #[test]
    fn the_name_is_argv0s_basename_never_the_exec_path_or_the_args() {
        let buf = procargs(
            "/u/.local/share/claude/versions/2.1.346",
            &["/u/.local/bin/claude", "--resume"],
        );
        assert_eq!(name_from_procargs(&buf).as_deref(), Some("claude"));
        assert_eq!(
            name_from_procargs(&procargs("/bin/sleep", &["sleep", "30"])).as_deref(),
            Some("sleep")
        );
    }

    #[test]
    fn a_truncated_or_empty_buffer_has_no_name() {
        let full = procargs("/bin/sleep", &["sleep"]);
        let cut = [
            &[][..],
            &full[..3],
            &full[..full.len() - 7],
            &full[..full.len() - 1],
        ];
        assert_eq!(
            cut.iter()
                .filter(|buf| name_from_procargs(buf).is_none())
                .count(),
            4
        );
    }

    #[test]
    fn with_no_arguments_the_environment_is_not_taken_for_a_name() {
        let mut buf = procargs("/bin/sleep", &[]);
        buf.extend_from_slice(b"PATH=/bin\0");
        assert_eq!(name_from_procargs(&buf), None);
    }
}
