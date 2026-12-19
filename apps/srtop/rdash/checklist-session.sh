#!/usr/bin/env bash
# PX-073-G02: sets up, and afterwards takes down, what CHECKLIST.md needs: two cloudboxes running
# the dashboard srtop (gate.sh up and deploy, unless they are already up), the installed client
# (apps/srtop/r1/srui-r1-install.sh), the transport relay on this Mac in front of box A's SSH port
# (srtop-demo tcp-relay, $SRTOP_RDASH_SESSION_RTT_MS added, default 0), and a marked
# `srtop-devbox` ssh_config alias pointing at the relay with box A's own key and known_hosts
# (apps/srtop/r1/ssh-config-alias.sh, asked first, restored byte for byte at the end). Then it
# opens the client's Connections window and reads workload commands until you press Enter on an
# empty line or type `done`. Whatever ends it (Enter, an error, ^C, a closed Terminal) it quits
# the client, removes the alias, stops the relay and runs `gate.sh down`.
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

WORK=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash-session.XXXXXX")
ALIAS_STATE=$WORK/alias
mkdir -m 700 "$ALIAS_STATE"
client_pid="" relay_pid="" boxes=""
teardown() {
  set +e
  if [ -n "$client_pid" ] && kill -0 "$client_pid" 2>/dev/null; then
    case "$(ps -p "$client_pid" -o comm= 2>/dev/null)" in
      *srui-client|*RendererDemoApp) kill -TERM "$client_pid" ;;
    esac
  fi
  "$ALIAS" remove "$ALIAS_STATE"
  exec 7>&- 2>/dev/null
  [ -n "$relay_pid" ] && wait "$relay_pid" 2>/dev/null
  rm -rf "$WORK"
  # Both boxes end, whatever happened; gate.sh down prints what is left tagged.
  [ -n "$boxes" ] && "$GATE" down
}
trap teardown EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

boxes=1
if [ ! -d "$STATE_ROOT/$A" ] || [ ! -d "$STATE_ROOT/$B" ]; then
  "$GATE" up
  "$GATE" deploy
else
  echo "checklist-session: using the running boxes $A and $B"
  "$GATE" install
fi
"$GATE" build >/dev/null
if [ ! -x "$PREFIX/bin/srui-client" ]; then
  "$REPO_ROOT/apps/srtop/r1/srui-r1-install.sh" install
elif [ "$(sed -n 's/^revision=//p' "$PREFIX/current/MANIFEST" 2>/dev/null)" != "$(git -C "$REPO_ROOT" rev-parse HEAD)" ]; then
  # An older client may lack --decline-profile (PX-073-G05) and would ignore it: the checklist
  # runs the client of this checkout. The release it replaces stays as `previous` (rollback).
  echo "checklist-session: the installed client is not this checkout's; updating it"
  "$REPO_ROOT/apps/srtop/r1/srui-r1-install.sh" update
fi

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
while printf 'session> ' && read -r command; do
  case "$command" in
    busy) helper "$A" busy "rdash-b-$((RANDOM % 9000 + 1000))" 100 && echo "started" ;;
    trend) helper "$A" trend "rdash-t-$((RANDOM % 9000 + 1000))" 80 10 && echo "started: 10 s busy, 10 s idle, for 80 s" ;;
    disk) helper "$A" disk 512 8 24 && echo "started: about 24 s" ;;
    net)
      ip=$(aws ec2 describe-instances --region "$("$CLOUDBOX" get region --name "$A")" \
        --instance-ids "$("$CLOUDBOX" get instance_id --name "$A")" --filters Name=tag:Project,Values=srui-cloudbox \
        --query 'Reservations[].Instances[].PrivateIpAddress' --output text)
      helper "$A" net-recv 47300 60 && sleep 2 && helper "$B" net-send "$ip" 47300 256 10240 && echo "started: about 26 s" ;;
    cut) echo cut >&7; sleep 0.3; tail -1 "$WORK/relay.out" ;;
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
      fi ;;
    ''|done) break ;;
    *) echo "commands: busy trend disk net cut replace fallback done" ;;
  esac
done
