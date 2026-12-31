#!/usr/bin/env bash
# Launch the read-only Process Explorer (R0) in the unchanged generic macOS client.
#
#   apps/srtop/run.sh fake               the fixed three-row fake snapshot, on this Mac
#   apps/srtop/run.sh sequence [MS]      the scripted refresh sequence, every MS ms (default 1000)
#   apps/srtop/run.sh dashboard [MS]     the dashboard's window over the fake host fixture (36
#                                        processes, 12 block devices, 3 interfaces), every MS ms
#   apps/srtop/run.sh devbox             live Linux /proc in the local Docker dev box
#   apps/srtop/run.sh ssh HOST [PORT] [IDENTITY] [KNOWN_HOSTS]
#                                        a Linux host that already serves srtop as the srui subsystem
#
# Stop: quit the client (Cmd-Q, or close its window). `fake`, `sequence` and `dashboard` then stop
# the srtop they started (SIGTERM, which removes its socket) and remove its private directory; Ctrl-C in
# this terminal does both. `devbox` leaves the box running: `apps/srtop/devbox/devbox.sh down`.
# On a real host, stop srtop there with Ctrl-C or SIGTERM.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
CLIENT="$ROOT/client-macos/.build/debug/RendererDemoApp"
SRTOP="$ROOT/apps/srtop/target/debug/srtop"

die() { echo "run.sh: $*" >&2; exit 1; }
usage() { sed -n '2,15p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "$1 is required ($2)"; }

[ "$(uname -s)" = Darwin ] || die "the client is the macOS AppKit client; run this on a Mac"
need swift "Xcode or the Swift toolchain, for the client"

build_client() {
  swift build --package-path "$ROOT/client-macos" --product RendererDemoApp
}

# What `fake`, `sequence` and `dashboard` started, for `cleanup`.
server=""
dir=""
# Set by a mode that runs with saved views: srtop then keeps its settings file in the run's
# private directory, which `cleanup` removes with it.
saved_views=""

# Stops the srtop this script started and removes its private directory, whatever ended the
# script: the client quitting, Ctrl-C, srtop refusing its arguments or dying first. No step may
# abort the others, and the script still exits with the status that ended it.
cleanup() {
  local status=$?
  set +e
  if [ -n "$server" ]; then
    kill -TERM "$server" 2>/dev/null
    wait "$server" 2>/dev/null
  fi
  if [ -n "$dir" ]; then
    # A clean stop removes the socket itself; one that died abnormally leaves it behind.
    [ -S "$dir/srtop.sock" ] && rm -f "$dir/srtop.sock"
    # The run's own saved views, where it had them: the settings file, its backup and what an
    # interrupted save of that srtop left (it names its temporary files by its process ID).
    if [ -n "$saved_views" ]; then
      rm -f "$dir/settings" "$dir/settings.bak"
      [ -n "$server" ] && rm -f "$dir/settings.tmp.$server" "$dir/settings.bak.tmp.$server"
    fi
    # Anything else in it is not this run's to delete.
    rmdir "$dir" 2>/dev/null || echo "run.sh: kept $dir: it holds files this run did not create" >&2
  fi
  exit "$status"
}

# srtop and the client on this Mac, joined by a private Unix socket: no SSH is involved.
local_source() {
  need cargo "the Rust toolchain, for srtop"
  cargo build --locked --manifest-path "$ROOT/apps/srtop/Cargo.toml"
  build_client
  trap cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  # srtop refuses a socket directory other users can enter; mktemp -d makes it 0700. /tmp keeps
  # the socket path short of the 104-byte AF_UNIX limit wherever TMPDIR points.
  dir=$(mktemp -d /tmp/srtop-run.XXXXXX)
  local socket="$dir/srtop.sock"
  # Saved views are on only where srtop is given a settings file: a fixture keeps none by default.
  [ -n "$saved_views" ] && set -- "$@" --settings-path "$dir/settings"
  "$SRTOP" --socket "$socket" "$@" &
  server=$!
  for _ in $(seq 1 100); do
    [ -S "$socket" ] && break
    kill -0 "$server" 2>/dev/null || die "srtop exited before publishing its socket"
    sleep 0.05
  done
  [ -S "$socket" ] || die "srtop did not publish $socket"
  echo "run.sh: srtop $* (pid $server) on $socket; quit the client window to stop both"
  "$CLIENT" --socket "$socket"
}

case "${1:-}" in
  fake)
    local_source --fake-source
    ;;
  sequence)
    local_source --fake-sequence --refresh-interval-ms "${2:-1000}"
    ;;
  dashboard)
    # PX-073-G16: the approved window (meter line, graph band, pages, status bar) with the process
    # history its inspector graphs show and the dry-run action controls. Nothing is sent to a
    # process, and the fixture reads nothing from this Mac. Saved views are on (PX-073-G15), so
    # the toolbar shows its saved-view pop-up; they are this run's own and are removed with it.
    saved_views=1
    local_source --fake-host --dashboard --process-history 900 --actions dry-run \
      --refresh-interval-ms "${2:-1000}"
    ;;
  devbox)
    need docker "Docker Desktop, for the Linux dev box"
    "$ROOT/apps/srtop/devbox/devbox.sh" up
    exec "$ROOT/apps/srtop/devbox/devbox.sh" client
    ;;
  ssh)
    [ -n "${2:-}" ] || usage
    build_client
    args=(--ssh "$2" --subsystem srui)
    [ -n "${3:-}" ] && args+=(--port "$3")
    [ -n "${4:-}" ] && args+=(--identity "$4")
    [ -n "${5:-}" ] && args+=(--known-hosts "$5")
    exec "$CLIENT" "${args[@]}"
    ;;
  *)
    usage
    ;;
esac
