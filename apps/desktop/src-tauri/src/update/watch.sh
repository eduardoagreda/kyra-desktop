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

# `ps` with a UTF-8 locale: without one it writes a letter with an accent as an escape, and a path would not
# match. `en_US.UTF-8` is on every macOS; `C.UTF-8` is not on the older ones.
processes() { LC_ALL=en_US.UTF-8 ps -ww "$@"; }

# The processes whose command line is $1, with or without arguments after it.
pids_of() {
  processes -ax -o pid=,command= | while read -r pid command; do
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
    "$update/service.pid" "$update/restore-failed" "$update/opened"
}

# Removes what is at $1. It is renamed first, so that a removal that is cut or fails half way leaves nothing
# under a name that is trusted. The next swap clears that name: it reads in it the number of this process, then
# what tells two of them apart.
discards=0
throw_away() {
  [ -e "$1" ] || return 0
  discards=$((discards + 1))
  aside="$(dirname "$installed")/.kyra-discard-$$-$(date +%s)$discards"
  mv "$1" "$aside" && rm -rf "$aside"
}

settle() {
  throw_away "$previous"
  rm -rf "$state"
  forget
}

discard_new() {
  case $(dirname "${new:-/}") in
    */.kyra-unpack-*) rm -rf "$(dirname "$new")" ;;
  esac
}

# The proof of a swap, the same as Kyra's: the app that was installed, told by the inode the pending update
# records at its end, is where a swap moves it. A folder an older update left there is another.
moved_aside() {
  recorded=$(LC_ALL=C sed -n 's/.*,"was":\([0-9][0-9]*\)}$/\1/p' "$update/pending.next.json")
  [ -n "$recorded" ] && [ "$(/usr/bin/stat -f %i "$previous" 2>/dev/null)" = "$recorded" ]
}

# Keeps the copy of the state where nothing replaces or removes it, and says where. One that cannot be moved
# stays where it is, and the update ends all the same.
keep_copy() {
  [ -e "$state" ] || return 0
  kept_in="$update/state.unrestored-$(date +%s)-$$"
  if mv "$state" "$kept_in"; then
    echo "the copy of the state is kept in $kept_in"
  else
    echo "the copy of the state could not be kept aside: it stays in $state"
  fi
}

# The new version was never where the installed app is: Kyra's state is the earlier one's still. The arguments
# are what is done with the copy of it.
never_put_in_place() {
  report not-put-in-place
  "$@"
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

# One round over the state files listed: `copy` puts each beside its place, `place` moves it there, and `drop`
# removes what a round that failed left beside.
each_state_file() {
  while read -r entry || [ -n "$entry" ]; do
    case $entry in
      "$skip") continue ;;
      config/*) target="$config/${entry#config/}" ;;
      home/*) target="$home/${entry#home/}" ;;
      *) continue ;;
    esac
    if [ "$1" = drop ]; then
      rm -f "$target.update-tmp"
    elif [ "$1" = copy ]; then
      [ ! -e "$state/$entry" ] ||
        { mkdir -p "$(dirname "$target")" && cp -p "$state/$entry" "$target.update-tmp"; } || return 1
    elif [ -e "$state/$entry" ]; then
      mv -f "$target.update-tmp" "$target" || return 1
    else
      rm -f "$target" || return 1
    fi
  done <"$update/watch.list"
}

# The state as it was before the update. Every file is first copied beside its place, so that a copy that
# cannot be read changes nothing.
put_state_back() {
  [ -d "$state/config" ] && [ -d "$state/home" ] && [ -f "$update/watch.list" ] || return 1
  skip=
  earlier_service && skip=home/sessions.json
  each_state_file copy && each_state_file place && return 0
  each_state_file drop
  return 1
}

# A rename of the undo was refused: what is installed is opened, so that a Kyra runs. `undoing` stays, so it is
# not taken as opened and what was kept is not removed.
not_undone() {
  echo "cannot undo the update: $installed could not be moved, the earlier version and its state are kept"
  launch
}

undo() {
  : >"$update/undoing"
  # shellcheck disable=SC2046
  stop $(pids_of "$app_program")
  if [ -d "$previous" ]; then
    if [ -e "$installed" ]; then
      # One left by an undo that was cut would take the new app inside it.
      throw_away "$installed.undone"
      mv "$installed" "$installed.undone" || { not_undone; return 1; }
    fi
    mv "$previous" "$installed" || {
      mv "$installed.undone" "$installed"
      not_undone
      return 1
    }
  fi
  throw_away "$installed.undone"
  # `restored`: from then on the copy may be half removed, and what was put back stays.
  if [ -f "$update/restored" ] || { put_state_back && : >"$update/restored"; }; then
    report did-not-open
    rm -rf "$state"
    forget
  else
    report state-not-restored
    # The update stays pending: the earlier version tries again when it starts.
    echo "the state could not be put back; the copy is kept in $state" | tee "$update/restore-failed"
  fi
  launch
}

# Recorded while the earlier Kyra runs, before the swap.
[ -f "$update/service.pid" ] || pids_of "$service_program" >"$update/service.pid"

# The old Kyra is waited for while its number is still its own: one that ends may be given to another program.
# A process on its way out is listed between parentheses.
if [ "$old" -gt 0 ]; then
  was=$(processes -p "$old" -o command=)
  while kill -0 "$old" 2>/dev/null; do
    case $(processes -p "$old" -o command=) in "$was" | "("* | "<defunct>") nap 0.2 ;; *) break ;; esac
  done
fi

if [ -f "$update/undoing" ]; then
  # An undo that began ends as one, even if the new version said it opened meanwhile.
  undo
elif [ -f "$update/opened" ]; then
  settle
elif [ ! -d "$installed" ]; then
  # A swap cut between its two renames.
  if mv "$previous" "$installed"; then
    never_put_in_place rm -rf "$state"
  else
    echo "there is no app to put back: nothing is at $installed and $previous could not be moved there"
  fi
elif [ -n "$new" ] && [ -e "$new" ]; then
  never_put_in_place rm -rf "$state"
elif [ -n "$new" ] && [ -f "$update/pending.next.json" ] && ! moved_aside; then
  # A new app that is gone is no proof of a swap. Nothing tells for sure: the copy is not removed.
  echo "nothing tells whether the new version was put in place"
  never_put_in_place keep_copy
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
