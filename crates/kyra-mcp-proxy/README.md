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

## Remote connectors

A remote connector is an MCP server reached over streamable HTTP. It signs in
one of three ways:

- **None.**
- **A header** whose value the person pastes once, kept as the secret
  `connector/<name>/header`.
- **OAuth**, following the MCP authorization spec: protected resource
  metadata, PKCE, and dynamic client registration under the host's
  `app_name` unless a client id is given. The credentials are kept as the
  secret `connector/<name>/oauth`.

`Proxy::sign_in` is the only thing that opens the person's browser; the host
calls it when the person asks. It waits up to 5 minutes for the browser to
come back to `http://127.0.0.1:<port>/callback`, then lists the connector's
tools once and stores them. Until then the connector lists no tools and a
call answers "<name>: sign in first, in {app_name}'s connectors". A token the
server refuses is refreshed once; refused again, the credentials are dropped
and the connector needs a new sign-in. `Proxy::state` tells which, without
contacting the server, and `Proxy::sign_out` forgets the credentials.

rmcp's `auth` feature does discovery, registration, the token exchange and
refreshing. Two pieces are written in this crate (`src/remote.rs`): the
credential store over the host's `Secrets`, and the loopback listener that
receives the browser's callback.

## Credentials

Credentials live only behind `Secrets`. They never appear in a file, an
argument list, a log, an error message or an approval preview.
