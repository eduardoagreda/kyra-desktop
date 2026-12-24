//! Version 1 of the settings file, read and never written. Its signature
//! covers the settings written out again from these shapes, so they stay as
//! they were: a field added to today's types is not added here.

use std::collections::BTreeSet;
use std::path::PathBuf;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use hmac::Mac;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{gate, host, settings};

#[derive(Serialize, Deserialize)]
enum Mode {
    #[serde(rename = "read-only")]
    ReadOnly,
    #[serde(rename = "read-and-send")]
    ReadAndSend,
}

#[derive(Serialize, Deserialize)]
enum RemoteAuth {
    None,
    Header { name: String },
    OAuth { client_id: Option<String> },
}

#[derive(Serialize, Deserialize)]
enum EnvValue {
    Plain(String),
    Secret,
}

#[derive(Serialize, Deserialize)]
struct EnvVar {
    name: String,
    value: EnvValue,
}

#[derive(Serialize, Deserialize)]
enum Kind {
    Remote {
        url: Url,
        auth: RemoteAuth,
    },
    Local {
        command: PathBuf,
        args: Vec<String>,
        env: Vec<EnvVar>,
    },
}

#[derive(Serialize, Deserialize)]
struct Connector {
    name: String,
    kind: Kind,
    mode: Mode,
    marks: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
enum Proof {
    Host,
    Signed { requirement: String },
    Unsigned { path: PathBuf, sha256: String },
    Unverified { detail: String },
}

#[derive(Serialize, Deserialize)]
struct ClientIdentity {
    name: String,
    proof: Proof,
}

#[derive(Serialize, Deserialize)]
struct Settings {
    connectors: Vec<Connector>,
    paired: Vec<ClientIdentity>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    v: u32,
    settings: serde_json::Value,
    mac: String,
}

/// The settings of the version 1 file `bytes`, if it is one: signed with
/// `key` and holding nothing version 1 did not have.
pub(super) fn read(key: &[u8], bytes: &[u8]) -> Option<settings::Settings> {
    let file: File = serde_json::from_slice(bytes).ok()?;
    if file.v != 1 {
        return None;
    }
    let old: Settings = serde_json::from_value(file.settings.clone()).ok()?;
    if !super::holds_only(&file.settings, &serde_json::to_value(&old).ok()?) {
        return None;
    }
    let claimed = STANDARD.decode(&file.mac).ok()?;
    let mut mac = super::keyed(key).ok()?;
    mac.update(&serde_json::to_vec(&old).ok()?);
    mac.verify_slice(&claimed).ok()?;
    Some(old.into())
}

impl From<Settings> for settings::Settings {
    fn from(old: Settings) -> Self {
        Self {
            connectors: old.connectors.into_iter().map(Into::into).collect(),
            paired: old.paired.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<Connector> for settings::Connector {
    fn from(old: Connector) -> Self {
        Self {
            name: old.name,
            kind: old.kind.into(),
            mode: match old.mode {
                Mode::ReadOnly => gate::Mode::ReadOnly,
                Mode::ReadAndSend => gate::Mode::ReadAndSend,
            },
            marks: old.marks,
            query_secret: false,
            unconfirmed: false,
            accepted: None,
            pending: false,
        }
    }
}

impl From<Kind> for settings::Kind {
    fn from(old: Kind) -> Self {
        match old {
            Kind::Remote { url, auth } => Self::Remote {
                url,
                auth: match auth {
                    RemoteAuth::None => settings::RemoteAuth::None,
                    RemoteAuth::Header { name } => settings::RemoteAuth::Header { name },
                    RemoteAuth::OAuth { client_id } => settings::RemoteAuth::OAuth { client_id },
                },
            },
            Kind::Local { command, args, env } => Self::Local {
                command,
                args,
                env: env.into_iter().map(Into::into).collect(),
            },
        }
    }
}

impl From<EnvVar> for settings::EnvVar {
    fn from(old: EnvVar) -> Self {
        Self {
            name: old.name,
            value: match old.value {
                EnvValue::Plain(value) => settings::EnvValue::Plain(value),
                EnvValue::Secret => settings::EnvValue::Secret,
            },
        }
    }
}

impl From<ClientIdentity> for host::ClientIdentity {
    fn from(old: ClientIdentity) -> Self {
        Self {
            name: old.name,
            proof: match old.proof {
                Proof::Host => host::Proof::Host,
                Proof::Signed { requirement } => host::Proof::Signed { requirement },
                Proof::Unsigned { path, sha256 } => host::Proof::Unsigned { path, sha256 },
                Proof::Unverified { detail } => host::Proof::Unverified { detail },
            },
        }
    }
}
