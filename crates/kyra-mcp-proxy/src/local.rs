//! A local connector: a program the person named, run as an MCP server over
//! stdio. Started and stopped by its [`Upstream`].

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use rmcp::model::ErrorData;
use rmcp::transport::child_process::process_wrap::tokio::CommandWrap;
use rmcp::transport::TokioChildProcess;
use rmcp::ServiceExt;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::host::{secret_key, Secrets};
use crate::proxy::ProxyOptions;
use crate::settings::{EnvValue, EnvVar};
use crate::upstream::{Connect, Session, Upstream};

/// The variables a local server inherits from the proxy.
const INHERITED: [&str; 4] = ["PATH", "HOME", "USER", "LANG"];
/// How much of a server's error output a failed start repeats.
const TAIL_LINES: usize = 20;
const TAIL_BYTES: usize = 2048;
/// A line longer than this is not kept, only counted.
const LONGEST_LINE: usize = 8 * 1024;
/// How long a failed start waits for the rest of the error output.
const TAIL_WAIT: Duration = Duration::from_millis(500);
/// What a secret's value is replaced with.
const MASK: &str = "••••";

/// The last lines a server wrote to its error output, its secrets masked.
struct Tail {
    secrets: Vec<String>,
    lines: VecDeque<String>,
    bytes: usize,
    partial: Vec<u8>,
    overlong: bool,
}

impl Tail {
    fn new(secrets: Vec<String>) -> Self {
        Self {
            secrets: secrets.into_iter().filter(|s| !s.is_empty()).collect(),
            lines: VecDeque::new(),
            bytes: 0,
            partial: Vec::new(),
            overlong: false,
        }
    }

    fn push(&mut self, mut chunk: &[u8]) {
        while let Some(at) = chunk.iter().position(|&b| b == b'\n') {
            self.extend_partial(&chunk[..at]);
            self.end_line();
            chunk = &chunk[at + 1..];
        }
        self.extend_partial(chunk);
    }

    fn extend_partial(&mut self, bytes: &[u8]) {
        if self.partial.len() + bytes.len() > LONGEST_LINE {
            self.overlong = true;
            self.partial.clear();
        } else if !self.overlong {
            self.partial.extend_from_slice(bytes);
        }
    }

    /// Masks a whole line, then keeps it, so a secret is never cut in two.
    fn end_line(&mut self) {
        let raw = std::mem::take(&mut self.partial);
        let mut line = if std::mem::take(&mut self.overlong) {
            "(a very long line was left out)".to_string()
        } else {
            let mut line = String::from_utf8_lossy(&raw)
                .trim_end_matches('\r')
                .to_string();
            for secret in &self.secrets {
                line = line.replace(secret.as_str(), MASK);
            }
            line
        };
        if line.len() > TAIL_BYTES {
            line = "(a very long line was left out)".to_string();
        }
        self.bytes += line.len() + 1;
        self.lines.push_back(line);
        while self.lines.len() > TAIL_LINES || self.bytes > TAIL_BYTES {
            let dropped = self
                .lines
                .pop_front()
                .expect("over the limit means not empty");
            self.bytes -= dropped.len() + 1;
        }
    }

    fn text(&mut self) -> String {
        if !self.partial.is_empty() || self.overlong {
            self.end_line();
        }
        self.lines.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

/// Reads a server's error output to its end, keeping only the tail.
async fn drain(mut from: impl AsyncRead + Unpin, tail: Arc<Mutex<Tail>>) {
    let mut chunk = [0u8; 4096];
    while let Ok(n) = from.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        tail.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(&chunk[..n]);
    }
}

/// Variables as `(name, value)`.
type Environment = Vec<(String, String)>;

struct Local {
    name: String,
    command: PathBuf,
    args: Vec<String>,
    env: Vec<EnvVar>,
    secrets: Arc<dyn Secrets>,
    options: ProxyOptions,
}

/// The shared connection to a local connector's server.
pub(crate) fn upstream(
    name: &str,
    command: PathBuf,
    args: Vec<String>,
    env: Vec<EnvVar>,
    secrets: Arc<dyn Secrets>,
    dir: PathBuf,
    options: ProxyOptions,
) -> Upstream {
    let local = Local {
        name: name.to_string(),
        command,
        args,
        env,
        secrets,
        options,
    };
    Upstream::new(name, Box::new(local), dir, options)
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
        match secrets.get(&secret_key(connector, &var.name)) {
            Ok(Some(v)) => values.push(v),
            Ok(None) => {}
            Err(e) => return Err(format!("the secret {} cannot be read: {e}", var.name)),
        }
    }
    Ok(values)
}

impl Local {
    fn error(&self, what: impl std::fmt::Display) -> ErrorData {
        ErrorData::internal_error(format!("{}: {what}", self.name), None)
    }

    /// The server's environment: the inherited variables, then the
    /// connector's own, secrets read now. Also the secrets' values.
    fn environment(&self) -> Result<(Environment, Vec<String>), ErrorData> {
        let mut secrets = Vec::new();
        let mut env: Vec<(String, String)> = INHERITED
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
            .collect();
        for var in &self.env {
            let value = match &var.value {
                EnvValue::Plain(v) => v.clone(),
                EnvValue::Secret => match self.secrets.get(&secret_key(&self.name, &var.name)) {
                    Ok(Some(v)) => {
                        secrets.push(v.clone());
                        v
                    }
                    Ok(None) => {
                        return Err(self.error(format!("the secret {} is not set", var.name)))
                    }
                    Err(e) => {
                        return Err(
                            self.error(format!("the secret {} cannot be read: {e}", var.name))
                        )
                    }
                },
            };
            env.retain(|(k, _)| k != &var.name);
            env.push((var.name.clone(), value));
        }
        Ok((env, secrets))
    }

    async fn start(&self) -> Result<Session, ErrorData> {
        let (env, secrets) = self.environment()?;
        let command = CommandWrap::with_new(&self.command, |command| {
            command.args(&self.args).env_clear().envs(env);
        });
        let (transport, stderr) = TokioChildProcess::builder(command)
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| self.error(format!("the program could not be started: {e}")))?;
        // Drained for as long as the server runs, so it never blocks on a
        // full pipe; only the tail is kept, for a failed start.
        let tail = Arc::new(Mutex::new(Tail::new(secrets)));
        let reader = stderr.map(|stderr| tokio::spawn(drain(stderr, Arc::clone(&tail))));
        // A timeout drops this future, and the transport with it: the child dies.
        let why = match tokio::time::timeout(self.options.start_timeout, ().serve(transport)).await
        {
            Ok(Ok(service)) => {
                return Ok(Session {
                    service,
                    credentials: None,
                })
            }
            Err(_) => format!(
                "the server did not answer within {:?} of starting",
                self.options.start_timeout
            ),
            Ok(Err(e)) => format!("the server did not speak MCP: {e}"),
        };
        if let Some(reader) = reader {
            let _ = tokio::time::timeout(TAIL_WAIT, reader).await;
        }
        let last = tail.lock().unwrap_or_else(|e| e.into_inner()).text();
        Err(if last.trim().is_empty() {
            self.error(why)
        } else {
            self.error(format!("{why}; its error output ended with:\n{last}"))
        })
    }
}

impl Connect for Local {
    fn open(&self) -> BoxFuture<'_, Result<Session, ErrorData>> {
        Box::pin(self.start())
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
        long.push(&vec![b'x'; LONGEST_LINE + 10]);
        long.push(b"\nshort\n");
        assert_eq!(long.text(), "(a very long line was left out)\nshort");
        let mut wide = Tail::new(vec![]);
        for _ in 0..10 {
            wide.push(&[b'y'; 600]);
            wide.push(b"\n");
        }
        assert!(wide.text().len() <= TAIL_BYTES);
    }
}
