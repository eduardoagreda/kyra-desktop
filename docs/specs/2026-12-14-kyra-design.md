# Kyra — design v1

**Status:** design for approval · **Date:** 2026-12-14 · **Name:** Kyra (after the author's husky)

## 1. Intent

The author's workflow is already agentic: they work in the terminal and the agents (Claude Code, Codex) write almost
everything, guided by gentle-ai (ODD, RDD, `odd/tasks`, Engram, CodeGraph). Today the only place they see code is GitHub
(PRs, reviews, deploys), and they see it late, when the work is already done.

Kyra is their **live workspace** on macOS: a terminal of its own and, around it, panels where they see **as it happens**
what the agents produce, the decisions being made, and which code they affect. The goal is for the human's mental context
to keep pace with the agents' work.

### Guiding principle

**Transparency so the human can decide** ("Iron Man decides, Jarvis executes"; always a human in the loop). Everything the
agent **produces** that needs review is visible in Kyra: code blocks, diffs, decisions, test evidence. What is **not**
shown is the noise: background processes and the raw output of commands. Kyra filters for the human and does not dump
everything that happens.

## 2. Goals, non-goals and anti-goals

**v1 goals**
1. An integrated, normal terminal: `claude`, `codex`, `zellij` or any command runs the same as in the macOS Terminal.
2. A live view of per-file diffs and of the code blocks the agents generate.
3. A view of the workflow's `.md` artifacts (`odd/tasks/*.md`, specs, plans, WIKI) while they are being written.
4. Decisions connected to their impact: Engram, the `## Log` of `odd/tasks`, and CodeGraph (who depends on what changed).
5. Several agents in parallel: see what each one is doing and detect when they collide (see §6.3).
6. GitHub inside Kyra: PRs, diff, comments, checks and deploy status; also, follow what the agent is reading when it
   reviews a PR.
7. Container logs (Docker/OrbStack) organized by compose project and by container.
8. An e2e and smoke test evidence panel: API responses plus front-end captures (video as secondary).
9. Credentials that the human sees and the agent cannot read (sandbox, §7).
10. Lightweight: a RAM budget measured against VS Code (§8).

**v1 non-goals**
- It is not a code editor. There is no LSP, Tree-sitter, autocomplete, or editing as a core function.
- No accept/reject buttons. The human answers the agents by **typing text in the terminal**, as they do today.
- No APU or Roshi in v1 (§10).
- macOS only.

**Anti-goals** (failure even if it works)
- **Kyra gets into the terminal.** Warp turned the terminal into the agent and that broke the author's flow. Kyra's
  terminal never intercepts, rewrites or "assists" what is typed.
- **Kyra drowns the human in noise.** If reviewing requires reading everything that happened, Kyra failed.
- **Kyra is as heavy as VS Code.**
- **Kyra depends on a model provider.** It observes what the agents produce; it does not integrate with any provider's API.

## 3. Constraints

- macOS (Apple Silicon), desktop app.
- Decided stack: **Tauri 2 + Svelte 5 + TypeScript + xterm.js**, with the backend in **Rust**.
- Secrets never enter logs, the output the agent sees, or telemetry.
- Engram and CodeGraph remain independent systems: Kyra **reads** them and neither replaces nor modifies them.
- Product and docs prose may be in Spanish (Mexican); code, identifiers and comments are in English.

## 4. Approaches considered

| Approach | Pros | Cons | Verdict |
|---|---|---|---|
| **Tauri 2 + Svelte 5 + xterm.js, Rust backend** | What is shown most (Markdown, Mermaid, diffs, images) is rendered on the web with mature libraries; Rust for PTY, watchers, SQLite and `gh`; Rust→UI streaming with `tauri::ipc::Channel` (verified on tauri.app). | Not 100% native; RAM is measured, not assumed. | **Chosen** |
| Native SwiftUI + SwiftTerm | The best Mac feel and the best performance. | Markdown, Mermaid and diffs end up in a WKWebView anyway; tied to macOS; Swift is not in the author's stack. | Rejected |
| Start from Zed | Already comes with a terminal, git and an agent panel. | Its extensions only add languages, themes, debuggers, snippets and MCP servers; **not custom panels** (verified on zed.dev/docs/extensions). It would mean maintaining a huge fork. | Rejected |
| Electron / TUI | — | Electron is too heavy; a TUI cannot display Mermaid, images or Markdown well. | Rejected outright |

## 5. Architecture

```
┌──────────────────────────── Kyra.app (Tauri) ────────────────────────────┐
│ UI (Svelte 5, WKWebView)                                                 │
│  Terminal(xterm.js) · Agents · Diffs/Code · .md artifacts ·              │
│  Decisions · GitHub · Container logs · Evidence · Credentials            │
│            ▲ tauri::ipc::Channel (streams)      │ commands               │
│ Backend (Rust)                                   ▼                        │
│  pty · sessions · fs_watch · git · agent_events · engram · codegraph ·   │
│  github(gh) · containers(docker API) · evidence · secrets_broker ·       │
│  sandbox(Seatbelt)                                                       │
└──────────────────────────────────────────────────────────────────────────┘
     │ PTY inside the sandbox           │ reads                    │ outside the sandbox
  agents (claude, codex…)      disk · git · Engram · CodeGraph · gh · docker   credentials broker
```

Data sources (everything read-only, except the PTY and the broker):

| Source | What it provides | How |
|---|---|---|
| Disk + git of each session's repo/worktree | live diffs, `.md` artifacts, evidence | file watcher scoped to the open repos, `git diff` |
| Agent tool events | which file it reads, which PR it opens, which code block it writes | Claude Code and Codex hooks (the same mechanism APU installs in `worker/local/install.py`), plus the session history Claude Code keeps on disk. **Codex: verify** what it exposes before promising it. |
| Engram | decisions and memory | local HTTP API (currently at `127.0.0.1:7437`) |
| CodeGraph | dependents of the changed symbol ("where it affects") | `.codegraph/` index (SQLite) or its read-only CLI |
| GitHub | PRs, diff, comments, checks, deploys | `gh` with the user's session |
| Docker / OrbStack | container logs | Docker API (OrbStack is compatible) |

## 6. Behavior

### 6.1 Terminal and interaction with the agents
- A real PTY in Rust rendered with xterm.js; several tabs and splits (Kyra takes over the layout role of Zellij/tmux).
- The human writes to the agents **in the terminal**. Kyra may offer a compose field that **types** the text into the
  chosen session's PTY, without reinterpreting it.
- Kyra never intercepts the terminal's input or modifies its output.

### 6.1.1 Sessions that survive Kyra *(author's decision)*
- **The agents stay alive if Kyra is closed or crashes, and Kyra reconnects when it is reopened.** That is why the PTYs
  live in a **separate process** (a session daemon, tmux-style) and the app is a client that connects to it. This
  separation is built from step 1.
- **If reconnecting is not possible** (for example, after restarting the Mac), it must be possible to pick up each agent
  where it left off. Since a dead process can no longer save anything, Kyra saves **while it runs**, not when it dies
  *(designer's decision)*:
  - per lane, continuously: agent, repo/worktree, branch, cwd, the agent's session id, the last state and the recent
    scrollback;
  - on resume, Kyra relaunches the agent with its own resume mechanism (e.g. `claude --resume <id>`; Codex's is
    **to be verified**) and types into the PTY a resume message with the lane's summary;
  - "what was learned" already lives in Engram and in the `## Log` of `odd/tasks`, because the gentle-ai flow saves it
    during the work. Kyra does not duplicate it: it links it in the resume summary.

### 6.2 What is shown and what is not
- **Shown:** per-file diffs, the agent's code blocks, `.md` artifacts, decisions, the PR and comments under review, files
  the agent opens to analyze, evidence.
- **Not shown:** background processes, raw command output and polling. That noise already stays in the terminal if it is
  needed.

### 6.3 Several agents in parallel
- Each terminal session is a **lane**: agent (claude/codex), repo/worktree, branch and state (working / waiting for your
  reply / idle).
- An overview shows all the lanes with the last file touched and the last code block of each.
- **Synergy:** Kyra warns when two lanes touch the same file or, with CodeGraph, symbols that depend on each other. That
  way you can coordinate them before they collide.
- Kyra warns when a lane is **waiting for your reply**, so that no agent sits idle without you knowing.

### 6.4 Decisions and impact
- A decision (an Engram entry or an `L#` line of the `## Log`) is linked to the files and symbols that changed afterward.
- For a changed symbol, CodeGraph gives its dependents and Kyra shows them as "affects N places".

### 6.5 GitHub
- List of the repo's PRs, diff, inline comments, checks and deploy status.
- If you ask the agent "let's review PR X", Kyra opens that PR and highlights what the agent is reading (via tool
  events).
- Replies to comments are written by the human or the agent, always through the terminal: Kyra does not publish on its own.

### 6.6 Container logs
- Grouped by compose project and by container; filter by text and level; incremental loading.
- Aligned in time with the terminal: when a test fails, the container log from that moment is visible.
- The output goes through the same secret redaction as in §7.

### 6.7 E2e and smoke evidence
- Kyra **finds** the evidence, it does not generate it: it watches the results folders the tests already use (e.g.
  Playwright).
- A run = API responses (status, body and redacted headers) + front-end captures (+ video, optional), grouped by
  environment (local / QA / prod), following `local-tests/sol-XXXX/<environment>/`.
- A gallery with thumbnails that load when opened; video plays only on request.
- Export a run as a package to attach to the PR or to the SOL. **Designer's proposal**, not requested.

## 7. Security: credentials and sandbox

**Verified problem.** Claude Code's `deny` rules "are not a complete block": they do not apply to a script that opens the
file on its own or to a `grep -r` (code.claude.com/docs/en/permissions). In the author's current configuration, `deny`
covers `.env*`, `~/.credentials/**`, `**/secrets/*`, `*.pem` and `*.key`, but **not `*.txt`**, and the sandbox is off.
Codex was not reviewed.

**Model:**
1. **Per-session sandbox.** Each agent terminal starts inside a macOS sandbox (Seatbelt / `sandbox-exec`, the same
   primitive used by `anthropics/sandbox-runtime`) that blocks reading the credential paths for the session **and its
   child processes**, and limits writing to the repo/worktree. It works the same with any agent.
2. **Credentials remain files** (e.g. the current `.txt` files), located outside the sandbox's reach. One secret per
   entry is not stored in the Keychain (the author ruled it out as unmanageable per repo).
3. **Execution broker.** Scripts that need credentials are run by Kyra **outside** the sandbox:
   - There is no manual script registration. The agent runs **any** command through Kyra and cites the credentials
     **by name** instead of by path, e.g. `--token-file {{icarus.qa.token}}`. Kyra replaces the reference with a `0600`
     temporary file (or with the value, depending on the credential) that exists only during that run.
   - **The credential determines the environment**, not a flag: measured, the real harnesses do not use `--qa/--prod`
     (`gps_sim.py` decides by `--es` or `--track-url`; `qa_acceptance.py` by `--base` and `--token-file`). Each
     credential is registered with its environment. If the command cites a prod one, it goes in red and asks for
     approval (point 4).
   - Credentials belong to the **repo/project**, not to the worktree: a new worktree or a freshly generated e2e uses the
     same ones.
   - The output (headers included) is redacted before it reaches the agent: token, passphrase, etc. The logic of APU's
     `worker/redact.py` can be ported.
4. **Human in the loop for what is risky.** The first time a **new or modified** script uses QA or prod credentials,
   Kyra shows the script or its diff and waits for your approval. After that it runs freely until the file changes.
   With local credentials it never asks.
   - **Approval is given on Kyra's own approval line**, outside the agent's terminal, which appears only when something
     is pending. The agent cannot write to it. *(Author's decision.)*
   - It is free text, in the author's own language: "ok Kyra, let's go with that", "Kyra, run it like this", "that's
     fine, but don't replicate the decision to the agent". *(Author's decision.)*
   - **When in doubt, it is not approved:** a text that Kyra cannot classify with certainty as an approval is treated as
     not approved, and Kyra asks again on that same line. Measured precedent in APU: a gates parser read a rejection as
     an approval. The starting point is the deterministic logic of APU's `worker/gates` rather than a model, so as not to
     depend on a provider (anti-goal). *(Designer's decision.)*
   - The agent receives only the **result** of the execution (redacted), never the text of the approval.
     *(Designer's decision, based on the author's example.)*
   - Reason: without this, the agent could write a script that prints the token encoded (base64, reversed, in pieces)
     and redaction would not cover it.
5. The active environment is always visible; prod is shown in red.
6. The human sees and edits the credentials from Kyra.

**To verify before implementing:** whether a process of the same user can read another's environment variables on macOS
(it would affect the broker's injection); what Codex's sandbox exposes.

## 8. Performance

- **Measured RAM budget:** Kyra against VS Code, opening the same workspace with one active agent session. The number is
  set with the first measurement; from then on, a regression against that number is a bug.
- Panels that load only when opened; long lists, logs and diffs loaded in parts; watchers only on the open repos; no
  extension processes.

## 9. v1 scope (suggested order)

1. App shell: windows, splits, PTY terminal + xterm.js, lanes per session.
2. Disk and git watchers: live diffs and rendered `.md` artifacts (Markdown + Mermaid).
3. Agent events (Claude Code hooks first): code blocks, files read, "waiting for reply" state.
4. Several agents: overview and collision warning.
5. Decisions: Engram + `## Log` + CodeGraph.
6. GitHub via `gh`.
7. Sandbox + credential broker + redaction.
8. Container logs.
9. Evidence.
10. RAM measurement from step 1, on every delivery.

## 10. After v1

- **APU** comes in as one more source (its runs, phases, gates and artifacts) when its local MCP is finished. That is a
  separate project, in `agents_worker`. As in v1, interaction with APU is by text, without buttons.
- **Evidence cleanup** *(author's decision)*: local evidence is temporary. Its destination is the impl-summary, which
  lives on the task's DEV-SOL page in Notion. When a run's evidence is already documented there, Kyra marks it as
  "documented" and offers to delete its images and videos (the SOL's scripts stay). Deleting asks for confirmation on
  Kyra's approval line. **How to check** that it is in the DEV-SOL is defined when the impl-summary skill is finished.
  Until then Kyra does not offer to delete anything.
- **Roshi** is left out: it is becoming independent of APU and is not in the author's workflow.
- Codex and other agents at Claude's level in tool events, depending on what they expose.

## 11. Designer's decisions (after the builder's review)

Marked as designer's decisions; the author may correct them.

- **Broker interface:** the agent invokes a `kyra run -- <command with {{credential}} references>` command that talks to
  Kyra over a local Unix socket. Kyra runs the script outside the sandbox with the credentials as environment variables
  **of that process only** and returns the redacted output. If the verification in §7 shows that another process of the
  same user can read that environment, it switches to a temporary file readable only during the execution.
- **What gets sandboxed:** **all** terminal tabs, because an agent can start in any of them. The human sees the
  credentials in Kyra's panel, not from the shell. Kyra derives an allow list (repo/worktree and its parent `.git`,
  `~/.claude`, `~/.codex`, caches, local Engram, network) and tunes it by measuring. `sandbox-exec` is marked as
  deprecated by Apple, but it is what Claude Code and Codex use; it is accepted for v1.
- **Hooks:** Kyra adds **its own** hook entry in the global configuration of Claude Code and Codex, without touching
  gentle-ai's or APU's, idempotently (the pattern of APU's `install_hooks`). Each PTY carries `KYRA_SESSION_ID` in its
  environment to tie each event to its lane. If there is no hook, the session history on disk is used.
- **Decision → code (§6.4):** in v1 it is a heuristic: what changed on the same lane/branch from that decision until the
  next one. When the `## Log` or Engram entry names files or symbols, that explicit reference takes precedence.
- **Codex in v1:** it may have reduced lanes (disk/git diffs, no "waiting for reply" state or code blocks) if its hooks
  do not expose more.
- **Signals:** "waiting for your reply" comes from the agent's hooks (notification or end of turn). "A test failed" comes
  from the tests' result files. Kyra does **not** read the terminal output to infer anything.
- **Session process:** measured with tmux as a reference: ~4 MB with 5 idle terminals and ~19 MB with 10 terminals and
  ~10k lines of history in 5 of them; a Claude Code session is around 221 MB. Kyra's daemon (Rust) is measured in
  step 1, and the per-terminal history has a line cap.
- **Credential sources (they vary by repo, as told by the author).** This is how they have been handled in recent
  features (measured in Engram and on disk on 2026-12-14):
  - loose tokens in unformatted `0600` files (`qa_token`, `prod-token.txt`, `track_key`), written with
    `pbpaste > file` from another terminal and stored in the **agent session's scratchpad**
    (`/private/tmp/claude-501/...`). That has two problems: the agent can read them (it is its own folder) and they are
    lost on restart. It has already happened: a prod token stayed in an old session and a QA ApiKey was never saved;
  - `.env` copied from the main checkout to each worktree (icarus), protected only by a hook;
  - tokens generated on the spot by a command (`gcloud auth print-access-token`);
  - e2e scripts in `local-overrides/sol-XXXX-e2e/` that receive the credential as a **path to a file**
    (`--track-key-file`), not as an environment variable;
  - plaintext keys inside versioned configuration (`serverless-qa.yml`). That is a separate finding, not something Kyra
    should replicate.

  That is why Kyra declares, **per repo and environment**, a list of sources, each of one type: a file with a loose
  token, a `KEY=value` file, or a command that generates it. And it declares how it is delivered to the script:
  environment variable or **path to a temporary** `0600` file that exists only while the script runs. Kyra gives those
  files a **durable home** outside the scratchpad and outside the sandbox, and the human loads them from Kyra (which
  replaces `pbpaste > file`).
- **`local-tests` folder *(author's decision)*.** Tests are organized outside the repos (a SOL may touch several),
  **first by SOL and then by environment**, because the tests are the same and only the environment changes:
  ```
  local-tests/
    sol-XXXX/
      <scripts and specs>      one copy, shared by every environment
      local/  qa/  prod/       evidence + non-secret config (base URLs) per environment
  ```
  - The evidence panel reads `local-tests/sol-XXXX/<environment>/`. It also records new files that appear in the
    command's folder while it runs, for tests that do not yet follow the convention.
  - `local-tests` does **not** hold credentials: the agent writes there.
  - `local-overrides` continues to exist for what is not tests (compose overrides, proxies). The current `sol-*-e2e`
    folders are migrated to `local-tests`; the migration is a separate Kyra task.
- **Deploy status in v1:** GitHub (Deployments/Actions via `gh`). Dokploy or other systems are left for later.

## 12. What is left to the builder's judgment

- The specific Markdown, Mermaid, diff and image libraries in the UI.
- The internal event format between Rust and the UI.
- The exact layout of the panels and the keyboard shortcuts.
- How to discover each repo's evidence folders (convention or per-repo configuration).
- The default location of the credential files, as long as it stays outside the sandbox.
