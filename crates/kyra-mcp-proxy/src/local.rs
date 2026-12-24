//! A local connector: a program the person named, run as an MCP server over
//! stdio. Started and stopped by its [`Upstream`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use rmcp::model::ErrorData;
use rmcp::service::ClientInitializeError;
use rmcp::transport::child_process::process_wrap::tokio::CommandWrap;
use rmcp::transport::TokioChildProcess;
use rmcp::ServiceExt;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::catalog::Catalog;
use crate::host::{secret_key, Host, Secrets};
use crate::kind::{Kinded, ProblemKind};
use crate::preview::{masked, Masker};
use crate::proxy::ProxyOptions;
use crate::settings::{EnvValue, EnvVar};
use crate::upstream::{Connect, Life, Listener, Refusal, Session, Upstream, REPLACED};

/// The guard the host holds back program starts with, once it has given one:
/// see [`Proxy::set_start_guard`](crate::proxy::Proxy::set_start_guard).
pub(crate) type StartGuard = Arc<OnceLock<Arc<Mutex<()>>>>;

/// How often a start looks whether the host's guard is free.
const GUARD_POLL: Duration = Duration::from_millis(5);

/// Held by the one program of the crate's being started.
static SPAWNING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The variables a local server inherits from the proxy.
const INHERITED: [&str; 4] = ["PATH", "HOME", "USER", "LANG"];
/// How much of a server's error output a failed start repeats.
const TAIL_LINES: usize = 20;
const TAIL_BYTES: usize = 2048;
/// How much raw error output is kept to cut the tail from (besides room
/// for the longest secret).
const WINDOW_BYTES: usize = 4 * TAIL_BYTES;
/// How long a failed start waits for the rest of the error output.
const TAIL_WAIT: Duration = Duration::from_millis(500);
/// How long the drain waits after a failed read before reading again.
const READ_RETRY: Duration = Duration::from_millis(20);
/// How many failed reads in a row end the drain: a second of them.
const MAX_READ_ERRORS: usize = 50;
/// What stands for a line too long to repeat.
const LEFT_OUT: &str = "(a very long line was left out)";

/// The last error output of a server, kept raw; its secrets are masked when
/// the tail is taken, over the whole text, so a secret that spans lines or
/// reads is masked whole.
struct Tail {
    masker: Masker,
    raw: Vec<u8>,
    /// Earlier output was dropped: the window starts mid-stream.
    cut: bool,
}

impl Tail {
    fn new(secrets: Vec<String>) -> Self {
        Self {
            masker: Masker::new(&secrets),
            raw: Vec::new(),
            cut: false,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        self.raw.extend_from_slice(chunk);
        let keep = WINDOW_BYTES + self.masker.longest();
        if self.raw.len() > keep {
            self.raw.drain(..self.raw.len() - keep);
            self.cut = true;
        }
    }

    /// Where the kept text starts. When earlier output was dropped, the
    /// window may begin inside a secret: the first `longest` bytes are left
    /// out, never stopping inside a masked secret, and then the rest of
    /// that line. `None` when no whole line is left.
    fn start(&self, text: &str, hits: &[std::ops::Range<usize>]) -> Option<usize> {
        if !self.cut {
            return Some(0);
        }
        // A lossy decode may widen a byte cut in two: leave room for it.
        let mut from = (self.masker.longest() + 3).min(text.len());
        loop {
            while !text.is_char_boundary(from) {
                from += 1;
            }
            if let Some(hit) = hits.iter().find(|h| h.start < from && from < h.end) {
                from = hit.end;
                continue;
            }
            let newline = from + text[from..].find('\n')?;
            match hits.iter().find(|h| h.start <= newline && newline < h.end) {
                Some(hit) => from = hit.end,
                None => return Some(newline + 1),
            }
        }
    }

    /// The last lines, masked, within [`TAIL_LINES`] and [`TAIL_BYTES`].
    fn text(&self) -> String {
        let text = String::from_utf8_lossy(&self.raw);
        let hits = self.masker.hits(&text);
        let Some(start) = self.start(&text, &hits) else {
            return LEFT_OUT.to_string();
        };
        let hits: Vec<_> = hits
            .into_iter()
            .filter(|h| h.start >= start)
            .map(|h| h.start - start..h.end - start)
            .collect();
        let masked = masked(&text[start..], &hits);
        let mut lines: Vec<String> = Vec::new();
        let mut bytes = 0;
        for line in masked.trim_end_matches('\n').split('\n').rev() {
            let mut line = self.masker.text(line.trim_end_matches('\r'));
            if line.len() > TAIL_BYTES {
                line = LEFT_OUT.to_string();
            }
            bytes += line.len() + 1;
            if lines.len() == TAIL_LINES || bytes > TAIL_BYTES {
                break;
            }
            lines.push(line);
        }
        lines.reverse();
        lines.join("\n")
    }
}

/// Reads a server's error output to its end, keeping only the tail. A
/// failed read is tried again, so a passing fault never closes the pipe
/// under a server still writing to it; [`MAX_READ_ERRORS`] in a row end
/// the drain, so a pipe that only fails is not read forever.
async fn drain(mut from: impl AsyncRead + Unpin, tail: Arc<Mutex<Tail>>) {
    let mut chunk = [0u8; 4096];
    let mut failed = 0;
    loop {
        match from.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                failed = 0;
                tail.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(&chunk[..n]);
            }
            Err(_) => {
                failed += 1;
                if failed == MAX_READ_ERRORS {
                    break;
                }
                tokio::time::sleep(READ_RETRY).await;
            }
        }
    }
}

/// Variables as `(name, value)`.
type Environment = Vec<(String, String)>;

/// Why each local connector's last start failed, by name, for the host app.
/// A start that works removes its entry.
pub(crate) type StartFailures = Arc<Mutex<HashMap<String, Kinded<String>>>>;

/// A failed start: what the app is shown, and what the call answers.
struct Failed {
    why: Kinded<String>,
    answer: ErrorData,
}

struct Local {
    name: String,
    command: PathBuf,
    args: Vec<String>,
    env: Vec<EnvVar>,
    secrets: Arc<dyn Secrets>,
    options: ProxyOptions,
    failures: StartFailures,
    /// Set once the connector is forgotten: a start still running then
    /// records nothing.
    retired: Arc<AtomicBool>,
    life: Life,
    guard: StartGuard,
}

/// The shared connection to a local connector's server. Once `retired` is
/// set, its starts no longer record in `failures`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn upstream(
    name: &str,
    command: PathBuf,
    args: Vec<String>,
    env: Vec<EnvVar>,
    host: &Host,
    catalog: Catalog,
    options: ProxyOptions,
    failures: StartFailures,
    retired: Arc<AtomicBool>,
    life: Life,
    guard: StartGuard,
) -> Upstream {
    let local = Local {
        name: name.to_string(),
        command,
        args,
        env,
        secrets: Arc::clone(&host.secrets),
        options,
        failures,
        retired,
        life,
        guard,
    };
    Upstream::new(name, Box::new(local), catalog, options)
}

/// The value of a local connector's secret variable `var`, if set. The
/// error names the variable, never a value. Starting a server and masking
/// a preview both read secrets through it.
fn secret(secrets: &dyn Secrets, connector: &str, var: &str) -> Result<Option<String>, String> {
    secrets
        .get(&secret_key(connector, var))
        .map_err(|e| format!("the secret {var} cannot be read: {e}"))
}

/// The values of a local connector's secret variables that are set, for
/// masking. The error names the variable, never a value.
pub(crate) fn secret_values(
    connector: &str,
    env: &[EnvVar],
    secrets: &dyn Secrets,
) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    for var in env.iter().filter(|v| v.value == EnvValue::Secret) {
        values.extend(secret(secrets, connector, &var.name)?);
    }
    Ok(values)
}

impl Local {
    /// A failure the call may name in full: it holds no server output.
    fn failed(&self, why: String, kind: ProblemKind) -> Failed {
        let answer = ErrorData::internal_error(format!("{}: {why}", self.name), None);
        Failed {
            why: Kinded::new(why, kind),
            answer,
        }
    }

    /// The server's environment: the inherited variables, then the
    /// connector's own, secrets read now. Also the secrets' values.
    fn environment(&self) -> Result<(Environment, Vec<String>), Failed> {
        let mut secrets = Vec::new();
        let mut env: Vec<(String, String)> = INHERITED
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
            .collect();
        for var in &self.env {
            let value = match &var.value {
                EnvValue::Plain(v) => v.clone(),
                EnvValue::Secret => match secret(self.secrets.as_ref(), &self.name, &var.name) {
                    Ok(Some(v)) => {
                        secrets.push(v.clone());
                        v
                    }
                    Ok(None) => {
                        let why = format!("the secret {} is not set", var.name);
                        return Err(self.failed(why, ProblemKind::SecretMissing));
                    }
                    Err(why) => return Err(self.failed(why, ProblemKind::SecretStore)),
                },
            };
            env.retain(|(k, _)| k != &var.name);
            env.push((var.name.clone(), value));
        }
        // Looked at after reading the secrets: see `Life`.
        if self.life.over() {
            return Err(self.failed(REPLACED.to_string(), ProblemKind::ConnectorChanged));
        }
        Ok((env, secrets))
    }

    /// Runs `start`, which forks and execs, while no other program of the
    /// crate's is being started, so that none inherits another's pipes, and
    /// while holding the host's guard if there is one. The crate's lock is
    /// taken first and the host's only tried: neither is waited for while the
    /// other is held. The guard is waited for without blocking a thread, and no
    /// longer than a start may take, so that a host holding it while it calls
    /// the proxy gets a failed start and not a deadlock. `None`: it was not
    /// freed in time.
    async fn while_held<T>(&self, start: impl FnOnce() -> T) -> Option<T> {
        let began = Instant::now();
        loop {
            let starting = SPAWNING.lock().await;
            let Some(guard) = self.guard.get() else {
                return Some(start());
            };
            match guard.try_lock() {
                Ok(_held) => return Some(start()),
                // The host panicked while holding it: it holds it no more.
                Err(TryLockError::Poisoned(poisoned)) => {
                    let _held = poisoned.into_inner();
                    return Some(start());
                }
                Err(TryLockError::WouldBlock) => {}
            }
            if began.elapsed() >= self.options.start_timeout {
                return None;
            }
            drop(starting);
            tokio::time::sleep(GUARD_POLL).await;
        }
    }

    /// Starts the server, and records for the app why a start failed or
    /// that it worked.
    async fn start(&self, listener: Listener) -> Result<Session, Refusal> {
        let started = self.try_start(listener).await;
        let mut failures = self.failures.lock().unwrap_or_else(|e| e.into_inner());
        // Checked under the lock that forgetting the connector takes after
        // setting it, so a late start never brings a failure back.
        if self.retired.load(Ordering::SeqCst) {
            return started.map_err(|Failed { why, answer }| Kinded::new(answer, why.kind));
        }
        match started {
            Ok(session) => {
                failures.remove(&self.name);
                Ok(session)
            }
            Err(Failed { why, answer }) => {
                let kind = why.kind;
                failures.insert(self.name.clone(), why);
                Err(Kinded::new(answer, kind))
            }
        }
    }

    async fn try_start(&self, listener: Listener) -> Result<Session, Failed> {
        let (env, secrets) = self.environment()?;
        let command = CommandWrap::with_new(&self.command, |command| {
            command.args(&self.args).env_clear().envs(env);
        });
        let not_started = |e: String| {
            let why = format!("the program could not be started: {e}");
            self.failed(why, ProblemKind::ServerDidNotStart)
        };
        // Only the fork and exec are inside: nothing here waits for the server.
        let spawned = self
            .while_held(|| {
                // It may have been removed while the guard was waited for.
                (!self.life.over()).then(|| {
                    TokioChildProcess::builder(command)
                        .stderr(Stdio::piped())
                        .spawn()
                })
            })
            .await;
        let (transport, stderr) = match spawned {
            Some(Some(spawned)) => spawned.map_err(|e| not_started(e.to_string()))?,
            Some(None) => {
                return Err(self.failed(REPLACED.to_string(), ProblemKind::ConnectorChanged))
            }
            None => {
                let waited = self.options.start_timeout;
                let why = format!("the host held back program starts for {waited:?}");
                return Err(not_started(why));
            }
        };
        // Drained for as long as the server runs, so it never blocks on a
        // full pipe; only the tail is kept, for a failed start.
        let tail = Arc::new(Mutex::new(Tail::new(secrets.clone())));
        let reader = stderr.map(|stderr| tokio::spawn(drain(stderr, Arc::clone(&tail))));
        // A timeout drops this future, and the transport with it: the child dies.
        let (why, kind) =
            match tokio::time::timeout(self.options.start_timeout, listener.serve(transport)).await
            {
                Ok(Ok(service)) => {
                    return Ok(Session {
                        service,
                        credentials: None,
                    })
                }
                Err(_) => (
                    format!(
                        "the server did not answer within {:?} of starting",
                        self.options.start_timeout
                    ),
                    ProblemKind::ServerDidNotAnswer,
                ),
                // The library's error repeats what the server answered: masked as
                // the server's error output is.
                Ok(Err(e)) => (
                    format!(
                        "the server did not speak MCP: {}",
                        Masker::new(&secrets).text(&e.to_string())
                    ),
                    match e {
                        ClientInitializeError::JsonRpcError(_) => ProblemKind::SessionRefused,
                        _ => ProblemKind::NotMcp,
                    },
                ),
            };
        if let Some(reader) = reader {
            let _ = tokio::time::timeout(TAIL_WAIT, reader).await;
        }
        let last = tail.lock().unwrap_or_else(|e| e.into_inner()).text();
        let why = if last.trim().is_empty() {
            why
        } else {
            format!("{why}; its error output ended with:\n{last}")
        };
        // The server's output may hold secrets the proxy cannot know: only
        // the app is shown it, never the calling client.
        let answer =
            ErrorData::internal_error(format!("{} did not start; see the app", self.name), None);
        Err(Failed {
            why: Kinded::new(why, kind),
            answer,
        })
    }
}

impl Connect for Local {
    fn open(&self, listener: Listener) -> BoxFuture<'_, Result<Session, Refusal>> {
        Box::pin(self.start(listener))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_keeps_the_last_lines_within_its_limits_and_masks_secrets() {
        let mut tail = Tail::new(vec!["hunter2".into(), String::new()]);
        for n in 0..30 {
            tail.push(format!("line {n}\n").as_bytes());
        }
        tail.push(b"pass=hun");
        tail.push(b"ter2 end");
        let text = tail.text();
        assert!(text.ends_with("pass=•••• end"), "{text}");
        assert!(!text.contains("line 10\n"), "{text}");
        assert_eq!(text.lines().count(), TAIL_LINES);
        let mut long = Tail::new(vec![]);
        long.push(&[b'x'; TAIL_BYTES + 10]);
        long.push(b"\nshort\n");
        assert_eq!(long.text(), "(a very long line was left out)\nshort");
        // A line longer than the whole window: what is left of it is dropped.
        let mut longer = Tail::new(vec![]);
        longer.push(&vec![b'x'; WINDOW_BYTES + 10]);
        longer.push(b"\nshort\n");
        assert_eq!(longer.text(), "short");
        let mut wide = Tail::new(vec![]);
        for _ in 0..10 {
            wide.push(&[b'y'; 600]);
            wide.push(b"\n");
        }
        assert!(wide.text().len() <= TAIL_BYTES);
    }

    #[tokio::test]
    async fn no_program_is_started_while_another_is_starting() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        let local = Local {
            name: "db".into(),
            command: PathBuf::from("/usr/bin/touch"),
            args: vec![ran.display().to_string()],
            env: vec![],
            secrets: Arc::new(crate::host::MemorySecrets::new()),
            options: ProxyOptions::default(),
            failures: StartFailures::default(),
            retired: Arc::default(),
            life: Life::default(),
            guard: StartGuard::default(),
        };
        let catalog = Catalog::open(dir.path(), local.secrets.as_ref());
        let upstream = Upstream::new("db", Box::new(local), catalog, ProxyOptions::default());
        // As another start holds it between its fork and its exec.
        let starting = SPAWNING.lock().await;
        let listing = tokio::spawn(async move { upstream.tools().await.is_err() });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!ran.exists(), "started while another start was under way");
        drop(starting);
        assert!(listing.await.unwrap());
        assert!(ran.exists());
    }

    #[test]
    fn the_longest_secret_is_masked_first() {
        let mut tail = Tail::new(vec!["abcd".into(), "abcdefgh".into()]);
        tail.push(b"key=abcdefgh\n");
        assert_eq!(tail.text(), "key=••••");
    }

    #[test]
    fn a_secret_spanning_lines_is_masked_whole() {
        let mut tail = Tail::new(vec![
            "-----BEGIN KEY-----\nc2VjcmV0\n-----END KEY-----".into()
        ]);
        tail.push(b"loading\n-----BEGIN KEY-----\nc2Vj");
        tail.push(b"cmV0\n-----END KEY-----\ndone\n");
        let text = tail.text();
        assert!(!text.contains("c2VjcmV0"), "{text}");
        assert_eq!(text, "loading\n••••\ndone");
    }

    #[test]
    fn a_secret_cut_in_two_where_the_window_starts_never_shows() {
        let secret = "0123456789abcdef";
        let mut tail = Tail::new(vec![secret.into()]);
        tail.push(format!("{secret}\n").as_bytes());
        // Enough after it that the kept window starts 8 bytes into it.
        let keep = WINDOW_BYTES + secret.len();
        let filler = keep + 8 - (secret.len() + 1);
        let mut rest = "y".repeat(99).add_line().repeat(filler / 100);
        rest.push_str(&"z".repeat(filler % 100 - 1));
        rest.push('\n');
        tail.push(rest.as_bytes());
        assert_eq!(tail.raw.len(), keep);
        let text = tail.text();
        assert!(!text.contains("89abcdef"), "{text}");
        assert!(text.ends_with(&"z".repeat(filler % 100 - 1)), "{text}");
    }

    trait AddLine {
        fn add_line(self) -> String;
    }

    impl AddLine for String {
        fn add_line(mut self) -> String {
            self.push('\n');
            self
        }
    }

    /// A store that holds `A` and fails on `B`.
    struct HalfBroken;

    impl Secrets for HalfBroken {
        fn get(&self, key: &str) -> Result<Option<String>, crate::host::SecretError> {
            match key {
                "connector/db/A" => Ok(Some("a-value".into())),
                _ => Err(crate::host::SecretError("locked".into())),
            }
        }
        fn put(&self, _: &str, _: &str) -> Result<(), crate::host::SecretError> {
            unreachable!()
        }
        fn delete(&self, _: &str) -> Result<(), crate::host::SecretError> {
            unreachable!()
        }
    }

    #[test]
    fn masking_and_starting_read_the_secrets_the_same_way() {
        let var = |name: &str| EnvVar {
            name: name.into(),
            value: EnvValue::Secret,
        };
        let local = |env: Vec<EnvVar>| Local {
            name: "db".into(),
            command: PathBuf::from("/nonexistent"),
            args: vec![],
            env,
            secrets: Arc::new(HalfBroken),
            options: ProxyOptions::default(),
            failures: StartFailures::default(),
            retired: Arc::default(),
            life: Life::default(),
            guard: StartGuard::default(),
        };
        let ok = local(vec![var("A")]);
        let (_, started) = ok.environment().ok().unwrap();
        assert_eq!(secret_values("db", &ok.env, &HalfBroken).unwrap(), started);
        let broken = local(vec![var("A"), var("B")]);
        let Err(Failed { why, .. }) = broken.environment() else {
            panic!("a store that fails fails the start");
        };
        assert_eq!(
            secret_values("db", &broken.env, &HalfBroken),
            Err(why.error)
        );
    }

    #[test]
    fn a_very_short_secret_is_masked_wherever_it_occurs() {
        let mut tail = Tail::new(vec!["ab".into()]);
        tail.push(b"ab\nabout\n");
        assert_eq!(tail.text(), "••••\n••••out");
    }

    /// Reads `steps` in order: bytes, or an error.
    struct Script(
        std::collections::VecDeque<Result<Vec<u8>, ()>>,
        Arc<Mutex<usize>>,
    );

    impl AsyncRead for Script {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            *self.1.lock().unwrap() += 1;
            std::task::Poll::Ready(match self.0.pop_front() {
                Some(Ok(bytes)) => {
                    buf.put_slice(&bytes);
                    Ok(())
                }
                Some(Err(())) => Err(std::io::Error::other("a read failed")),
                None => Ok(()),
            })
        }
    }

    #[tokio::test]
    async fn the_drain_stops_after_a_run_of_failed_reads() {
        let reads = Arc::new(Mutex::new(0));
        // Failures broken by a read that works start the count again.
        let mut steps: std::collections::VecDeque<Result<Vec<u8>, ()>> =
            std::iter::repeat_n(Err(()), MAX_READ_ERRORS - 1).collect();
        steps.push_back(Ok(b"between\n".to_vec()));
        steps.extend(std::iter::repeat_n(Err(()), 10 * MAX_READ_ERRORS));
        let tail = Arc::new(Mutex::new(Tail::new(vec![])));
        drain(Script(steps, Arc::clone(&reads)), Arc::clone(&tail)).await;
        assert_eq!(*reads.lock().unwrap(), 2 * MAX_READ_ERRORS);
        assert_eq!(tail.lock().unwrap().text(), "between");
    }

    #[tokio::test]
    async fn the_drain_keeps_reading_after_a_read_error_and_past_its_cap() {
        let reads = Arc::new(Mutex::new(0));
        let mut steps: std::collections::VecDeque<Result<Vec<u8>, ()>> =
            [Ok(b"one\n".to_vec()), Err(()), Ok(b"two\n".to_vec())].into();
        // Far more than the tail keeps: read and dropped, never refused.
        for _ in 0..64 {
            steps.push_back(Ok(vec![b'z'; 4096]));
        }
        steps.push_back(Ok(b"\nlast\n".to_vec()));
        let count = steps.len() + 1;
        let tail = Arc::new(Mutex::new(Tail::new(vec![])));
        drain(Script(steps, Arc::clone(&reads)), Arc::clone(&tail)).await;
        assert_eq!(*reads.lock().unwrap(), count, "it stopped before the end");
        assert!(tail.lock().unwrap().text().ends_with("last"));
    }
}
