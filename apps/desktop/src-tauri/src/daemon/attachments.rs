//! The live attach streams, one per session; an entry exists exactly while its stream can still deliver.
//! An entry also owns the session's input channel, so every path that drops the stream closes it too.

use super::{AttachEvent, AttachHandle, DaemonClient, InputChannel};
use anyhow::{bail, Context, Result};
use kyra_protocol::{Bytes, Message, Request, SessionId};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The daemon's error code for an id it does not hold.
const UNKNOWN_SESSION: &str = "unknown_session";

struct Entry {
    token: u64,
    _stream: AttachHandle,
    input: Option<InputChannel>,
}

type Entries = Mutex<HashMap<SessionId, Entry>>;

#[derive(Default)]
pub struct Attachments {
    entries: Arc<Entries>,
    next_token: AtomicU64,
}

fn lock(entries: &Entries) -> MutexGuard<'_, HashMap<SessionId, Entry>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes `id` only while it still holds the stream that `token` identifies.
fn remove_if(entries: &Entries, id: &str, token: u64) {
    let mut map = lock(entries);
    if map.get(id).is_some_and(|entry| entry.token == token) {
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
        map.insert(
            id,
            Entry {
                token,
                _stream: handle,
                input: None,
            },
        );
        Ok(())
    }

    /// The input channel of an attached session, opened on first use.
    pub fn input_channel(&self, client: &DaemonClient, id: &str) -> Result<InputChannel> {
        self.channel_if_attached(client, id)?
            .with_context(|| format!("session {id} is not attached"))
    }

    /// [`Self::input_channel`], or none when the session is not attached: one look, so that nothing detaches it
    /// between asking and taking the channel. The channel delivers what it is given even if that happens later.
    fn channel_if_attached(&self, client: &DaemonClient, id: &str) -> Result<Option<InputChannel>> {
        let mut map = lock(&self.entries);
        let Some(entry) = map.get_mut(id) else {
            return Ok(None);
        };
        if let Some(channel) = &entry.input {
            return Ok(Some(channel.clone()));
        }
        let channel = client.open_input(id.to_string())?;
        entry.input = Some(channel.clone());
        Ok(Some(channel))
    }

    /// Writes `data` to the session behind every earlier input, waiting for the daemon's `Ok`.
    pub fn input(&self, client: &DaemonClient, id: &str, data: Vec<u8>) -> Result<()> {
        self.input_channel(client, id)?.send(data)
    }

    /// Writes `data` to the session whether or not it is attached: only the terminal on screen is.
    /// An attached one gets it behind every earlier input.
    pub fn write(&self, client: &DaemonClient, id: &str, data: Vec<u8>) -> Result<()> {
        if let Some(channel) = self.channel_if_attached(client, id)? {
            return channel.send(data);
        }
        client.request_ok(Request::Input {
            id: id.to_string(),
            data: Bytes(data),
        })
    }

    /// Drops the stream (and input channel) for `id`; true when there was one.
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

    /// Has the daemon drop an exited session, then drops its stream; a refused forget keeps the stream.
    /// An id the daemon no longer has is already forgotten, so that counts as done.
    pub fn forget(&self, client: &DaemonClient, id: SessionId) -> Result<()> {
        match client.request(Request::Forget { id: id.clone() })? {
            Message::Ok => {}
            Message::Error { code, .. } if code == UNKNOWN_SESSION => {}
            Message::Error { code, message } => bail!("daemon error {code}: {message}"),
            other => bail!("unexpected daemon reply: {other:?}"),
        }
        self.detach(&id);
        Ok(())
    }

    pub fn contains(&self, id: &str) -> bool {
        lock(&self.entries).contains_key(id)
    }
}
