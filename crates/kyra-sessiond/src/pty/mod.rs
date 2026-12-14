//! Adapter over portable-pty: the only module that touches it.

use anyhow::{bail, Context, Result};
use kyra_protocol::SpawnSpec;
use portable_pty::{native_pty_system, Child, ChildKiller, CommandBuilder, MasterPty, PtySize};
use std::io::{Read, Write};
use std::sync::{Mutex, PoisonError};

pub struct PtyProcess {
    master: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

impl PtyProcess {
    /// Starts `spec.command` on a fresh PTY with `extra_env` on top of `spec.env`.
    pub fn spawn(spec: &SpawnSpec, extra_env: &[(&str, &str)]) -> Result<Self> {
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
        for (key, value) in &spec.env {
            command.env(key, value);
        }
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let child = pair
            .slave
            .spawn_command(command)
            .with_context(|| format!("spawn {program}"))?;
        let killer = child.clone_killer();
        Ok(Self {
            master: Mutex::new(pair.master),
            child: Mutex::new(child),
            killer: Mutex::new(killer),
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

    pub fn kill(&self) -> Result<()> {
        lock(&self.killer).kill().context("kill child")
    }

    /// Blocks until the child exits; `None` when no code is available.
    pub fn wait(&self) -> Result<Option<i32>> {
        let status = lock(&self.child).wait().context("wait for child")?;
        match i32::try_from(status.exit_code()) {
            Ok(code) => Ok(Some(code)),
            Err(_) => bail!("exit code out of range"),
        }
    }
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
