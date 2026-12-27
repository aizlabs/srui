#!/usr/bin/env bash
# PX-073-G02: sets up, and afterwards takes down, what CHECKLIST.md needs: two cloudboxes running
# the dashboard srtop (each box launched and deployed if it is not up, `gate.sh configure`d if it
# is), this checkout's installed client (client-check.sh: asks [y/N] before it installs or updates
# it with apps/srtop/r1/srui-r1-install.sh, and stops without changing it on no), the transport
# relay on this Mac in front of box A's SSH port
# (srtop-demo tcp-relay, $SRTOP_RDASH_SESSION_RTT_MS added, default 0), and a marked
# `srtop-devbox` ssh_config alias pointing at the relay with box A's own key and known_hosts
# (apps/srtop/r1/ssh-config-alias.sh, asked first, restored byte for byte at the end). Then it
# opens the client's Connections window and reads workload commands until you press Enter on an
# empty line or type `done`. Whatever ends it (Enter, an error, ^C, a closed Terminal) it quits
# the client, removes the alias, stops the relay and runs `gate.sh down` for the boxes this
# session launched, and only those: a box that was up before it is left running as it was found
# (PR #151 review: a failed setup used to take down a box the person already had). Boxes that are
# already up are used only after `gate.sh configure` has checked their revision and given srtop
# the gate's arguments (the dashboard). The session holds gate.sh's lock on each of its two boxes, so
# it never runs beside a gate run on either; a workload command that fails says so and the session
# goes on.
#
#   apps/srtop/rdash/checklist-session.sh [--yes] [--client yes|no] [--alias yes|no] [--recover yes|no]
#   apps/srtop/rdash/checklist-session.sh --recover-only [--recover yes|no]
#
# PX-073-G09: every question's answer can be given up front, for a run driven by another program:
#   --client yes|no    install or update the client (SRUI_RDASH_ANSWER_CLIENT)
#   --alias yes|no     add the srtop-devbox alias (SRUI_RDASH_ANSWER_ALIAS)
#   --recover yes|no   take down what a session that died left (SRUI_RDASH_ANSWER_RECOVER)
#   --yes              all three yes
# A flag wins over its variable; an answer not given is asked on stdin, and no answer is no.
#
# A session that is killed (SIGKILL, or its runner ending it without a signal it can trap) cannot
# run its own teardown. So each session keeps a record of what it set up,
# $SRTOP_CLOUDBOX_STATE/.rdash-sessions/session-PID (boxes launched and found, relay and client
# pids, the alias's backup), and starts a watchdog in its own process session, which survives the
# session's process group and terminal: when the session is gone with its record still there, the
# watchdog takes down what the record names (first a setup step still running, gate.sh up,
# deploy, configure or build, each run in its own recorded process group, which must be gone before
# anything else is taken down; then the client, the relay, the alias while its block is still the
# session's, `gate.sh down` for the boxes the session launched and still owns (box_owned: never one
# it found up, nor one another run has locked or relaunched since), and the locks the session held, never
# another holder's), logging to session-PID.log. A record whose session and watchdog are both gone
# is found at the next start, which offers to take it down ([y/N], --recover), or by
# --recover-only, which does only that. A session that ends normally removes its record.
#
# Commands at its prompt (each runs in box A as srui, bounded, owned by the harness; durations
# are fitted to the checklist items and within box_helper.py's bounds):
#   busy      one CPU-bound worker rdash-b-NNNN for 120 s (items 2-3, 12, 17)
#   trend     one worker rdash-t-NNNN, 10 s busy / 10 s idle for 180 s (items 5-8: select it,
#             watch a minute, read it, pause, then see it exit)
#   disk      1024 MiB written in 8 MiB chunks with fsync over 48 s (about 21 MiB/s), then deleted
#   net       600 MiB from box B to box A at 10 MiB/s (about 60 s)
#   cut       cut the transport at the relay (the window goes stale)
#   replace   restart srtop on box A while attached (a new incarnation)
#   fallback  quit the client and open it again with --decline-profile io.github.aizlabs.srui.metrics/1
#             (PX-073-G05): every graph is then the server's numeric fallback table
#   done      end the session
#
# SRUI_RDASH_GATE and SRUI_RDASH_CLOUDBOX replace gate.sh and cloudbox.sh (selftest.sh's fakes).
set -euo pipefail

RDASH_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd "$RDASH_DIR/../../.." && pwd)
SELF=$RDASH_DIR/$(basename "${BASH_SOURCE[0]}")
GATE=${SRUI_RDASH_GATE:-$RDASH_DIR/gate.sh}
CLOUDBOX=${SRUI_RDASH_CLOUDBOX:-$REPO_ROOT/apps/srtop/cloudbox/cloudbox.sh}
ALIAS=$REPO_ROOT/apps/srtop/r1/ssh-config-alias.sh
A=${SRTOP_RDASH_A:-rdash-a}
B=${SRTOP_RDASH_B:-rdash-b}
STATE_ROOT=${SRTOP_CLOUDBOX_STATE:-$HOME/.codex/srtop-cloudbox}
SESSIONS=$STATE_ROOT/.rdash-sessions
PREFIX=${SRUI_R1_PREFIX:-$HOME/.local/share/srui-r1}
RTT=${SRTOP_RDASH_SESSION_RTT_MS:-0}
export SRTOP_RDASH_A=$A SRTOP_RDASH_B=$B
export SRTOP_CLOUDBOX_REGION=${SRTOP_CLOUDBOX_REGION:-eu-central-1}
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO_ROOT/apps/srtop/demo/target}
RELAY=$TARGET_DIR/release/srtop-demo

# PX-073-G09 (b): the workloads' sizes. box_helper.py refuses anything outside its bounds (busy
# <= 120 s, trend <= 180 s and period <= 30 s, disk <= 1024 MiB and <= 120 s, net-recv <= 300 s,
# net-send <= 1024 MiB); selftest.sh runs these through box_helper.py's own argument checks.
BUSY_SECONDS=120
TREND_SECONDS=180 TREND_PERIOD=10
DISK_MIB=1024 DISK_CHUNK_MIB=8 DISK_SECONDS=48
NET_MIB=600 NET_RATE_KIB=10240 NET_RECV_SECONDS=90

die() { echo "checklist-session: $*" >&2; exit 1; }
usage() { awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$SELF"; }

ANSWER_CLIENT=${SRUI_RDASH_ANSWER_CLIENT:-}
ANSWER_ALIAS=${SRUI_RDASH_ANSWER_ALIAS:-}
ANSWER_RECOVER=${SRUI_RDASH_ANSWER_RECOVER:-}
MODE=session WATCH_FILE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --yes) ANSWER_CLIENT=yes ANSWER_ALIAS=yes ANSWER_RECOVER=yes; shift ;;
    --client) [ $# -ge 2 ] || die "--client needs yes or no"; ANSWER_CLIENT=$2; shift 2 ;;
    --alias) [ $# -ge 2 ] || die "--alias needs yes or no"; ANSWER_ALIAS=$2; shift 2 ;;
    --recover) [ $# -ge 2 ] || die "--recover needs yes or no"; ANSWER_RECOVER=$2; shift 2 ;;
    --recover-only) MODE=recover; shift ;;
    --watch) [ $# -ge 2 ] || die "--watch needs a session record"; MODE=watch WATCH_FILE=$2; shift 2 ;;  # internal
    -h|--help) usage; exit 0 ;;
    *) die "unknown argument '$1' (see --help)" ;;
  esac
done
for given in "$ANSWER_CLIENT" "$ANSWER_ALIAS" "$ANSWER_RECOVER"; do
  case "$given" in ''|yes|no) ;; *) die "an answer is yes or no, not '$given'" ;; esac
done
export SRUI_RDASH_ANSWER_CLIENT=$ANSWER_CLIENT
[ "$(id -u)" -ne 0 ] && [ -z "${SUDO_USER:-}" ] || die "run it as your own user, never as root or under sudo"
case "$RTT" in ''|*[!0-9]*) die "SRTOP_RDASH_SESSION_RTT_MS must be whole milliseconds" ;; esac

# gate.sh's per-box locks (lock.sh): A's and B's, taken below for the whole session, once its
# teardown is in place, and inherited by every gate.sh it starts.
# shellcheck source=apps/srtop/rdash/lock.sh
. "$RDASH_DIR/lock.sh"

# ask GIVEN QUESTION: 0 on yes. GIVEN (a flag's or variable's answer) is used without reading.
ask() {
  local reply=""
  printf '%s [y/N] ' "$2"
  if [ -n "$1" ]; then
    echo "$1 (given)"
    reply=$1
  else
    read -r reply || true
  fi
  case "$reply" in y|Y|yes|YES) return 0 ;; *) return 1 ;; esac
}

# A process is identified by its pid and start time, so a reused pid is never taken for it.
proc_start() { ps -p "$1" -o lstart= 2>/dev/null | tr -s ' ' || true; }
same_process() { [ -n "$1" ] && [ -n "$2" ] && kill -0 "$1" 2>/dev/null && [ "$(proc_start "$1")" = "$2" ]; }
state_value() { [ ! -f "$1" ] || awk -v key="$2=" 'index($0, key) == 1 { print substr($0, length(key) + 1); exit }' "$1"; }

# What this session set up, rewritten whole at each change.
STATE_FILE="" SELF_START="" WORK="" ALIAS_STATE=""
client_pid="" client_start="" relay_pid="" relay_start="" launched="" reused="" watchdog_pid="" watchdog_start=""
setup_pid="" setup_start="" instances=""
record() {
  [ -n "$STATE_FILE" ] || return 0
  printf '%s\n' "pid=$$" "start=$SELF_START" "a=$A" "b=$B" "region=$SRTOP_CLOUDBOX_REGION" "work=$WORK" \
    "alias_state=$ALIAS_STATE" "launched=$launched" "reused=$reused" "relay_pid=$relay_pid" \
    "relay_start=$relay_start" "client_pid=$client_pid" "client_start=$client_start" \
    "watchdog_pid=$watchdog_pid" "watchdog_start=$watchdog_start" \
    "setup_pid=$setup_pid" "setup_start=$setup_start" "instances=$instances" > "$STATE_FILE.new"
  mv -f "$STATE_FILE.new" "$STATE_FILE"
}

# PR #158 review: a setup step (gate.sh up, deploy, configure, build, with their cloudbox.sh and
# aws children) outlives a killed session, and an `up` still running after a recovery's `down`
# would launch a box nobody takes down. So each runs as the leader of its own process group,
# recorded (setup_pid, setup_start) before the command is started: the wrapper waits until the
# record names it and exits 125 without running anything if the session dies first. Every
# teardown and recovery ends that group, and makes sure it is gone, before it takes boxes down.
run_setup() { # COMMAND...
  local status=0
  python3 -I -c '
import os, sys, time
os.setpgid(0, 0)
record, argv = sys.argv[1], sys.argv[2:]
mine, parent, deadline = "setup_pid=%d\n" % os.getpid(), os.getppid(), time.monotonic() + 30
while True:
    try:
        if mine in open(record).read():
            break
    except OSError:
        pass
    if os.getppid() != parent or time.monotonic() > deadline:
        sys.exit(125)
    time.sleep(0.05)
os.execvp(argv[0], argv)' "$STATE_FILE" "$@" </dev/null &
  setup_pid=$!
  setup_start=$(proc_start "$setup_pid")
  record
  wait "$setup_pid" || status=$?
  setup_pid="" setup_start=""
  record
  return "$status"
}

# Whether process group PGID has a member that is not a zombie.
group_alive() { ps -A -o pgid=,stat= | awk -v g="$1" '$1 == g && $2 !~ /^Z/ { found = 1 } END { exit !found }'; }
# stop_setup PID START: 0 once the setup group led by PID (started at START) is gone, ended with
# TERM, then KILL after 30 s; 1 if it is still there 5 s later. A leader pid now held by another
# process means the group is gone: a pid is not reused while a group of that id exists.
stop_setup() {
  local pid=$1 start=$2 tries
  [ -n "$pid" ] || return 0
  case "$pid" in *[!0-9]*) echo "checklist-session: not a setup pid: '$pid'" >&2; return 1 ;; esac
  if kill -0 "$pid" 2>/dev/null && [ "$(proc_start "$pid")" != "$start" ]; then return 0; fi
  group_alive "$pid" || return 0
  echo "checklist-session: stopping its unfinished setup (process group $pid) before anything is taken down"
  kill -TERM -- "-$pid" 2>/dev/null
  for tries in $(seq 1 300); do group_alive "$pid" || return 0; sleep 0.1; done
  kill -KILL -- "-$pid" 2>/dev/null
  for tries in $(seq 1 50); do group_alive "$pid" || return 0; sleep 0.1; done
  echo "checklist-session: its setup (process group $pid) is still running; nothing taken down" >&2
  return 1
}

# The instance id cloudbox.sh's state holds for BOX now (empty when the box has no state).
box_instance() { awk 'index($0, "instance_id=") == 1 { print substr($0, 13); exit }' "$STATE_ROOT/$1/instance" 2>/dev/null || true; }
# recorded_instance INSTANCES BOX: BOX's id in a record's `instances` (BOX=ID words).
recorded_instance() { local pair; for pair in $1; do case "$pair" in "$2="*) echo "${pair#*=}"; return ;; esac; done; }

# box_owned PID BOX RECORDED_INSTANCE: 0 when BOX is still the one the dead session PID launched,
# so a recovery may take it down. PR #158 review: after `gate.sh unlock` and `gate.sh down`, the
# same name may be another run's box, and `gate.sh down` acts on whatever box the name has now.
#  - its lock held by another process (alive, or a dead one other than PID): another run's; no;
#  - its lock still PID's: no run has had it since, so it is the session's (its `up` may have been
#    cut before an instance id was recorded); yes, unless the id is known and differs;
#  - no lock: yes only if its instance id is the one recorded at launch, and only once this
#    recovery holds the lock (taken here, released by recover_session after `down`), so no run
#    takes the box between this check and `down`.
# A box with no state now has nothing left to take down. RECOVERY_LOCKS lists the locks taken.
box_owned() {
  local pid=$1 box=$2 recorded=$3 dir holder current
  dir=$(rdash_lock_dir "$box")
  # cloudbox.sh writes the state file before it creates anything in AWS.
  if [ ! -f "$STATE_ROOT/$box/instance" ]; then
    echo "checklist-session: box $box has no state now; nothing of it to take down"
    return 1
  fi
  current=$(box_instance "$box")
  if [ -d "$dir" ]; then
    holder=$(cat "$dir/pid" 2>/dev/null || true)
    if [ "$holder" != "$pid" ] || kill -0 "$holder" 2>/dev/null; then
      echo "checklist-session: box $box is locked by pid ${holder:-?}, not session $pid: it is another run's now; not taken down" >&2
      return 1
    fi
    if [ -n "$recorded" ] && [ -n "$current" ] && [ "$recorded" != "$current" ]; then
      echo "checklist-session: box $box is instance $current, not the $recorded session $pid launched; not taken down" >&2
      return 1
    fi
    return 0
  fi
  if [ -z "$recorded" ] || [ "$recorded" != "$current" ]; then
    echo "checklist-session: box $box (instance ${current:-not yet recorded}) is unlocked and not proven the instance session $pid launched (${recorded:-none recorded}); not taken down. If it is no one's: $GATE down $box" >&2
    return 1
  fi
  rdash_take_one "$box" || { echo "checklist-session: box $box was just locked by another run; not taken down" >&2; return 1; }
  RECOVERY_LOCKS="$RECOVERY_LOCKS $box"
  if [ "$(box_instance "$box")" != "$recorded" ]; then
    rdash_release_one "$box"
    RECOVERY_LOCKS=${RECOVERY_LOCKS% "$box"}
    echo "checklist-session: box $box changed while it was checked; not taken down" >&2
    return 1
  fi
  return 0
}

# Takes down what the session recorded in FILE left, once that session is gone: the same steps as
# its teardown, each only for what the record names and only if it is still what was recorded.
# The record (and its directory of work files) is removed only when every step succeeded.
recover_session() { # FILE
  local file=$1 pid start a b region work alias_state boxes status=0 box comm
  pid=$(state_value "$file" pid)
  start=$(state_value "$file" start)
  a=$(state_value "$file" a)
  b=$(state_value "$file" b)
  region=$(state_value "$file" region)
  work=$(state_value "$file" work)
  alias_state=$(state_value "$file" alias_state)
  case "$pid" in ''|*[!0-9]*) echo "checklist-session: $file has no session pid; not used" >&2; return 1 ;; esac
  rdash_box_names "$a" "$b" || return 1
  if same_process "$pid" "$start"; then
    echo "checklist-session: session $pid still runs; nothing taken down" >&2
    return 1
  fi
  echo "checklist-session: taking down what session $pid left ($(date -u +%Y-%m-%dT%H:%M:%SZ))"
  # First its setup step, if one was running: nothing is taken down, and the record and locks
  # stay, until it is gone.
  stop_setup "$(state_value "$file" setup_pid)" "$(state_value "$file" setup_start)" || return 1
  if same_process "$(state_value "$file" client_pid)" "$(state_value "$file" client_start)"; then
    comm=$(ps -p "$(state_value "$file" client_pid)" -o comm= 2>/dev/null || true)
    case "$comm" in *srui-client|*RendererDemoApp) kill -TERM "$(state_value "$file" client_pid)" && echo "checklist-session: quit its client" ;; esac
  fi
  if same_process "$(state_value "$file" relay_pid)" "$(state_value "$file" relay_start)"; then
    comm=$(ps -p "$(state_value "$file" relay_pid)" -o comm= 2>/dev/null || true)
    case "$comm" in *srtop-demo) kill -TERM "$(state_value "$file" relay_pid)" && echo "checklist-session: stopped its relay" ;; esac
  fi
  # ssh-config-alias.sh removes the block only if it is still the one this session added.
  if [ -n "$alias_state" ] && [ -d "$alias_state" ]; then "$ALIAS" remove "$alias_state" || status=1; fi
  # PR #158 review: only boxes the session still owns are taken down (box_owned); the others are
  # dropped from the record, never touched.
  boxes="" RECOVERY_LOCKS=""
  for box in $(state_value "$file" launched); do
    if [ "$box" = "$a" ] || [ "$box" = "$b" ]; then
      if box_owned "$pid" "$box" "$(recorded_instance "$(state_value "$file" instances)" "$box")"; then
        boxes="$boxes $box"
      fi
    fi
  done
  if [ -n "$boxes" ]; then
    # shellcheck disable=SC2086 # box names, split on purpose
    SRTOP_RDASH_A=$a SRTOP_RDASH_B=$b SRTOP_CLOUDBOX_REGION=${region:-$SRTOP_CLOUDBOX_REGION} "$GATE" down $boxes || status=1
  fi
  # The locks this recovery took for unlocked boxes it owns; a retry takes them again.
  for box in $RECOVERY_LOCKS; do rdash_release_one "$box"; done
  if [ "$status" -ne 0 ]; then
    # Kept for a retry: only the boxes still its own.
    awk -v keep="launched=${boxes# }" 'index($0, "launched=") == 1 { print keep; next } { print }' "$file" > "$file.new" \
      && mv -f "$file.new" "$file"
  fi
  [ -z "$(state_value "$file" reused)" ] \
    || echo "checklist-session: left running as found: $(state_value "$file" reused) (end with: $GATE down $(state_value "$file" reused))"
  # Its locks go once its boxes are down; while one is not, they keep any other run off it.
  if [ "$status" -eq 0 ]; then rdash_unlock_left_by "$pid" "$a" "$b" || status=1; fi
  if [ "$status" -eq 0 ]; then
    case "$work" in */srui-rdash-session.??????) [ -d "$work" ] && rm -rf "$work" ;; esac
    rm -f "$file"
    # A watchdog keeps its own log for the next start to report; a log left by a watchdog that
    # was itself killed is done with here.
    [ "$MODE" = watch ] || rm -f "$file.log"
    echo "checklist-session: session $pid's leftovers are taken down"
  else
    echo "checklist-session: not everything session $pid left could be taken down; its record stays: run $SELF --recover-only again" >&2
  fi
  return "$status"
}

# Records of sessions that are gone and whose watchdog is not (or no longer) at work on them.
dead_sessions() {
  local file pid
  for file in "$SESSIONS"/session-*; do
    case "$file" in *.new|*.log) continue ;; esac
    [ -f "$file" ] || continue
    pid=$(state_value "$file" pid)
    [ "$pid" != "$$" ] || continue
    same_process "$pid" "$(state_value "$file" start)" && continue
    if same_process "$(state_value "$file" watchdog_pid)" "$(state_value "$file" watchdog_start)"; then
      echo "checklist-session: session $pid is gone and its watchdog is taking down what it left (log: $file.log)" >&2
      continue
    fi
    echo "$file"
  done
}

# The watchdog: waits for the session, then takes down what its record still names.
if [ "$MODE" = watch ]; then
  watched=$(state_value "$WATCH_FILE" pid)
  watched_start=$(state_value "$WATCH_FILE" start)
  while same_process "$watched" "$watched_start"; do sleep 2; done
  if [ ! -f "$WATCH_FILE" ]; then
    rm -f "$WATCH_FILE.log"
    exit 0
  fi
  echo "checklist-session watchdog: session $watched ended without finishing its teardown"
  recover_session "$WATCH_FILE"
  exit $?
fi

mkdir -p "$SESSIONS" && chmod 700 "$SESSIONS"
# What watchdogs did for sessions that were killed: said once, then removed (a log whose record
# is still there belongs to a recovery that did not finish, and stays with it).
for log in "$SESSIONS"/session-*.log; do
  [ -f "$log" ] && [ ! -f "${log%.log}" ] || continue
  echo "checklist-session: a previous session was killed; its watchdog took down what it left:"
  sed 's/^/  | /' "$log"
  rm -f "$log"
done
leftovers=$(dead_sessions)
# One record per line; a path is never split on blanks.
IFS_WAS=$IFS
IFS=$'\n'
for file in $leftovers; do
  IFS=$IFS_WAS
  echo "checklist-session: session $(state_value "$file" pid) ended without its teardown and left:"
  echo "  boxes it launched:$(state_value "$file" launched) (taken down); found up:$(state_value "$file" reused) (left running)"
  echo "  its relay, client, srtop-devbox alias and box locks, if still there"
  if ask "$ANSWER_RECOVER" "Take them down now?"; then
    recover_session "$file" || die "session $(state_value "$file" pid)'s leftovers were not all taken down (see above)"
  else
    echo "checklist-session: left as is; take them down later with: $SELF --recover-only"
  fi
done
IFS=$IFS_WAS
if [ "$MODE" = recover ]; then
  [ -n "$leftovers" ] || echo "checklist-session: no session left anything behind"
  exit 0
fi

WORK=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash-session.XXXXXX")
ALIAS_STATE=$WORK/alias
mkdir -m 700 "$ALIAS_STATE"
STATE_FILE=$SESSIONS/session-$$
SELF_START=$(proc_start $$)
record
# The watchdog runs in its own process session (setsid), so a signal to this session's process
# group or terminal does not reach it; it ends by itself once this session is gone.
if command -v python3 >/dev/null 2>&1; then
  python3 -I -c 'import os, sys; os.setsid(); os.execv(sys.argv[1], sys.argv[1:])' \
    /bin/bash "$SELF" --watch "$STATE_FILE" </dev/null >>"$STATE_FILE.log" 2>&1 &
else
  echo "checklist-session: no python3 for the watchdog's own process session; it runs in this one" >&2
  nohup /bin/bash "$SELF" --watch "$STATE_FILE" </dev/null >>"$STATE_FILE.log" 2>&1 &
fi
watchdog_pid=$!
watchdog_start=$(proc_start "$watchdog_pid")
record

teardown() {
  set +e
  local status=0 setup_gone=1
  # A setup step this session was waiting for (^C, a closed Terminal) ends first.
  if [ -n "$setup_pid" ]; then
    if stop_setup "$setup_pid" "$setup_start"; then wait "$setup_pid" 2>/dev/null; else setup_gone="" status=1; fi
  fi
  if [ -n "$client_pid" ] && kill -0 "$client_pid" 2>/dev/null; then
    case "$(ps -p "$client_pid" -o comm= 2>/dev/null)" in
      *srui-client|*RendererDemoApp) kill -TERM "$client_pid" ;;
    esac
  fi
  "$ALIAS" remove "$ALIAS_STATE" || status=1
  exec 7>&- 2>/dev/null
  # The relay ends when its input closes; it is ended after 10 s if not.
  if [ -n "$relay_pid" ]; then
    for _ in $(seq 1 10); do kill -0 "$relay_pid" 2>/dev/null || break; sleep 1; done
    kill "$relay_pid" 2>/dev/null
    wait "$relay_pid" 2>/dev/null
  fi
  # The boxes this session launched end, whatever happened (gate.sh down prints what is left
  # tagged); the ones it found up are left as they were.
  # shellcheck disable=SC2086 # box names, split on purpose
  if [ -n "$launched" ] && [ -n "$setup_gone" ]; then "$GATE" down $launched || status=1; fi
  [ -n "$reused" ] && echo "checklist-session: left running as found:$reused (end with: $GATE down$reused)"
  # The record and the locks go only once everything it names is down; otherwise the watchdog
  # (or the next start) tries again, and removes this session's locks when it succeeds.
  if [ "$status" -eq 0 ]; then
    rdash_unlock
    rm -rf "$WORK"
    rm -f "$STATE_FILE"
  else
    echo "checklist-session: the teardown did not finish; its record ($STATE_FILE) and box locks stay, and its watchdog tries again" >&2
  fi
}
trap teardown EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Locked before anything touches a box; refused, the session ends without taking any box down
# (none is launched yet), since another run is using them.
rdash_lock "$A" "$B" || die "not started: a box it uses is locked (see above)"
# Then the client, before any box is launched or configured, so declining an install or update
# costs no box (PX-073-G05). It asks [y/N] before running the installer and never replaces a
# client without a yes.
"$RDASH_DIR/client-check.sh" "$PREFIX" "$(git -C "$REPO_ROOT" rev-parse HEAD)" \
  || die "no client change was approved; nothing was started"
# Each box on its own (PR #151 review: with one box up, `gate.sh up` for both refused the one up
# and the teardown then took it down). A box cloudbox.sh has state for is reused, the other is
# launched; it is recorded as launched before `up` starts, so a launch that fails half-way is
# still taken down.
for box in "$A" "$B"; do
  if [ -f "$STATE_ROOT/$box/instance" ]; then reused="$reused $box"; else launched="$launched $box"; fi
done
record
# shellcheck disable=SC2086 # box names, split on purpose
if [ -n "$launched" ]; then
  echo "checklist-session: launching$launched"
  run_setup "$GATE" up $launched
  # The instance each launch made: a recovery takes a box down only while it is still this one.
  for box in $launched; do instances="$instances $box=$(box_instance "$box")"; done
  record
  run_setup "$GATE" deploy $launched
fi
# shellcheck disable=SC2086 # box names, split on purpose
if [ -n "$reused" ]; then
  # Boxes that are up may have been deployed by plain cloudbox.sh (R1's arguments, no dashboard)
  # or at another revision: checked, and srtop restarted with the gate's arguments (PR #151 review).
  echo "checklist-session: using the running box(es)$reused"
  run_setup "$GATE" configure $reused
fi
run_setup "$GATE" build >/dev/null

host=$("$CLOUDBOX" get host --name "$A")
mkfifo "$WORK/relay.in"
"$RELAY" tcp-relay --upstream "$host:22" --rtt-ms "$RTT" <"$WORK/relay.in" >"$WORK/relay.out" 2>"$WORK/relay.err" &
relay_pid=$!
exec 7>"$WORK/relay.in"
relay_start=$(proc_start "$relay_pid")
record
for _ in $(seq 1 50); do grep -q '^ready' "$WORK/relay.out" 2>/dev/null && break; sleep 0.1; done
port=$(sed -n 's/^ready port=\([0-9]*\) .*/\1/p' "$WORK/relay.out")
[ -n "$port" ] || die "the relay did not start: $(cat "$WORK/relay.err")"

echo "checklist-session: the Connect form reaches box $A through an ssh_config alias. This adds"
echo "a marked block for host 'srtop-devbox' to ~/.ssh/config (127.0.0.1 port $port, the relay;"
echo "the box's own key and known_hosts under $STATE_ROOT/$A). When the session ends, the file"
echo "is put back exactly as it was."
ask "$ANSWER_ALIAS" "Add it?" || die "not added; nothing was changed"
"$ALIAS" add "$ALIAS_STATE" "$port" "$STATE_ROOT/$A" "$host"

# The client runs as the installed bundle (PX-073-G09): srui-client execs it, so client_pid is
# the client's own process.
start_client() { # [ARGS...]
  "$PREFIX/bin/srui-client" "$@" >/dev/null 2>"$WORK/client.err" &
  client_pid=$!
  client_start=$(proc_start "$client_pid")
  record
}
start_client
printf '%s\n' "" \
  "checklist-session: the client is open (its Connections window). In the Connect form use" \
  "  Host: srtop-devbox    Remote User: srui    (Port and Name empty)" \
  "Box A is $host ($SRTOP_CLOUDBOX_REGION), $RTT ms added by the relay. Commands:" \
  "  busy  trend  disk  net  cut  replace  fallback  done (or an empty line)"

helper() { "$CLOUDBOX" exec -d -u srui "$1" python3 -I /home/srui/rdash/box_helper.py "${@:2}"; }
net() {
  local ip
  ip=$(aws ec2 describe-instances --region "$("$CLOUDBOX" get region --name "$A")" \
    --instance-ids "$("$CLOUDBOX" get instance_id --name "$A")" --filters Name=tag:Project,Values=srui-cloudbox \
    --query 'Reservations[].Instances[].PrivateIpAddress' --output text) || return 1
  [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || { echo "checklist-session: no private address for $A: $ip" >&2; return 1; }
  helper "$A" net-recv 47300 "$NET_RECV_SECONDS" && sleep 2 && helper "$B" net-send "$ip" 47300 "$NET_MIB" "$NET_RATE_KIB"
}
# A command's failure is said and the session goes on: under errexit it would end the session and
# take its boxes down in the middle of a person's run.
workload() {
  case "$1" in
    busy) helper "$A" busy "rdash-b-$((RANDOM % 9000 + 1000))" "$BUSY_SECONDS" && echo "started: for $BUSY_SECONDS s" ;;
    trend) helper "$A" trend "rdash-t-$((RANDOM % 9000 + 1000))" "$TREND_SECONDS" "$TREND_PERIOD" \
      && echo "started: $TREND_PERIOD s busy, $TREND_PERIOD s idle, for $TREND_SECONDS s" ;;
    disk) helper "$A" disk "$DISK_MIB" "$DISK_CHUNK_MIB" "$DISK_SECONDS" && echo "started: about $DISK_SECONDS s" ;;
    net) net && echo "started: about $((NET_MIB * 1024 / NET_RATE_KIB + 2)) s" ;;
    cut) echo cut >&7 && sleep 0.3 && tail -1 "$WORK/relay.out" ;;
    replace) "$CLOUDBOX" restart-srtop --name "$A" ;;
    fallback)
      # PX-073-G05: the same shipped client, launched without the metrics profile (D1 section 15).
      if [ -n "$client_pid" ] && kill -0 "$client_pid" 2>/dev/null; then
        kill -TERM "$client_pid"
        wait "$client_pid" 2>/dev/null || true
      fi
      start_client --decline-profile io.github.aizlabs.srui.metrics/1
      sleep 1
      if kill -0 "$client_pid" 2>/dev/null; then
        echo "reopened without the metrics profile: open the srtop-devbox entry in the Connections window"
      else
        echo "the client did not start: $(cat "$WORK/client.err")" >&2
        return 1
      fi ;;
  esac
}
while printf 'session> ' && read -r command; do
  case "$command" in
    busy|trend|disk|net|cut|replace|fallback) workload "$command" || echo "checklist-session: '$command' failed (see above); the session goes on" ;;
    ''|done) break ;;
    *) echo "commands: busy trend disk net cut replace fallback done" ;;
  esac
done
