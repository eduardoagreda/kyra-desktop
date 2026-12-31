//! Framed JSON messages exchanged between the session daemon and the app.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::PathBuf;

/// UUID v4 text.
pub type SessionId = String;

/// Largest accepted frame body, in bytes.
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

/// Largest raw payload of one `Replay` frame; base64 keeps it well under `MAX_FRAME`.
pub const REPLAY_CHUNK: usize = 1024 * 1024;

/// Version of the session service and its wire; raised when a release changes either.
/// `scripts/update-manifest.sh` reads this line.
pub const SERVICE_VERSION: u32 = 3;

/// The shells of every system, by name.
const SHELLS: [&str; 12] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "elvish", "xonsh", "pwsh",
];

/// Whether `program`, a path or a name, is a shell a person types in: one that waits is not at work.
pub fn is_shell(program: &str) -> bool {
    if cfg!(windows) {
        return is_windows_shell(program);
    }
    let name = |path: &str| {
        let last = path.rsplit('/').next().unwrap_or(path);
        last.trim_start_matches('-').to_owned()
    };
    let name = name(program);
    SHELLS.contains(&name.as_str())
        || std::env::var("SHELL").is_ok_and(|own| own.rsplit('/').next() == Some(&name))
}

/// As Windows names them: either separator, capitals or not, with or without `.exe`, and its own two besides.
fn is_windows_shell(program: &str) -> bool {
    let last = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = last.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    SHELLS.contains(&name) || ["cmd", "powershell"].contains(&name)
}

/// Raw bytes, serialized as standard-alphabet base64.
#[derive(Debug, Clone, PartialEq)]
pub struct Bytes(pub Vec<u8>);

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        STANDARD
            .decode(text)
            .map(Bytes)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SpawnSpec {
    pub command: Vec<String>,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    pub cols: u16,
    pub rows: u16,
    /// What the lane is called, when the program that asked for it named it; old specs have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum SessionStatus {
    Running,
    Exited { code: Option<i32> },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub command: Vec<String>,
    pub cwd: PathBuf,
    /// RFC 3339, UTC.
    pub created_at: String,
    pub status: SessionStatus,
    /// Working directory of the foreground process (else the shell), read at `List` time; never persisted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_cwd: Option<PathBuf>,
    /// Executable name of the foreground process; `None` while the session's own shell is in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    /// The git checkout `live_cwd` is in, read from the `.git` files; boxed to keep `Message` small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<Box<GitPlace>>,
    /// What the program in front says it is doing; `None` when it says nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentStatus>,
    /// The spec's title, when it had one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Idle,
    Working,
    Done,
    Error,
    /// Waiting for the user.
    Blocked,
}

/// Why a blocked program waits.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AgentNeed {
    Permission,
    Question,
    Auth,
}

/// The status a program reported through its terminal (OSC 7501).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentStatus {
    pub state: AgentState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub need: Option<AgentNeed>,
    /// Numbers the changes of a session's status; `Seen` names the one the user saw.
    pub change: u64,
    pub seen: bool,
}

/// An agent (`claude`, `codex`) in front of a running session, and the memory it and its processes use.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AgentInfo {
    pub session_id: SessionId,
    pub name: String,
    /// Summed physical footprint of the agent and every process it started, in KiB.
    pub footprint_kib: u64,
}

/// Where a folder sits in git: the repository, its branch or detached commit, and the linked worktree.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct GitPlace {
    /// Folder name of the main checkout.
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Short (7 character) commit id when HEAD is detached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached: Option<String>,
    /// Name of the linked worktree; `None` in the main checkout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Request {
    Create(SpawnSpec),
    List,
    Attach {
        id: SessionId,
    },
    Input {
        id: SessionId,
        data: Bytes,
    },
    Resize {
        id: SessionId,
        cols: u16,
        rows: u16,
    },
    Kill {
        id: SessionId,
    },
    /// Drops an exited session from the daemon; a running one is refused.
    Forget {
        id: SessionId,
    },
    /// The user saw the status numbered `change`; a later one stays unseen.
    Seen {
        id: SessionId,
        change: u64,
    },
    /// Every running session with an agent in front; answered with `Agents`.
    AgentSummary,
    /// Stops the agent in front of a session and every process it started; the shell is never signalled.
    StopAgent {
        id: SessionId,
    },
    /// The version of the running service; answered with `Version`.
    Version,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Message {
    Created(SessionInfo),
    Sessions(Vec<SessionInfo>),
    /// One chunk (at most `REPLAY_CHUNK` raw bytes) of the scrollback; zero or more, in order.
    Replay {
        id: SessionId,
        data: Bytes,
    },
    /// Closes the replay; live `Output`/`Exited` follow.
    ReplayEnd {
        id: SessionId,
    },
    Output {
        id: SessionId,
        data: Bytes,
    },
    Exited {
        id: SessionId,
        code: Option<i32>,
    },
    Agents(Vec<AgentInfo>),
    Version {
        service: u32,
    },
    Ok,
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug)]
pub enum FrameError {
    Io(io::Error),
    TooLarge(usize),
    Json(serde_json::Error),
    /// Clean end of stream before any byte of a new frame.
    Eof,
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Io(e) => write!(f, "frame I/O error: {e}"),
            FrameError::TooLarge(n) => {
                write!(f, "frame of {n} bytes exceeds the {MAX_FRAME} byte limit")
            }
            FrameError::Json(e) => write!(f, "frame is not valid JSON for this type: {e}"),
            FrameError::Eof => write!(f, "end of stream"),
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FrameError::Io(e) => Some(e),
            FrameError::Json(e) => Some(e),
            _ => None,
        }
    }
}

/// Writes a u32 big-endian length followed by the JSON body.
pub fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(io::Error::other)?;
    if body.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "frame exceeds MAX_FRAME",
        ));
    }
    w.write_all(&(body.len() as u32).to_be_bytes())?;
    w.write_all(&body)?;
    w.flush()
}

/// Reads one frame; the length is checked before the body is read.
pub fn read_frame<R: Read, T: DeserializeOwned>(r: &mut R) -> Result<T, FrameError> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < len.len() {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Err(FrameError::Eof),
            Ok(0) => return Err(FrameError::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FrameError::Io(e)),
        }
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(FrameError::Io)?;
    serde_json::from_slice(&body).map_err(FrameError::Json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shells_of_windows_are_shells() {
        for program in [
            "bash.exe",
            "pwsh.exe",
            "powershell.exe",
            "cmd.exe",
            "cmd",
            "PowerShell",
            r"C:\Program Files\Git\bin\bash.exe",
            "C:/Windows/System32/CMD.EXE",
        ] {
            assert!(is_windows_shell(program), "{program}");
        }
        for program in ["claude.exe", "node", r"C:\cmd\git.exe", ""] {
            assert!(!is_windows_shell(program), "{program}");
        }
    }

    #[test]
    fn a_spawn_spec_without_a_title_still_parses() {
        let spec: SpawnSpec = serde_json::from_str(
            r#"{"command":["/bin/zsh"],"cwd":"/tmp","env":{},"cols":80,"rows":24}"#,
        )
        .expect("an old spec parses");
        assert_eq!(spec.title, None);
    }

    #[test]
    fn a_request_round_trips_through_a_frame() {
        let req = Request::Input {
            id: "s1".into(),
            data: Bytes(vec![0x00, 0xe2, 0x82, 0xff]),
        };
        let mut buf = Vec::new();
        write_frame(&mut buf, &req).unwrap();
        let back: Request = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!(back, req);
    }

    #[test]
    fn every_message_round_trips_and_a_full_replay_chunk_fits_a_frame() {
        let messages = [
            Message::Replay {
                id: "s1".into(),
                data: Bytes(vec![0xff; REPLAY_CHUNK]),
            },
            Message::ReplayEnd { id: "s1".into() },
            Message::Output {
                id: "s1".into(),
                data: Bytes(vec![1, 2]),
            },
            Message::Exited {
                id: "s1".into(),
                code: Some(3),
            },
            Message::Ok,
        ];
        for message in messages {
            let mut buf = Vec::new();
            write_frame(&mut buf, &message).unwrap();
            let back: Message = read_frame(&mut buf.as_slice()).unwrap();
            assert_eq!(back, message);
        }
    }

    #[test]
    fn request_and_reply_round_trip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &Request::Version).unwrap();
        let request: Request = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!(request, Request::Version);

        let reply = Message::Version {
            service: SERVICE_VERSION,
        };
        let mut buf = Vec::new();
        write_frame(&mut buf, &reply).unwrap();
        let back: Message = read_frame(&mut buf.as_slice()).unwrap();
        assert_eq!(back, reply);
    }

    #[test]
    fn a_frame_over_the_limit_is_refused_without_reading_its_body() {
        let buf = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
        assert!(
            matches!(read_frame::<_, Request>(&mut buf.as_slice()), Err(FrameError::TooLarge(n)) if n == MAX_FRAME + 1)
        );
    }

    #[test]
    fn a_truncated_frame_is_an_error_not_a_hang() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &Request::List).unwrap();
        buf.truncate(buf.len() - 1);
        let err = read_frame::<_, Request>(&mut buf.as_slice()).unwrap_err();
        assert!(matches!(err, FrameError::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof));
    }

    #[test]
    fn a_partial_length_prefix_is_unexpected_eof_not_eof() {
        for n in 1..=3 {
            let buf = vec![0u8; n];
            let err = read_frame::<_, Request>(&mut buf.as_slice()).unwrap_err();
            assert!(
                matches!(err, FrameError::Io(e) if e.kind() == io::ErrorKind::UnexpectedEof),
                "prefix of {n} bytes"
            );
        }
    }

    #[test]
    fn a_body_over_the_limit_is_refused_on_write() {
        let req = Request::Input {
            id: "s1".into(),
            data: Bytes(vec![0u8; MAX_FRAME]),
        };
        let mut buf = Vec::new();
        let err = write_frame(&mut buf, &req).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(buf.is_empty(), "nothing is written for a refused frame");
    }

    fn plain_info() -> SessionInfo {
        SessionInfo {
            id: "s1".into(),
            command: vec!["/bin/zsh".into(), "-l".into()],
            cwd: PathBuf::from("/tmp"),
            created_at: "2026-12-14T10:00:00Z".into(),
            status: SessionStatus::Running,
            live_cwd: None,
            foreground: None,
            git: None,
            agent: None,
            title: None,
        }
    }

    fn round_trip(info: &SessionInfo) -> SessionInfo {
        let mut buf = Vec::new();
        write_frame(&mut buf, &Message::Sessions(vec![info.clone()])).unwrap();
        match read_frame(&mut buf.as_slice()).unwrap() {
            Message::Sessions(mut list) if list.len() == 1 => list.remove(0),
            other => panic!("expected one session, got {other:?}"),
        }
    }

    #[test]
    fn session_info_with_its_place_round_trips() {
        let info = SessionInfo {
            live_cwd: Some(PathBuf::from("/tmp/kyra/apps")),
            foreground: Some("claude".into()),
            git: Some(Box::new(GitPlace {
                repo: "kyra".into(),
                branch: Some("main".into()),
                detached: None,
                worktree: Some("t12".into()),
            })),
            agent: Some(AgentStatus {
                state: AgentState::Blocked,
                need: Some(AgentNeed::Permission),
                change: 3,
                seen: false,
            }),
            ..plain_info()
        };
        assert_eq!(round_trip(&info), info);
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(
            json["agent"],
            serde_json::json!({"state": "blocked", "need": "permission", "change": 3, "seen": false})
        );
    }

    #[test]
    fn session_info_without_a_place_round_trips_and_omits_the_fields() {
        let info = plain_info();
        assert_eq!(round_trip(&info), info);
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(
            json.as_object().unwrap().len(),
            5,
            "only the original fields: {json}"
        );
    }

    #[test]
    fn an_old_daemons_session_info_still_decodes() {
        let old = r#"{"id":"s1","command":["/bin/zsh","-l"],"cwd":"/tmp",
            "created_at":"2026-12-14T10:00:00Z","status":"Running"}"#;
        let info: SessionInfo = serde_json::from_str(old).unwrap();
        assert_eq!(info, plain_info());
    }

    #[test]
    fn the_agent_requests_round_trip() {
        let requests = [
            Request::AgentSummary,
            Request::StopAgent { id: "s1".into() },
        ];
        let mut back = Vec::new();
        for request in &requests {
            let mut buf = Vec::new();
            write_frame(&mut buf, request).unwrap();
            back.push(read_frame::<_, Request>(&mut buf.as_slice()).unwrap());
        }
        assert_eq!(back, requests);
    }

    #[test]
    fn the_agent_list_round_trips() {
        let message = Message::Agents(vec![
            AgentInfo {
                session_id: "s1".into(),
                name: "claude".into(),
                footprint_kib: 512_000,
            },
            AgentInfo {
                session_id: "s2".into(),
                name: "codex".into(),
                footprint_kib: 1,
            },
        ]);
        let mut buf = Vec::new();
        write_frame(&mut buf, &message).unwrap();
        assert_eq!(
            read_frame::<_, Message>(&mut buf.as_slice()).unwrap(),
            message
        );
    }

    /// A service and an app of different builds meet on these bytes.
    #[test]
    fn the_version_messages_keep_their_wire_bytes() {
        let request = r#""Version""#;
        assert_eq!(serde_json::to_string(&Request::Version).unwrap(), request);
        assert_eq!(
            serde_json::from_str::<Request>(request).unwrap(),
            Request::Version
        );
        let reply = r#"{"Version":{"service":1}}"#;
        let version = Message::Version { service: 1 };
        assert_eq!(serde_json::to_string(&version).unwrap(), reply);
        assert_eq!(serde_json::from_str::<Message>(reply).unwrap(), version);
    }

    #[test]
    fn an_empty_stream_is_eof() {
        assert!(matches!(
            read_frame::<_, Request>(&mut [].as_slice()),
            Err(FrameError::Eof)
        ));
    }
}
