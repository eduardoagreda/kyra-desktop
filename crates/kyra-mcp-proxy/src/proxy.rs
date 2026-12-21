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
use crate::gate::{offered, qualified, reads, split};
use crate::host::{ClientIdentity, Host, Proof};
use crate::local::Local;
use crate::settings::{self, Kind, Loaded, Settings, SettingsError};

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
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Settings(e) => e.fmt(f),
        }
    }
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
    /// One per local connector, made on first use and shared by every client.
    locals: Mutex<HashMap<String, Arc<Local>>>,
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
            locals: Mutex::new(HashMap::new()),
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

    /// Tools left out, as `(connector, reason)`.
    pub fn problems(&self) -> Vec<(String, String)> {
        self.listing().problems
    }

    fn settings(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The shared local server of connector `name`, if it is a local one.
    fn local(&self, name: &str) -> Option<Arc<Local>> {
        let mut locals = self.locals.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(local) = locals.get(name) {
            return Some(Arc::clone(local));
        }
        let (command, args, env) = {
            let settings = self.settings();
            let connector = settings.connectors.iter().find(|c| c.name == name)?;
            match &connector.kind {
                Kind::Local { command, args, env } => (command.clone(), args.clone(), env.clone()),
                Kind::Remote { .. } => return None,
            }
        };
        let local = Arc::new(Local::new(
            name,
            command,
            args,
            env,
            Arc::clone(&self.host.secrets),
            self.host.dir.clone(),
            self.options,
        ));
        locals.insert(name.to_string(), Arc::clone(&local));
        Some(local)
    }

    /// Asks a local connector's server for its tools, starting it if needed,
    /// and stores the answer for later listings.
    pub async fn refresh_tools(&self, connector: &str) -> Result<usize, ErrorData> {
        let local = self.local(connector).ok_or_else(|| {
            ErrorData::invalid_params(format!("{connector}: no such local connector"), None)
        })?;
        Ok(local.list().await?.len())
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
            .map(|c| (c.name.clone(), c.mode, c.marks.clone()))
            .collect();
        for (name, mode, marks) in &connectors {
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
                let Some(full) = qualified(name, &original, self.host.name_limit) else {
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
        let unknown = || ErrorData::invalid_params(format!("unknown tool {}", request.name), None);
        if !proxy.is_paired(&self.who) {
            return Err(unknown());
        }
        let name = request.name.to_string();
        let (connector, tool) = split(&name).ok_or_else(unknown)?;
        let (mode, marks) = proxy
            .settings()
            .connectors
            .iter()
            .find(|c| c.name == connector)
            .map(|c| (c.mode, c.marks.clone()))
            .ok_or_else(unknown)?;
        let stored = catalog::stored(&proxy.host.dir, connector)
            .into_iter()
            .find(|t| t.name == tool);
        // Only what the listing offers right now may run; the server is not
        // contacted otherwise. Asking the host to approve the tool comes later (K6).
        let Some(stored) = stored.filter(|t| offered(t, mode, &marks)) else {
            return Err(ErrorData::invalid_params(
                format!("{name} is not available"),
                None,
            ));
        };
        let local = proxy.local(connector).ok_or_else(unknown)?;
        let retry = reads(&stored, &marks);
        request.name = tool.to_string().into();
        Ok(local.call(request, retry).await?.into())
    }
}
