# RAM baseline

- Date: 2026-12-14
- macOS: 27.2.1
- Workspace for every case: `agents_worker`
- Tool: `scripts/measure-ram.sh <label>` (Kyra) and `scripts/measure-ram.sh --vscode <label>` (VS Code).
  Add `-v` to list every matched process on stderr. Numbers are RSS in integer MB (KiB / 1024, rounded
  to nearest); `total_mb` is rounded from the exact sum, so the parts may differ from it by 1-2 MB.

This table is the budget: later plans re-run cases 1 and 3, and a regression above the recorded
value plus 15% is a bug.

## Kyra

| Case | kyra_app_mb | kyra_webview_mb | kyra_sessiond_mb | total_mb | agent RSS (mb) |
|------|-------------|-----------------|------------------|----------|----------------|
| 1. 1 terminal idle | pendiente | pendiente | pendiente | pendiente | n/a |
| 2. 1 terminal running `claude` | pendiente | pendiente | pendiente | pendiente | pendiente (reported apart, not in total) |
| 3. 5 terminals, 1 with `cat` of a 20k-line file | pendiente | pendiente | pendiente | pendiente | n/a |

## VS Code

| Case | vscode_main_mb | vscode_helpers_mb | total_mb | agent RSS (mb) |
|------|----------------|-------------------|----------|----------------|
| 4. same folder, 1 integrated terminal running `claude` | pendiente | pendiente | pendiente | pendiente (reported apart) |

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
