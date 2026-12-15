//! One live session: a PTY process, its scrollback and its callbacks.

use super::agent;
use super::scrollback::Scrollback;
use crate::place::{self, ProcessEntry};
use crate::pty::{is_pty_closed, ChildEnv, PtyProcess};
use anyhow::{Context, Result};
use kyra_protocol::{AgentInfo, Bytes, Message, SessionId, SessionInfo, SessionStatus, SpawnSpec};
use std::io::{self, Read, Write};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

const READ_CHUNK: usize = 8192;
/// How long a child gets to honour SIGHUP before it is SIGKILLed.
const KILL_GRACE: Duration = Duration::from_millis(500);
/// Messages a subscriber may lag behind before it is dropped (about 8 MiB at the read size).
const SUBSCRIBER_BUFFER: usize = 1024;
/// How long an exit waits for the reader to drain; a grandchild holding the PTY open must not block it forever.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

/// Identity of the terminal the daemon was launched from: a shell that sees it resumes that terminal's
/// saved session (zsh's "Restored session"), and tools would take Kyra for iTerm2 or Terminal.app.
const FOREIGN_TERMINAL_VARS: [&str; 5] = [
    "TERM_SESSION_ID",
    "ITERM_SESSION_ID",
    "__CFBundleIdentifier",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
];

pub type OnOutput = Box<dyn Fn(&[u8]) + Send>;
pub type OnExit = Box<dyn Fn(Option<i32>) + Send>;

pub struct Session {
    id: SessionId,
    spec: SpawnSpec,
    created_at: String,
    process: Arc<PtyProcess>,
    writer: Mutex<Box<dyn Write + Send>>,
    shared: Arc<Mutex<Shared>>,
    /// Name of the agent `stop_agent` ended, until it is cleared or an agent is in front again.
    stopped_agent: Mutex<Option<String>>,
}

/// State touched by the reader, the waiter and `attach`; one lock keeps replay and live stream gap-free.
struct Shared {
    scrollback: Scrollback,
    status: SessionStatus,
    subscribers: Vec<Subscriber>,
    next_token: u64,
}

struct Subscriber {
    token: u64,
    tx: SyncSender<Message>,
}

/// A consistent view for a new client: the scrollback so far and every later message.
pub struct Attachment {
    pub replay: Vec<u8>,
    pub live: Receiver<Message>,
    /// Identifies this subscription for `Session::detach`.
    pub token: u64,
}

impl Session {
    pub fn spawn(
        id: SessionId,
        spec: SpawnSpec,
        on_output: OnOutput,
        on_exit: OnExit,
    ) -> Result<Session> {
        let env = ChildEnv {
            unset: &FOREIGN_TERMINAL_VARS,
            defaults: &[
                ("TERM_PROGRAM", "Kyra"),
                ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
            ],
            forced: &[("KYRA_SESSION_ID", &id)],
        };
        let process = Arc::new(PtyProcess::spawn(&spec, &env)?);
        let reader = process.reader()?;
        let writer = process.writer()?;
        let shared = Arc::new(Mutex::new(Shared {
            scrollback: Scrollback::default(),
            status: SessionStatus::Running,
            subscribers: Vec::new(),
            next_token: 0,
        }));
        let created_at = OffsetDateTime::now_utc()
            .format(&Rfc3339)
            .context("format created_at")?;

        let (drained_tx, drained_rx) = channel();
        spawn_reader(
            id.clone(),
            reader,
            Arc::clone(&shared),
            on_output,
            drained_tx,
        );
        spawn_waiter(
            id.clone(),
            Arc::clone(&process),
            Arc::clone(&shared),
            drained_rx,
            on_exit,
        );

        Ok(Session {
            id,
            spec,
            created_at,
            process,
            writer: Mutex::new(writer),
            shared,
            stopped_agent: Mutex::new(None),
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
                crate::daemon_log!("session {id}: {error:#}");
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
            status: relock(&self.shared).status.clone(),
            live_cwd: None,
            foreground: None,
            git: None,
            stopped_agent: relock(&self.stopped_agent).clone(),
        }
    }

    /// `info` plus where the session is now: live folder, foreground program and git place.
    /// Read fresh on every call; an exited session, or anything unreadable, leaves those fields `None`.
    /// An agent back in front clears `stopped_agent`; the flag says whether this call cleared it.
    pub fn located_info(&self) -> (SessionInfo, bool) {
        let mut info = self.info();
        let Some((shell, front)) = self.live_front() else {
            return (info, false);
        };
        info.live_cwd = front
            .and_then(place::process_cwd)
            .or_else(|| place::process_cwd(shell));
        info.foreground = front.and_then(place::process_name);
        info.git = info
            .live_cwd
            .as_deref()
            .and_then(place::git_place)
            .map(Box::new);
        let cleared =
            info.foreground.as_deref().is_some_and(agent::is_agent) && self.clear_stopped_agent();
        if cleared {
            info.stopped_agent = None;
        }
        (info, cleared)
    }

    /// The shell's pid and the foreground leader when it is not the shell; `None` once the session ended.
    fn live_front(&self) -> Option<(libc::pid_t, Option<libc::pid_t>)> {
        // `has_exited` is set at reap, before `status` changes: the pid may already be someone else's.
        if relock(&self.shared).status != SessionStatus::Running || self.process.has_exited() {
            return None;
        }
        let shell = self.process.pid()?;
        Some((
            shell,
            self.process.foreground_pid().filter(|&pid| pid != shell),
        ))
    }

    /// The agent in front of the shell, as its name and table entry.
    fn front_agent(&self, table: &[ProcessEntry]) -> Option<(String, ProcessEntry, ProcessEntry)> {
        let (shell, front) = self.live_front()?;
        let front = front?;
        let name = place::process_name(front).filter(|name| agent::is_agent(name))?;
        let find = |pid| table.iter().copied().find(|e| e.pid == pid);
        let shell = find(shell).unwrap_or(ProcessEntry {
            pid: shell,
            ppid: 0,
            pgid: shell,
        });
        Some((name, find(front)?, shell))
    }

    /// The agent in front with the memory its whole process tree uses, read from `table`.
    pub fn agent_info(&self, table: &[ProcessEntry]) -> Option<AgentInfo> {
        let (name, leader, _) = self.front_agent(table)?;
        Some(AgentInfo {
            session_id: self.id.clone(),
            name,
            footprint_kib: agent::footprint_kib(table, leader.pid),
        })
    }

    /// Stops the agent in front and every process it started, never the shell; blocks up to
    /// `agent::STOP_GRACE` plus a settle time. `None` when no agent is in front.
    pub fn stop_agent(&self) -> Option<String> {
        let table = place::process_table();
        let (name, leader, shell) = self.front_agent(&table)?;
        let plan = agent::plan_stop(&table, leader, shell)?;
        agent::execute(&plan);
        *relock(&self.stopped_agent) = Some(name.clone());
        Some(name)
    }

    /// True when there was a mark to clear.
    pub fn clear_stopped_agent(&self) -> bool {
        relock(&self.stopped_agent).take().is_some()
    }

    pub fn scrollback(&self) -> Vec<u8> {
        relock(&self.shared).scrollback.snapshot()
    }

    /// Scrollback so far plus a stream of every later `Output`, then `Exited`; no byte lost or repeated.
    /// A subscriber that lags more than `SUBSCRIBER_BUFFER` messages is dropped: its stream ends without `Exited`.
    pub fn attach(&self) -> Attachment {
        let (tx, live) = sync_channel(SUBSCRIBER_BUFFER);
        let mut shared = relock(&self.shared);
        let token = shared.next_token;
        shared.next_token += 1;
        let replay = shared.scrollback.snapshot();
        match shared.status {
            SessionStatus::Running => shared.subscribers.push(Subscriber { token, tx }),
            SessionStatus::Exited { code } => {
                let _ = tx.send(Message::Exited {
                    id: self.id.clone(),
                    code,
                });
            }
        }
        Attachment {
            replay,
            live,
            token,
        }
    }

    /// Ends a subscription; its `live` stream then closes. Unknown tokens are ignored.
    pub fn detach(&self, token: u64) {
        relock(&self.shared)
            .subscribers
            .retain(|s| s.token != token);
    }

    pub fn subscriber_count(&self) -> usize {
        relock(&self.shared).subscribers.len()
    }
}

fn spawn_reader(
    id: SessionId,
    mut reader: Box<dyn Read + Send>,
    shared: Arc<Mutex<Shared>>,
    on_output: OnOutput,
    drained: Sender<()>,
) {
    thread::spawn(move || {
        let mut buf = [0u8; READ_CHUNK];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    publish(&id, &shared, &buf[..n]);
                    on_output(&buf[..n]);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if is_pty_closed(&error) => break,
                Err(error) => {
                    crate::daemon_log!("session {id}: pty read failed: {error}");
                    break;
                }
            }
        }
        drop(drained);
    });
}

/// Appends to the scrollback and fans out under one lock; channel sends never block.
fn publish(id: &SessionId, shared: &Mutex<Shared>, data: &[u8]) {
    let mut shared = relock(shared);
    shared.scrollback.push(data);
    shared.subscribers.retain(|sub| {
        let message = Message::Output {
            id: id.clone(),
            data: Bytes(data.to_vec()),
        };
        match sub.tx.try_send(message) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                crate::daemon_log!("session {id}: dropping a subscriber that stopped reading");
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    });
}

/// Reports the exit only after the reader finished (or `DRAIN_TIMEOUT`), so `Exited` follows all output.
fn spawn_waiter(
    id: SessionId,
    process: Arc<PtyProcess>,
    shared: Arc<Mutex<Shared>>,
    drained: Receiver<()>,
    on_exit: OnExit,
) {
    thread::spawn(move || {
        let code = process.wait().unwrap_or_else(|error| {
            crate::daemon_log!("session {id}: {error:#}");
            None
        });
        // The reader never sends: it signals completion by dropping its sender.
        let _ = drained.recv_timeout(DRAIN_TIMEOUT);
        {
            let mut shared = relock(&shared);
            shared.status = SessionStatus::Exited { code };
            for sub in shared.subscribers.drain(..) {
                let _ = sub.tx.try_send(Message::Exited {
                    id: id.clone(),
                    code,
                });
            }
        }
        on_exit(code);
    });
}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
