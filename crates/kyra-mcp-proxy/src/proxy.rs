//! The proxy: one endpoint for every connector. This half answers listings
//! from the stored tool lists; calls come later.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rmcp::model::{
    ErrorData, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler};

use crate::catalog;
use crate::gate::{offered, qualified};
use crate::host::{ClientIdentity, Host, Proof};
use crate::settings::{self, Loaded, Settings, SettingsError};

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
        for c in &self.settings().connectors {
            for mut tool in catalog::stored(&self.host.dir, &c.name) {
                if !offered(&tool, c.mode, &c.marks) {
                    continue;
                }
                let original = tool.name.to_string();
                let Some(name) = qualified(&c.name, &original, self.host.name_limit) else {
                    problems.push((
                        c.name.clone(),
                        format!("tool {original} was left out: its name is too long"),
                    ));
                    continue;
                };
                if !taken.insert(name.clone()) {
                    problems.push((
                        c.name.clone(),
                        format!("tool {original} was left out: its name clashes with another tool"),
                    ));
                    continue;
                }
                tool.name = name.into();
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
}
