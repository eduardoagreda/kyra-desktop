#!/bin/sh
# Watches the first opening of a new Kyra, and puts the earlier one back when it does not come. Kyra starts it
# before it swaps the app; it outlives that Kyra. It can be killed at any point and run again.
#
#   watch.sh <installed> <update_dir> <old_pid> <config> <new_app> <version>
#
# <old_pid> 0: nothing to wait for. <new_app>: where the new app was before the swap, empty when the swap is
# known to be done. <update_dir>/watch.list names the state files, as they are under <update_dir>/state.
# KYRA_WATCH_OPEN and KYRA_WATCH_SECONDS: what opens the app, and how long a new version has to open.
set -u

installed=$1
update=$2
old=$3
config=$4
new=$5
version=$6

home=$(dirname "$update")
previous="$installed.previous"
state="$update/state"
open_app=${KYRA_WATCH_OPEN:-/usr/bin/open}
seconds=${KYRA_WATCH_SECONDS:-60}
app_program="$installed/Contents/MacOS/kyra-desktop"
service_program="$installed/Contents/MacOS/kyra-sessiond serve"

# Without the lock Kyra hands over on stdin, which would otherwise be held for as long as the pause.
nap() { sleep "$1" </dev/null; }

# The processes whose command line is $1, with or without arguments after it. With no UTF-8 locale `ps`
# writes a letter with an accent as an escape, and the path would not match.
pids_of() {
  LC_ALL=C.UTF-8 ps -axww -o pid=,command= | while read -r pid command; do
    case $command in "$1" | "$1 "*) echo "$pid" ;; esac
  done
}

# Ends the processes given, by force when they do not end by themselves.
stop() {
  [ $# -gt 0 ] || return 0
  kill "$@" 2>/dev/null
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    alive=
    for pid; do kill -0 "$pid" 2>/dev/null && alive=1; done
    [ -n "$alive" ] || return 0
    nap 0.25
  done
  kill -9 "$@" 2>/dev/null
}

launch() {
  "$open_app" "$installed" </dev/null || echo "cannot open $installed"
}

report() {
  printf '{"version":"%s","reason":"%s"}\n' "$version" "$1" >"$update/undone.json.part" &&
    mv -f "$update/undone.json.part" "$update/undone.json"
}

# What says an update is under way. `opened` is removed last: it is what a second run settles by.
forget() {
  rm -f "$update/pending.json" "$update/pending.next.json" "$update/undoing" "$update/restored" \
    "$update/service.pid" "$update/opened"
}

settle() {
  rm -rf "$previous" "$state"
  forget
}

discard_new() {
  case $(dirname "${new:-/}") in
    */.kyra-unpack-*) rm -rf "$(dirname "$new")" ;;
  esac
}

# The new version was never where the installed app is: Kyra's state is the earlier one's still.
never_put_in_place() {
  report not-put-in-place
  rm -rf "$state"
  forget
  discard_new
  launch
}

# Whether the session service that ran before the swap still runs. One that does not was started by the new
# version, and is stopped: it writes the list of sessions.
earlier_service() {
  running=$(pids_of "$service_program")
  for pid in $running; do
    grep -qx "$pid" "$update/service.pid" 2>/dev/null && return 0
  done
  # shellcheck disable=SC2086
  stop $running
  return 1
}

# The state as it was before the update. Every file is first copied beside its place, so that a copy that
# cannot be read changes nothing.
put_state_back() {
  [ -d "$state/config" ] && [ -d "$state/home" ] && [ -f "$update/watch.list" ] || return 1
  skip=
  earlier_service && skip=home/sessions.json
  for round in copy place; do
    while read -r entry; do
      case $entry in
        "$skip") continue ;;
        config/*) target="$config/${entry#config/}" ;;
        home/*) target="$home/${entry#home/}" ;;
        *) continue ;;
      esac
      if [ "$round" = copy ]; then
        [ ! -e "$state/$entry" ] ||
          { mkdir -p "$(dirname "$target")" && cp -p "$state/$entry" "$target.update-tmp"; } || return 1
      elif [ -e "$state/$entry" ]; then
        mv -f "$target.update-tmp" "$target" || return 1
      else
        rm -f "$target" || return 1
      fi
    done <"$update/watch.list"
  done
}

undo() {
  : >"$update/undoing"
  # shellcheck disable=SC2046
  stop $(pids_of "$app_program")
  if [ -d "$previous" ]; then
    if [ -e "$installed" ]; then
      rm -rf "$installed.undone"
      mv "$installed" "$installed.undone" || return 1
    fi
    mv "$previous" "$installed" || {
      mv "$installed.undone" "$installed"
      return 1
    }
  fi
  rm -rf "$installed.undone"
  # `restored`: from then on the copy may be half removed, and what was put back stays.
  if [ -f "$update/restored" ] || { put_state_back && : >"$update/restored"; }; then
    report did-not-open
    rm -rf "$state"
  else
    report state-not-restored
  fi
  forget
  launch
}

# Recorded while the earlier Kyra runs, before the swap.
[ -f "$update/service.pid" ] || pids_of "$service_program" >"$update/service.pid"

if [ "$old" -gt 0 ]; then
  while kill -0 "$old" 2>/dev/null; do nap 0.2; done
fi

if [ -f "$update/undoing" ]; then
  # An undo that began ends as one, even if the new version said it opened meanwhile.
  undo
elif [ -f "$update/opened" ]; then
  settle
elif [ ! -d "$installed" ]; then
  # A swap cut between its two renames.
  mv "$previous" "$installed" && never_put_in_place
elif [ -n "$new" ] && [ -e "$new" ]; then
  never_put_in_place
else
  [ ! -f "$update/pending.next.json" ] || mv -f "$update/pending.next.json" "$update/pending.json"
  if [ -f "$update/pending.json" ]; then
    launch
    waited=0
    while [ ! -f "$update/opened" ] && [ "$waited" -lt "$seconds" ]; do
      nap 1
      waited=$((waited + 1))
    done
    if [ -f "$update/opened" ]; then settle; else undo; fi
  else
    rm -f "$update/service.pid"
  fi
fi
