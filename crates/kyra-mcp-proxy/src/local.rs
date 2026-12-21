//! A local connector: a program the person named, run as an MCP server over
//! stdio. Started and stopped by its [`Upstream`].

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use futures::future::BoxFuture;
use rmcp::model::ErrorData;
use rmcp::service::RunningService;
use rmcp::transport::child_process::process_wrap::tokio::CommandWrap;
use rmcp::transport::TokioChildProcess;
use rmcp::{RoleClient, ServiceExt};

use crate::host::{secret_key, Secrets};
use crate::proxy::ProxyOptions;
use crate::settings::{EnvValue, EnvVar};
use crate::upstream::{Connect, Upstream};

/// The variables a local server inherits from the proxy.
const INHERITED: [&str; 4] = ["PATH", "HOME", "USER", "LANG"];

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

impl Local {
    fn error(&self, what: impl std::fmt::Display) -> ErrorData {
        ErrorData::internal_error(format!("{}: {what}", self.name), None)
    }

    /// The server's environment: the inherited variables, then the
    /// connector's own, secrets read now.
    fn environment(&self) -> Result<Vec<(String, String)>, ErrorData> {
        let mut env: Vec<(String, String)> = INHERITED
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v)))
            .collect();
        for var in &self.env {
            let value = match &var.value {
                EnvValue::Plain(v) => v.clone(),
                EnvValue::Secret => match self.secrets.get(&secret_key(&self.name, &var.name)) {
                    Ok(Some(v)) => v,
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
        Ok(env)
    }

    async fn start(&self) -> Result<RunningService<RoleClient, ()>, ErrorData> {
        let env = self.environment()?;
        let command = CommandWrap::with_new(&self.command, |command| {
            command.args(&self.args).env_clear().envs(env);
        });
        let (transport, _) = TokioChildProcess::builder(command)
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| self.error(format!("the program could not be started: {e}")))?;
        // A timeout drops this future, and the transport with it: the child dies.
        match tokio::time::timeout(self.options.start_timeout, ().serve(transport)).await {
            Err(_) => Err(self.error(format!(
                "the server did not answer within {:?} of starting",
                self.options.start_timeout
            ))),
            Ok(Err(e)) => Err(self.error(format!("the server did not speak MCP: {e}"))),
            Ok(Ok(service)) => Ok(service),
        }
    }
}

impl Connect for Local {
    fn open(&self) -> BoxFuture<'_, Result<RunningService<RoleClient, ()>, ErrorData>> {
        Box::pin(self.start())
    }

    fn refused(&self) -> ErrorData {
        self.error("the server refused the call")
    }
}
