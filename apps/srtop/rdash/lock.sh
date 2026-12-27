# shellcheck shell=bash
# PX-073-G02: one lock per cloudbox, shared by gate.sh and checklist-session.sh (sourced by both).
# A run or session takes the lock of every box it uses, so two of them never share a box, whatever
# pair each names (PR #151 review: a lock per pair let (a, b) and (a, c), or (b, a), overlap).
#
#   rdash_lock BOX...        take every BOX's lock, in sorted name order, all or none: a box that
#                            is held stops it, and the locks it took before are released first
#   rdash_unlock             release the locks this process took (never inherited ones)
#   rdash_unlock_stale BOX...  remove a lock whose holder no longer runs (`gate.sh unlock`)
#   rdash_unlock_left_by PID BOX...  remove a BOX lock only if PID, which no longer runs, holds
#                            it (PX-073-G09: a killed checklist session's, by its watchdog)
#
# A lock is the directory $STATE_ROOT/.rdash-<box>.lock holding the taker's pid. Taking it is one
# `mkdir`, which exactly one contender wins. A lock that is there is never taken over, whoever
# left it (PR #151 review: two contenders could both read a dead holder's pid, and one's `rm -rf`
# then removed the lock the other had just taken): its taker is refused and told to run
# `gate.sh unlock BOX` if the holder is dead. Removing a lock (its holder's release, or an unlock)
# is done only under the box's removal mutex, the directory .rdash-<box>.lock.release, so the
# lock an unlock inspects is the one it removes: nothing can remove and re-create it in between.
# A process that holds locks exports SRTOP_RDASH_LOCK, the boxes it holds; a gate.sh it starts
# asks only for boxes among those and then takes nothing, and asking for any other box is refused.
# Needs STATE_ROOT; bash 3.2.

RDASH_LOCKS_TAKEN=""
RDASH_GATE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/gate.sh"

rdash_lock_dir() { printf '%s/.rdash-%s.lock' "$STATE_ROOT" "$1"; }

rdash_box_names() { # BOX...: each a cloudbox name, or a refusal
  local box
  for box in "$@"; do
    case "$box" in ''|-*|*[!a-z0-9-]*) echo "rdash lock: not a box name: '$box'" >&2; return 1 ;; esac
  done
}

# BOX COMMAND...: COMMAND while holding BOX's removal mutex. It is held for one check and one
# `rm -rf`; one left by a process killed inside that window is named, never waited on forever.
rdash_removing() {
  local mutex tries=0 status
  mutex="$(rdash_lock_dir "$1").release"
  shift
  until mkdir "$mutex" 2>/dev/null; do
    tries=$((tries + 1))
    if [ "$tries" -gt 50 ]; then
      echo "rdash lock: $mutex has been there for 5 s; if no gate, session or unlock runs, remove it: rmdir '$mutex'" >&2
      return 1
    fi
    sleep 0.1
  done
  "$@"
  status=$?
  rmdir "$mutex"
  return "$status"
}

rdash_remove_if_mine() { # DIR
  if [ "$(cat "$1/pid" 2>/dev/null)" = "$$" ]; then rm -rf "$1"; fi
  return 0
}

rdash_remove_if_dead() { # BOX DIR
  local holder
  if [ ! -d "$2" ]; then
    echo "rdash unlock: box $1 is not locked"
    return 0
  fi
  holder=$(cat "$2/pid" 2>/dev/null || true)
  if [ -z "$holder" ]; then
    echo "rdash unlock: $2 holds no pid (being taken, or left half-made); if no gate or session runs, remove it: rmdir '$2'" >&2
    return 1
  fi
  if kill -0 "$holder" 2>/dev/null; then
    echo "rdash unlock: box $1 is held by pid $holder, which runs; not removed" >&2
    return 1
  fi
  rm -rf "$2"
  echo "rdash unlock: removed box $1's lock, left by pid $holder (no longer running)"
}

rdash_release_one() { # BOX: its lock, only if this process holds it
  rdash_removing "$1" rdash_remove_if_mine "$(rdash_lock_dir "$1")"
}

rdash_take_one() { # BOX: 0 when taken, 1 (and why, on stderr) when not
  local dir holder
  dir=$(rdash_lock_dir "$1")
  if mkdir "$dir" 2>/dev/null; then
    # Written whole, then renamed into place: a reader sees no pid or all of it, never part.
    echo "$$" >"$dir/pid.new" && mv "$dir/pid.new" "$dir/pid"
    return
  fi
  holder=$(cat "$dir/pid" 2>/dev/null || true)
  if [ -z "$holder" ]; then
    echo "rdash lock: $dir holds no pid (being taken, or left half-made); if no gate or session runs, remove it: rmdir '$dir'" >&2
  elif kill -0 "$holder" 2>/dev/null; then
    echo "rdash lock: box $1 is in use by pid $holder ($dir)" >&2
  else
    echo "rdash lock: box $1's lock was left by pid $holder, which no longer runs; if no gate or session uses $1, run: $RDASH_GATE unlock $1" >&2
  fi
  return 1
}

rdash_lock() { # BOX...
  local box boxes taken="" inherited=1 undo
  rdash_box_names "$@" || return 1
  boxes=$(printf '%s\n' "$@" | sort -u)
  for box in $boxes; do
    case " ${SRTOP_RDASH_LOCK:-} " in *" $box "*) ;; *) inherited="" ;; esac
  done
  if [ -n "${SRTOP_RDASH_LOCK:-}" ]; then
    [ -n "$inherited" ] && return 0
    echo "rdash lock: this runs under a lock on '$SRTOP_RDASH_LOCK' and asks for '$(printf '%s' "$boxes" | tr '\n' ' ')'" >&2
    return 1
  fi
  mkdir -p "$STATE_ROOT" || return 1
  for box in $boxes; do
    if rdash_take_one "$box"; then
      taken="$taken $box"
    else
      for undo in $taken; do rdash_release_one "$undo"; done
      return 1
    fi
  done
  RDASH_LOCKS_TAKEN=${taken# }
  export SRTOP_RDASH_LOCK=$RDASH_LOCKS_TAKEN
}

rdash_unlock() {
  local box
  for box in $RDASH_LOCKS_TAKEN; do rdash_release_one "$box"; done
  RDASH_LOCKS_TAKEN=""
}

rdash_remove_if_left_by() { # PID BOX DIR
  [ -d "$3" ] || return 0
  [ "$(cat "$3/pid" 2>/dev/null || true)" = "$1" ] || return 0
  if kill -0 "$1" 2>/dev/null; then
    echo "rdash unlock: box $2's lock is held by pid $1, which runs (a reused pid?); not removed. If no gate or session uses $2: $RDASH_GATE unlock $2" >&2
    return 1
  fi
  rm -rf "$3"
  echo "rdash unlock: removed box $2's lock, left by pid $1 (no longer running)"
}

rdash_unlock_left_by() { # PID BOX...: a lock another holder has is never touched
  local pid=$1 box status=0
  shift
  case "$pid" in ''|*[!0-9]*) echo "rdash unlock: not a pid: '$pid'" >&2; return 1 ;; esac
  rdash_box_names "$@" || return 1
  for box in "$@"; do
    rdash_removing "$box" rdash_remove_if_left_by "$pid" "$box" "$(rdash_lock_dir "$box")" || status=1
  done
  return "$status"
}

rdash_unlock_stale() { # BOX...: each box's lock removed if its holder no longer runs
  local box status=0
  rdash_box_names "$@" || return 1
  for box in "$@"; do
    rdash_removing "$box" rdash_remove_if_dead "$box" "$(rdash_lock_dir "$box")" || status=1
  done
  return "$status"
}
