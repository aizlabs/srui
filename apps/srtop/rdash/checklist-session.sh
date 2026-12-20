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
#   apps/srtop/rdash/checklist-session.sh
#
# Commands at its prompt (each runs in box A as srui, bounded, owned by the harness):
#   busy      one CPU-bound worker rdash-b-NNNN for 100 s
#   trend     one worker rdash-t-NNNN, 10 s busy / 10 s idle for 80 s
#   disk      512 MiB written in 8 MiB chunks with fsync over 24 s, then deleted
#   net       256 MiB from box B to box A at 10 MiB/s
#   cut       cut the transport at the relay (the window goes stale)
#   replace   restart srtop on box A while attached (a new incarnation)
#   fallback  quit the client and open it again with --decline-profile io.github.aizlabs.srui.metrics/1
#             (PX-073-G05): every graph is then the server's numeric fallback table
#   done      end the session
set -euo pipefail

RDASH_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd "$RDASH_DIR/../../.." && pwd)
GATE=$RDASH_DIR/gate.sh
CLOUDBOX=$REPO_ROOT/apps/srtop/cloudbox/cloudbox.sh
ALIAS=$REPO_ROOT/apps/srtop/r1/ssh-config-alias.sh
A=${SRTOP_RDASH_A:-rdash-a}
B=${SRTOP_RDASH_B:-rdash-b}
STATE_ROOT=${SRTOP_CLOUDBOX_STATE:-$HOME/.codex/srtop-cloudbox}
PREFIX=${SRUI_R1_PREFIX:-$HOME/.local/share/srui-r1}
RTT=${SRTOP_RDASH_SESSION_RTT_MS:-0}
export SRTOP_RDASH_A=$A SRTOP_RDASH_B=$B
export SRTOP_CLOUDBOX_REGION=${SRTOP_CLOUDBOX_REGION:-eu-central-1}
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO_ROOT/apps/srtop/demo/target}
RELAY=$TARGET_DIR/release/srtop-demo

die() { echo "checklist-session: $*" >&2; exit 1; }
[ "$(id -u)" -ne 0 ] && [ -z "${SUDO_USER:-}" ] || die "run it as your own user, never as root or under sudo"
case "$RTT" in ''|*[!0-9]*) die "SRTOP_RDASH_SESSION_RTT_MS must be whole milliseconds" ;; esac

# gate.sh's per-box locks (lock.sh): A's and B's, taken below for the whole session, once its
# teardown is in place, and inherited by every gate.sh it starts.
# shellcheck source=apps/srtop/rdash/lock.sh
. "$RDASH_DIR/lock.sh"

WORK=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash-session.XXXXXX")
ALIAS_STATE=$WORK/alias
mkdir -m 700 "$ALIAS_STATE"
client_pid="" relay_pid="" launched="" reused=""
teardown() {
  set +e
  if [ -n "$client_pid" ] && kill -0 "$client_pid" 2>/dev/null; then
    case "$(ps -p "$client_pid" -o comm= 2>/dev/null)" in
      *srui-client|*RendererDemoApp) kill -TERM "$client_pid" ;;
    esac
  fi
  "$ALIAS" remove "$ALIAS_STATE"
  exec 7>&- 2>/dev/null
  # The relay ends when its input closes; it is ended after 10 s if not.
  if [ -n "$relay_pid" ]; then
    for _ in $(seq 1 10); do kill -0 "$relay_pid" 2>/dev/null || break; sleep 1; done
    kill "$relay_pid" 2>/dev/null
    wait "$relay_pid" 2>/dev/null
  fi
  rm -rf "$WORK"
  # The boxes this session launched end, whatever happened (gate.sh down prints what is left
  # tagged); the ones it found up are left as they were.
  # shellcheck disable=SC2086 # box names, split on purpose
  [ -n "$launched" ] && "$GATE" down $launched
  [ -n "$reused" ] && echo "checklist-session: left running as found:$reused (end with: $GATE down$reused)"
  rdash_unlock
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
# shellcheck disable=SC2086 # box names, split on purpose
if [ -n "$launched" ]; then
  echo "checklist-session: launching$launched"
  "$GATE" up $launched
  "$GATE" deploy $launched
fi
# shellcheck disable=SC2086 # box names, split on purpose
if [ -n "$reused" ]; then
  # Boxes that are up may have been deployed by plain cloudbox.sh (R1's arguments, no dashboard)
  # or at another revision: checked, and srtop restarted with the gate's arguments (PR #151 review).
  echo "checklist-session: using the running box(es)$reused"
  "$GATE" configure $reused
fi
"$GATE" build >/dev/null

host=$("$CLOUDBOX" get host --name "$A")
mkfifo "$WORK/relay.in"
"$RELAY" tcp-relay --upstream "$host:22" --rtt-ms "$RTT" <"$WORK/relay.in" >"$WORK/relay.out" 2>"$WORK/relay.err" &
relay_pid=$!
exec 7>"$WORK/relay.in"
for _ in $(seq 1 50); do grep -q '^ready' "$WORK/relay.out" 2>/dev/null && break; sleep 0.1; done
port=$(sed -n 's/^ready port=\([0-9]*\) .*/\1/p' "$WORK/relay.out")
[ -n "$port" ] || die "the relay did not start: $(cat "$WORK/relay.err")"

echo "checklist-session: the Connect form reaches box $A through an ssh_config alias. This adds"
echo "a marked block for host 'srtop-devbox' to ~/.ssh/config (127.0.0.1 port $port, the relay;"
echo "the box's own key and known_hosts under $STATE_ROOT/$A). When the session ends, the file"
echo "is put back exactly as it was."
printf 'Add it? [y/N] '
read -r answer
case "$answer" in y|Y|yes|YES) ;; *) die "not added; nothing was changed" ;; esac
"$ALIAS" add "$ALIAS_STATE" "$port" "$STATE_ROOT/$A" "$host"

"$PREFIX/bin/srui-client" >/dev/null 2>&1 &
client_pid=$!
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
  helper "$A" net-recv 47300 60 && sleep 2 && helper "$B" net-send "$ip" 47300 256 10240
}
# A command's failure is said and the session goes on: under errexit it would end the session and
# take its boxes down in the middle of a person's run.
workload() {
  case "$1" in
    busy) helper "$A" busy "rdash-b-$((RANDOM % 9000 + 1000))" 100 && echo "started" ;;
    trend) helper "$A" trend "rdash-t-$((RANDOM % 9000 + 1000))" 80 10 && echo "started: 10 s busy, 10 s idle, for 80 s" ;;
    disk) helper "$A" disk 512 8 24 && echo "started: about 24 s" ;;
    net) net && echo "started: about 26 s" ;;
    cut) echo cut >&7 && sleep 0.3 && tail -1 "$WORK/relay.out" ;;
    replace) "$CLOUDBOX" restart-srtop --name "$A" ;;
    fallback)
      # PX-073-G05: the same shipped client, launched without the metrics profile (D1 section 15).
      if [ -n "$client_pid" ] && kill -0 "$client_pid" 2>/dev/null; then
        kill -TERM "$client_pid"
        wait "$client_pid" 2>/dev/null || true
      fi
      "$PREFIX/bin/srui-client" --decline-profile io.github.aizlabs.srui.metrics/1 >/dev/null 2>"$WORK/client.err" &
      client_pid=$!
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
