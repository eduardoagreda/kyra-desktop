//! A stdio MCP server for tests. Its tools are `read`, `query`, `drop` and
//! `whoami`. Environment: `FAKE_TOKEN` is echoed by `whoami`; `FAKE_NOISE=1`
//! prints a line that is not JSON before speaking; `FAKE_HANG=1` never answers
//! `initialize`; `FAKE_STARTS` names a file that gets one line per start.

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

struct Fake;

impl ServerHandler for Fake {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(vec![
            tool("read", Some(ToolAnnotations::new().read_only(true))),
            tool("query", None),
            tool("drop", Some(ToolAnnotations::new().destructive(true))),
            tool("whoami", None),
        ]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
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
        writeln!(file, "start")?;
    }
    if std::env::var("FAKE_NOISE").as_deref() == Ok("1") {
        println!("this line is not JSON");
    }
    if std::env::var("FAKE_HANG").as_deref() == Ok("1") {
        std::future::pending::<()>().await;
    }
    let service = Fake.serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}
