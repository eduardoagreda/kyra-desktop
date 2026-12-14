//! Live sessions by id, plus change notifications.

use super::session::Session;
use kyra_protocol::{Message, SessionId, SessionInfo, SpawnSpec};
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub type ChangeListener = Box<dyn Fn(Vec<SessionInfo>) + Send + Sync>;

#[derive(Debug)]
pub enum RegistryError {
    UnknownSession(SessionId),
    Spawn(anyhow::Error),
    Io(io::Error),
    Kill(anyhow::Error),
    Resize(anyhow::Error),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSession(id) => write!(f, "no session with id {id}"),
            Self::Spawn(e) => write!(f, "cannot start session: {e:#}"),
            Self::Io(e) => write!(f, "session I/O failed: {e}"),
            Self::Kill(e) => write!(f, "cannot kill session: {e:#}"),
            Self::Resize(e) => write!(f, "cannot resize session: {e:#}"),
        }
    }
}

impl std::error::Error for RegistryError {}

pub struct Registry {
    sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    listeners: Mutex<Vec<ChangeListener>>,
}

impl Registry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sessions: Mutex::new(HashMap::new()),
            listeners: Mutex::new(Vec::new()),
        })
    }

    /// `f` receives the full session list after every create, exit and kill.
    pub fn on_change(&self, f: ChangeListener) {
        relock(&self.listeners).push(f);
    }

    pub fn create(self: &Arc<Self>, spec: SpawnSpec) -> Result<SessionInfo, RegistryError> {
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

    pub fn list(&self) -> Vec<SessionInfo> {
        let mut list: Vec<SessionInfo> = self.snapshot().iter().map(|s| s.info()).collect();
        list.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    /// Scrollback so far and the live stream (`Output`, then `Exited`).
    pub fn attach(&self, id: &str) -> Result<(Vec<u8>, Receiver<Message>), RegistryError> {
        Ok(self.get(id)?.attach())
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

    /// Listeners run one at a time, each seeing the list as of its own call.
    fn notify(&self) {
        let listeners = relock(&self.listeners);
        let list = self.list();
        for listener in listeners.iter() {
            listener(list.clone());
        }
    }
}

fn relock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
