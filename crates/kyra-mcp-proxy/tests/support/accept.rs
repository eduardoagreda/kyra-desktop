//! The person's yes to a connector's read tools, for a connector added with
//! `add`: what its server declares read only does not run before it.

use kyra_mcp_proxy::proxy::{Choice, Proxy, Suggestion};

/// Accepts every stored tool of `connector` that its server declares read only.
pub async fn accept_declared(proxy: &Proxy, connector: &str) {
    let tools = proxy.tools(connector).await.unwrap();
    let choices: Vec<_> = tools
        .into_iter()
        .filter(|t| t.suggestion == Suggestion::Reads)
        .map(|t| Choice {
            tool: t.tool.name.to_string(),
            fingerprint: t.fingerprint,
            reads: true,
        })
        .collect();
    proxy.decide(connector, &choices).await.unwrap();
}

/// Accepts `tool` of `connector` as it is stored.
#[allow(dead_code)]
pub async fn accept(proxy: &Proxy, connector: &str, tool: &str) {
    let tools = proxy.tools(connector).await.unwrap();
    let shown = tools.into_iter().find(|t| t.tool.name == tool).unwrap();
    let choice = Choice {
        tool: tool.to_string(),
        fingerprint: shown.fingerprint,
        reads: true,
    };
    proxy.decide(connector, &[choice]).await.unwrap();
}
