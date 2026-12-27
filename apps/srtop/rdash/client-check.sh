#!/usr/bin/env bash
# PX-073-G05: checklist-session.sh's check that the installed client is this checkout's, since an
# older one may not know --decline-profile (CHECKLIST.md item 17) and would ignore it. It never
# runs the installer without the person's go-ahead: a missing client or one built from another
# revision is installed or updated only after a [y/N] answer of yes on stdin; any other answer
# changes nothing and exits 3 naming the command to run. A client built from HEAD with local
# client-macos edits (MANIFEST revision `<HEAD>-modified`) counts as this checkout's, so a session
# with uncommitted client edits is not rebuilt and rotated on every start.
#
#   apps/srtop/rdash/client-check.sh PREFIX HEAD_REVISION
#
# SRUI_RDASH_INSTALLER names the installer (default apps/srtop/r1/srui-r1-install.sh; selftest.sh
# puts a fake one on PATH). PX-073-G09: SRUI_RDASH_ANSWER_CLIENT=yes|no (checklist-session.sh's
# --client) answers the question without reading stdin. Exit 0: the client is ready; 3: the person
# declined; other: the installer's failure. Bash 3.2 compatible.
set -euo pipefail

RDASH_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
INSTALLER=${SRUI_RDASH_INSTALLER:-$(cd "$RDASH_DIR/../r1" && pwd)/srui-r1-install.sh}
PREFIX=${1:?PREFIX}
HEAD_REVISION=${2:?HEAD_REVISION}

ask() { # action reason
  echo "checklist-session: $2"
  echo "Item 17 needs this checkout's client. This runs: $INSTALLER $1"
  echo "(a release build of client-macos, a few minutes; on update the current client becomes"
  echo "'previous' and the release that was 'previous' is removed)."
  printf '%s the client? [y/N] ' "$1"
  local answer=""
  case "${SRUI_RDASH_ANSWER_CLIENT:-}" in
    yes|no) answer=$SRUI_RDASH_ANSWER_CLIENT; echo "$answer (given)" ;;
    '') read -r answer || true ;;
    *) echo "checklist-session: SRUI_RDASH_ANSWER_CLIENT is yes or no, not '$SRUI_RDASH_ANSWER_CLIENT'" >&2; exit 2 ;;
  esac
  case "$answer" in
    y|Y|yes|YES) "$INSTALLER" "$1" ;;
    *)
      echo "checklist-session: the client was not changed. To use this checkout's client, run" >&2
      echo "  $INSTALLER $1" >&2
      echo "and start checklist-session.sh again." >&2
      exit 3 ;;
  esac
}

if [ ! -x "$PREFIX/bin/srui-client" ]; then
  ask install "no client is installed in $PREFIX."
  exit 0
fi
installed=$(sed -n 's/^revision=//p' "$PREFIX/current/MANIFEST" 2>/dev/null || true)
case "$installed" in
  "$HEAD_REVISION") ;;
  "$HEAD_REVISION-modified")
    echo "checklist-session: the installed client is this checkout's HEAD with local client-macos edits; using it" ;;
  *) ask update "the installed client is revision '${installed:-unknown}', not this checkout's $HEAD_REVISION." ;;
esac
