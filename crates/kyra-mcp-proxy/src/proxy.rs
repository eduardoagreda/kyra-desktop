//! The proxy: one endpoint for every connector. Listings come from the
//! stored tool lists; calls go to the connector's server.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ErrorData, ListToolsResult, PaginatedRequestParams,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler};

use crate::catalog;
use crate::gate::{can_mark, listed_name, offered, reads, split};
use crate::host::{ClientIdentity, Decision, Host, Proof, ToolApproval};
use crate::local;
use crate::preview::{preview, PREVIEW_CHARS};
use crate::remote;
use crate::settings::{self, Kind, Loaded, RemoteAuth, Settings, SettingsError};
use crate::upstream::Upstream;

#[derive(Debug, Clone, Copy)]
pub struct ProxyOptions {
    /// How long a local server or remote connection may sit unused.
    pub idle: Duration,
    /// How long one call may take.
    pub call_timeout: Duration,
    /// How long a local server may take to start.
    pub start_timeout: Duration,
}

impl Default for ProxyOptions {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(5 * 60),
            call_timeout: Duration::from_secs(30),
            start_timeout: Duration::from_secs(20),
        }
    }
}

#[derive(Debug)]
pub enum ProxyError {
    Settings(SettingsError),
    NoSuchConnector(String),
    /// Something about one connector, its message starting with its name.
    Connector(String),
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Settings(e) => e.fmt(f),
            Self::NoSuchConnector(name) => write!(f, "there is no connector named \"{name}\""),
            Self::Connector(m) => f.write_str(m),
        }
    }
}

/// Whether a connector can be used now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectorState {
    Ready,
    /// A remote connector that signs in with OAuth and has no credentials.
    NeedsSignIn,
    Problem(String),
}

impl std::error::Error for ProxyError {}

impl From<SettingsError> for ProxyError {
    fn from(e: SettingsError) -> Self {
        Self::Settings(e)
    }
}

pub struct Proxy {
    host: Host,
    options: ProxyOptions,
    settings: Mutex<Settings>,
    /// One per connector, made on first use and shared by every client.
    upstreams: Mutex<HashMap<String, Arc<Upstream>>>,
    /// Remote connectors that cannot be used until signed in or out again.
    faults: remote::Faults,
    /// Connectors whose tools could not be listed after a sign-in.
    unlisted: Mutex<HashMap<String, String>>,
    /// Local connectors whose last start failed, and why.
    start_failures: local::StartFailures,
}

struct Listing {
    tools: Vec<Tool>,
    problems: Vec<(String, String)>,
}

impl Proxy {
    /// Loads the settings and returns what loading found alongside the proxy.
    /// A file that was set aside leaves the proxy with no connectors.
    pub fn start(host: Host, options: ProxyOptions) -> Result<(Arc<Proxy>, Loaded), ProxyError> {
        let loaded = settings::load(&host.dir, host.secrets.as_ref())?;
        let settings = match &loaded {
            Loaded::Fresh(s) | Loaded::Read(s) => s.clone(),
            Loaded::SetAside { .. } => Settings::default(),
        };
        let proxy = Proxy {
            host,
            options,
            settings: Mutex::new(settings),
            upstreams: Mutex::new(HashMap::new()),
            faults: remote::Faults::default(),
            unlisted: Mutex::new(HashMap::new()),
            start_failures: local::StartFailures::default(),
        };
        Ok((Arc::new(proxy), loaded))
    }

    pub fn options(&self) -> &ProxyOptions {
        &self.options
    }

    pub fn client(self: &Arc<Self>, who: ClientIdentity) -> ProxyClient {
        ProxyClient {
            proxy: Arc::clone(self),
            who,
        }
    }

    /// What the person should know about, as `(connector, reason)`: tools
    /// left out, lists that could not be read, starts that failed.
    pub fn problems(&self) -> Vec<(String, String)> {
        let mut problems = self.listing().problems;
        let unlisted = self.unlisted.lock().unwrap_or_else(|e| e.into_inner());
        problems.extend(unlisted.iter().map(|(c, why)| (c.clone(), why.clone())));
        drop(unlisted);
        problems.extend(self.start_failures());
        problems
    }

    /// Why local connectors' last starts failed, in name order.
    fn start_failures(&self) -> Vec<(String, String)> {
        let failures = self
            .start_failures
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut failures: Vec<_> = failures
            .iter()
            .map(|(c, why)| (c.clone(), why.clone()))
            .collect();
        failures.sort();
        failures
    }

    fn fault(&self, connector: &str) -> Option<String> {
        let faults = self.faults.lock().unwrap_or_else(|e| e.into_inner());
        faults.get(connector).cloned()
    }

    /// Clears what a sign-in or sign-out settles.
    fn settle(&self, connector: &str) {
        self.faults
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(connector);
        self.unlisted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(connector);
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The shared connection to connector `name`'s server.
    fn upstream(&self, name: &str) -> Option<Arc<Upstream>> {
        let mut upstreams = self.upstreams.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(upstream) = upstreams.get(name) {
            return Some(Arc::clone(upstream));
        }
        let kind = self
            .settings()
            .connectors
            .iter()
            .find(|c| c.name == name)?
            .kind
            .clone();
        let upstream = match kind {
            Kind::Local { command, args, env } => local::upstream(
                name,
                command,
                args,
                env,
                &self.host,
                self.options,
                Arc::clone(&self.start_failures),
            ),
            Kind::Remote { url, auth } => remote::upstream(
                name,
                url,
                auth,
                &self.host,
                self.options,
                Arc::clone(&self.faults),
            ),
        };
        let upstream = Arc::new(upstream);
        upstreams.insert(name.to_string(), Arc::clone(&upstream));
        Some(upstream)
    }

    /// Asks a connector's server for its tools, connecting if needed, and
    /// stores the answer for later listings.
    pub async fn refresh_tools(&self, connector: &str) -> Result<usize, ErrorData> {
        let upstream = self.upstream(connector).ok_or_else(|| {
            ErrorData::invalid_params(format!("{connector}: no such connector"), None)
        })?;
        let tools = upstream.list().await?;
        self.unlisted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(connector);
        Ok(tools.len())
    }

    /// Signs a remote OAuth connector in, opening the person's browser, then
    /// lists its tools once and stores them. A listing that fails then does
    /// not undo the sign-in: it is reported among [`Proxy::problems`]. Only
    /// the host app calls this, when the person asks.
    pub async fn sign_in(&self, connector: &str) -> Result<(), ProxyError> {
        let (url, client_id) = match self.kind(connector)? {
            Kind::Remote {
                url,
                auth: RemoteAuth::OAuth { client_id },
            } => (url, client_id),
            _ => {
                return Err(ProxyError::Connector(format!(
                    "{connector}: this connector does not sign in with OAuth"
                )))
            }
        };
        remote::sign_in(
            connector,
            &url,
            client_id.as_deref(),
            &self.host,
            self.options.start_timeout,
        )
        .await
        .map_err(|why| ProxyError::Connector(format!("{connector}: the sign-in failed: {why}")))?;
        self.settle(connector);
        // A connection opened before held no credentials.
        self.forget_upstream(connector);
        if let Err(e) = self.refresh_tools(connector).await {
            self.unlisted
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    connector.to_string(),
                    format!(
                        "its tool list could not be read after signing in: {}",
                        e.message
                    ),
                );
        }
        Ok(())
    }

    /// Forgets a remote connector's credentials and closes its connection.
    pub fn sign_out(&self, connector: &str) -> Result<(), ProxyError> {
        if let Kind::Remote { auth, .. } = self.kind(connector)? {
            remote::sign_out(self.host.secrets.as_ref(), connector, &auth).map_err(|e| {
                ProxyError::Connector(format!("{connector}: the secret store failed: {e}"))
            })?;
        }
        self.settle(connector);
        self.forget_upstream(connector);
        Ok(())
    }

    /// Whether `connector` can be used now. Nothing is sent to its server.
    pub fn state(&self, connector: &str) -> ConnectorState {
        match self.kind(connector) {
            Ok(Kind::Local { .. }) => {
                let failures = self
                    .start_failures
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                match failures.get(connector) {
                    Some(why) => ConnectorState::Problem(why.clone()),
                    None => ConnectorState::Ready,
                }
            }
            Ok(Kind::Remote { auth, .. }) => match self.fault(connector) {
                Some(why) => ConnectorState::Problem(why),
                None => remote::state(self.host.secrets.as_ref(), connector, &auth),
            },
            Err(e) => ConnectorState::Problem(e.to_string()),
        }
    }

    fn kind(&self, connector: &str) -> Result<Kind, ProxyError> {
        self.settings()
            .get(connector)
            .map(|c| c.kind.clone())
            .ok_or_else(|| ProxyError::NoSuchConnector(connector.to_string()))
    }

    /// Drops the shared connection to `connector`; the next use opens a new one.
    fn forget_upstream(&self, connector: &str) {
        let mut upstreams = self.upstreams.lock().unwrap_or_else(|e| e.into_inner());
        upstreams.remove(connector);
    }

    /// The values of `connector`'s secrets, for masking an approval's
    /// preview. The error names what failed, never a value.
    fn secret_values(&self, connector: &str, kind: &Kind) -> Result<Vec<String>, String> {
        let secrets = self.host.secrets.as_ref();
        match kind {
            Kind::Local { env, .. } => local::secret_values(connector, env, secrets),
            Kind::Remote { auth, .. } => remote::secret_values(secrets, connector, auth)
                .map_err(|e| format!("the secret store failed: {e}")),
        }
    }

    /// Marks `tool` of `connector` as read only and saves the settings. A
    /// mark that cannot be saved is not kept, so memory matches the file.
    fn mark(&self, connector: &str, tool: &str) -> Result<(), SettingsError> {
        let mut settings = self.settings();
        let Some(c) = settings.get_mut(connector) else {
            return Ok(());
        };
        if !c.marks.insert(tool.to_string()) {
            return Ok(());
        }
        let saved = settings::save(&self.host.dir, self.host.secrets.as_ref(), &settings);
        if saved.is_err() {
            if let Some(c) = settings.get_mut(connector) {
                c.marks.remove(tool);
            }
        }
        saved
    }

    /// Asks the person about one call of a tool that does not read. Returns
    /// whether the tool reads from now on, or the error the agent gets.
    async fn approve(
        &self,
        who: &ClientIdentity,
        name: &str,
        connector: &str,
        stored: &Tool,
        kind: &Kind,
        arguments: Option<&rmcp::model::JsonObject>,
    ) -> Result<bool, ErrorData> {
        let secrets = self
            .secret_values(connector, kind)
            .map_err(|why| ErrorData::internal_error(format!("{connector}: {why}"), None))?;
        let empty = rmcp::model::JsonObject::new();
        let markable = can_mark(stored);
        let ask = ToolApproval {
            client: who.name.clone(),
            connector: connector.to_string(),
            tool: stored.name.to_string(),
            preview: preview(arguments.unwrap_or(&empty), &secrets, PREVIEW_CHARS),
            can_mark: markable,
        };
        match self.host.approver.tool(ask).await {
            Decision::Allow => Ok(false),
            Decision::AllowReadOnly if markable => {
                // The person allowed this call: a mark that cannot be saved
                // only means the next call asks again.
                Ok(self.mark(connector, &stored.name).is_ok())
            }
            Decision::AllowReadOnly => Ok(false),
            Decision::Refuse => Err(ErrorData::invalid_request(
                format!("The person did not allow {name}."),
                None,
            )),
            Decision::Unavailable => Err(ErrorData::invalid_request(
                format!("Open {} to approve this.", self.host.app_name),
                None,
            )),
        }
    }

    fn is_paired(&self, who: &ClientIdentity) -> bool {
        who.proof == Proof::Host || self.settings().paired.contains(who)
    }

    /// The host's tools unprefixed, then each connector's stored tools that
    /// its mode offers, qualified, in settings order.
    fn listing(&self) -> Listing {
        let mut tools = self
            .host
            .extra
            .as_ref()
            .map_or_else(Vec::new, |e| e.tools());
        let mut taken: BTreeSet<String> = tools.iter().map(|t| t.name.to_string()).collect();
        let mut problems = Vec::new();
        // Copy what is needed out of the lock: the files are read without it.
        let connectors: Vec<_> = self
            .settings()
            .connectors
            .iter()
            .map(|c| (c.name.clone(), c.mode, c.marks.clone(), c.kind.clone()))
            .collect();
        for (name, mode, marks, kind) in &connectors {
            if let Kind::Remote { .. } = kind {
                match self.state(name) {
                    ConnectorState::Ready => {}
                    ConnectorState::NeedsSignIn => continue,
                    ConnectorState::Problem(why) => {
                        problems.push((name.clone(), why));
                        continue;
                    }
                }
            }
            let stored = match catalog::load(&self.host.dir, name) {
                Ok(stored) => stored,
                Err(why) => {
                    problems.push((name.clone(), why));
                    continue;
                }
            };
            for mut tool in stored {
                if !offered(&tool, *mode, marks) {
                    continue;
                }
                let original = tool.name.to_string();
                let Some(full) = listed_name(name, &tool, *mode, marks, self.host.name_limit)
                else {
                    problems.push((
                        name.clone(),
                        format!("tool {original} was left out: its name is too long"),
                    ));
                    continue;
                };
                if !taken.insert(full.clone()) {
                    problems.push((
                        name.clone(),
                        format!("tool {original} was left out: its name clashes with another tool"),
                    ));
                    continue;
                }
                tool.name = full.into();
                tools.push(tool);
            }
        }
        Listing { tools, problems }
    }
}

/// One connected program's view of the proxy.
pub struct ProxyClient {
    proxy: Arc<Proxy>,
    who: ClientIdentity,
}

impl ServerHandler for ProxyClient {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = if self.proxy.is_paired(&self.who) {
            self.proxy.listing().tools
        } else {
            Vec::new()
        };
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        mut request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let proxy = &self.proxy;
        if !proxy.is_paired(&self.who) {
            return Err(ErrorData::invalid_params(
                format!("unknown tool {}", request.name),
                None,
            ));
        }
        let name = request.name.to_string();
        // The host's own tools are listed unprefixed, ahead of the
        // connectors', so the same name reaches them here. They carry their
        // own approvals, if any.
        if let Some(extra) = &proxy.host.extra {
            if extra.tools().iter().any(|t| t.name == name) {
                return Ok(extra.call(request, self.who.clone()).await?.into());
            }
        }
        let not_available = || ErrorData::invalid_params(format!("{name} is not available"), None);
        let (connector, tool) = split(&name).ok_or_else(not_available)?;
        let (mode, marks, kind) = proxy
            .settings()
            .connectors
            .iter()
            .find(|c| c.name == connector)
            .map(|c| (c.mode, c.marks.clone(), c.kind.clone()))
            .ok_or_else(not_available)?;
        // A remote connector that cannot be used says why, and sends nothing.
        if let Kind::Remote { .. } = &kind {
            match proxy.state(connector) {
                ConnectorState::Ready => {}
                ConnectorState::NeedsSignIn => {
                    return Err(ErrorData::invalid_request(
                        remote::sign_in_first(connector, &proxy.host.app_name),
                        None,
                    ))
                }
                ConnectorState::Problem(why) => {
                    return Err(ErrorData::invalid_request(
                        format!("{connector}: {why}"),
                        None,
                    ))
                }
            }
        }
        let stored = catalog::stored(&proxy.host.dir, connector)
            .into_iter()
            .find(|t| t.name == tool);
        // Only what the listing offers right now may run; the server is not
        // contacted otherwise.
        let limit = proxy.host.name_limit;
        let Some(stored) = stored
            .filter(|t| listed_name(connector, t, mode, &marks, limit).as_deref() == Some(&name))
        else {
            return Err(not_available());
        };
        // A tool that reads runs; any other waits for the person, before
        // any server is contacted.
        let mut retry = reads(&stored, &marks);
        if !retry {
            retry = proxy
                .approve(
                    &self.who,
                    &name,
                    connector,
                    &stored,
                    &kind,
                    request.arguments.as_ref(),
                )
                .await?;
        }
        let upstream = proxy.upstream(connector).ok_or_else(not_available)?;
        request.name = tool.to_string().into();
        Ok(upstream.call(request, retry).await?.into())
    }
}
