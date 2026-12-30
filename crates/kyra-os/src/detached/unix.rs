//! A session of its own, and every descriptor past the three of `stdio` closed for the program.

use crate::{failed, private};
use std::ffi::OsStr;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

pub(super) type Program = Child;

/// The highest descriptor the started program is cleared of; past it a caller would have to try hard.
const MAX_INHERITED_FD: libc::c_long = 4096;

pub(super) fn start(
    program: &Path,
    args: &[&str],
    env: &[(&str, &OsStr)],
    log: &Path,
) -> io::Result<Program> {
    let log = private::open_append(log).map_err(failed("open"))?;
    let log_err = log.try_clone().map_err(failed("clone"))?;
    let mut command = Command::new(program);
    command
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err);
    // Whatever the caller inherited or had open (someone's pipe, say) must not live on in the program: whoever
    // waits for that pipe's end would wait for as long as the program runs.
    // SAFETY: `sysconf` before the fork; only the async-signal-safe `setsid` and `fcntl` run between fork and exec.
    let open_max = match unsafe { libc::sysconf(libc::_SC_OPEN_MAX) } {
        n if n > 0 => n.min(MAX_INHERITED_FD) as libc::c_int,
        _ => MAX_INHERITED_FD as libc::c_int,
    };
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            for fd in 3..open_max {
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            Ok(())
        });
    }
    command.spawn().map_err(failed("start"))
}

pub(super) fn wait(program: &mut Program) -> io::Result<()> {
    program.wait().map(drop)
}
