# kyra-mcp-proxy

A generic MCP proxy. One MCP endpoint sits in front of many local and remote
MCP servers ("connectors"), names their tools `<connector>__<tool>`, and gates
which tools a client may see and call.

## What a program supplies

A program embeds the crate by building a `Host`:

- `secrets`: a `Secrets` store (`get`, `put`, `delete`).
- `approver`: an `Approver` that asks the person to allow a tool call or to
  pair a connecting program.
- `browser`: a function that opens a URL in the person's browser.
- `dir`: the directory where the proxy keeps its files.
- `extra`: optional `Extra` tools the host adds next to the connectors' own.
- `name_limit`: the longest qualified tool name the host's client accepts.
- `app_name`: the name shown in "Open {app_name} to approve this."

## Credentials

Credentials live only behind `Secrets`. They never appear in a file, an
argument list, a log, an error message or an approval preview.
