# Kyra Plan 1 — Foundation (session daemon, app shell, terminal, lanes) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A macOS app whose terminals live in a separate session daemon, so agents keep running when Kyra quits, and Kyra reattaches with their recent output when it reopens.

**Architecture:** A Cargo workspace with three Rust parts: `kyra-protocol` (framed JSON over a Unix socket), `kyra-sessiond` (owns the PTYs, the capped scrollback and the lane snapshot) and the Tauri 2 backend (a client of the daemon that streams to the UI through `tauri::ipc::Channel`). The Svelte 5 UI renders each session with xterm.js and lists sessions as lanes.

**Tech Stack:** Rust (stable), `portable-pty`, `serde`/`serde_json`, `tokio`; Tauri 2; Svelte 5 + TypeScript; `@xterm/xterm` + `@xterm/addon-fit`; `vitest`; `pnpm`.

**Spec:** `docs/specs/2026-12-14-kyra-design.md` (§3, §6.1, §6.1.1, §6.3, §8, §9 step 1, §11 "Proceso de sesiones" and "Hooks").

**This is plan 1 of several.** The design is split into one plan per subsystem. Later plans cover diffs/artifacts, agent events, multi-agent overlap, decisions, GitHub, sandbox + credential broker, container logs and evidence. **Sessions in this plan are NOT sandboxed yet**: the sandbox arrives in the sandbox plan.

## Global Constraints

- macOS on Apple Silicon only.
- Stack: Tauri 2 + Svelte 5 + TypeScript + xterm.js, backend in Rust.
- "Kyra nunca intercepta la entrada ni modifica la salida de la terminal." Bytes typed go to the PTY unchanged; PTY bytes reach xterm.js unchanged.
- "Los agentes siguen vivos si Kyra se cierra o se cae, y Kyra se reconecta al volver a abrir."
- "el historial por terminal lleva un tope de líneas": 10,000 lines per session, plus a hard 8 MiB byte ceiling for output with no newlines.
- Each PTY carries `KYRA_SESSION_ID` in its environment (spec §11, "Hooks").
- Code, identifiers and comments are in English. Secrets never go to logs.
- State lives under `KYRA_HOME`, default `~/Library/Application Support/Kyra`. Tests always set `KYRA_HOME` to a `mktemp -d` directory.
- RAM is measured, never assumed (spec §8): the baseline is recorded in Task 8.

## Review Focus

1. **Stale socket after a crash.** The daemon died and left `sessiond.sock` behind. The next start must remove it and serve, not fail with "address in use". Tested in Task 3.
2. **Second daemon.** Opening Kyra twice must not start two daemons that fight over the socket. Tested in Task 3 (lock file).
3. **Output flood.** `cat` of a huge file, or a process printing without newlines, must not grow memory without bound. Tested in Task 2 (line and byte caps).
4. **Split multibyte characters and raw bytes.** A UTF-8 character cut across two reads, or non-UTF-8 bytes, must arrive intact. The daemon never decodes output as text. Tested in Task 2 and Task 1.
5. **The child exits while nobody is attached.** The lane shows `exited` with its exit code when Kyra reopens, instead of vanishing or hanging. Tested in Task 3 and Task 4.

---

## File Structure

```
kyra/
  Cargo.toml                         workspace
  crates/kyra-protocol/src/lib.rs    messages + frame codec
  crates/kyra-sessiond/src/
    main.rs                          composition root only: paths, lock, wiring, serve (no logic)
    paths.rs                         KYRA_HOME resolution
    sessions/                        core: what a session is (knows nothing of socket or disk)
      mod.rs
      scrollback.rs                  capped ring of output bytes
      session.rs                     one live session: PtyProcess + scrollback + callbacks
      registry.rs                    sessions by id, attach fan-out, change notifications
    pty/                             adapter: portable-pty
      mod.rs                         PtyProcess: spawn, reader, writer, resize, kill, wait
    ipc/                             adapter: Unix socket
      mod.rs
      server.rs                      accept loop, Request -> registry calls -> Message
    persistence/                     adapter: disk
      mod.rs
      snapshot.rs                    sessions.json, atomic writes
  crates/kyra-sessiond/tests/        integration tests (real daemon in a temp KYRA_HOME)
  apps/desktop/                      Tauri 2 + Svelte 5 app
    src-tauri/src/daemon/client.rs   adapter: connect-or-spawn, request/response, attach stream
    src-tauri/src/commands/session.rs adapter: Tauri commands the UI calls
    src-tauri/src/lifecycle.rs       app exit (never kills) and restore on reopen
    src/lib/platform/tauri.ts        the ONLY module that imports @tauri-apps/api
    src/lib/features/terminal/Terminal.svelte  xterm.js view of one session
    src/lib/features/terminal/input.ts         onData string -> UTF-8 bytes
    src/lib/features/lanes/lanes.ts            lane store (pure reducer)
    src/lib/features/lanes/LaneList.svelte
    src/lib/features/workspace/Workspace.svelte  tabs + split

Dependency rule (spec S8): `sessions/` imports only `kyra-protocol` types and `pty/`; it never imports `ipc/` or `persistence/`. `main.rs` wires them. Svelte components import `platform/tauri.ts`, never `@tauri-apps/api` directly. No trait "just in case": a trait appears only when a second implementation or a test needs it.
  scripts/measure-ram.sh
  docs/perf/ram-baseline.md
```

---

### Task 1: Workspace bootstrap and `kyra-protocol`

**Files:**
- Create: `Cargo.toml`, `crates/kyra-protocol/Cargo.toml`, `crates/kyra-protocol/src/lib.rs`, `.gitignore`
- Test: `crates/kyra-protocol/src/lib.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Produces:
  - `type SessionId = String` (UUID v4 text)
  - `struct SpawnSpec { command: Vec<String>, cwd: PathBuf, env: BTreeMap<String,String>, cols: u16, rows: u16 }`
  - `enum SessionStatus { Running, Exited { code: Option<i32> } }`
  - `struct SessionInfo { id: SessionId, command: Vec<String>, cwd: PathBuf, created_at: String /* RFC 3339 UTC */, status: SessionStatus }`
  - `enum Request { Create(SpawnSpec), List, Attach { id: SessionId }, Input { id: SessionId, data: Bytes }, Resize { id: SessionId, cols: u16, rows: u16 }, Kill { id: SessionId } }`
  - `enum Message { Created(SessionInfo), Sessions(Vec<SessionInfo>), Replay { id: SessionId, data: Bytes }, ReplayEnd { id: SessionId }, Output { id: SessionId, data: Bytes }, Exited { id: SessionId, code: Option<i32> }, Ok, Error { code: String, message: String } }`
  - `struct Bytes(pub Vec<u8>)`, serialized as base64 in JSON
  - `const MAX_FRAME: usize = 4 * 1024 * 1024`
  - `fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()>`: u32 big-endian length, then JSON
  - `fn read_frame<R: Read, T: DeserializeOwned>(r: &mut R) -> Result<T, FrameError>`, where `enum FrameError { Io(io::Error), TooLarge(usize), Json(serde_json::Error), Eof }`

- [ ] **Step 1: Init the repo.** `git init -b main` in `~/Documents/Simplit/kyra` (the docs are already there), add the workspace `Cargo.toml` with member `crates/*`, and a `.gitignore` with `target/`, `node_modules/`, `dist/`.
- [ ] **Step 2: Write the failing tests**

```rust
#[test] fn a_request_round_trips_through_a_frame() {
    let req = Request::Input { id: "s1".into(), data: Bytes(vec![0x00, 0xe2, 0x82, 0xff]) };
    let mut buf = Vec::new(); write_frame(&mut buf, &req).unwrap();
    let back: Request = read_frame(&mut buf.as_slice()).unwrap();
    assert_eq!(back, req);
}
#[test] fn a_frame_over_the_limit_is_refused_without_reading_its_body() {
    let mut buf = ((MAX_FRAME + 1) as u32).to_be_bytes().to_vec();
    assert!(matches!(read_frame::<_, Request>(&mut buf.as_slice()), Err(FrameError::TooLarge(n)) if n == MAX_FRAME + 1));
}
#[test] fn a_truncated_frame_is_an_error_not_a_hang() {
    let mut buf = Vec::new(); write_frame(&mut buf, &Request::List).unwrap(); buf.truncate(buf.len() - 1);
    assert!(read_frame::<_, Request>(&mut buf.as_slice()).is_err());
}
#[test] fn an_empty_stream_is_eof() {
    assert!(matches!(read_frame::<_, Request>(&mut [].as_slice()), Err(FrameError::Eof)));
}
```

- [ ] **Step 3: Run** `cargo test -p kyra-protocol`. Expected: FAIL (types not defined).
- [ ] **Step 4: Implement** the types and the codec in `crates/kyra-protocol/src/lib.rs`. Derive `Serialize, Deserialize, Debug, Clone, PartialEq` on all of them. `Bytes` uses the `base64` crate (standard alphabet).
- [ ] **Step 5: Run** `cargo test -p kyra-protocol`. Expected: 4 passed.
- [ ] **Step 6: Commit** `feat(protocol): framed JSON messages for the session daemon`

| Test | Mutation that must kill it |
|---|---|
| round_trips | serialize `Bytes` as lossy UTF-8 instead of base64 |
| over_the_limit | drop the `MAX_FRAME` check |
| truncated | treat short read as success with partial JSON |
| empty_stream_is_eof | map a zero-byte read to `Io` |

---

### Task 2: `Scrollback` and `Session`

**Files:**
- Create: `crates/kyra-sessiond/Cargo.toml`, `src/sessions/mod.rs`, `src/sessions/scrollback.rs`, `src/sessions/session.rs`, `src/pty/mod.rs`, `src/paths.rs`, and `src/lib.rs` exposing the modules so integration tests can use them
- Test: unit tests in `sessions/scrollback.rs`; `crates/kyra-sessiond/tests/session.rs`

**Interfaces:**
- Consumes: `SpawnSpec`, `SessionInfo`, `SessionStatus` (Task 1)
- Produces:
  - `struct Scrollback`; `Scrollback::new(max_lines: usize, max_bytes: usize)`, `push(&mut self, data: &[u8])`, `snapshot(&self) -> Vec<u8>`. Defaults `MAX_LINES = 10_000`, `MAX_BYTES = 8 * 1024 * 1024`.
  - `struct Session`; `Session::spawn(id: SessionId, spec: SpawnSpec, on_output: Box<dyn Fn(&[u8]) + Send>, on_exit: Box<dyn Fn(Option<i32>) + Send>) -> anyhow::Result<Session>`. The PTY env gets `KYRA_SESSION_ID=<id>` on top of `spec.env`.
  - `Session::write_input(&self, data: &[u8]) -> io::Result<()>`, `resize(&self, cols: u16, rows: u16) -> anyhow::Result<()>`, `kill(&self) -> anyhow::Result<()>`, `info(&self) -> SessionInfo`, `scrollback(&self) -> Vec<u8>`
  - `fn kyra_home() -> PathBuf` in `paths.rs`: `$KYRA_HOME`, else `~/Library/Application Support/Kyra`

- [ ] **Step 1: Write the failing tests**

```rust
// sessions/scrollback.rs
#[test] fn keeps_only_the_last_max_lines() {
    let mut sb = Scrollback::new(3, 1 << 20);
    for i in 0..10 { sb.push(format!("l{i}\n").as_bytes()); }
    assert_eq!(sb.snapshot(), b"l7\nl8\nl9\n");
}
#[test] fn output_without_newlines_is_capped_by_bytes() {
    let mut sb = Scrollback::new(10_000, 1024);
    sb.push(&vec![b'x'; 5000]);
    assert_eq!(sb.snapshot().len(), 1024);
}
#[test] fn a_multibyte_char_split_across_pushes_survives() {
    let mut sb = Scrollback::new(10, 1024);
    sb.push(&[0xe2, 0x82]); sb.push(&[0xac, b'\n']);         // "€\n"
    assert_eq!(sb.snapshot(), "€\n".as_bytes());
}
// tests/session.rs (real PTY, KYRA_HOME in a tempdir)
#[test] fn input_bytes_reach_the_child_and_come_back_unchanged() { /* spawn ["cat"], write b"hola \xe2\x82\xac\n", wait for echo, assert received output contains exactly those bytes */ }
#[test] fn the_child_sees_its_kyra_session_id() { /* spawn ["sh","-c","printf %s \"$KYRA_SESSION_ID\""], assert output contains the id */ }
#[test] fn an_exit_is_reported_with_its_code() { /* spawn ["sh","-c","exit 7"], assert on_exit called with Some(7) within 5 s and info().status == Exited{code:Some(7)} */ }
```

- [ ] **Step 2: Run** `cargo test -p kyra-sessiond`. Expected: FAIL.
- [ ] **Step 3: Implement.** `Scrollback` is a `VecDeque<u8>` plus a newline count. Trim from the front at a newline boundary while over `max_lines`; then trim bytes while over `max_bytes`. It never decodes UTF-8. `Session` uses `portable_pty::native_pty_system().openpty(PtySize{..})`, `slave.spawn_command(CommandBuilder)` with `cwd` and env, one reader thread over `master.try_clone_reader()` that calls `on_output` and pushes to its `Scrollback` (behind a `Mutex`), and `child.wait()` on a second thread for `on_exit`. The writer comes from `master.take_writer()`.
- [ ] **Step 4: Run** `cargo test -p kyra-sessiond`. Expected: 6 passed.
- [ ] **Step 5: Commit** `feat(sessiond): PTY session with capped scrollback`

| Test | Mutation |
|---|---|
| keeps_only_the_last_max_lines | skip the line trim |
| capped_by_bytes | skip the byte trim |
| multibyte_split | push `String::from_utf8_lossy` instead of raw bytes |
| input_unchanged | strip `\r` or decode/re-encode in the writer |
| kyra_session_id | forget to set the env var |
| exit_code | report `None` on every exit |

---

### Task 3: Registry and socket server (single instance, stale socket, reattach)

**Files:**
- Create: `src/sessions/registry.rs`, `src/ipc/mod.rs`, `src/ipc/server.rs`, `src/main.rs`
- Test: `crates/kyra-sessiond/tests/daemon.rs`

**Interfaces:**
- Consumes: `Session` (Task 2), `Request`/`Message`/codec (Task 1), `kyra_home()`
- Produces:
  - Binary `kyra-sessiond`, run as `kyra-sessiond serve`
  - Files in `KYRA_HOME`: `sessiond.sock`, `sessiond.lock`
  - Protocol behavior: each connection sends `Request`s. `Attach` answers with the scrollback as zero or more `Replay` frames (each ≤ 1 MiB raw), then exactly one `ReplayEnd`, and then streams `Output`/`Exited` for that id on the same connection until it closes. Closing a connection never kills a session. Unknown id → `Error{code:"unknown_session"}`.
  - `fn serve(home: &Path) -> anyhow::Result<()>`
  - `Registry::on_change(&self, f: Box<dyn Fn(Vec<SessionInfo>) + Send + Sync>)`: called with the full current list after every create, exit and kill. Task 4 subscribes to it from `main.rs`.

- [ ] **Step 1: Write the failing tests** (each starts the real binary with `KYRA_HOME` set to a fresh tempdir; a helper `connect(home) -> UnixStream` retries for up to 3 s)

```rust
#[test] fn a_session_outlives_its_client_and_replays_on_reattach() {
    // client A: Create(["sh","-c","echo ready; sleep 30"]) -> Created(info); drop A
    // client B: Attach{id} -> first message is Replay whose data contains b"ready"
}
#[test] fn two_clients_attached_to_one_session_both_get_output() { /* attach twice, Input "echo x\n", both see Output containing b"x" */ }
#[test] fn a_second_daemon_exits_nonzero_and_leaves_the_first_serving() { /* spawn serve twice; second exits != 0 with "already running" on stderr; List still answers */ }
#[test] fn a_stale_socket_file_is_replaced() { /* create an ordinary file at sessiond.sock, start serve, List answers */ }
#[test] fn an_exit_while_detached_is_listed_with_its_code() { /* Create(["sh","-c","exit 3"]), drop client, wait 1 s, List shows status Exited{code:Some(3)} */ }
#[test] fn an_unknown_session_is_an_error_message() { /* Attach{id:"nope"} -> Error{code:"unknown_session"} */ }
```

- [ ] **Step 2: Run** `cargo test -p kyra-sessiond --test daemon`. Expected: FAIL.
- [ ] **Step 3: Implement.** `main.rs`: take an exclusive `flock` on `sessiond.lock`, or print `kyra-sessiond: already running` and exit 1. After holding the lock, remove any existing `sessiond.sock` (the lock proves no live owner), then bind. `registry.rs`: a `Mutex<HashMap<SessionId, Entry>>`, where `Entry` holds the `Session` and a `Vec<Sender<Message>>` of attached connections. `on_output` fans out and drops closed senders. `server.rs`: one thread per connection (sessions are few, so threads stay simple). The daemon detaches from the terminal that launched it: `setsid` happens when the app spawns it (Task 5).
- [ ] **Step 4: Run** the daemon tests. Expected: 6 passed.
- [ ] **Step 5: Commit** `feat(sessiond): socket server with reattach and single instance`

| Test | Mutation |
|---|---|
| outlives_client | kill sessions owned by a connection when it closes |
| two_clients | keep only the latest attached sender |
| second_daemon | skip the lock |
| stale_socket | bind without removing the old path |
| exit_while_detached | remove exited sessions from the registry |
| unknown_session | panic / close connection on unknown id |

---

### Task 4: Lane snapshot (`sessions.json`) for resume

**Files:**
- Create: `src/persistence/mod.rs`, `src/persistence/snapshot.rs`; Modify: `src/main.rs` (subscribe to the registry's change notification from Task 3 and call `write_snapshot` with the current list). The registry never imports `persistence/`.
- Test: unit tests in `persistence/snapshot.rs`; one case added to `tests/daemon.rs`

**Interfaces:**
- Produces:
  - `KYRA_HOME/sessions.json` = `{"version":1,"sessions":[SessionInfo...]}`, rewritten on every change
  - `fn write_snapshot(home: &Path, sessions: &[SessionInfo]) -> io::Result<()>`: write `sessions.json.tmp`, fsync, rename
  - `fn read_snapshot(home: &Path) -> Vec<SessionInfo>`: a missing or corrupt file gives `vec![]` and logs one warning line to stderr, never a panic

This is the "guardar mientras corre" part of spec §6.1.1. Agent session ids and resume messages come in the agent-events plan; this task stores what the daemon knows.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn the_snapshot_round_trips() { /* write 2 infos, read back == same 2 */ }
#[test] fn a_corrupt_snapshot_reads_as_empty() { /* write "{not json" to sessions.json; read_snapshot == vec![] */ }
#[test] fn a_crash_mid_write_leaves_the_previous_snapshot() { /* write A; create a stale sessions.json.tmp with garbage; read == A */ }
// tests/daemon.rs
#[test] fn the_snapshot_tracks_create_and_exit() { /* Create exit-3 session; after 1 s sessions.json has 1 entry with Exited{code:Some(3)} */ }
```

- [ ] **Step 2: Run.** Expected: FAIL. **Step 3: Implement.** **Step 4: Run.** Expected: 4 passed.
- [ ] **Step 5: Commit** `feat(sessiond): persist the lane snapshot atomically`

| Test | Mutation |
|---|---|
| round_trips | drop `cwd` from the written entry |
| corrupt_reads_empty | `unwrap()` the parse |
| crash_mid_write | read `.tmp` if present / write in place |
| tracks_create_and_exit | only write on create |

---

### Task 5: Tauri app scaffold and `DaemonClient`

**Files:**
- Create: `apps/desktop/` via `pnpm create tauri-app` (template: Svelte + TypeScript, Tauri 2), then `src-tauri/src/daemon/mod.rs`, `src-tauri/src/daemon/client.rs`, `src-tauri/src/commands/mod.rs`, `src-tauri/src/commands/session.rs`
- Test: `apps/desktop/src-tauri/tests/daemon_client.rs`

**Interfaces:**
- Consumes: protocol (Task 1); the `kyra-sessiond` binary path. Resolution order: `$KYRA_SESSIOND_BIN` (tests), then the bundled sidecar.
- Protocol note (from Task 3): a replay arrives as several `Replay` frames ended by `ReplayEnd`; a slow client is disconnected by the daemon and must reattach.
- Produces:
  - `struct DaemonClient`; `DaemonClient::connect_or_spawn(home: &Path, bin: &Path) -> anyhow::Result<DaemonClient>`: connect; if that fails, spawn `bin serve` detached (`setsid`, stdio to `KYRA_HOME/sessiond.log`) and retry for up to 3 s
  - `request(&self, req: Request) -> anyhow::Result<Message>` (a new connection per request)
  - `attach(&self, id: SessionId, on_msg: impl Fn(Message) + Send + 'static) -> anyhow::Result<AttachHandle>`; dropping `AttachHandle` closes the stream
  - Tauri commands (all `async`): `session_create(spec: SpawnSpec) -> SessionInfo`, `session_list() -> Vec<SessionInfo>`, `session_attach(id: String, channel: tauri::ipc::Channel<Message>) -> ()`, `session_input(id: String, data: Vec<u8>) -> ()`, `session_resize(id: String, cols: u16, rows: u16) -> ()`, `session_kill(id: String) -> ()`

- [ ] **Step 1: Scaffold** the app, set the Rust package name to `kyra-desktop` in `src-tauri/Cargo.toml`, add `src-tauri` to the workspace members, and add `kyra-sessiond` as a Tauri sidecar (`bundle.externalBin`). Check: `pnpm tauri dev` opens the template window.
- [ ] **Step 2: Write the failing tests**

```rust
#[test] fn connect_or_spawn_starts_the_daemon_when_none_runs() { /* tempdir home, KYRA_SESSIOND_BIN = built binary; connect_or_spawn ok; request(List) == Sessions([]) */ }
#[test] fn connect_or_spawn_reuses_a_running_daemon() { /* call twice; exactly one kyra-sessiond pid holds sessiond.lock (check via `lsof` or the lock) */ }
#[test] fn the_daemon_survives_the_client_process() { /* spawn a helper process that connect_or_spawns and Creates a sleep session then exits; a new client Lists 1 Running session */ }
```

- [ ] **Step 3: Run** `cargo test -p kyra-desktop --test daemon_client`. Expected: FAIL. **Step 4: Implement.** **Step 5: Run.** Expected: 3 passed.
- [ ] **Step 6: Commit** `feat(desktop): daemon client and Tauri session commands`

| Test | Mutation |
|---|---|
| starts_the_daemon | never spawn, only connect |
| reuses | always spawn |
| survives_client | spawn the daemon as a child without `setsid` (dies with parent) |

---

### Task 6: Terminal view, input passthrough, lanes, tabs and split

**Files:**
- Create: `src/lib/platform/tauri.ts` (typed wrappers over the Task 5 commands; the only importer of `@tauri-apps/api`), `src/lib/features/terminal/input.ts`, `src/lib/features/terminal/Terminal.svelte`, `src/lib/features/lanes/lanes.ts`, `src/lib/features/lanes/LaneList.svelte`, `src/lib/features/workspace/Workspace.svelte`; Modify: `src/App.svelte`
- Test: `src/lib/features/terminal/input.test.ts`, `src/lib/features/lanes/lanes.test.ts` (vitest)

**Interfaces:**
- Consumes: Tauri commands (Task 5)
- Produces:
  - `encodeInput(data: string): Uint8Array`: `new TextEncoder().encode(data)`, nothing else
  - `type Lane = { id: string; command: string[]; cwd: string; status: "running" | "exited"; exitCode: number | null }`
  - `lanesReducer(state: Lane[], ev: { kind: "listed"; sessions: SessionInfo[] } | { kind: "created"; info: SessionInfo } | { kind: "exited"; id: string; code: number | null }): Lane[]`
  - `Terminal.svelte` props `{ sessionId: string }`: creates `new Terminal({ scrollback: 10000 })` + `FitAddon`, attaches through `session_attach` with a `Channel`, writes every `Replay` chunk, then (after `ReplayEnd`) every `Output`, as `Uint8Array`, sends `onData` through `encodeInput` to `session_input`, sends `onResize` to `session_resize`
  - `Workspace.svelte`: tabs, each tab one session or a two-pane split; "new terminal" spawns the user's `$SHELL -l` in the chosen folder

- [ ] **Step 1: Write the failing tests**

```ts
test("encodeInput passes control and multibyte input through untouched", () => {
  expect(Array.from(encodeInput("\x03\x1b[A€"))).toEqual([0x03, 0x1b, 0x5b, 0x41, 0xe2, 0x82, 0xac]);
});
test("an exited session stays as a lane with its code", () => {
  let s = lanesReducer([], { kind: "created", info: info("a") });
  s = lanesReducer(s, { kind: "exited", id: "a", code: 3 });
  expect(s).toHaveLength(1); expect(s[0]).toMatchObject({ status: "exited", exitCode: 3 });
});
test("listing after reopen restores every lane exactly once", () => {
  const s = lanesReducer([], { kind: "listed", sessions: [info("a"), info("b"), info("a")] });
  expect(s.map(l => l.id)).toEqual(["a", "b"]);
});
```

- [ ] **Step 2: Run** `pnpm vitest run`. Expected: FAIL. **Step 3: Implement.** **Step 4: Run.** Expected: 3 passed.
- [ ] **Step 5: Manual check** (`pnpm tauri dev`): run `vim`, `htop`, `claude`. Ctrl-C, arrows and resizing behave as in Terminal.app; a split shows two live sessions.
- [ ] **Step 6: Commit** `feat(desktop): xterm terminal, lanes, tabs and split`

| Test | Mutation |
|---|---|
| encodeInput untouched | normalize `\r` → `\n`, or trim |
| exited stays | remove lane on exit |
| listed once | append without dedupe |

---

### Task 7: Quit and reopen reattach

**Files:**
- Modify: `src/App.svelte` (on mount: `session_list` → `listed` → mount a `Terminal` for each running lane), `src-tauri/src/main.rs` (quitting the app never sends `Kill`)
- Test: `apps/desktop/src-tauri/tests/reopen.rs`

**Interfaces:**
- Consumes: Tasks 5–6
- Produces: `fn on_app_exit(client: &DaemonClient)` in `src-tauri/src/lifecycle.rs`, called from the Tauri `RunEvent::ExitRequested`/`Exit` handler. It drops attach handles and never sends `Kill`. `fn restore(client: &DaemonClient) -> anyhow::Result<Vec<(SessionInfo, Vec<u8>)>>`: every session from `List`, each with its replay bytes: every `Replay` chunk concatenated until `ReplayEnd` (exited ones included, with empty replay allowed).

The daemon-level reattach is already proven in Task 3. This task tests the **app's** two decisions: quitting kills nothing, and reopening restores every lane.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn app_exit_leaves_every_session_running() {
    // client: Create two `sleep 30` sessions, attach both; on_app_exit(&client); new client: List == 2 Running
}
#[test] fn restore_returns_every_session_with_its_recent_output() {
    // Create sessions printing "one" / "two" then sleeping, and one `exit 3`; restore() has 3 entries,
    // replays contain "one" / "two", and the exited one is Exited{code:Some(3)}
}
```

- [ ] **Step 2: Run** `cargo test -p kyra-desktop --test reopen`. Expected: FAIL (`on_app_exit`, `restore` not defined). **Step 3: Implement** and wire `restore` into `App.svelte` mount via a `session_restore` command. **Step 4: Run.** Expected: 2 passed.
- [ ] **Step 5: Manual check:** start `sleep 600; echo done` in Kyra, quit with Cmd-Q, check with `ps` that it is still alive, reopen, and confirm the lane is there with its output.
- [ ] **Step 6: Commit** `feat(desktop): reattach every running session on reopen`

| Test | Mutation |
|---|---|
| app_exit_leaves_running | `on_app_exit` sends `Kill` to attached sessions |
| restore_returns_every_session | `restore` skips exited sessions or omits the replay |

---

### Task 8: RAM baseline

**Files:**
- Create: `scripts/measure-ram.sh`, `docs/perf/ram-baseline.md`

**Interfaces:**
- Produces: `scripts/measure-ram.sh <label>` prints one line `<label> kyra_app_mb=<n> kyra_webview_mb=<n> kyra_sessiond_mb=<n> total_mb=<n>`, summing RSS over the Kyra app process, its WebKit WebContent/Networking children and `kyra-sessiond`. With `--vscode` it sums every `Code Helper*` + `Code` process instead.

- [ ] **Step 1: Implement the script** with `ps -axo pid,ppid,rss,comm` and a process-tree walk from the app pid. Verify it by running it on Kyra with 1 idle terminal: total > 0 and every part is listed.
- [ ] **Step 2: Measure and record** in `docs/perf/ram-baseline.md`, all on the same workspace (`agents_worker`):
  1. Kyra, 1 terminal idle.
  2. Kyra, 1 terminal running `claude` (count Kyra's own processes; report the agent's RSS separately).
  3. Kyra, 5 terminals, 1 with `cat` of a 20k-line file.
  4. VS Code with the same folder open and 1 integrated terminal running `claude`.
  Record the date, the macOS version, and the numbers. **That table becomes the budget**: later plans re-run case 1 and case 3, and a regression above the recorded value plus 15% is a bug.
- [ ] **Step 3: Commit** `chore(perf): RAM measurement script and baseline`

(No mutation table: this task ships a measurement, not a guard. The 15% regression check lands as a test in a later plan, once CI exists.)
