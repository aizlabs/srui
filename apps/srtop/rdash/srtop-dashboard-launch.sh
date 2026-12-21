#!/usr/bin/env bash
# PX-073-G02, PX-073-G06: the package's Linux launcher. It starts srtop exactly as the R1 package's
# Linux side does (apps/srtop/r1/README.md, "The Linux side": your own user, a socket in a
# directory only you can enter, the live /proc source) and adds the dashboard, the package's
# default presentation since PX-073-G06 (the user's decision of 2026-12-21): `--dashboard` with the
# process history the inspector's drill-down shows (`--process-history 900`, PX-090's 15-minute
# maximum). `--no-dashboard` is the way back to the R1 window: srtop without either option, as R1
# launched it (for a host past the dashboard's lower row ceiling, or for the plainer window). srtop
# itself is unchanged: `--dashboard` stays an option of the binary. No action is offered, as in R1.
#
#   srtop-dashboard-launch.sh SOCKET [--no-dashboard] [--refresh-interval-ms MS]
#
# SRTOP_BIN names the srtop binary (default: srtop on PATH). Never run it as root; srtop refuses
# root itself as well.
set -euo pipefail

die() { echo "srtop-dashboard-launch: $*" >&2; exit 2; }
[ "$(id -u)" -ne 0 ] || die "run it as your own user, never as root"
[ $# -ge 1 ] || die "usage: srtop-dashboard-launch.sh SOCKET [--no-dashboard] [--refresh-interval-ms MS]"
socket=$1
shift
presentation=(--dashboard --process-history 900)
interval=()
while [ $# -gt 0 ]; do
  case "$1" in
    --no-dashboard) [ ${#presentation[@]} -gt 0 ] || die "--no-dashboard given twice"; presentation=(); shift ;;
    --refresh-interval-ms)
      [ ${#interval[@]} -eq 0 ] || die "--refresh-interval-ms given twice"
      [ $# -ge 2 ] || die "--refresh-interval-ms needs MS"
      interval=(--refresh-interval-ms "$2"); shift 2 ;;
    *) die "only --no-dashboard and --refresh-interval-ms MS may follow the socket" ;;
  esac
done
exec "${SRTOP_BIN:-srtop}" --socket "$socket" --live-source ${presentation[@]+"${presentation[@]}"} ${interval[@]+"${interval[@]}"}
