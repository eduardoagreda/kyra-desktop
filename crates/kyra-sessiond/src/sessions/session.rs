//! One live session: a PTY process, its scrollback and its callbacks.

use super::scrollback::Scrollback;
use crate::pty::PtyProcess;
use anyhow::{Context, Result};
use kyra_protocol::{SessionId, SessionInfo, SessionStatus, SpawnSpec};
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

const READ_CHUNK: usize = 8192;

pub type OnOutput = Box<dyn Fn(&[u8]) + Send>;
pub type OnExit = Box<dyn Fn(Option<i32>) + Send>;

pub struct Session {
    id: SessionId,
    spec: SpawnSpec,
    created_at: String,
    process: Arc<PtyProcess>,
    writer: Mutex<Box<dyn Write + Send>>,
    scrollback: Arc<Mutex<Scrollback>>,
    status: Arc<Mutex<SessionStatus>>,
}

impl Session {
    pub fn spawn(
        id: SessionId,
        spec: SpawnSpec,
        on_output: OnOutput,
        on_exit: OnExit,
    ) -> Result<Session> {
        let process = Arc::new(PtyProcess::spawn(&spec, &[("KYRA_SESSION_ID", &id)])?);
        let reader = process.reader()?;
        let writer = process.writer()?;
        let scrollback = Arc::new(Mutex::new(Scrollback::default()));
        let status = Arc::new(Mutex::new(SessionStatus::Running));
        let created_at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .context("format created_at")?;

        spawn_reader(reader, Arc::clone(&scrollback), on_output);
        spawn_waiter(Arc::clone(&process), Arc::clone(&status), on_exit);

        Ok(Session {
            id,
            spec,
            created_at,
            process,
            writer: Mutex::new(writer),
            scrollback,
            status,
        })
    }

    pub fn write_input(&self, data: &[u8]) -> io::Result<()> {
        let mut writer = relock(&self.writer);
        writer.write_all(data)?;
        writer.flush()
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.process.resize(cols, rows)
    }

    pub fn kill(&self) -> Result<()> {
        self.process.kill()
    }

    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            id: self.id.clone(),
            command: self.spec.command.clone(),
            cwd: self.spec.cwd.clone(),
            created_at: self.created_at.clone(),
            status: relock(&self.status).clone(),
        }
    }

    pub fn scrollback(&self) -> Vec<u8> {
        relock(&self.scrollback).snapshot()
    }
}

fn spawn_reader(
    mut reader: Box<dyn Read + Send>,
    scrollback: Arc<Mutex<Scrollback>>,
    on_output: OnOutput,
) {
    thread::spawn(move || {
        let mut buf = [0u8; READ_CHUNK];
        // EOF or EIO both mean the child side closed.
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            relock(&scrollback).push(&buf[..n]);
            on_output(&buf[..n]);
        }
    });
}

fn spawn_waiter(process: Arc<PtyProcess>, status: Arc<Mutex<SessionStatus>>, on_exit: OnExit) {
    thread::spawn(move || {
        let code = process.wait().unwrap_or(None);
        *relock(&status) = SessionStatus::Exited { code };
        on_exit(code);
    });
}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
