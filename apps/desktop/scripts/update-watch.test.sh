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
# A case that is cut may leave a folder that cannot be changed: its flag is cleared before all is removed.
trap 'while read -r p; do kill "$p" 2>/dev/null; done < "$pids"; chflags -R nouchg "$scratch" 2>/dev/null || :; rm -rf "$scratch"' EXIT

check() { # name, condition...
  name="$1"; shift
  if "$@"; then echo "ok   $case_name: $name"; return; fi
  echo "FAIL $case_name: $name"; failures=$((failures + 1))
}
not() { ! "$@"; }
alive() { kill -0 "$1" 2>/dev/null; }
is() { [ "$(cat "$1" 2>/dev/null)" = "$2" ]; }
mode_of() { ls -l "$1" | cut -c1-10; }

# Waits for "$@" to hold, for 10 seconds at most.
until_true() {
  tries=0
  until "$@"; do
    tries=$((tries + 1))
    [ "$tries" -lt 200 ] || return 1
    sleep 0.05
  done
}
# `-ww`: the command line whole, however narrow the terminal is.
running_as() { case $(LC_ALL=en_US.UTF-8 ps -ww -p "$1" -o command=) in "$2"*) ;; *) return 1 ;; esac; }
says() { grep -q "$2" "$1" 2>/dev/null; }

# A process whose command line is "$1 $2".
program() {
  bash -c 'exec -a "$0" sleep 30' "$1${2:+ $2}" </dev/null >/dev/null 2>&1 &
  echo $! >> "$pids"
  spawned=$!
  # A program that never shows would let the cases about it pass for the wrong reason.
  until_true running_as "$spawned" "$1" || check "the program $1 runs" false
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

# An `rm` that is cut while it removes $CUT, or with CUT_OLD the earlier app under whatever name it has: the
# files go, the folders stay and the watcher is killed.
mkdir "$scratch/bin"
cat > "$scratch/bin/rm" <<'SH'
#!/bin/sh
for path; do
  if [ -n "${KEEP_DISCARDS:-}" ]; then
    case $path in */.kyra-discard-*) exit 1 ;; esac
  fi
  if [ -n "${CUT_OLD:-}" ] && [ "$(cat "$path/version" 2>/dev/null)" = old ]; then CUT=$path; fi
  [ "$path" != "${CUT:-}" ] || { find "$path" -type f -exec /bin/rm -f {} +; kill -9 "$PPID"; exit 1; }
done
exec /bin/rm "$@"
SH
chmod +x "$scratch/bin/rm"

# An `mv` that refuses to move $FAIL_MV.
cat > "$scratch/bin/mv" <<'SH'
#!/bin/sh
for path; do
  case $path in -*) continue ;; esac
  [ "$path" != "${FAIL_MV:-}" ] || { echo "mv: refused: $path" >&2; exit 1; }
  break
done
exec /bin/mv "$@"
SH
chmod +x "$scratch/bin/mv"

# A `ps` of a macOS with no C.UTF-8 locale, when NO_C_UTF8 is set.
cat > "$scratch/bin/ps" <<'SH'
#!/bin/sh
if [ -n "${NO_C_UTF8:-}" ] && [ "${LC_ALL:-}" = C.UTF-8 ]; then export LC_ALL=C; fi
exec /bin/ps "$@"
SH
chmod +x "$scratch/bin/ps"

# A `date` that answers $SECOND_IS, for what happens within one second.
cat > "$scratch/bin/date" <<'SH'
#!/bin/sh
[ -z "${SECOND_IS:-}" ] || { echo "$SECOND_IS"; exit 0; }
exec /bin/date "$@"
SH
chmod +x "$scratch/bin/date"

inode_of() { /usr/bin/stat -f %i "$1"; }
# How many copies of the state were kept aside.
unrestored() { find "$update" -maxdepth 1 -name 'state.unrestored-*' | wc -l | tr -d ' '; }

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
    KYRA_WATCH_OPEN="${opener:-$scratch/open}" KYRA_WATCH_SECONDS="${seconds:-2}" \
    sh "$script" "$installed" "$update" "$1" "$config" "$new" 9.9.9 >> "$dir/watch.log" 2>&1
}

gone() { [ ! -e "$1" ]; }
# How many entries beside the installed app are being removed.
discards() { find "$dir/apps" -maxdepth 1 -name '.kyra-discard-*' | wc -l | tr -d ' '; }
# Each of them has a name the next swap clears: a number of a process that is gone, then the time.
left_for_the_next_swap() {
  for left in "$dir/apps/.kyra-discard-"*; do
    name=${left##*/.kyra-discard-}
    number=${name%%-*}
    case $name in "$number"-?*) ;; *) return 1 ;; esac
    case $number in "" | *[!0-9]*) return 1 ;; esac
    kill -0 "$number" 2>/dev/null && return 1
  done
  return 0
}
undone_because() {
  is "$update/undone.json" "{\"version\":\"9.9.9\",\"reason\":\"$1\"}"
}
nothing_left() {
  for left in "$installed.previous" "$installed.undone" "$update/state" "$update/pending.json" \
    "$update/pending.next.json" "$update/opened" "$update/undoing" "$update/restored" "$update/service.pid" \
    "$update/restore-failed"; do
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
until_true [ -f "$update/service.pid" ]
sleep 0.5
check "nothing is opened while it runs" gone "$dir/opened.log"
kill "$old"
wait "$watcher"
check "then the new one is" is "$dir/opened.log" new

fresh a_pending_not_yet_named_is_named_by_the_watcher
: > "$dir/new-opens"
rm "$update/pending.json"
# The earlier app is the one that was installed: the swap was made.
named="{\"next\":true,\"was\":$(inode_of "$installed.previous")}"
printf '%s' "$named" > "$update/pending.next.json"
seconds=20
rm "$dir/new-opens"
watch 0 &
watcher=$!
until_true [ -f "$dir/opened.log" ]
check "it is pending.json" is "$update/pending.json" "$named"
check "and not the next one" gone "$update/pending.next.json"
: > "$update/opened"
wait "$watcher"
check "nothing is left" nothing_left
seconds=

fresh killed_while_waiting_and_run_again_is_undone
seconds=20
watch 0 &
until_true [ -f "$dir/opened.log" ]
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
check "it stays pending for another try" [ -f "$update/pending.json" ]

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

# `Jos` and an e with an acute accent, as bytes: whatever the encoding of this file.
accent="$(printf ' Jos\303\251')"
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

NO_C_UTF8=1
export NO_C_UTF8
fresh with_no_c_utf8_locale_an_app_with_an_accent_is_still_ended
watch 0
check "the new app was ended" not alive "$(cat "$dir/app-new.pid")"
unset NO_C_UTF8
accent=

fresh the_earlier_app_is_never_left_half_removed_under_its_name
: > "$dir/new-opens"
CUT_OLD=1 watch 0
unset CUT_OLD CUT
check "nothing is under the name a going back trusts" gone "$installed.previous"
check "what is left of it is one entry" [ "$(discards)" = 1 ]
check "which the next swap clears" left_for_the_next_swap
watch 0
check "the new app stays" is "$installed/version" new
check "nothing is left" nothing_left

for refused in installed previous; do
  fresh "a_rename_of_the_undo_that_fails_leaves_a_kyra_running_$refused"
  if [ "$refused" = installed ]; then FAIL_MV="$installed"; else FAIL_MV="$installed.previous"; fi
  export FAIL_MV
  watch 0
  unset FAIL_MV
  check "the new app is where it was" is "$installed/version" new
  check "and is opened again" is "$dir/opened.log" "$(printf 'new\nnew')"
  check "the earlier one is kept" is "$installed.previous/version" old
  check "the copy is kept" is "$update/state/config/preferences.json" before
  check "the cause is told" says "$dir/watch.log" "cannot undo the update"
done

fresh two_removals_that_fail_within_a_second_stay_apart
mkdir -p "$installed.undone/Contents"
echo stale > "$installed.undone/version"
KEEP_DISCARDS=1 SECOND_IS=1000 watch 0
unset KEEP_DISCARDS SECOND_IS
check "the earlier app is back" is "$installed/version" old
check "each is left by itself" [ "$(discards)" = 2 ]
check "and the next swap clears both" left_for_the_next_swap

fresh an_install_cut_before_the_swap_whose_unpacked_app_is_gone_leaves_the_state
rm -rf "$installed.previous"
echo old > "$installed/version"
rm "$update/pending.json"
echo '{}' > "$update/pending.next.json"
echo later > "$config/preferences.json"
watch 0
check "the installed app stays" is "$installed/version" old
check "it was opened" is "$dir/opened.log" old
check "the state is not touched" is "$config/preferences.json" later
check "the reason is written" undone_because not-put-in-place
check "nothing is left" nothing_left
check "the copy is kept aside" [ "$(unrestored)" = 1 ]
check "why it is kept is said" says "$dir/watch.log" "nothing tells whether the new version was put in place"
check "where it is kept is said" says "$dir/watch.log" "the copy of the state is kept in .*state.unrestored-"

fresh a_copy_that_cannot_be_kept_aside_is_said_and_the_update_still_ends
rm -rf "$installed.previous"
echo old > "$installed/version"
rm "$update/pending.json"
echo '{}' > "$update/pending.next.json"
chflags uchg "$update/state"
watch 0
chflags nouchg "$update/state"
check "it was opened" is "$dir/opened.log" old
check "the reason is written" undone_because not-put-in-place
check "the update is over" gone "$update/pending.next.json"
check "the copy stays where it was" is "$update/state/config/preferences.json" before
check "it is said" says "$dir/watch.log" "could not be kept aside"
check "and why it was to be kept" says "$dir/watch.log" "nothing tells whether the new version was put in place"

fresh an_app_an_older_update_left_is_no_proof_of_a_swap
echo old > "$installed/version"
echo older > "$installed.previous/version"
rm "$update/pending.json"
printf '{"new_app":"%s","was":%s}' "$new" "$(inode_of "$installed")" > "$update/pending.next.json"
echo later > "$config/preferences.json"
watch 0
check "the installed app stays" is "$installed/version" old
check "it was opened" is "$dir/opened.log" old
check "what the older update left stays" is "$installed.previous/version" older
check "the state is not touched" is "$config/preferences.json" later
check "the reason is written" undone_because not-put-in-place
check "the update is over" gone "$update/pending.next.json"
check "the copy is kept aside" [ "$(unrestored)" = 1 ]

fresh with_neither_app_there_it_says_so
rm -rf "$installed" "$installed.previous"
watch 0
check "it says so" says "$dir/watch.log" "there is no app to put back"
check "the update stays pending" [ -f "$update/pending.json" ]
check "the copy is kept" is "$update/state/config/preferences.json" before

fresh a_list_whose_last_line_has_no_newline_is_read_whole
printf 'config/preferences.json\nhome/sessions.json' > "$update/watch.list"
watch 0
check "the last file is back" is "$dir/home/sessions.json" before

fresh a_state_partly_put_back_leaves_no_copies_beside_and_can_be_tried_again
FAIL_MV="$config/preferences.json.update-tmp" watch 0
unset FAIL_MV
check "the reason says so" undone_because state-not-restored
check "no copy is left beside the preferences" gone "$config/preferences.json.update-tmp"
check "nor beside the sessions" gone "$dir/home/sessions.json.update-tmp"
check "why is kept" [ -s "$update/restore-failed" ]
check "it stays pending" [ -f "$update/pending.json" ]
watch 0
check "a run again puts it back" is "$config/preferences.json" before
check "and says so" undone_because did-not-open
check "nothing is left" nothing_left

fresh a_number_that_is_no_longer_the_old_kyra_is_not_waited_for
: > "$dir/new-opens"
bash -c 'while [ ! -e "$1" ]; do sleep 0.1; done; exec -a another-program sleep 30' old-kyra "$dir/reused" \
  </dev/null >/dev/null 2>&1 &
old=$!
echo "$old" >> "$pids"
watch "$old" &
watcher=$!
until_true [ -f "$update/service.pid" ]
sleep 0.5
check "nothing is opened while it is the old Kyra" gone "$dir/opened.log"
: > "$dir/reused"
check "then the new one is" until_true [ -f "$dir/opened.log" ]
kill "$old" 2>/dev/null
wait "$watcher"

fresh an_app_that_ignores_the_first_signal_is_killed
bash -c 'trap "" TERM; exec -a "$0" sleep 30' "$installed/Contents/MacOS/kyra-desktop" </dev/null >/dev/null 2>&1 &
stubborn=$!
echo "$stubborn" >> "$pids"
check "it runs" until_true running_as "$stubborn" "$installed"
watch 0
check "it is ended" not alive "$stubborn"
check "the earlier app is back" is "$installed/version" old

fresh an_app_that_cannot_be_opened_is_said
opener="$scratch/no-such-open"
watch 0
opener=
check "it is said" says "$dir/watch.log" "cannot open"
check "the earlier app is back" is "$installed/version" old

echo
if [ "$failures" -ne 0 ]; then echo "$failures failed"; exit 1; fi
echo "all passed"
