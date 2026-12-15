#!/usr/bin/env bash
# Tests for measure-ram.sh against captured snapshots ("pid ppid rpid rss_kib comm").
set -u
here="$(cd "$(dirname "$0")" && pwd)"
script="$here/measure-ram.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
fails=0

check() { # name expected actual
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1"; echo "  want: $2"; echo "  got:  $3"; fails=$((fails + 1)); fi
}

# Kyra app (100 MiB), its 2 WebKit helpers (ppid 1, responsible = app: 50 + 25 MiB), a Safari
# WebContent (ppid 1, responsible = Safari: 900 MiB, must NOT count), detached daemon (10 MiB).
cat >"$tmp/kyra.ps" <<'P'
1 0 -1 5000 /sbin/launchd
200 1 200 102400 /Users/e/dev/kyra/target/debug/kyra-desktop
201 1 200 51200 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent
202 1 200 25600 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.Networking.xpc/Contents/MacOS/com.apple.WebKit.Networking
300 1 300 400000 /Applications/Safari.app/Contents/MacOS/Safari
301 1 300 921600 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent
210 1 210 10240 /Users/e/dev/kyra/target/debug/kyra-sessiond-aarch64-apple-darwin
P
out="$("$script" case1 --ps-file "$tmp/kyra.ps" 2>/dev/null)"
check "kyra: app+webview attributed, Safari excluded, detached daemon found" \
  "case1 kyra_app_mb=100 kyra_webview_mb=75 kyra_sessiond_mb=10 total_mb=185" "$out"

# VS Code: Code + every Code Helper* variant (110 MiB main, 255 MiB helpers), nothing else (Kyra, crashpad handler).
cat >"$tmp/vscode.ps" <<'P'
400 1 400 112640 /Applications/Visual Studio Code.app/Contents/MacOS/Code
401 400 400 204800 /Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Renderer).app/Contents/MacOS/Code Helper (Renderer)
402 400 400 51200 /Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper (Plugin).app/Contents/MacOS/Code Helper (Plugin)
403 400 400 5120 /Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper
404 1 400 2048 /Applications/Visual Studio Code.app/Contents/Frameworks/Electron Framework.framework/Helpers/chrome_crashpad_handler
200 1 200 102400 /Users/e/dev/kyra/target/debug/kyra-desktop
P
out="$("$script" vs --vscode --ps-file "$tmp/vscode.ps" 2>/dev/null)"
check "vscode: Code + Code Helper* only" "vs vscode_main_mb=110 vscode_helpers_mb=255 total_mb=365" "$out"

# App absent: a lone daemon and an unrelated WebKit helper must not turn into a zero line.
cat >"$tmp/absent.ps" <<'P'
210 1 210 10240 /Users/e/dev/kyra/target/debug/kyra-sessiond
301 1 300 921600 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent
P
out="$("$script" gone --ps-file "$tmp/absent.ps" 2>"$tmp/err")"; rc=$?
check "absent: non-zero exit" "3" "$rc"
check "absent: nothing on stdout" "" "$out"
check "absent: message on stderr" "1" "$(grep -c 'not running' "$tmp/err")"

# App up, no daemon: must still print the line (daemon = 0) and say so; app pid is reported.
cat >"$tmp/nodaemon.ps" <<'P'
200 1 200 102400 /Users/e/dev/kyra/target/debug/kyra-desktop
201 1 200 51200 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent
P
out="$("$script" nd --ps-file "$tmp/nodaemon.ps" 2>"$tmp/err")"; rc=$?
check "no daemon: exit 0" "0" "$rc"
check "no daemon: line printed with sessiond 0" "nd kyra_app_mb=100 kyra_webview_mb=50 kyra_sessiond_mb=0 total_mb=150" "$out"
check "no daemon: stderr note" "1" "$(awk '/sessiond is not running/ { n++ } END { print n + 0 }' "$tmp/err")"
check "no daemon: app pid on stderr" "1" "$(awk '/kyra-desktop pid\(s\): 200$/ { n++ } END { print n + 0 }' "$tmp/err")"

# tauri dev: helpers' responsible pid is the launching Terminal -> not counted, WARNING printed.
cat >"$tmp/term.ps" <<'P'
500 1 500 300000 /System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal
200 500 500 102400 /Users/e/dev/kyra/target/debug/kyra-desktop
201 1 500 51200 /System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent
210 1 210 10240 /Users/e/dev/kyra/target/debug/kyra-sessiond
P
out="$("$script" tm --ps-file "$tmp/term.ps" 2>"$tmp/err")"; rc=$?
check "terminal-owned helpers: not counted, line still printed" "tm kyra_app_mb=100 kyra_webview_mb=0 kyra_sessiond_mb=10 total_mb=110" "$out"
check "terminal-owned helpers: exit 0" "0" "$rc"
check "terminal-owned helpers: WARNING on stderr" "1" "$(awk '/WARNING: no WebKit helper attributed/ { n++ } END { print n + 0 }' "$tmp/err")"
check "healthy run: no WARNING, daemon pid on stderr" "0 1" \
  "$("$script" ok --ps-file "$tmp/kyra.ps" 2>&1 >/dev/null | awk '/WARNING/ { w++ } /sessiond pid\(s\): 210$/ { d++ } END { print w + 0, d + 0 }')"

[ "$fails" -eq 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
