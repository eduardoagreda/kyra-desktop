//! A group of its own for the program, its three pipes served at once, and the group killed at the end.

use super::{Captured, Limits};
use crate::pid::signalable;
use anyhow::{bail, Context, Result};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{ChildStderr, Command, Stdio};
use std::time::{Duration, Instant};

/// Reads a pipe so its writer never stalls, and keeps the last `keep` bytes.
pub(super) struct Tail {
    /// `None` once it ended.
    pipe: Option<ChildStderr>,
    bytes: Vec<u8>,
    keep: usize,
}

impl Tail {
    fn fd(&self) -> RawFd {
        self.pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd)
    }

    /// The end of what it printed on stderr. Everyone who could hold that pipe is gone, unless one left the group:
    /// it is not waited for long.
    pub(super) fn end(&mut self) -> &[u8] {
        let deadline = Instant::now() + Duration::from_millis(200);
        while self.pipe.is_some() && Instant::now() < deadline {
            let _ = wait_for_any(&[(self.fd(), libc::POLLIN)], Duration::from_millis(10));
            self.read();
        }
        &self.bytes
    }

    /// Takes what is there now, at most one chunk.
    fn read(&mut self) {
        if read_some(&mut self.pipe, &mut self.bytes).is_err() {
            self.pipe = None;
        }
        let extra = self.bytes.len().saturating_sub(self.keep);
        self.bytes.drain(..extra);
    }
}

pub(super) fn capture(
    command: &mut Command,
    what: &str,
    stdin: &[u8],
    limits: Limits,
) -> Result<Captured> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not start {what}"))?;
    let Limits {
        output: limit,
        errors: keep,
        time,
    } = limits;
    let deadline = Instant::now() + time;
    let mut input = child.stdin.take();
    let mut output = child.stdout.take();
    let mut errors = Tail {
        pipe: child.stderr.take(),
        bytes: Vec::new(),
        keep,
    };
    let mut head = Vec::new();
    // All three pipes are served while the child runs, so none can fill up and stall it.
    let mut serve = || -> io::Result<bool> {
        let mut unsent = stdin;
        for fd in [fd_of(&input), fd_of(&output), errors.fd()] {
            never_block(fd)?;
        }
        loop {
            if unsent.is_empty() {
                input = None;
            }
            if head.len() > limit || (output.is_none() && has_exited(child.id())?) {
                return Ok(true);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // It still runs, or it exited and a helper holds its output.
                return Ok(false);
            }
            // With its output closed only its exit is missing, and no pipe tells that.
            let pause = if output.is_some() {
                left
            } else {
                left.min(Duration::from_millis(1))
            };
            let pipes = [
                (fd_of(&input), libc::POLLOUT),
                (fd_of(&output), libc::POLLIN),
                (errors.fd(), libc::POLLIN),
            ];
            let [writable, readable, failing] = wait_for_any(&pipes, pause)?;
            if let (true, Some(pipe)) = (writable, &mut input) {
                match pipe.write(unsent) {
                    Ok(sent) => unsent = &unsent[sent..],
                    Err(error) if is_not_ready(&error) => {}
                    // The child may exit without reading everything; that is its answer, not an error.
                    Err(_) => unsent = &[],
                }
            }
            if readable {
                read_some(&mut output, &mut head)?;
            }
            if failing {
                errors.read();
            }
        }
    };
    let ended = serve();
    if let Some(group) = signalable(child.id()) {
        // SAFETY: the child leads this group (`process_group(0)`) and has not been collected (`has_exited` only
        // looks), so its pid still names the group and nothing else. An empty group is a harmless error.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    let status = child.wait();
    if !ended.with_context(|| format!("could not read {what}"))? {
        bail!("{what} timed out after {} ms", time.as_millis());
    }
    let cut = head.len() > limit;
    head.truncate(limit);
    Ok(Captured {
        stdout: head,
        cut,
        status: status.with_context(|| format!("could not wait for {what}"))?,
        errors,
    })
}

fn fd_of(pipe: &Option<impl AsRawFd>) -> RawFd {
    pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd)
}

/// Adds to `bytes` what `pipe` has now, at most one chunk; a pipe that ended becomes `None`.
fn read_some(pipe: &mut Option<impl Read>, bytes: &mut Vec<u8>) -> io::Result<()> {
    let mut chunk = [0; 64 * 1024];
    match pipe.as_mut().map(|pipe| pipe.read(&mut chunk)) {
        Some(Ok(0)) => *pipe = None,
        Some(Ok(read)) => bytes.extend_from_slice(&chunk[..read]),
        Some(Err(error)) if !is_not_ready(&error) => return Err(error),
        _ => {}
    }
    Ok(())
}

fn is_not_ready(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
    )
}

fn never_block(fd: RawFd) -> io::Result<()> {
    // SAFETY: both calls only read and set the flags of a descriptor this process owns.
    let set = unsafe {
        libc::fcntl(
            fd,
            libc::F_SETFL,
            libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK,
        )
    };
    if set == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Which of `pipes` (a descriptor, or -1 for none, and what it is waited for) have something to tell, after `pause` at
/// most.
fn wait_for_any<const N: usize>(
    pipes: &[(RawFd, libc::c_short); N],
    pause: Duration,
) -> io::Result<[bool; N]> {
    let mut polled = pipes.map(|(fd, events)| libc::pollfd {
        fd,
        events,
        revents: 0,
    });
    // Rounded up, or the last millisecond would be spent in a loop.
    let pause = libc::c_int::try_from(pause.as_millis() + 1).unwrap_or(libc::c_int::MAX);
    // SAFETY: `polled` is an array of N valid entries that outlives the call; a negative descriptor is skipped.
    if unsafe { libc::poll(polled.as_mut_ptr(), N as libc::nfds_t, pause) } == -1 {
        let error = io::Error::last_os_error();
        if !is_not_ready(&error) {
            return Err(error);
        }
    }
    Ok(polled.map(|entry| entry.revents != 0))
}

/// Has the child `pid` exited? It is not collected.
fn has_exited(pid: u32) -> io::Result<bool> {
    // SAFETY: an all-zero `siginfo_t` is a valid value, and the call only writes to it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` outlives the call and `pid` is a child of this process that nobody has collected.
    if unsafe { libc::waitid(libc::P_PID, pid, &mut info, options) } != 0 {
        let error = io::Error::last_os_error();
        return if is_not_ready(&error) {
            Ok(false)
        } else {
            Err(error)
        };
    }
    // SAFETY: `waitid` filled `info` for a child, or left it all zero.
    Ok(unsafe { info.si_pid() } != 0)
}
