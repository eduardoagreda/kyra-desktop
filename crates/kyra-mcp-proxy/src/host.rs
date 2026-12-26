//! What a program embedding the proxy supplies: where secrets live, how the
//! person is asked, how a browser opens, and where files go.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use rmcp::model::{CallToolRequestParams, CallToolResult, ErrorData, JsonObject, Tool};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::preview::fields;

/// A failure reading or writing a secret. The message never holds the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretError(pub String);

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SecretError {}

/// The only place credentials live.
pub trait Secrets: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError>;
    fn put(&self, key: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, key: &str) -> Result<(), SecretError>;
}

/// Secrets held in memory, for tests.
#[derive(Default)]
pub struct MemorySecrets {
    map: Mutex<HashMap<String, String>>,
}

impl MemorySecrets {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Secrets for MemorySecrets {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        Ok(self.lock().get(key).cloned())
    }

    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.lock().insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.lock().remove(key);
        Ok(())
    }
}

/// How many of the store's latest error texts are remembered.
const WORDS_KEPT: usize = 32;

/// The host's store, remembering what its errors said. A store's error may
/// repeat a secret: the app may be shown it, a calling client never.
pub(crate) struct Remembered {
    inner: Arc<dyn Secrets>,
    said: Said,
}

/// The texts of a store's latest errors, the newest last.
pub(crate) type Said = Arc<Mutex<Vec<String>>>;

impl Remembered {
    pub(crate) fn wrap(inner: Arc<dyn Secrets>) -> (Arc<dyn Secrets>, Said) {
        let said = Said::default();
        let store = Remembered {
            inner,
            said: Arc::clone(&said),
        };
        (Arc::new(store), said)
    }

    fn remember<T>(&self, result: Result<T, SecretError>) -> Result<T, SecretError> {
        if let Err(e) = &result {
            let mut said = self.said.lock().unwrap_or_else(|e| e.into_inner());
            said.retain(|words| words != &e.0);
            said.push(e.0.clone());
            if said.len() > WORDS_KEPT {
                said.remove(0);
            }
        }
        result
    }
}

impl Secrets for Remembered {
    fn get(&self, key: &str) -> Result<Option<String>, SecretError> {
        self.remember(self.inner.get(key))
    }

    fn put(&self, key: &str, value: &str) -> Result<(), SecretError> {
        self.remember(self.inner.put(key, value))
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.remember(self.inner.delete(key))
    }
}

/// The key under which a connector's secret `name` is stored.
pub fn secret_key(connector: &str, name: &str) -> String {
    format!("connector/{connector}/{name}")
}

/// The key of the secret that signs the settings file.
pub const SETTINGS_KEY: &str = "settings-key";

/// How a connecting program proved who it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Proof {
    Host,
    /// A signed program's designated requirement, which names the one
    /// program (its signing identifier) as well as who signed it (its
    /// team): a requirement naming only a team would pair every program of
    /// that team. The host derives it; the proxy compares it whole.
    Signed {
        requirement: String,
    },
    Unsigned {
        path: PathBuf,
        sha256: String,
    },
    /// A program the host cannot identify reliably, such as a script run by
    /// an interpreter (node, python, sh): `detail` is what the host knows of
    /// it, such as "node /path/to/script.js", for the person to read, never
    /// a secret. It is never remembered as paired: the person is asked on
    /// every connection, which [`Approver::pairing`] can tell by this proof.
    Unverified {
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientIdentity {
    pub name: String,
    pub proof: Proof,
}

/// What kind of value a [`Field`] holds, read after masking: a number or a
/// yes/no that held a secret is [`FieldKind::Text`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldKind {
    Text,
    Number,
    /// Yes or no.
    Flag,
    /// `null`.
    Nothing,
    List,
    /// An object.
    Group,
}

/// One argument of a call, its secrets masked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Field {
    /// The argument's name. Two that mask to the same text are both kept, the
    /// second with ` (2)` after it.
    pub name: String,
    /// The whole value.
    pub value: serde_json::Value,
    pub kind: FieldKind,
    /// The characters of a text, the items of a list or the entries of an
    /// object; for a number, a yes/no or nothing, the characters of its JSON
    /// text.
    pub size: usize,
    /// What the field takes to travel: the bytes of the name written as JSON
    /// and of the value written as compact JSON.
    pub bytes: usize,
    /// Whether masking changed the name or anything in the value.
    pub masked: bool,
    /// Whether the content is more than [`FOLD_CHARS`](crate::preview::FOLD_CHARS)
    /// characters: those of a text, or of the compact JSON of anything else.
    pub folded: bool,
}

/// A request to let a client call one tool.
///
/// It carries the whole call in `fields`. A host does not offer
/// [`Decision::Allow`] or [`Decision::AllowReadOnly`] while a folded field has
/// not been opened: the proxy cannot check it, since it cannot know what was
/// seen.
///
/// More fields may come: build one with [`ToolApproval::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolApproval {
    pub client: String,
    pub connector: String,
    pub tool: String,
    /// One for each argument, in the order the arguments map iterates: by
    /// name, unless the program turns on serde_json's `preserve_order`, and
    /// then as the agent wrote them.
    pub fields: Vec<Field>,
    /// Whether this answer may be [`Decision::AllowReadOnly`].
    pub can_mark: bool,
    /// Whether the tool was never accepted as read only, or was and changed.
    pub standing: Standing,
}

impl ToolApproval {
    /// An approval as the proxy would ask it for `arguments`, which hold no
    /// secret: for a host's own tests. The answer may not mark the tool, and
    /// the tool was never accepted; set the fields that should differ.
    pub fn new(
        client: impl Into<String>,
        connector: impl Into<String>,
        tool: impl Into<String>,
        arguments: JsonObject,
    ) -> Self {
        // No ceiling here: a host's test may want an approval of any size.
        Self {
            client: client.into(),
            connector: connector.into(),
            tool: tool.into(),
            fields: fields(&arguments, &[]),
            can_mark: false,
            standing: Standing::NotAccepted,
        }
    }
}

/// What the person decided about a tool, against the tool as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// Never accepted as read only.
    NotAccepted,
    /// Accepted as read only, and still the tool that was accepted.
    Accepted,
    /// Accepted as read only, and not that tool any more: with both
    /// versions, when the one accepted is at hand.
    Changed(Option<Box<ToolChange>>),
}

/// A tool before and after, each with its name, description, input schema and
/// annotations, its secrets masked.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolChange {
    /// As it was when the person accepted it.
    pub before: Tool,
    /// As it is stored now.
    pub after: Tool,
}

/// Only those parts are set, and each of them is `Eq`.
impl Eq for ToolChange {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    AllowReadOnly,
    Refuse,
    Unavailable,
}

/// Asks the person. Only the host knows how.
///
/// [`Decision::Unavailable`] means nobody answered: there was nobody to ask,
/// or the question expired or was withdrawn. [`Decision::Refuse`] is only the
/// person's own no. A pairing refused is remembered for the connection; after
/// one nobody answered, the connection does not ask again by itself: it does on
/// its first request after the host calls
/// [`Proxy::someone_can_be_asked`](crate::proxy::Proxy::someone_can_be_asked),
/// and meanwhile is among
/// [`Proxy::unanswered_pairings`](crate::proxy::Proxy::unanswered_pairings).
/// A host that cannot ask right now answers `Unavailable` at once, showing
/// nothing. A verified program has one pairing question at a time; a host
/// that queues the questions of unverified ones de-duplicates them itself.
pub trait Approver: Send + Sync {
    fn tool(&self, ask: ToolApproval) -> BoxFuture<'static, Decision>;
    fn pairing(&self, who: ClientIdentity) -> BoxFuture<'static, Decision>;
}

/// Opens a URL in the person's browser.
pub type Browser = Arc<dyn Fn(&Url) -> Result<(), String> + Send + Sync>;

/// Tools the host adds next to the connectors' own.
pub trait Extra: Send + Sync {
    fn tools(&self) -> Vec<Tool>;
    fn call(
        &self,
        request: CallToolRequestParams,
        who: ClientIdentity,
    ) -> BoxFuture<'static, Result<CallToolResult, ErrorData>>;
}

/// Everything a program supplies to run the proxy.
pub struct Host {
    pub secrets: Arc<dyn Secrets>,
    pub approver: Arc<dyn Approver>,
    pub browser: Browser,
    pub dir: PathBuf,
    pub extra: Option<Arc<dyn Extra>>,
    /// The longest qualified tool name the host's client accepts.
    pub name_limit: usize,
    /// Fills "Open {app_name} to approve this."
    pub app_name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_keys_are_scoped_to_their_connector() {
        assert_eq!(secret_key("github", "token"), "connector/github/token");
    }

    #[test]
    fn memory_secrets_round_trip() {
        let s = MemorySecrets::new();
        assert_eq!(s.get("k").unwrap(), None);
        s.put("k", "v").unwrap();
        assert_eq!(s.get("k").unwrap().as_deref(), Some("v"));
        s.delete("k").unwrap();
        assert_eq!(s.get("k").unwrap(), None);
    }
}
