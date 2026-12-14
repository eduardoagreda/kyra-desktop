//! One live session: a PTY process, its scrollback and its callbacks.

use super::scrollback::Scrollback;
use crate::pty::{is_pty_closed, PtyProcess};
use anyhow::{Context, Result};
use kyra_protocol::{SessionId, SessionInfo, SessionStatus, SpawnSpec};
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

const READ_CHUNK: usize = 8192;
/// How long a child gets to honour SIGHUP before it is SIGKILLed.
const KILL_GRACE: Duration = Duration::from_millis(500);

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

        spawn_reader(id.clone(), reader, Arc::clone(&scrollback), on_output);
        spawn_waiter(
            id.clone(),
            Arc::clone(&process),
            Arc::clone(&status),
            on_exit,
        );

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

    /// SIGHUP now, SIGKILL after `KILL_GRACE` if the child is still alive. Errors once the child exited.
    pub fn kill(&self) -> Result<()> {
        self.process.kill()?;
        let process = Arc::clone(&self.process);
        let id = self.id.clone();
        thread::spawn(move || {
            thread::sleep(KILL_GRACE);
            if let Err(error) = process.kill_hard() {
                eprintln!("kyra-sessiond: session {id}: {error:#}");
            }
        });
        Ok(())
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
    id: SessionId,
    mut reader: Box<dyn Read + Send>,
    scrollback: Arc<Mutex<Scrollback>>,
    on_output: OnOutput,
) {
    thread::spawn(move || {
        let mut buf = [0u8; READ_CHUNK];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    relock(&scrollback).push(&buf[..n]);
                    on_output(&buf[..n]);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if is_pty_closed(&error) => break,
                Err(error) => {
                    eprintln!("kyra-sessiond: session {id}: pty read failed: {error}");
                    break;
                }
            }
        }
    });
}

fn spawn_waiter(
    id: SessionId,
    process: Arc<PtyProcess>,
    status: Arc<Mutex<SessionStatus>>,
    on_exit: OnExit,
) {
    thread::spawn(move || {
        let code = process.wait().unwrap_or_else(|error| {
            eprintln!("kyra-sessiond: session {id}: {error:#}");
            None
        });
        *relock(&status) = SessionStatus::Exited { code };
        on_exit(code);
    });
}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
