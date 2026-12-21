//! A remote MCP server for tests, on loopback: an rmcp streamable HTTP server
//! at `/mcp` behind the chosen check.

#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::json;

/// What `/mcp` asks of a request.
#[derive(Clone)]
pub enum Check {
    None,
    Header { name: String, value: String },
    OAuth,
}

#[derive(Default)]
pub struct RemoteState {
    origin: String,
    issued: Mutex<HashSet<String>>,
    refused: Mutex<HashSet<String>>,
    refuse_all: AtomicBool,
    /// MCP sessions opened (one per `initialize`).
    sessions: AtomicUsize,
    /// MCP sessions closed by the client (`DELETE /mcp`).
    closed: AtomicUsize,
    /// Names of the tools called, in order.
    calls: Mutex<Vec<String>>,
}

pub struct FakeRemote {
    /// The MCP endpoint, `http://127.0.0.1:<port>/mcp`.
    pub url: String,
    state: Arc<RemoteState>,
}

impl FakeRemote {
    pub async fn start(check: Check) -> FakeRemote {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(RemoteState {
            origin: origin.clone(),
            ..Default::default()
        });

        let mcp_state = state.clone();
        let service: StreamableHttpService<Fake, LocalSessionManager> = StreamableHttpService::new(
            move || {
                Ok(Fake {
                    state: mcp_state.clone(),
                })
            },
            Default::default(),
            StreamableHttpServerConfig::default(),
        );
        let checked = state.clone();
        let mcp = Router::new()
            .route_service("/mcp", service)
            .layer(middleware::from_fn(move |request: Request, next: Next| {
                let state = checked.clone();
                let check = check.clone();
                async move { gate(state, check, request, next).await }
            }));
        tokio::spawn(async move { axum::serve(listener, mcp).await.unwrap() });
        FakeRemote {
            url: format!("{origin}/mcp"),
            state,
        }
    }

    /// Answer 401 to `token` from now on.
    pub fn refuse(&self, token: &str) {
        self.state.refused.lock().unwrap().insert(token.to_string());
    }

    /// Answer 401 to every token from now on.
    pub fn refuse_all(&self) {
        self.state.refuse_all.store(true, Ordering::SeqCst);
    }

    pub fn sessions(&self) -> usize {
        self.state.sessions.load(Ordering::SeqCst)
    }

    pub fn closed(&self) -> usize {
        self.state.closed.load(Ordering::SeqCst)
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.calls.lock().unwrap().clone()
    }
}

async fn gate(state: Arc<RemoteState>, check: Check, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let accepted = match &check {
        Check::None => true,
        Check::Header { name, value } => {
            headers.get(name.as_str()).and_then(|v| v.to_str().ok()) == Some(value.as_str())
        }
        Check::OAuth => headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|token| {
                !state.refuse_all.load(Ordering::SeqCst)
                    && state.issued.lock().unwrap().contains(token)
                    && !state.refused.lock().unwrap().contains(token)
            }),
    };
    if !accepted {
        let challenge = format!(
            "Bearer error=\"invalid_token\", resource_metadata=\"{}/.well-known/oauth-protected-resource\"",
            state.origin
        );
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, challenge)],
        )
            .into_response();
    }
    if request.method() == Method::DELETE {
        state.closed.fetch_add(1, Ordering::SeqCst);
    }
    next.run(request).await
}

#[derive(Clone)]
struct Fake {
    state: Arc<RemoteState>,
}

fn tool(name: &str, read_only: bool) -> Tool {
    let schema = json!({"type": "object", "properties": {"id": {"type": "string"}}})
        .as_object()
        .unwrap()
        .clone();
    let mut annotations = ToolAnnotations::new();
    annotations.read_only_hint = Some(read_only);
    Tool::new(name.to_string(), format!("{name} test tool"), schema).with_annotations(annotations)
}

impl ServerHandler for Fake {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn initialize(
        &self,
        request: rmcp::model::InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::InitializeResult, ErrorData> {
        self.state.sessions.fetch_add(1, Ordering::SeqCst);
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![
            tool("echo", true),
            tool("write", false),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.state
            .calls
            .lock()
            .unwrap()
            .push(request.name.to_string());
        let id = request
            .arguments
            .as_ref()
            .and_then(|args| args.get("id"))
            .and_then(|id| id.as_str())
            .unwrap_or_default()
            .to_string();
        Ok(CallToolResult::success(vec![ContentBlock::text(id)]).into())
    }
}
