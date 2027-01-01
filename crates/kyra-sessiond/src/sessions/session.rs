//! One live session: a PTY process, its scrollback and its callbacks.

use super::agent;
use super::scrollback::Scrollback;
use super::status::{StatusTracker, ANSWER};
use crate::place::{self, ProcessEntry};
use crate::pty::{is_pty_closed, ChildEnv, PtyProcess, PtyWriter};
use anyhow::{Context, Result};
use kyra_protocol::{
    is_shell, AgentInfo, Bytes, Message, SessionId, SessionInfo, SessionStatus, SpawnSpec,
};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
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
/// The least time between two answers to a status query. A terminal that echoes the answer as it is asks again with it.
const ANSWER_GAP: Duration = Duration::from_millis(100);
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

/// Who sent a status: a number and when its process began, since Windows soon gives a number again.
type Owner = (u32, u64);

pub struct Session {
    id: SessionId,
    spec: SpawnSpec,
    created_at: String,
    process: Arc<PtyProcess>,
    writer: PtyWriter,
    shared: Arc<Mutex<Shared>>,
    status: Arc<Mutex<StatusTracker<Owner>>>,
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
        let writer: PtyWriter = Arc::new(Mutex::new(process.writer()?));
        let status = Arc::new(Mutex::new(StatusTracker::default()));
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
            listen(&id, &process, &writer, &status, on_output),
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
            writer,
            shared,
            status,
        })
    }

    pub fn write_input(&self, data: &[u8]) -> io::Result<()> {
        write(&self.writer, data)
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
            agent: None,
            title: self.spec.title.clone(),
        }
    }

    /// `info` plus where the session is now: live folder, foreground program and git place.
    /// Read fresh on every call; an exited session, or anything unreadable, leaves those fields `None`.
    pub fn located_info(&self) -> SessionInfo {
        let mut info = self.info();
        let rows = self.process.rows(&[]);
        let Some((shell, foreground)) = self.live_front(&rows) else {
            return info;
        };
        let front = foreground.map(|(pid, _)| pid).filter(|&pid| pid != shell);
        info.live_cwd = self.process.folder(front, shell);
        // A lane opened for a program has it where the shell would be.
        let front = front.or(Some(shell));
        info.foreground = front
            .and_then(|pid| self.process.program_name(pid))
            .and_then(|name| {
                if front != Some(shell) || !is_shell(&name) {
                    return Some(name);
                }
                // The shell that reads a script the lane was opened for is not one that waits for the person.
                let command = self.spec.command.first()?;
                let script = command.rsplit('/').next().filter(|_| !is_shell(command))?;
                Some(script.to_owned())
            });
        // A program caught while it dies has no name any more, and its last words no longer hold.
        let began = foreground.map_or(0, |(_, began)| began);
        let named = front
            .filter(|_| info.foreground.is_some())
            .map(|pid| (pid, began));
        info.agent = relock(&self.status).status(named);
        info.git = info
            .live_cwd
            .as_deref()
            .and_then(place::git_place)
            .map(Box::new);
        info
    }

    pub fn see(&self, change: u64) {
        relock(&self.status).see(change);
    }

    /// The shell's pid and what leads the foreground, which is the shell itself at its prompt; `None` once the session
    /// ended. `rows` is from [`PtyProcess::rows`].
    fn live_front(&self, rows: &[ProcessEntry]) -> Option<(u32, Option<Owner>)> {
        // `has_exited` is set at reap, before `status` changes: the pid may already be someone else's.
        if relock(&self.shared).status != SessionStatus::Running || self.process.has_exited() {
            return None;
        }
        let shell = self.process.pid()?;
        Some((shell, self.process.front_in(rows)))
    }

    /// The agent in front of the shell, as its name and table entry.
    fn front_agent(&self, rows: &[ProcessEntry]) -> Option<(String, ProcessEntry, ProcessEntry)> {
        let (shell, foreground) = self.live_front(rows)?;
        let (front, _) = foreground.filter(|&(pid, _)| pid != shell)?;
        let name = self
            .process
            .program_name(front)
            .filter(|name| agent::is_agent(name))?;
        let find = |pid| rows.iter().copied().find(|e| e.pid == pid);
        let shell = find(shell).unwrap_or(ProcessEntry {
            pid: shell,
            ppid: 0,
            pgid: shell,
            began: 0,
        });
        Some((name, find(front)?, shell))
    }

    /// The agent in front with the memory it and its processes use, read from `table`.
    pub fn agent_info(&self, table: &[ProcessEntry]) -> Option<AgentInfo> {
        let rows = self.process.rows(table);
        let (name, leader, _) = self.front_agent(&rows)?;
        Some(AgentInfo {
            session_id: self.id.clone(),
            name,
            footprint_kib: self.process.footprint_kib(&rows, leader.pid),
        })
    }

    /// Stops the agent in front and every process it started, never the shell; blocks up to
    /// `agent::STOP_GRACE` plus a settle time. False when no agent is in front.
    pub fn stop_agent(&self) -> bool {
        let shared = crate::pty::shared_table();
        let table = self.process.rows(&shared);
        let Some((_, leader, shell)) = self.front_agent(&table) else {
            return false;
        };
        self.process
            .stop(&table, leader, shell, agent::STOP_GRACE, &|line| {
                crate::daemon_log!("{line}")
            })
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

fn write(writer: &PtyWriter, data: &[u8]) -> io::Result<()> {
    let mut writer = relock(writer);
    writer.write_all(data)?;
    writer.flush()
}

/// Reads what programs report about themselves out of the output, then hands it to `on_output`.
fn listen(
    id: &SessionId,
    process: &Arc<PtyProcess>,
    writer: &PtyWriter,
    status: &Arc<Mutex<StatusTracker<Owner>>>,
    on_output: OnOutput,
) -> OnOutput {
    let (id, process) = (id.clone(), Arc::clone(process));
    let (writer, status) = (process.answers(writer), Arc::clone(status));
    let asked = Arc::new(AtomicUsize::new(0));
    Box::new(move |data| {
        if take_in(&status, data, || process.front()) {
            answer(&id, &writer, &asked);
        }
        on_output(data);
    })
}

/// Reads `data` into `status`. True when a program asked whether it is being read.
/// The system is asked who is in front only for a report, and without the lock, which whoever looks at the lane takes.
fn take_in(
    status: &Mutex<StatusTracker<Owner>>,
    data: &[u8],
    front: impl FnOnce() -> Option<Owner>,
) -> bool {
    let heard = relock(status).hear(data);
    let front = heard.has_reports().then(front).flatten();
    relock(status).take(heard, front)
}

/// Answers from its own thread: a program that is not reading its input would otherwise stop the reader,
/// and with it the output that program is waiting to write. One answer at a time, for every query before it; `asked`
/// counts those without one.
fn answer(id: &SessionId, writer: &PtyWriter, asked: &Arc<AtomicUsize>) {
    if asked.fetch_add(1, Ordering::SeqCst) > 0 {
        return;
    }
    let (id, writer, asked) = (id.clone(), Arc::clone(writer), Arc::clone(asked));
    thread::spawn(move || loop {
        let answered = asked.load(Ordering::SeqCst);
        if let Err(error) = write(&writer, ANSWER) {
            crate::daemon_log!("session {id}: cannot answer a status query: {error}");
        }
        thread::sleep(ANSWER_GAP);
        if asked.fetch_sub(answered, Ordering::SeqCst) == answered {
            break;
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Keeps what is written, and asks again with each write when it has `echo`.
    struct Terminal {
        written: Arc<Mutex<Vec<u8>>>,
        echo: Option<Box<dyn Fn() + Send>>,
    }

    impl Write for Terminal {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            relock(&self.written).extend_from_slice(data);
            if let Some(echo) = &self.echo {
                echo();
            }
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn terminal(echo: Option<Box<dyn Fn() + Send>>) -> (PtyWriter, Arc<Mutex<Vec<u8>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let terminal = Terminal {
            written: Arc::clone(&written),
            echo,
        };
        (Arc::new(Mutex::new(Box::new(terminal))), written)
    }

    fn answers(written: &Mutex<Vec<u8>>) -> usize {
        relock(written).len() / ANSWER.len()
    }

    #[test]
    fn the_status_can_be_read_while_the_system_is_asked_who_is_in_front() {
        let status = Mutex::new(StatusTracker::default());
        let free = std::cell::Cell::new(false);
        take_in(&status, b"\x1b]7501;state=working\x07", || {
            free.set(status.try_lock().is_ok());
            Some((7, 0))
        });
        assert!(free.get());
    }

    #[test]
    fn a_query_that_comes_while_another_is_answered_gets_its_own_answer() {
        let (writer, written) = terminal(None);
        let asked = Arc::new(AtomicUsize::new(0));
        answer(&"s".into(), &writer, &asked);
        while answers(&written) == 0 {
            thread::yield_now();
        }
        answer(&"s".into(), &writer, &asked);
        while asked.load(Ordering::SeqCst) > 0 {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(answers(&written), 2);
    }

    #[test]
    fn a_terminal_that_echoes_the_answer_is_not_answered_without_rest() {
        let asked = Arc::new(AtomicUsize::new(0));
        let again = Arc::clone(&asked);
        let echo = move || {
            again.fetch_add(1, Ordering::SeqCst);
        };
        let (writer, written) = terminal(Some(Box::new(echo)));
        let started = std::time::Instant::now();
        answer(&"s".into(), &writer, &asked);
        thread::sleep(ANSWER_GAP * 3);
        let most = started.elapsed().as_millis() / ANSWER_GAP.as_millis() + 1;
        let count = answers(&written) as u128;
        assert!((2..=most).contains(&count), "{count} answers");
    }
}
