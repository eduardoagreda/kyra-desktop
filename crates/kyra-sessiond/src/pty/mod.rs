//! Adapter over portable-pty: the only module that touches it.

use anyhow::{bail, Context, Result};
use kyra_protocol::SpawnSpec;
use portable_pty::{
    native_pty_system, Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize,
};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// How a child's environment differs from the daemon's, applied in field order around `spec.env`.
pub struct ChildEnv<'a> {
    /// Inherited variables the child must not see.
    pub unset: &'a [&'a str],
    /// Set before `spec.env`, so an explicit spec value wins.
    pub defaults: &'a [(&'a str, &'a str)],
    /// Set after `spec.env`; the spec cannot change them.
    pub forced: &'a [(&'a str, &'a str)],
}

pub struct PtyProcess {
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    pid: Option<u32>,
    reaped: AtomicBool,
}

impl PtyProcess {
    /// Starts `spec.command` on a fresh PTY; `env` shapes what it inherits around `spec.env`.
    pub fn spawn(spec: &SpawnSpec, env: &ChildEnv) -> Result<Self> {
        let (program, args) = spec
            .command
            .split_first()
            .context("spawn command is empty")?;
        let pair = native_pty_system()
            .openpty(size(spec.cols, spec.rows))
            .context("open pty")?;
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command.cwd(&spec.cwd);
        for key in env.unset {
            command.env_remove(key);
        }
        for (key, value) in env.defaults {
            command.env(key, value);
        }
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        for (key, value) in env.forced {
            command.env(key, value);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .with_context(|| format!("spawn {program}"))?;
        let killer = child.clone_killer();
        let pid = child.process_id();
        Ok(Self {
            master: Mutex::new(pair.master),
            child: Mutex::new(child),
            killer: Mutex::new(killer),
            pid,
            reaped: AtomicBool::new(false),
        })
    }

    pub fn reader(&self) -> Result<Box<dyn Read + Send>> {
        lock(&self.master).try_clone_reader()
    }

    /// Hand this out once; later calls fail.
    pub fn writer(&self) -> Result<Box<dyn Write + Send>> {
        lock(&self.master).take_writer()
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        lock(&self.master).resize(size(cols, rows))
    }

    /// Politely asks the child to hang up (SIGHUP); it may ignore this.
    pub fn kill(&self) -> Result<()> {
        if self.has_exited() {
            bail!("child already exited");
        }
        lock(&self.killer).kill().context("kill child")
    }

    /// SIGKILL; a no-op once the child is reaped. The reap-vs-signal window is a few instructions wide.
    pub fn kill_hard(&self) -> Result<()> {
        let Some(pid) = self.pid.filter(|_| !self.has_exited()) else {
            return Ok(());
        };
        let pid = libc::pid_t::try_from(pid).context("pid out of range")?;
        // SAFETY: plain syscall on a pid this process spawned and has not reaped.
        let rc = unsafe { libc::kill(pid, libc::SIGKILL) };
        sigkill_outcome(rc, io::Error::last_os_error())
    }

    pub fn pid(&self) -> Option<libc::pid_t> {
        self.pid.and_then(|pid| libc::pid_t::try_from(pid).ok())
    }

    /// Leader of the terminal's foreground process group (the shell itself while it waits at a prompt).
    pub fn foreground_pid(&self) -> Option<libc::pid_t> {
        lock(&self.master).process_group_leader()
    }

    pub fn has_exited(&self) -> bool {
        self.reaped.load(Ordering::SeqCst)
    }

    /// Blocks until the child exits; `None` when no code is available.
    pub fn wait(&self) -> Result<Option<i32>> {
        let status = lock(&self.child).wait();
        if was_reaped(&status) {
            self.reaped.store(true, Ordering::SeqCst);
        }
        let status = status.context("wait for child")?;
        match i32::try_from(status.exit_code()) {
            Ok(code) => Ok(Some(code)),
            Err(_) => bail!("exit code out of range"),
        }
    }
}

/// Result of a `kill(pid, SIGKILL)` call: `error` is its errno, read right after the call.
/// ESRCH means the process is already gone, which is what the caller wanted.
fn sigkill_outcome(rc: libc::c_int, error: io::Error) -> Result<()> {
    if rc != -1 || error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(());
    }
    Err(error).context("SIGKILL child")
}

/// Whether the child's pid may now belong to someone else. Only a finished wait (`Ok`) or ECHILD
/// (someone already reaped it) say so; any other error leaves the child unreaped and still ours.
fn was_reaped(wait: &io::Result<ExitStatus>) -> bool {
    match wait {
        Ok(_) => true,
        Err(error) => error.raw_os_error() == Some(libc::ECHILD),
    }
}

/// True for the errors a PTY reader sees when the child side closes (EIO on macOS/Linux).
pub fn is_pty_closed(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::EIO)
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn lock<T: ?Sized>(mutex: &Mutex<Box<T>>) -> std::sync::MutexGuard<'_, Box<T>> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn spawn(command: &[&str]) -> PtyProcess {
        let spec = SpawnSpec {
            command: command.iter().map(|s| s.to_string()).collect(),
            cwd: std::env::temp_dir(),
            env: BTreeMap::new(),
            cols: 80,
            rows: 24,
            title: None,
        };
        let env = ChildEnv {
            unset: &[],
            defaults: &[],
            forced: &[],
        };
        PtyProcess::spawn(&spec, &env).expect("spawn")
    }

    #[test]
    fn kill_hard_after_the_child_was_reaped_sends_nothing() {
        let process = spawn(&["true"]);
        process.wait().expect("wait");
        assert!(process.has_exited());
        // Without the reap guard this signals a pid that no longer exists: ESRCH.
        process.kill_hard().expect("a reaped child is left alone");
    }

    #[test]
    fn killing_a_process_that_just_ended_is_not_an_error() {
        let gone = || io::Error::from_raw_os_error(libc::ESRCH);
        let denied = || io::Error::from_raw_os_error(libc::EPERM);
        sigkill_outcome(-1, gone()).expect("ESRCH means it is already gone");
        assert!(
            sigkill_outcome(-1, denied()).is_err(),
            "EPERM is a real failure"
        );
        // A signal that went through ignores whatever errno was left behind.
        sigkill_outcome(0, denied()).expect("rc 0 is success");
    }

    #[test]
    fn a_failed_wait_leaves_the_child_killable() {
        let interrupted = io::Error::from_raw_os_error(libc::EINTR);
        assert!(!was_reaped(&Err(interrupted)));
        // Only these two mean the pid is free to be reused by someone else.
        let no_child = io::Error::from_raw_os_error(libc::ECHILD);
        assert!(was_reaped(&Err(no_child)));
        assert!(was_reaped(&Ok(ExitStatus::with_exit_code(0))));
    }

    #[test]
    fn kill_hard_stops_a_child_that_is_still_running() {
        let process = spawn(&["sleep", "30"]);
        process.kill_hard().expect("SIGKILL");
        assert_eq!(process.wait().expect("wait"), Some(1));
    }
}
