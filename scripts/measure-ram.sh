#!/usr/bin/env bash
# Sum resident memory (RSS) per process group for Kyra or VS Code.
#   measure-ram.sh [-v] [--ps-file FILE] <label>
#   measure-ram.sh [-v] [--ps-file FILE] --vscode <label>
# Snapshot format, one process per line: "pid ppid rpid footprint_kib comm"
#   rpid = macOS "responsible pid" (the app a launchd/XPC helper works for).
# Values are printed as integer MB (KiB / 1024, rounded to nearest).
set -euo pipefail

usage() { echo "usage: $0 [-v] [--ps-file FILE] [--vscode] <label>" >&2; exit 64; }

vscode=0 verbose=0 ps_file="" label=""
while [ $# -gt 0 ]; do
  case "$1" in
    --vscode) vscode=1 ;;
    -v) verbose=1 ;;
    --ps-file) [ $# -ge 2 ] || usage; ps_file="$2"; shift ;;
    -*) usage ;;
    *) [ -z "$label" ] || usage; label="$1" ;;
  esac
  shift
done
[ -n "$label" ] || usage

# Live snapshot: ps plus each process's responsible pid and physical footprint (libSystem, no root).
# Footprint, not RSS: RSS leaves out compressed memory, which is most of an idle process.
live_snapshot() {
  local ps_out
  ps_out="$(ps -axww -o pid=,ppid=,rss=,comm=)"
  command -v python3 >/dev/null 2>&1 || { echo "measure-ram: python3 is required to resolve WebKit helpers" >&2; exit 2; }
  printf '%s\n' "$ps_out" | python3 -c '
import ctypes, sys
lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
responsible = lib.responsibility_get_pid_responsible_for_pid
responsible.argtypes = [ctypes.c_int]; responsible.restype = ctypes.c_int
lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
usage = (ctypes.c_uint64 * 40)()  # rusage_info_v2: 16-byte uuid, then uint64 fields
def footprint_kib(pid, rss_kib):
    if lib.proc_pid_rusage(pid, 2, ctypes.byref(usage)) != 0:
        return rss_kib  # not ours to inspect (root process): RSS is the best available
    return str(usage[2 + 7] // 1024)  # ri_phys_footprint
for line in sys.stdin:
    p = line.split(None, 3)
    if len(p) < 4: continue
    print(p[0], p[1], responsible(int(p[0])), footprint_kib(int(p[0]), p[2]), p[3].rstrip("\n"))
'
}

if [ -n "$ps_file" ]; then
  [ -r "$ps_file" ] || { echo "measure-ram: cannot read $ps_file" >&2; exit 2; }
  snapshot="$(cat "$ps_file")"
else
  snapshot="$(live_snapshot)"
fi

# Emits "<part> <kib> <pid> <comm>" for every attributed process; the app pids are found first.
attribute() {
  awk -v mode="$1" '
    function base(p) { sub(/.*\//, "", p); return p }
    { pid[NR]=$1; ppid[NR]=$2; rpid[NR]=$3; rss[NR]=$4
      c=$0; for (i=1;i<=4;i++) sub(/^[ \t]*[^ \t]+[ \t]+/, "", c); comm[NR]=c }
    END {
      if (mode == "vscode") {
        for (i=1;i<=NR;i++) {
          b=base(comm[i])
          if (b == "Code") print "vscode_main", rss[i], pid[i], b
          else if (b ~ /^Code Helper/) print "vscode_helpers", rss[i], pid[i], b
        }
        exit
      }
      for (i=1;i<=NR;i++) {
        b=base(comm[i])
        if (b == "kyra-desktop" || comm[i] ~ /\/Kyra\.app\/Contents\/MacOS\/Kyra$/) app[pid[i]]=1
      }
      for (i=1;i<=NR;i++) {
        b=base(comm[i])
        if (pid[i] in app) print "kyra_app", rss[i], pid[i], b
        else if (b ~ /^com\.apple\.WebKit\.(WebContent|Networking|GPU)(\..*)?$/ && ((rpid[i] in app) || (ppid[i] in app)))
          print "kyra_webview", rss[i], pid[i], b
        else if (b ~ /^kyra-sessiond(-.*)?$/) print "kyra_sessiond", rss[i], pid[i], b
      }
    }' <<<"$snapshot"
}

if [ "$vscode" -eq 1 ]; then mode=vscode; parts="vscode_main vscode_helpers"; else mode=kyra; parts="kyra_app kyra_webview kyra_sessiond"; fi
rows="$(attribute "$mode")"

# awk, never grep -c/-q: both exit non-zero on 0 matches and pipefail would abort the script.
count_of() { awk -v p="$1" '$1 == p { n++ } END { print n + 0 }' <<<"$rows"; }
pids_of() { awk -v p="$1" '$1 == p { s = s (s ? "," : "") $3 } END { print s }' <<<"$rows"; }

if [ "$mode" = vscode ]; then
  [ "$(count_of vscode_main)" -ge 1 ] || { echo "measure-ram: VS Code (Code) is not running" >&2; exit 3; }
else
  n_app="$(count_of kyra_app)"
  [ "$n_app" -ge 1 ] || { echo "measure-ram: Kyra app (kyra-desktop) is not running" >&2; exit 3; }
  n_sd="$(count_of kyra_sessiond)"
  [ "$n_app" -le 1 ] || echo "measure-ram: $n_app kyra-desktop processes found, summing all" >&2
  echo "measure-ram: kyra-desktop pid(s): $(pids_of kyra_app)" >&2
  if [ "$n_sd" -ge 1 ]; then
    echo "measure-ram: kyra-sessiond pid(s): $(pids_of kyra_sessiond)" >&2
    [ "$n_sd" -le 1 ] || echo "measure-ram: $n_sd kyra-sessiond processes found, summing all" >&2
  else
    echo "measure-ram: kyra-sessiond is not running (counted as 0)" >&2
  fi
  [ "$(count_of kyra_webview)" -ge 1 ] || echo "measure-ram: WARNING: no WebKit helper attributed to Kyra; kyra_webview_mb=0 is likely wrong (under tauri dev the helpers' responsible pid may be the launching terminal). Re-run with -v." >&2
fi
[ "$verbose" -eq 0 ] || printf '%s\n' "$rows" | awk '{ n=$4; for (i=5;i<=NF;i++) n=n " " $i; printf "measure-ram: %-15s pid=%s %s\n", $1, $3, n }' >&2

printf '%s\n' "$rows" | awk -v label="$label" -v parts="$parts" '
  { kib[$1] += $2; total += $2 }
  function mb(k) { return int(k / 1024 + 0.5) }
  END {
    n = split(parts, p, " "); out = label
    for (i = 1; i <= n; i++) out = out " " p[i] "_mb=" mb(kib[p[i]])
    print out " total_mb=" mb(total)
  }'
