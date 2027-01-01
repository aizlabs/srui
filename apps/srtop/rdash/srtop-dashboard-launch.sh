#!/usr/bin/env bash
# PX-073-G02, PX-073-G21: the dashboard package's Linux launcher. It starts srtop exactly as the R1
# package's Linux side does (apps/srtop/r1/README.md, "The Linux side": your own user, a socket in a
# directory only you can enter, the live /proc source) and adds the dashboard explicitly:
# `--dashboard` with the process history the inspector's drill-down shows (`--process-history 900`,
# PX-090's 15-minute maximum), and Terminate (`--actions terminate`, the user's decision of
# 2027-01-01): whoever uses the window can ask one process at a time to quit, after a question that
# names it, with SIGTERM and your account's rights. srtop never runs as root, asks only processes of
# your own account, and refuses PID 1, itself and the processes that carry the connection.
# `--read-only` starts the same window without it: srtop then holds no control and no handler that
# can reach a process. `--no-dashboard` starts the R1 window, which is read-only too.
#
#   srtop-dashboard-launch.sh SOCKET [--read-only] [--no-dashboard] [--refresh-interval-ms MS]
#
# On a kernel before Linux 5.3 the window says that Terminate is not available and everything else
# of it works. SRTOP_BIN names the srtop binary (default: srtop on PATH). Never run it as root; srtop
# refuses root itself as well.
set -euo pipefail

die() { echo "srtop-dashboard-launch: $*" >&2; exit 2; }
[ "$(id -u)" -ne 0 ] || die "run it as your own user, never as root"
[ $# -ge 1 ] || die "usage: srtop-dashboard-launch.sh SOCKET [--read-only] [--no-dashboard] [--refresh-interval-ms MS]"
socket=$1
shift
# An option where the socket belongs would start srtop on a socket named like it.
case "$socket" in -*) die "the socket comes first, then the options" ;; esac
presentation=(--dashboard --process-history 900)
actions=(--actions terminate)
interval=()
read_only=
while [ $# -gt 0 ]; do
  case "$1" in
    --read-only) [ -z "$read_only" ] || die "--read-only given twice"; read_only=1; actions=(); shift ;;
    --no-dashboard) [ ${#presentation[@]} -gt 0 ] || die "--no-dashboard given twice"; presentation=(); actions=(); shift ;;
    --refresh-interval-ms)
      [ ${#interval[@]} -eq 0 ] || die "--refresh-interval-ms given twice"
      [ $# -ge 2 ] || die "--refresh-interval-ms needs MS"
      interval=(--refresh-interval-ms "$2"); shift 2 ;;
    *) die "only --read-only, --no-dashboard and --refresh-interval-ms MS may follow the socket" ;;
  esac
done
exec "${SRTOP_BIN:-srtop}" --socket "$socket" --live-source ${presentation[@]+"${presentation[@]}"} \
  ${actions[@]+"${actions[@]}"} ${interval[@]+"${interval[@]}"}
