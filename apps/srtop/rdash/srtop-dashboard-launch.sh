#!/usr/bin/env bash
# PX-073-G02: the dashboard package's Linux launcher. It starts srtop exactly as the R1 package's
# Linux side does (apps/srtop/r1/README.md, "The Linux side": your own user, a socket in a
# directory only you can enter, the live /proc source) and adds the dashboard explicitly:
# `--dashboard` with the process history the inspector's drill-down shows (`--process-history 900`,
# PX-090's 15-minute maximum). The R1 package and its launch are unchanged: without this launcher
# srtop publishes the R1 shell, as it always did (dashboard.md A11). No action is offered, as in R1.
#
#   srtop-dashboard-launch.sh SOCKET [--refresh-interval-ms MS]
#
# SRTOP_BIN names the srtop binary (default: srtop on PATH). Never run it as root; srtop refuses
# root itself as well.
set -euo pipefail

die() { echo "srtop-dashboard-launch: $*" >&2; exit 2; }
[ "$(id -u)" -ne 0 ] || die "run it as your own user, never as root"
[ $# -ge 1 ] || die "usage: srtop-dashboard-launch.sh SOCKET [--refresh-interval-ms MS]"
socket=$1
shift
case "$#:${1:-}" in
  0:) ;;
  2:--refresh-interval-ms) ;;
  *) die "only --refresh-interval-ms MS may follow the socket" ;;
esac
exec "${SRTOP_BIN:-srtop}" --socket "$socket" --live-source --dashboard --process-history 900 "$@"
