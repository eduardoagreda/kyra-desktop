//! Adapter over `kyra_os::console`, which holds every call to the system.

use super::ChildEnv;
use anyhow::{bail, Context, Result};
use kyra_os::console::{Command, Console};
use kyra_protocol::SpawnSpec;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct PtyProcess {
    console: Console,
    reaped: AtomicBool,
}

impl PtyProcess {
    /// Starts `spec.command` on a fresh console; `env` shapes what it inherits around `spec.env`.
    pub fn spawn(spec: &SpawnSpec, env: &ChildEnv) -> Result<Self> {
        let (program, args) = spec
            .command
            .split_first()
            .context("spawn command is empty")?;
        // In this order: of two with a name, whatever its capitals, the later one is what the child sees.
        let set: Vec<(&str, &str)> = env
            .defaults
            .iter()
            .copied()
            .chain(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .chain(env.forced.iter().copied())
            .collect();
        let console = Console::spawn(&Command {
            program,
            args,
            cwd: &spec.cwd,
            unset: env.unset,
            env: &set,
            cols: spec.cols,
            rows: spec.rows,
        })
        .with_context(|| format!("spawn {program}"))?;
        Ok(Self {
            console,
            reaped: AtomicBool::new(false),
        })
    }

    /// Hand this out once; later calls fail. It ends when the shell does.
    pub fn reader(&self) -> Result<Box<dyn Read + Send>> {
        Ok(Box::new(self.console.reader()?))
    }

    /// Hand this out once; later calls fail.
    pub fn writer(&self) -> Result<Box<dyn Write + Send>> {
        Ok(Box::new(self.console.writer()?))
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        Ok(self.console.resize(cols, rows)?)
    }

    /// Closes the console, which its programs hear; they may take their time.
    pub fn kill(&self) -> Result<()> {
        if self.has_exited() {
            bail!("child already exited");
        }
        self.console.close();
        Ok(())
    }

    /// Ends the shell; a no-op once it is gone.
    pub fn kill_hard(&self) -> Result<()> {
        if self.has_exited() {
            return Ok(());
        }
        self.console.end().context("end child")
    }

    pub fn pid(&self) -> Option<u32> {
        Some(self.console.pid())
    }

    /// Windows has no program in front of a terminal: what runs in a lane is told from `members`.
    pub fn foreground_pid(&self) -> Option<u32> {
        None
    }

    /// The numbers of the shell and of everything it started that still runs.
    pub fn members(&self) -> Vec<u32> {
        self.console.members()
    }

    pub fn has_exited(&self) -> bool {
        self.reaped.load(Ordering::SeqCst)
    }

    /// Blocks until the child exits.
    pub fn wait(&self) -> Result<Option<i32>> {
        let code = self.console.wait().context("wait for child")?;
        self.reaped.store(true, Ordering::SeqCst);
        // Windows writes its own endings, such as that of a closed console, with the highest bit set.
        Ok(Some(code as i32))
    }
}

/// True for the error a reader sees when the console's end of the pipe is gone.
pub fn is_pty_closed(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::BrokenPipe
}
