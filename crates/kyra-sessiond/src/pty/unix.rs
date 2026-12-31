//! Adapter over portable-pty: nothing but this module touches it.

use super::{ChildEnv, PtyWriter};
use anyhow::{bail, Context, Result};
use kyra_os::processes::{
    descendants, phys_footprint, process_cwd, process_name, process_table, ProcessEntry,
};
use kyra_os::stop;
use kyra_protocol::SpawnSpec;
use portable_pty::{
    native_pty_system, Child, ChildKiller, CommandBuilder, ExitStatus, MasterPty, PtySize,
};
use std::borrow::Cow;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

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
        kyra_os::stop::kill_hard(pid).context("SIGKILL child")
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Leader of the terminal's foreground process group (the shell itself while it waits at a prompt). The terminal
    /// says it, so when it began is not asked.
    pub fn front(&self) -> Option<(u32, u64)> {
        foreground_pid(lock(&self.master).as_ref()).map(|pid| (pid, 0))
    }

    /// [`Self::front`], with the table at hand, which this system does not need.
    pub fn front_in(&self, _rows: &[ProcessEntry]) -> Option<(u32, u64)> {
        self.front()
    }

    /// The part of `shared`, from [`shared_table`], that this lane is looked up in: all of it.
    pub fn rows<'a>(&self, shared: &'a [ProcessEntry]) -> Cow<'a, [ProcessEntry]> {
        Cow::Borrowed(shared)
    }

    /// The name of the program `pid`, as an agent is recognized and a lane names what is in front.
    pub fn program_name(&self, pid: u32) -> Option<String> {
        process_name(pid)
    }

    /// The folder of the lane whose shell is `shell`, with `front` in front of it.
    pub fn folder(&self, front: Option<u32>, shell: u32) -> Option<PathBuf> {
        front.and_then(process_cwd).or_else(|| process_cwd(shell))
    }

    /// Summed physical footprint of `leader` and its descendants, in KiB; unreadable processes are skipped.
    pub fn footprint_kib(&self, table: &[ProcessEntry], leader: u32) -> u64 {
        std::iter::once(leader)
            .chain(descendants(table, leader).iter().map(|e| e.pid))
            .filter_map(phys_footprint)
            .sum::<u64>()
            / 1024
    }

    /// Stops `leader` and everything it started, never `shell`; false when that cannot be done.
    pub fn stop(
        &self,
        table: &[ProcessEntry],
        leader: ProcessEntry,
        shell: ProcessEntry,
        grace: Duration,
        tell: &dyn Fn(String),
    ) -> bool {
        let Some(plan) = stop::plan(table, leader, shell) else {
            return false;
        };
        stop::end(&plan, grace, tell);
        true
    }

    /// Where the service writes its own answers to the program.
    pub fn answers(&self, writer: &PtyWriter) -> PtyWriter {
        Arc::clone(writer)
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

/// What is read once for all the lanes looked at together.
pub fn shared_table() -> Vec<ProcessEntry> {
    process_table()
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

/// Leader of the terminal's foreground process group.
fn foreground_pid(master: &(dyn MasterPty + Send)) -> Option<u32> {
    u32::try_from(master.process_group_leader()?).ok()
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn a_failed_wait_leaves_the_child_killable() {
        let interrupted = io::Error::from_raw_os_error(libc::EINTR);
        assert!(!was_reaped(&Err(interrupted)));
        // Only these two mean the pid is free to be reused by someone else.
        let no_child = io::Error::from_raw_os_error(libc::ECHILD);
        assert!(was_reaped(&Err(no_child)));
        assert!(was_reaped(&Ok(ExitStatus::with_exit_code(0))));
    }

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
    fn kill_hard_stops_a_child_that_is_still_running() {
        let process = spawn(&["sleep", "30"]);
        process.kill_hard().expect("SIGKILL");
        assert_eq!(process.wait().expect("wait"), Some(1));
    }
}
