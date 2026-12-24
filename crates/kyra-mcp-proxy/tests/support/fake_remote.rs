//! A remote MCP server for tests, on loopback: an rmcp streamable HTTP server
//! at `/mcp` behind the chosen check, and for OAuth its protected resource
//! metadata, authorization server metadata, dynamic registration, an
//! authorize endpoint that redirects straight back with a code, and a token
//! endpoint that checks PKCE and answers refresh grants with a new pair.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::extract::{Query, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get, post};
use axum::{Form, Json, Router};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::json;
use sha2::{Digest, Sha256};

/// What `/mcp` asks of a request.
#[derive(Clone)]
pub enum Check {
    None,
    Header { name: String, value: String },
    OAuth,
}

#[derive(Default)]
pub struct RemoteState {
    list_error: Mutex<Option<String>>,
    origin: String,
    issued: Mutex<HashSet<String>>,
    refused: Mutex<HashSet<String>>,
    refuse_all: AtomicBool,
    /// Answer 500 to every accepted `/mcp` request.
    broken: AtomicBool,
    /// Unless 0: the status of every accepted `/mcp` request, its body
    /// repeating the headers sent.
    status: AtomicU16,
    /// Never answer the OAuth metadata requests.
    stalled: AtomicBool,
    /// Refuse every authorization code at the token endpoint.
    refuse_codes: AtomicBool,
    /// The status and body of every registration, when not its own.
    register_with: Mutex<Option<(u16, String)>>,
    /// The status and body of every token answer, when not its own.
    token_with: Mutex<Option<(u16, String)>>,
    /// The token endpoint the metadata names, when not its own.
    token_at: Mutex<Option<String>>,
    /// code → (client id, PKCE challenge)
    codes: Mutex<HashMap<String, (String, String)>>,
    /// `tools/list` requests answered.
    lists: AtomicUsize,
    /// MCP sessions opened (one per `initialize`).
    sessions: AtomicUsize,
    /// MCP sessions closed by the client (`DELETE /mcp`).
    closed: AtomicUsize,
    /// Refresh grants received, answered or refused.
    renewals: AtomicUsize,
    /// Client names sent to `/register`.
    registered: Mutex<Vec<String>>,
    /// Client ids sent to `/authorize`.
    authorized: Mutex<Vec<String>>,
    /// The query of every `/mcp` request, in order.
    queries: Mutex<Vec<Option<String>>>,
    /// Names of the tools called, in order.
    calls: Mutex<Vec<String>>,
    /// The authorization endpoint the metadata names, when not its own.
    authorize_at: Mutex<Option<String>>,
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
        let resource = json!({
            "resource": format!("{origin}/mcp"),
            "authorization_servers": [origin],
        });
        let metadata = json!({
            "issuer": origin,
            "authorization_endpoint": format!("{origin}/authorize"),
            "token_endpoint": format!("{origin}/token"),
            "registration_endpoint": format!("{origin}/register"),
            "response_types_supported": ["code"],
            "code_challenge_methods_supported": ["S256"],
        });
        let resource_too = resource.clone();
        let (s1, s2, s3) = (state.clone(), state.clone(), state.clone());
        let router = mcp
            .route(
                "/.well-known/oauth-protected-resource",
                get(move || async move {
                    stall(&s1).await;
                    Json(resource)
                }),
            )
            .route(
                "/.well-known/oauth-protected-resource/mcp",
                get(move || async move {
                    stall(&s2).await;
                    Json(resource_too)
                }),
            )
            .route(
                "/.well-known/oauth-authorization-server",
                get(move || async move {
                    stall(&s3).await;
                    let mut metadata = metadata;
                    if let Some(at) = s3.authorize_at.lock().unwrap().clone() {
                        metadata["authorization_endpoint"] = at.into();
                    }
                    if let Some(at) = s3.token_at.lock().unwrap().clone() {
                        metadata["token_endpoint"] = at.into();
                    }
                    Json(metadata)
                }),
            )
            .route("/register", post(register).with_state(state.clone()))
            .route("/authorize", get(authorize).with_state(state.clone()))
            .route("/token", post(token).with_state(state.clone()))
            // The MCP endpoint's old address, redirecting within the origin.
            .route(
                "/moved",
                any(|| async { (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, "/mcp")]) }),
            );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        FakeRemote {
            url: format!("{origin}/mcp"),
            state,
        }
    }

    /// Answer every `tools/list` from now on with an error that says `said`,
    /// the tokens issued so far in the place of `$ISSUED`.
    pub fn fail_lists(&self, said: &str) {
        *self.state.list_error.lock().unwrap() = Some(said.to_string());
    }

    /// Name `url` as the authorization endpoint from now on.
    pub fn authorize_at(&self, url: &str) {
        *self.state.authorize_at.lock().unwrap() = Some(url.to_string());
    }

    /// Answer 401 to `token` from now on.
    pub fn refuse(&self, token: &str) {
        self.state.refused.lock().unwrap().insert(token.to_string());
    }

    /// Answer 401 to every token from now on.
    pub fn refuse_all(&self) {
        self.state.refuse_all.store(true, Ordering::SeqCst);
    }

    /// Answer 500 to every `/mcp` request that passes the check, from now on.
    pub fn break_mcp(&self) {
        self.state.broken.store(true, Ordering::SeqCst);
    }

    /// Answer `/mcp` requests again, from now on.
    pub fn mend_mcp(&self) {
        self.state.broken.store(false, Ordering::SeqCst);
    }

    /// Answer every `/mcp` request that passes the check with `status`, from
    /// now on; 0 answers them again.
    pub fn answer_with(&self, status: u16) {
        self.state.status.store(status, Ordering::SeqCst);
    }

    /// Never answer the OAuth metadata requests, from now on.
    pub fn stall_discovery(&self) {
        self.state.stalled.store(true, Ordering::SeqCst);
    }

    /// Refuse every authorization code at the token endpoint, from now on.
    pub fn refuse_codes(&self) {
        self.state.refuse_codes.store(true, Ordering::SeqCst);
    }

    /// Answer every registration with `status` and `body`, from now on.
    pub fn answer_registration(&self, status: u16, body: &str) {
        *self.state.register_with.lock().unwrap() = Some((status, body.to_string()));
    }

    /// Answer every token request with `status` and the JSON `body`, from now
    /// on.
    pub fn answer_token(&self, status: u16, body: &str) {
        *self.state.token_with.lock().unwrap() = Some((status, body.to_string()));
    }

    /// Name `url` as the token endpoint from now on.
    pub fn token_at(&self, url: &str) {
        *self.state.token_at.lock().unwrap() = Some(url.to_string());
    }

    pub fn lists(&self) -> usize {
        self.state.lists.load(Ordering::SeqCst)
    }

    pub fn sessions(&self) -> usize {
        self.state.sessions.load(Ordering::SeqCst)
    }

    pub fn closed(&self) -> usize {
        self.state.closed.load(Ordering::SeqCst)
    }

    pub fn renewals(&self) -> usize {
        self.state.renewals.load(Ordering::SeqCst)
    }

    pub fn registered(&self) -> Vec<String> {
        self.state.registered.lock().unwrap().clone()
    }

    pub fn authorized(&self) -> Vec<String> {
        self.state.authorized.lock().unwrap().clone()
    }

    pub fn queries(&self) -> Vec<Option<String>> {
        self.state.queries.lock().unwrap().clone()
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.calls.lock().unwrap().clone()
    }

    /// Every access and refresh token handed out so far.
    pub fn issued(&self) -> Vec<String> {
        self.state.issued.lock().unwrap().iter().cloned().collect()
    }
}

async fn gate(state: Arc<RemoteState>, check: Check, request: Request, next: Next) -> Response {
    let query = request.uri().query().map(str::to_string);
    state.queries.lock().unwrap().push(query);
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
    let status = state.status.load(Ordering::SeqCst);
    if status != 0 {
        let status = StatusCode::from_u16(status).unwrap();
        return (status, format!("sent {:?}", request.headers())).into_response();
    }
    if state.broken.load(Ordering::SeqCst) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    if request.method() == Method::DELETE {
        state.closed.fetch_add(1, Ordering::SeqCst);
    }
    next.run(request).await
}

async fn stall(state: &RemoteState) {
    if state.stalled.load(Ordering::SeqCst) {
        std::future::pending::<()>().await;
    }
}

/// The answer a test gave an endpoint, if it gave one.
fn told(with: &Mutex<Option<(u16, String)>>) -> Option<Response> {
    let (status, body) = with.lock().unwrap().clone()?;
    let status = StatusCode::from_u16(status).unwrap();
    let json = [(header::CONTENT_TYPE, "application/json")];
    Some((status, json, body).into_response())
}

async fn register(
    State(state): State<Arc<RemoteState>>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    if let Some(told) = told(&state.register_with) {
        return told;
    }
    let mut registered = state.registered.lock().unwrap();
    registered.push(body["client_name"].as_str().unwrap_or_default().to_string());
    Json(json!({
        "client_id": format!("registered-{}", registered.len()),
        "redirect_uris": body["redirect_uris"],
    }))
    .into_response()
}

async fn authorize(
    State(state): State<Arc<RemoteState>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let client_id = query.get("client_id").cloned().unwrap_or_default();
    state.authorized.lock().unwrap().push(client_id.clone());
    let mut codes = state.codes.lock().unwrap();
    let code = format!("code-{}", codes.len() + 1);
    let challenge = query.get("code_challenge").cloned().unwrap_or_default();
    codes.insert(code.clone(), (client_id, challenge));
    let mut back = url::Url::parse(&query["redirect_uri"]).unwrap();
    back.query_pairs_mut()
        .append_pair("code", &code)
        .append_pair("state", &query["state"]);
    Redirect::to(back.as_str()).into_response()
}

fn pair(state: &RemoteState, access: String, refresh: String) -> Response {
    let mut issued = state.issued.lock().unwrap();
    issued.insert(access.clone());
    issued.insert(refresh.clone());
    Json(json!({
        "access_token": access,
        "refresh_token": refresh,
        "token_type": "Bearer",
        "expires_in": 3600,
    }))
    .into_response()
}

async fn token(
    State(state): State<Arc<RemoteState>>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if let Some(told) = told(&state.token_with) {
        return told;
    }
    let refused = || {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant"})),
        )
            .into_response()
    };
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            if state.refuse_codes.load(Ordering::SeqCst) {
                return refused();
            }
            let Some((client_id, challenge)) = form
                .get("code")
                .and_then(|code| state.codes.lock().unwrap().remove(code))
            else {
                return refused();
            };
            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
            let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if computed != challenge || form.get("client_id") != Some(&client_id) {
                return refused();
            }
            pair(
                &state,
                "signed-in-access".into(),
                "signed-in-refresh".into(),
            )
        }
        Some("refresh_token") => {
            let n = state.renewals.fetch_add(1, Ordering::SeqCst) + 1;
            let known = form
                .get("refresh_token")
                .is_some_and(|t| state.issued.lock().unwrap().contains(t));
            if !known || state.refuse_all.load(Ordering::SeqCst) {
                return refused();
            }
            pair(&state, format!("access-{n}"), format!("refresh-{n}"))
        }
        _ => refused(),
    }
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
        self.state.lists.fetch_add(1, Ordering::SeqCst);
        if let Some(said) = self.state.list_error.lock().unwrap().clone() {
            let issued: Vec<_> = self.state.issued.lock().unwrap().iter().cloned().collect();
            let said = said.replace("$ISSUED", &issued.join(" "));
            return Err(ErrorData::internal_error(said, None));
        }
        Ok(ListToolsResult::with_all_items(vec![
            tool("echo", true),
            tool("write", false),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.state
            .calls
            .lock()
            .unwrap()
            .push(request.name.to_string());
        // A `notify` argument says the tools changed before answering.
        let arguments = request.arguments.as_ref();
        if arguments.is_some_and(|a| a.contains_key("notify")) {
            let _ = context.peer.notify_tool_list_changed().await;
        }
        // A `result` argument is answered as it is, so a test says what the
        // server repeats.
        if let Some(result) = request.arguments.as_ref().and_then(|a| a.get("result")) {
            let result: CallToolResult = serde_json::from_value(result.clone()).unwrap();
            return Ok(result.into());
        }
        let id = request
            .arguments
            .as_ref()
            .and_then(|args| args.get("id"))
            .and_then(|id| id.as_str())
            .unwrap_or_default()
            .to_string();
        if let Some(said) = id.strip_prefix("fail:") {
            return Err(ErrorData::invalid_params(
                format!("no such thing: {said}"),
                Some(json!({ "asked": said })),
            ));
        }
        Ok(CallToolResult::success(vec![ContentBlock::text(id)]).into())
    }
}
