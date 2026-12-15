//! Reads another process's working directory and executable from the kernel (macOS `libproc`).

use std::path::PathBuf;

#[cfg(target_os = "macos")]
pub fn process_cwd(pid: libc::pid_t) -> Option<PathBuf> {
    use std::ffi::CStr;
    use std::os::unix::ffi::OsStrExt;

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

/// Basename of the process's executable, e.g. `claude` for `/opt/homebrew/bin/claude`.
#[cfg(target_os = "macos")]
pub fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buf = vec![0u8; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
    let capacity = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` holds `capacity` writable bytes.
    let written = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), capacity) };
    let written = usize::try_from(written).ok().filter(|&n| n > 0)?;
    buf.truncate(written);
    let path = PathBuf::from(String::from_utf8(buf).ok()?);
    path.file_name()?.to_str().map(str::to_owned)
}

#[cfg(not(target_os = "macos"))]
pub fn process_cwd(_pid: libc::pid_t) -> Option<PathBuf> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn process_name(_pid: libc::pid_t) -> Option<String> {
    None
}
