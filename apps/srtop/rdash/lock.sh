# shellcheck shell=bash
# PX-073-G02: one lock per cloudbox, shared by gate.sh and checklist-session.sh (sourced by both).
# A run or session takes the lock of every box it uses, so two of them never share a box, whatever
# pair each names (PR #151 review: a lock per pair let (a, b) and (a, c), or (b, a), overlap).
#
#   rdash_lock BOX...   take every BOX's lock, in sorted name order, all or none: a box that is
#                       held stops it, and the locks it took before are released first
#   rdash_unlock        release the locks this process took (never inherited ones)
#
# A lock is the directory $STATE_ROOT/.rdash-<box>.lock holding the taker's pid. A lock whose pid
# no longer runs is taken over; one without a pid (being taken, or left half-made) is refused. A
# process that holds locks exports SRTOP_RDASH_LOCK, the boxes it holds; a gate.sh it starts asks
# only for boxes among those and then takes nothing, and asking for any other box is refused.
# Needs STATE_ROOT; bash 3.2.

RDASH_LOCKS_TAKEN=""

rdash_lock_dir() { printf '%s/.rdash-%s.lock' "$STATE_ROOT" "$1"; }

rdash_release_one() { # BOX: its lock, only if this process holds it
  local dir
  dir=$(rdash_lock_dir "$1")
  if [ "$(cat "$dir/pid" 2>/dev/null)" = "$$" ]; then rm -rf "$dir"; fi
}

rdash_take_one() { # BOX: 0 when taken, 1 (and why, on stderr) when not
  local dir holder
  dir=$(rdash_lock_dir "$1")
  if ! mkdir "$dir" 2>/dev/null; then
    holder=$(cat "$dir/pid" 2>/dev/null || true)
    if [ -z "$holder" ]; then
      echo "rdash lock: $dir is being taken or was left without a pid; remove it if no gate or session runs" >&2
      return 1
    fi
    if kill -0 "$holder" 2>/dev/null; then
      echo "rdash lock: box $1 is in use by pid $holder ($dir)" >&2
      return 1
    fi
    echo "rdash lock: taking over the lock pid $holder left ($dir)" >&2
    rm -rf "$dir"
    mkdir "$dir" 2>/dev/null || { echo "rdash lock: could not take $dir" >&2; return 1; }
  fi
  echo "$$" >"$dir/pid"
}

rdash_lock() { # BOX...
  local box boxes taken="" inherited=1
  for box in "$@"; do
    case "$box" in ''|-*|*[!a-z0-9-]*) echo "rdash lock: not a box name: '$box'" >&2; return 1 ;; esac
  done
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
      local undo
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
