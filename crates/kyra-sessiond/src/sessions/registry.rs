//! Live sessions by id, plus change notifications.

use super::session::{Attachment, Session};
use crate::place;
use kyra_protocol::{AgentInfo, SessionId, SessionInfo, SessionStatus, SpawnSpec};
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub type ChangeListener = Box<dyn Fn(Vec<SessionInfo>) + Send + Sync>;
type SharedListener = Arc<dyn Fn(Vec<SessionInfo>) + Send + Sync>;

#[derive(Debug)]
pub enum RegistryError {
    UnknownSession(SessionId),
    Spawn(anyhow::Error),
    Io(io::Error),
    Kill(anyhow::Error),
    Resize(anyhow::Error),
    StillRunning(SessionId),
    /// The spec's folder is relative (clients send absolute paths), missing, or not a directory.
    BadCwd(PathBuf),
    /// No agent is in front of the session's shell, so there is nothing to stop.
    NoAgent(SessionId),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSession(id) => write!(f, "no session with id {id}"),
            Self::Spawn(e) => write!(f, "cannot start session: {e:#}"),
            Self::Io(e) => write!(f, "session I/O failed: {e}"),
            Self::Kill(e) => write!(f, "cannot kill session: {e:#}"),
            Self::Resize(e) => write!(f, "cannot resize session: {e:#}"),
            Self::StillRunning(id) => write!(f, "session {id} is still running"),
            Self::BadCwd(path) => write!(f, "Folder not found: {}", path.display()),
            Self::NoAgent(id) => write!(f, "no agent is running in session {id}"),
        }
    }
}

impl std::error::Error for RegistryError {}

pub struct Registry {
    sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    listeners: Mutex<Vec<SharedListener>>,
    /// Orders notifications so a listener never sees an older list after a newer one.
    notify_gate: Mutex<()>,
}

impl Registry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sessions: Mutex::new(HashMap::new()),
            listeners: Mutex::new(Vec::new()),
            notify_gate: Mutex::new(()),
        })
    }

    /// `f` receives the full session list after every create, exit, kill and forget.
    pub fn on_change(&self, f: ChangeListener) {
        relock(&self.listeners).push(Arc::from(f));
    }

    /// Refuses a relative, missing or non-directory `cwd` before spawning: the PTY would open elsewhere silently.
    pub fn create(self: &Arc<Self>, spec: SpawnSpec) -> Result<SessionInfo, RegistryError> {
        if spec.cwd.is_relative() || !spec.cwd.is_dir() {
            return Err(RegistryError::BadCwd(spec.cwd));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let on_exit = {
            let registry = Arc::downgrade(self);
            Box::new(move |_code| {
                if let Some(registry) = registry.upgrade() {
                    registry.notify();
                }
            })
        };
        let session = Session::spawn(id.clone(), spec, Box::new(|_| {}), on_exit)
            .map_err(RegistryError::Spawn)?;
        let info = session.info();
        relock(&self.sessions).insert(id, Arc::new(session));
        self.notify();
        Ok(info)
    }

    /// Oldest first; what change listeners (and so the snapshot on disk) see.
    pub fn list(&self) -> Vec<SessionInfo> {
        sorted(self.snapshot().iter().map(|s| s.info()).collect())
    }

    /// `list` plus each running session's live folder, foreground program and git place, read now.
    /// A session whose agent is back in front loses its `stopped_agent` mark, and listeners hear of it.
    pub fn list_located(&self) -> Vec<SessionInfo> {
        let mut cleared = false;
        let list = self
            .snapshot()
            .iter()
            .map(|s| {
                let (info, was_cleared) = s.located_info();
                cleared |= was_cleared;
                info
            })
            .collect();
        if cleared {
            self.notify();
        }
        sorted(list)
    }

    /// Every running session with an agent in front, oldest first; the process table is read once.
    pub fn agents(&self) -> Vec<AgentInfo> {
        let table = place::process_table();
        let mut found: Vec<(String, AgentInfo)> = self
            .snapshot()
            .iter()
            .filter_map(|s| Some((s.info().created_at, s.agent_info(&table)?)))
            .collect();
        found.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.session_id.cmp(&b.1.session_id))
        });
        found.into_iter().map(|(_, agent)| agent).collect()
    }

    /// Stops the agent in front of `id` and its processes (never the shell), then records it as stopped.
    pub fn stop_agent(&self, id: &str) -> Result<(), RegistryError> {
        self.get(id)?
            .stop_agent()
            .ok_or_else(|| RegistryError::NoAgent(id.to_string()))?;
        self.notify();
        Ok(())
    }

    pub fn clear_stopped_agent(&self, id: &str) -> Result<(), RegistryError> {
        if self.get(id)?.clear_stopped_agent() {
            self.notify();
        }
        Ok(())
    }

    /// Scrollback so far and the live stream (`Output`, then `Exited`).
    pub fn attach(&self, id: &str) -> Result<Attachment, RegistryError> {
        Ok(self.get(id)?.attach())
    }

    /// Ends a subscription made by `attach`; a vanished session is not an error.
    pub fn detach(&self, id: &str, token: u64) {
        if let Ok(session) = self.get(id) {
            session.detach(token);
        }
    }

    pub fn subscriber_count(&self, id: &str) -> Result<usize, RegistryError> {
        Ok(self.get(id)?.subscriber_count())
    }

    pub fn write_input(&self, id: &str, data: &[u8]) -> Result<(), RegistryError> {
        self.get(id)?.write_input(data).map_err(RegistryError::Io)
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), RegistryError> {
        self.get(id)?
            .resize(cols, rows)
            .map_err(RegistryError::Resize)
    }

    pub fn kill(&self, id: &str) -> Result<(), RegistryError> {
        self.get(id)?.kill().map_err(RegistryError::Kill)?;
        self.notify();
        Ok(())
    }

    /// Drops an exited session; a running one is refused so its process is never orphaned.
    pub fn forget(&self, id: &str) -> Result<(), RegistryError> {
        {
            let mut sessions = relock(&self.sessions);
            let session = sessions
                .get(id)
                .ok_or_else(|| RegistryError::UnknownSession(id.to_string()))?;
            if session.info().status == SessionStatus::Running {
                return Err(RegistryError::StillRunning(id.to_string()));
            }
            sessions.remove(id);
        }
        self.notify();
        Ok(())
    }

    /// Clones the handle so the map lock is never held across a session call that can block.
    fn get(&self, id: &str) -> Result<Arc<Session>, RegistryError> {
        relock(&self.sessions)
            .get(id)
            .cloned()
            .ok_or_else(|| RegistryError::UnknownSession(id.to_string()))
    }

    fn snapshot(&self) -> Vec<Arc<Session>> {
        relock(&self.sessions).values().cloned().collect()
    }

    /// Listeners run outside the listeners lock, one notification at a time.
    fn notify(&self) {
        let _gate = relock(&self.notify_gate);
        let listeners: Vec<SharedListener> = relock(&self.listeners).clone();
        let list = self.list();
        for listener in listeners {
            listener(list.clone());
        }
    }
}

fn sorted(mut list: Vec<SessionInfo>) -> Vec<SessionInfo> {
    list.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    list
}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
