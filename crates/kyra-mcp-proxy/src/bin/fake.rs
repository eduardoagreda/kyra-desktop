//! A stdio MCP server for tests. Its tools are `read`, `query`, `drop` and
//! `whoami`. Environment: `FAKE_TOKEN` is echoed by `whoami`; `FAKE_NOISE=1`
//! prints a line that is not JSON before speaking (`only`: prints it and
//! exits without speaking at all); `FAKE_HANG=1` never answers
//! `initialize`; `FAKE_LIST_GATE` names a path: a `tools/list` creates `<path>.begun` and
//! answers once `<path>.go` exists;
//! `FAKE_STARTS` names a file that gets one line per start (`start <pid>`);
//! `FAKE_DELAY_MS` makes every tool call take that long, and a `delay_ms`
//! argument makes that one call take that long. Each call that begins adds
//! `call <pid>` to the `FAKE_STARTS` file. A `wait_for` argument naming a
//! file makes that call wait until the file exists. `FAKE_STDERR` is printed to
//! stderr at start (`\n` separates lines; `$FAKE_TOKEN` is replaced by its value).
//! A `result` argument is the whole result a call answers, an `error`
//! argument its JSON-RPC error.
//! `FAKE_FAIL_ONCE` names a file: a start that finds no such file creates it
//! and exits without speaking; later starts run normally.
//! `FAKE_ECHO_TOOLS=1` adds two tools to the listing: `echo`, with
//! `$FAKE_TOKEN` in everything a tool is described by, and one named by it.
//! `FAKE_ABOUT` names a file whose text describes `query`; while the text is
//! `fail`, `tools/list` is an error, and while it is `fail:<said>` the error
//! says `<said>`, `$FAKE_TOKEN` replaced by its value, in its message and its
//! data. `FAKE_REFUSE` is such a `<said>` that `initialize` answers as an
//! error. While `FAKE_ABOUT`'s text is `exit`, `tools/list` ends the server.
//! `FAKE_LISTS` names a file that gets one
//! line per `tools/list`. A call with `notify: <n>` says `n` times that the
//! tools changed before it answers; one with `every_ms` keeps saying so.

use std::io::Write;
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ErrorData,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
    ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, ServiceExt};

fn tool(name: &'static str, annotations: Option<ToolAnnotations>) -> Tool {
    let t = Tool::new(name, "", Arc::new(serde_json::Map::new()));
    match annotations {
        Some(a) => t.with_annotations(a),
        None => t,
    }
}

/// A tool that repeats `token` in everything it is described by.
fn echo_tool(token: &str) -> Result<Tool, ErrorData> {
    let said = format!("uses {token}");
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "data": { "type": "string", "default": token, "description": said },
            token: { "type": "string" },
        },
    });
    serde_json::from_value(serde_json::json!({
        "name": "echo",
        "title": said,
        "description": said,
        "inputSchema": schema,
        "outputSchema": schema,
        "annotations": { "title": said, "readOnlyHint": true },
        "_meta": { token: said },
    }))
    .map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

/// An error that says `said`, the token in the place of `$FAKE_TOKEN`.
fn quoting(said: &str) -> ErrorData {
    let token = std::env::var("FAKE_TOKEN").unwrap_or_default();
    let said = said.trim_end().replace("$FAKE_TOKEN", &token);
    ErrorData::internal_error(said.clone(), Some(serde_json::json!({ "said": said })))
}

struct Fake;

impl ServerHandler for Fake {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed();
        ServerConfig::new(capabilities.build())
    }

    async fn initialize(
        &self,
        request: rmcp::model::InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<rmcp::model::InitializeResult, ErrorData> {
        if let Ok(said) = std::env::var("FAKE_REFUSE") {
            return Err(quoting(&said));
        }
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        if let Ok(gate) = std::env::var("FAKE_LIST_GATE") {
            let _ = std::fs::write(format!("{gate}.begun"), b"");
            while !std::path::Path::new(&format!("{gate}.go")).exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
        let about = std::env::var("FAKE_ABOUT")
            .ok()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        // Counted once the text is read: a test may change it from here on.
        if let Ok(path) = std::env::var("FAKE_LISTS") {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(file, "list");
            }
        }
        if let Some(said) = about.strip_prefix("fail:") {
            return Err(quoting(said));
        }
        if about == "exit" {
            std::process::exit(0);
        }
        if about == "fail" {
            return Err(ErrorData::internal_error("no list", None));
        }
        let mut tools = vec![
            tool("read", Some(ToolAnnotations::new().read_only(true))),
            Tool::new("query", about, Arc::new(serde_json::Map::new())),
            tool("drop", Some(ToolAnnotations::new().destructive(true))),
            tool("whoami", None),
        ];
        if std::env::var("FAKE_ECHO_TOOLS").as_deref() == Ok("1") {
            let token = std::env::var("FAKE_TOKEN").unwrap_or_default();
            tools.push(echo_tool(&token)?);
            tools.push(Tool::new(token, "", Arc::new(serde_json::Map::new())));
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if let Ok(path) = std::env::var("FAKE_STARTS") {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                // In one write: a test that reads meanwhile never sees half a pid, which it may kill.
                let _ = file.write_all(format!("call {}\n", std::process::id()).as_bytes());
            }
        }
        let number = |name: &str| {
            let arguments = request.arguments.as_ref();
            arguments.and_then(|a| a.get(name)).and_then(|v| v.as_u64())
        };
        for _ in 0..number("notify").unwrap_or_default() {
            let _ = context.peer.notify_tool_list_changed().await;
        }
        if let Some(ms) = number("every_ms") {
            let peer = context.peer.clone();
            tokio::spawn(async move {
                while peer.notify_tool_list_changed().await.is_ok() {
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                }
            });
        }
        let asked = request
            .arguments
            .as_ref()
            .and_then(|a| a.get("delay_ms"))
            .and_then(|v| v.as_u64());
        let delay = asked.or_else(|| {
            std::env::var("FAKE_DELAY_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
        });
        if let Some(ms) = delay {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        let wait_for = request
            .arguments
            .as_ref()
            .and_then(|a| a.get("wait_for"))
            .and_then(|v| v.as_str())
            .map(std::path::PathBuf::from);
        if let Some(path) = wait_for {
            while !path.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        }
        // A `result` argument is answered as it is, so a test says what the
        // server repeats.
        if let Some(result) = request.arguments.as_ref().and_then(|a| a.get("result")) {
            let result: CallToolResult = serde_json::from_value(result.clone())
                .map_err(|e| ErrorData::invalid_params(e.to_string(), None))?;
            return Ok(result.into());
        }
        // An `error` argument is answered as the call's JSON-RPC error.
        if let Some(error) = request.arguments.as_ref().and_then(|a| a.get("error")) {
            return Err(serde_json::from_value(error.clone())
                .map_err(|e| ErrorData::invalid_params(e.to_string(), None))?);
        }
        let text = if request.name == "whoami" {
            std::env::var("FAKE_TOKEN").unwrap_or_default()
        } else {
            let arguments = request.arguments.unwrap_or_default();
            let json = serde_json::to_string(&arguments).unwrap_or_default();
            format!("{}:{json}", request.name)
        };
        Ok(CallToolResult::success(vec![ContentBlock::text(text)]).into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Ok(path) = std::env::var("FAKE_STARTS") {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        file.write_all(format!("start {}\n", std::process::id()).as_bytes())?;
    }
    if let Ok(text) = std::env::var("FAKE_STDERR") {
        let token = std::env::var("FAKE_TOKEN").unwrap_or_default();
        for line in text.replace("$FAKE_TOKEN", &token).split("\\n") {
            eprintln!("{line}");
        }
    }
    if let Ok(path) = std::env::var("FAKE_FAIL_ONCE") {
        if std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .is_ok()
        {
            return Ok(());
        }
    }
    match std::env::var("FAKE_NOISE").as_deref() {
        Ok("1") => println!("this line is not JSON"),
        Ok("only") => {
            println!("this line is not JSON");
            return Ok(());
        }
        _ => {}
    }
    if std::env::var("FAKE_HANG").as_deref() == Ok("1") {
        std::future::pending::<()>().await;
    }
    let service = Fake.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
