#!/bin/sh
# Tests src-tauri/src/update/watch.sh on a fake app, a fake session service and a fake `open`, in a temp dir.
#   sh apps/desktop/scripts/update-watch.test.sh
# Needs bash, for processes that pass for the app's programs.
set -u

script="$(cd "$(dirname "$0")/.." && pwd)/src-tauri/src/update/watch.sh"
scratch="$(mktemp -d)"
failures=0
pids="$scratch/pids"
: > "$pids"
trap 'while read -r p; do kill "$p" 2>/dev/null; done < "$pids"; rm -rf "$scratch"' EXIT

check() { # name, condition...
  name="$1"; shift
  if "$@"; then echo "ok   $case_name: $name"; return; fi
  echo "FAIL $case_name: $name"; failures=$((failures + 1))
}
not() { ! "$@"; }
alive() { kill -0 "$1" 2>/dev/null; }
is() { [ "$(cat "$1" 2>/dev/null)" = "$2" ]; }
mode_of() { ls -l "$1" | cut -c1-10; }

# A process whose command line is "$1 $2".
program() {
  bash -c 'exec -a "$0" sleep 30' "$1${2:+ $2}" </dev/null >/dev/null 2>&1 &
  echo $! >> "$pids"
  spawned=$!
  sleep 0.2
}

# The fake `open`: notes which version it opened, starts its app and, when told to, acts as it would.
cat > "$scratch/open" <<'SH'
#!/bin/sh
app="$1"
version="$(cat "$app/version")"
echo "$version" >> "$DIR/opened.log"
bash -c 'exec -a "$0" sleep 30' "$app/Contents/MacOS/kyra-desktop" </dev/null >/dev/null 2>&1 &
echo "$!" >> "$PIDS"
echo "$!" > "$DIR/app-$version.pid"
[ "$version" = new ] || exit 0
echo changed > "$CONFIG/preferences.json"
echo changed > "$UPDATE/../sessions.json"
echo of-new > "$CONFIG/lost.json"
if [ -e "$DIR/new-starts-service" ]; then
  bash -c 'exec -a "$0" sleep 30' "$app/Contents/MacOS/kyra-sessiond serve" </dev/null >/dev/null 2>&1 &
  echo "$!" >> "$PIDS"
  echo "$!" > "$DIR/service-new.pid"
fi
[ ! -e "$DIR/new-opens" ] || : > "$UPDATE/opened"
SH
chmod +x "$scratch/open"

# An `rm` that is cut while it removes $CUT: the files go, the folders stay and the watcher is killed.
mkdir "$scratch/bin"
cat > "$scratch/bin/rm" <<'SH'
#!/bin/sh
for path; do
  [ "$path" != "${CUT:-}" ] || { find "$path" -type f -exec /bin/rm -f {} +; kill -9 "$PPID"; exit 1; }
done
exec /bin/rm "$@"
SH
chmod +x "$scratch/bin/rm"

# A swap done: the new app installed, the earlier one beside it, the state copied before it.
fresh() {
  case_name="$1"
  dir="$scratch/$case_name/with spaces${accent:-}"
  update="$dir/home/update"
  config="$dir/config"
  installed="$dir/apps/Kyra.app"
  mkdir -p "$update/state/config" "$update/state/home" "$config" "$installed.previous" "$installed/Contents/MacOS"
  mkdir -p "$installed.previous/Contents/MacOS"
  echo new > "$installed/version"
  echo old > "$installed.previous/version"
  new="$dir/apps/.kyra-unpack-1/Kyra.app"
  echo before > "$config/preferences.json"
  chmod 640 "$config/preferences.json"
  echo before > "$dir/home/sessions.json"
  cp -p "$config/preferences.json" "$update/state/config/"
  cp -p "$dir/home/sessions.json" "$update/state/home/"
  printf '%s\n' config/preferences.json config/worktrees.json config/lost.json home/sessions.json home/reviewed.json \
    > "$update/watch.list"
  echo '{}' > "$update/pending.json"
}

# Run with no locale, as an app started from the Finder is.
watch() { # old_pid
  env -u LANG -u LC_ALL -u LC_CTYPE PATH="$scratch/bin:$PATH" DIR="$dir" PIDS="$pids" UPDATE="$update" CONFIG="$config" \
    KYRA_WATCH_OPEN="$scratch/open" KYRA_WATCH_SECONDS="${seconds:-2}" \
    sh "$script" "$installed" "$update" "$1" "$config" "$new" 9.9.9 >> "$dir/watch.log" 2>&1
}

gone() { [ ! -e "$1" ]; }
undone_because() {
  is "$update/undone.json" "{\"version\":\"9.9.9\",\"reason\":\"$1\"}"
}
nothing_left() {
  for left in "$installed.previous" "$installed.undone" "$update/state" "$update/pending.json" \
    "$update/pending.next.json" "$update/opened" "$update/undoing" "$update/restored" "$update/service.pid"; do
    gone "$left" || { echo "     left: $left"; return 1; }
  done
}

fresh a_new_version_that_opens_is_kept
: > "$dir/new-opens"
watch 0
check "the new app stays" is "$installed/version" new
check "it was opened once" is "$dir/opened.log" new
check "nothing is kept of the earlier one" nothing_left
check "no undone is written" gone "$update/undone.json"
check "what the new version wrote stays" is "$config/preferences.json" changed

fresh a_start_that_finds_pending_and_no_opened_after_60s_is_undone
watch 0
check "the earlier app is back" is "$installed/version" old
check "new then old were opened" is "$dir/opened.log" "$(printf 'new\nold')"
check "the new app was ended" not alive "$(cat "$dir/app-new.pid")"
check "the old app was left running" alive "$(cat "$dir/app-old.pid")"
check "the preferences are back" is "$config/preferences.json" before
check "with their mode" [ "$(mode_of "$config/preferences.json")" = "-rw-r-----" ]
check "the sessions are back" is "$dir/home/sessions.json" before
check "a file the new version made is gone" gone "$config/lost.json"
check "the reason is written" undone_because did-not-open
check "nothing is left" nothing_left

fresh a_swap_cut_between_its_renames_is_put_back
mv "$installed" "$dir/apps/new-held"
mkdir -p "${new%/*}"
mv "$dir/apps/new-held" "$new"
echo later > "$config/preferences.json"
rm "$update/pending.json"
echo '{}' > "$update/pending.next.json"
watch 0
check "the earlier app is back" is "$installed/version" old
check "only the old one was opened" is "$dir/opened.log" old
check "the state is not touched" is "$config/preferences.json" later
check "the reason is written" undone_because not-put-in-place
check "the unpacked app is removed" gone "${new%/*}"
check "nothing is left" nothing_left

fresh an_app_never_swapped_stays
rm -rf "$installed.previous"
echo old > "$installed/version"
mkdir -p "$new"
watch 0
check "the installed app stays" is "$installed/version" old
check "it was opened" is "$dir/opened.log" old
check "the state is not touched" is "$config/preferences.json" before
check "the reason is written" undone_because not-put-in-place
check "the unpacked app is removed" gone "${new%/*}"
check "nothing is left" nothing_left

fresh the_old_kyra_is_waited_for
: > "$dir/new-opens"
program old-kyra
old=$spawned
watch "$old" &
watcher=$!
sleep 1
check "nothing is opened while it runs" gone "$dir/opened.log"
kill "$old"
wait "$watcher"
check "then the new one is" is "$dir/opened.log" new

fresh a_pending_not_yet_named_is_named_by_the_watcher
: > "$dir/new-opens"
rm "$update/pending.json"
echo '{"next":true}' > "$update/pending.next.json"
seconds=20
rm "$dir/new-opens"
watch 0 &
watcher=$!
sleep 1
check "it is pending.json" is "$update/pending.json" '{"next":true}'
check "and not the next one" gone "$update/pending.next.json"
: > "$update/opened"
wait "$watcher"
check "nothing is left" nothing_left
seconds=

fresh killed_while_waiting_and_run_again_is_undone
seconds=20
watch 0 &
sleep 1
# The watcher itself, not the shell that started it.
pkill -f "watch.sh $installed " || :
wait
seconds=2
watch 0
check "the earlier app is back" is "$installed/version" old
check "the preferences are back" is "$config/preferences.json" before
check "nothing is left" nothing_left
seconds=

fresh killed_while_undoing_and_run_again_ends_undone
: > "$update/undoing"
rm -rf "$installed"
mv "$installed.previous" "$installed"
echo changed > "$config/preferences.json"
watch 0
check "the earlier app stays" is "$installed/version" old
check "the preferences are back" is "$config/preferences.json" before
check "the reason is written" undone_because did-not-open
check "nothing is left" nothing_left

fresh killed_between_the_renames_of_the_undo_ends_undone
: > "$update/undoing"
mv "$installed" "$installed.undone"
watch 0
check "the earlier app is back" is "$installed/version" old
check "nothing is left" nothing_left

fresh run_again_after_it_settled_does_nothing
: > "$dir/new-opens"
watch 0
rm "$dir/opened.log"
watch 0
check "nothing is opened" gone "$dir/opened.log"
check "the new app stays" is "$installed/version" new
check "no undone is written" gone "$update/undone.json"

fresh a_service_that_ran_before_keeps_its_terminals_and_its_list
program "$installed/Contents/MacOS/kyra-sessiond" serve
service=$spawned
watch 0
check "the earlier app is back" is "$installed/version" old
check "the service still runs" alive "$service"
check "its list of sessions is not replaced" is "$dir/home/sessions.json" changed
check "the preferences are back" is "$config/preferences.json" before

fresh a_service_the_new_version_started_is_stopped_before_the_sessions_are_put_back
: > "$dir/new-starts-service"
watch 0
check "it was stopped" not alive "$(cat "$dir/service-new.pid")"
check "the sessions are back" is "$dir/home/sessions.json" before

fresh a_state_that_cannot_be_put_back_is_kept_and_said
rm -rf "$update/state/home"
watch 0
check "the earlier app is back" is "$installed/version" old
check "no state file is removed" is "$config/preferences.json" changed
check "the copy is kept" is "$update/state/config/preferences.json" before
check "the reason says so" undone_because state-not-restored
check "nothing is pending" gone "$update/pending.json"

fresh an_undo_that_began_ends_as_one_though_the_new_version_said_it_opened
: > "$update/undoing"
: > "$update/opened"
mv "$installed" "$installed.undone"
watch 0
check "the earlier app is back" is "$installed/version" old
check "the preferences are the ones of before" is "$config/preferences.json" before
check "the reason is written" undone_because did-not-open
check "nothing is left" nothing_left

fresh cut_while_the_copy_is_removed_and_run_again_keeps_what_was_put_back
CUT="$update/state" watch 0
check "it was cut there" [ -d "$update/state/config" ]
check "after the state was put back" is "$config/preferences.json" before
# In `sh`, what is set for a function call stays after it.
unset CUT
watch 0
check "the preferences stay" is "$config/preferences.json" before
check "the sessions stay" is "$dir/home/sessions.json" before
check "the reason is written" undone_because did-not-open
check "nothing is left" nothing_left

accent=" JosÃ©"
accent="$(printf '%b' "$accent")"
fresh an_app_in_a_folder_with_an_accent_is_ended
watch 0
check "the earlier app is back" is "$installed/version" old
check "the new app was ended" not alive "$(cat "$dir/app-new.pid")"

fresh a_service_in_a_folder_with_an_accent_is_seen
program "$installed/Contents/MacOS/kyra-sessiond" serve
service=$spawned
watch 0
check "the service still runs" alive "$service"
check "its list of sessions is not replaced" is "$dir/home/sessions.json" changed
accent=

echo
if [ "$failures" -ne 0 ]; then echo "$failures failed"; exit 1; fi
echo "all passed"
