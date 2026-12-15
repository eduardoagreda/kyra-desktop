# RAM baseline

- Date: 2026-12-14 (VS Code), 2026-12-15 (Kyra, signed release bundle)
- macOS: 27.2.1
- Folder: Kyra cases 1-3 ran in `icarus-api` and `simpli-2-router` (a terminal's folder does not change Kyra's own
  footprint); case 4 opens `icarus-api` in VS Code, the folder of Kyra's case 2.
- Tool: `scripts/measure-ram.sh <label>` (Kyra) and `scripts/measure-ram.sh --vscode <label>` (VS Code).
  Add `-v` to list every matched process on stderr. Numbers are physical footprint (`ri_phys_footprint`, the
  value `footprint -p` reports) in integer MB (KiB / 1024, rounded to nearest); `total_mb` is rounded from the
  exact sum, so the parts may differ from it by 1-2 MB. Each Kyra row is three readings 5 s apart; the
  settled value is recorded.

This table is the budget: later plans re-run cases 1 and 3, and a regression above the recorded
value plus 15% is a bug.

## Kyra

| Case | kyra_app_mb | kyra_webview_mb | kyra_sessiond_mb | total_mb | agent RSS (mb) |
|------|-------------|-----------------|------------------|----------|----------------|
| 0. window open, no terminals | 33 | 62 | 2 | 97 | n/a |
| 1. 1 terminal idle (fresh shell) | 33 | 68 | 3 | 104 | n/a |
| 1c. 1 idle terminal whose scrollback holds a `claude` session, window just reopened | 31 | 71 | 3 | 104 | n/a |
| 1b. 2 terminals idle (zsh, no children) | 33 | 70 | 2 | 106 | n/a (2 zsh: 7 MB RSS) |
| 2. 1 terminal running `claude` (idle, loaded) | 32 | 92 | 3 | 127 | 664 (`claude` with its MCP children, 13 processes; not in total) |
| 2b. 3 terminals, 2 running `claude` (idle, loaded) | 33 | 97 | 2 | 132 | 535 + 526 (each `claude` with its MCP children, 13-14 processes) |
| 3. 5 terminals, 1 with `cat` of a 20k-line file (1.6 MB, shown) | 36 | 196 | 10 | 242 | n/a |

## VS Code

| Case | vscode_main_mb | vscode_helpers_mb | total_mb | agent RSS (mb) |
|------|----------------|-------------------|----------|----------------|
| 4. `icarus-api`, 1 integrated terminal running `claude` (idle, loaded), Kyra closed | 180 | 2562-2731 | 2742-2910 | 679 (`claude` with its MCP children, 13 processes; not in total) |

Case 4 had not settled after six readings (helpers drifting down); the range is recorded. The largest helpers were
the extension host (622 MB), the window renderer (538 MB) and Pylance (398 MB).

## Comparison

Same folder, one terminal with an idle `claude` (cases 2 and 4): Kyra 127 MB against VS Code 2742-2910 MB, about
22x less. The agent costs the same in both (664 vs 679 MB) and dominates Kyra's case.

## Attribution method and limits

- **Kyra app**: processes whose executable is `kyra-desktop` (dev/cargo build) or `Kyra.app/Contents/MacOS/Kyra`.
  Several matches are summed and announced on stderr.
- **WebKit helpers**: on macOS they are launched through launchd/XPC (ppid 1), not as children of the app, so a
  process-tree walk misses them. The script asks the kernel for each process's *responsible pid*
  (`responsibility_get_pid_responsible_for_pid` in libSystem, called through `python3` + ctypes; no root needed,
  unlike `launchctl procinfo`). A `com.apple.WebKit.{WebContent,Networking,GPU}` process counts only when its
  responsible pid (or ppid, as a fallback) is the Kyra app, so Safari's or another app's WebContent is excluded.
  Checked on this machine: a ppid-1 XPC service reports its owning app, not 1.
- **`kyra-sessiond`**: detached (ppid 1), found by executable name `kyra-sessiond` or `kyra-sessiond-<triple>`;
  several are summed and announced on stderr. Not running is reported on stderr and counted as 0.
- **Unattributed WebKit**: with the app up and 0 helpers attributed, a WARNING goes to stderr (under `tauri dev` the
  helpers' responsible pid may be the launching terminal, not Kyra) and the line is still printed. Check with `-v`.
  Matched app and daemon pids are printed on stderr on every run.
- **Kyra not running** exits 3 with a message instead of printing zeros. Same for `--vscode` without VS Code.
- **VS Code**: executable `Code` plus every `Code Helper*` (Helper, Renderer, Plugin, GPU). Other Electron
  processes of the same app (e.g. `chrome_crashpad_handler`, a few MB) and VS Code Insiders are not counted.
- Limits: RSS counts shared pages in every process that maps them, so sums over-state true footprint
  (the same bias on both sides of the comparison). The agent (`claude`) and the shell children of a terminal
  are deliberately outside Kyra's total and are reported separately for cases 2 and 4.
- `--ps-file <path>` replaces live `ps` with a snapshot (`pid ppid rpid rss_kib comm`); `bash scripts/measure-ram.test.sh`
  tests the attribution against fixtures.
