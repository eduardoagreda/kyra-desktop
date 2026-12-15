//! The live attach streams, one per session; an entry exists exactly while its stream can still deliver.

use super::{AttachEvent, AttachHandle, DaemonClient};
use anyhow::Result;
use kyra_protocol::{Request, SessionId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Entries = Mutex<HashMap<SessionId, (u64, AttachHandle)>>;

#[derive(Default)]
pub struct Attachments {
    entries: Arc<Entries>,
    next_token: AtomicU64,
}

fn lock(entries: &Entries) -> MutexGuard<'_, HashMap<SessionId, (u64, AttachHandle)>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes `id` only while it still holds the stream that `token` identifies.
fn remove_if(entries: &Entries, id: &str, token: u64) {
    let mut map = lock(entries);
    if map.get(id).is_some_and(|(current, _)| *current == token) {
        map.remove(id);
    }
}

impl Attachments {
    /// Attaches `id`, replacing any earlier stream for it. The entry is dropped (closing the stream)
    /// when `on_event` returns false or the stream reports `Ended`.
    pub fn attach(
        &self,
        client: &DaemonClient,
        id: SessionId,
        on_event: impl Fn(AttachEvent) -> bool + Send + 'static,
    ) -> Result<()> {
        let token = self.next_token.fetch_add(1, Ordering::SeqCst);
        let entries = Arc::clone(&self.entries);
        let key = id.clone();
        // Held until the entry is inserted, so an immediate `Ended` cannot remove it too early.
        let mut map = lock(&self.entries);
        let handle = client.attach(id.clone(), move |event| {
            let ended = matches!(event, AttachEvent::Ended { .. });
            if !on_event(event) || ended {
                remove_if(&entries, &key, token);
            }
        })?;
        map.insert(id, (token, handle));
        Ok(())
    }

    /// Drops the stream for `id`; true when there was one.
    pub fn detach(&self, id: &str) -> bool {
        lock(&self.entries).remove(id).is_some()
    }

    /// Drops every stream; the sessions themselves are untouched.
    pub fn clear(&self) {
        lock(&self.entries).clear();
    }

    /// Kills the session, then drops its stream; a failed kill keeps the stream.
    pub fn kill(&self, client: &DaemonClient, id: SessionId) -> Result<()> {
        client.request_ok(Request::Kill { id: id.clone() })?;
        self.detach(&id);
        Ok(())
    }

    pub fn contains(&self, id: &str) -> bool {
        lock(&self.entries).contains_key(id)
    }
}
