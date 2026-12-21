#!/usr/bin/env bash
# PX-073-G05: self-test of client-check.sh, checklist-session.sh's check that the installed client
# is this checkout's. No build, no box, no SSH: a fake srui-r1-install.sh on PATH records every
# call and writes the MANIFEST a real install would, in a throwaway prefix under one temporary
# directory, removed at the end.
#
#   apps/srtop/rdash/selftest.sh
#
# Cases: another revision and an answer of no (or no answer) runs no installer, exits 3 and names
# the command; yes runs `update`; the same revision and `<HEAD>-modified` ask nothing and run
# nothing; an update with local client edits (recorded `<HEAD>-modified`) does not prompt or
# rebuild again on the next start; no client installed asks before `install`.
# Bash 3.2 compatible. Exit 0 only if every case passes.
set -uo pipefail

RDASH_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CHECK=$RDASH_DIR/client-check.sh
ROOT=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash-selftest.XXXXXX")
ROOT=$(cd "$ROOT" && pwd -P)
# Removes only this run's own directory.
# shellcheck disable=SC2064
trap "rm -rf '$ROOT'" EXIT
FAILURES=0
CASES=0
HEAD_REV=1111111111111111111111111111111111111111
OLD_REV=2222222222222222222222222222222222222222

pass() { CASES=$((CASES + 1)); echo "PASS $*"; }
fail() { CASES=$((CASES + 1)); FAILURES=$((FAILURES + 1)); echo "FAIL $*"; }

# The fake installer: records its arguments and installs revision $FAKE_INSTALL_REVISION.
mkdir -p "$ROOT/bin"
cat > "$ROOT/bin/srui-r1-install.sh" <<'FAKE'
#!/usr/bin/env bash
set -eu
echo "$*" >> "$FAKE_CALLS"
mkdir -p "$FAKE_PREFIX/bin" "$FAKE_PREFIX/current"
printf '#!/bin/sh\n' > "$FAKE_PREFIX/bin/srui-client"
chmod 755 "$FAKE_PREFIX/bin/srui-client"
printf 'revision=%s\n' "$FAKE_INSTALL_REVISION" > "$FAKE_PREFIX/current/MANIFEST"
FAKE
chmod 755 "$ROOT/bin/srui-r1-install.sh"

n=0
# setup INSTALLED_REVISION|none: a fresh prefix holding that install (or none) and no calls.
setup() {
  n=$((n + 1))
  PREFIX=$ROOT/prefix-$n
  CALLS=$ROOT/calls-$n
  : > "$CALLS"
  if [ "$1" != none ]; then
    mkdir -p "$PREFIX/bin" "$PREFIX/current"
    printf '#!/bin/sh\n' > "$PREFIX/bin/srui-client"
    chmod 755 "$PREFIX/bin/srui-client"
    printf 'format=x\nrevision=%s\nsha256=x\n' "$1" > "$PREFIX/current/MANIFEST"
  fi
}
# run ANSWER|eof INSTALL_REVISION: client-check.sh with that answer on stdin; sets STATUS, OUT.
run() {
  local input
  if [ "$1" = eof ]; then input=/dev/null; else input=$ROOT/answer; printf '%s\n' "$1" > "$input"; fi
  OUT=$(PATH="$ROOT/bin:$PATH" SRUI_RDASH_INSTALLER=srui-r1-install.sh FAKE_CALLS=$CALLS FAKE_PREFIX=$PREFIX \
    FAKE_INSTALL_REVISION=$2 bash "$CHECK" "$PREFIX" "$HEAD_REV" < "$input" 2>&1)
  STATUS=$?
}
prompted() { case "$OUT" in *"[y/N]"*) return 0 ;; *) return 1 ;; esac; }
calls() { tr '\n' ' ' < "$CALLS" | sed 's/ $//'; }
expect() { # description condition...
  local description=$1
  shift
  if "$@"; then pass "$description"; else fail "$description (status $STATUS, calls '$(calls)', output: $OUT)"; fi
}

echo "== client-check.sh"
for answer in n N no "" eof; do
  setup "$OLD_REV"
  run "$answer" "$HEAD_REV"
  expect "another revision, answer '$answer': asked, nothing installed, exit 3, the command named" \
    test "$STATUS" = 3 -a -z "$(calls)" -a "$(sed -n 's/^revision=//p' "$PREFIX/current/MANIFEST")" = "$OLD_REV"
  case "$OUT" in *"srui-r1-install.sh update"*"start checklist-session.sh again"*) prompted && pass "  and prompted and named 'srui-r1-install.sh update'" ;; *) fail "  no prompt or no command named: $OUT" ;; esac
done

for answer in y yes; do
  setup "$OLD_REV"
  run "$answer" "$HEAD_REV"
  expect "another revision, answer '$answer': update runs once, exit 0" \
    test "$STATUS" = 0 -a "$(calls)" = update
  prompted || fail "  answer '$answer' was given without a prompt"
done

setup "$HEAD_REV"
run eof "$HEAD_REV"
expect "the same revision: no prompt, no installer, exit 0" sh -c '[ "$1" = 0 ] && [ -z "$2" ]' _ "$STATUS" "$(calls)"
prompted && fail "  the same revision prompted: $OUT"

setup "$HEAD_REV-modified"
run eof "$HEAD_REV"
expect "HEAD with local client edits (-modified): no prompt, no installer, exit 0" \
  sh -c '[ "$1" = 0 ] && [ -z "$2" ]' _ "$STATUS" "$(calls)"
prompted && fail "  -modified prompted: $OUT"

# The loop the verification found: an update with local edits records <HEAD>-modified; the next
# start must neither ask nor rebuild.
setup "$OLD_REV"
run y "$HEAD_REV-modified"
first=$(calls)
run eof "$HEAD_REV-modified"
expect "an update recorded as -modified: the next start asks nothing and runs nothing" \
  sh -c '[ "$1" = update ] && [ "$2" = 0 ] && [ "$3" = update ]' _ "$first" "$STATUS" "$(calls)"
prompted && fail "  the second start prompted: $OUT"

setup "$HEAD_REV-modifiedx"
run n "$HEAD_REV"
expect "a revision that only starts with HEAD is another revision: asked, exit 3" \
  sh -c '[ "$1" = 3 ] && [ -z "$2" ]' _ "$STATUS" "$(calls)"

setup none
run n "$HEAD_REV"
expect "no client, answer no: asked, nothing installed, exit 3" \
  sh -c '[ "$1" = 3 ] && [ -z "$2" ] && [ ! -e "$3" ]' _ "$STATUS" "$(calls)" "$PREFIX/bin/srui-client"
setup none
run y "$HEAD_REV"
expect "no client, answer yes: install runs once, exit 0" \
  sh -c '[ "$1" = 0 ] && [ "$2" = install ]' _ "$STATUS" "$(calls)"

# PX-073-G06: the package launcher's arguments (the dashboard by default, --no-dashboard the R1
# window), with /bin/echo standing in for srtop so the exact command line is read back.
echo "== srtop-dashboard-launch.sh"
LAUNCH=$RDASH_DIR/srtop-dashboard-launch.sh
launch() { OUT=$(SRTOP_BIN=/bin/echo bash "$LAUNCH" "$@" 2>&1); STATUS=$?; }
launched() { # description expected-output args...
  local description=$1 expected=$2
  shift 2
  launch "$@"
  if [ "$STATUS" = 0 ] && [ "$OUT" = "$expected" ]; then pass "$description"; else fail "$description (status $STATUS, output: $OUT)"; fi
}
refused() { # description args...
  local description=$1
  shift
  launch "$@"
  if [ "$STATUS" = 2 ]; then pass "$description"; else fail "$description (status $STATUS, output: $OUT)"; fi
}
launched "the default is the dashboard" \
  "--socket /s/srtop.sock --live-source --dashboard --process-history 900" /s/srtop.sock
launched "the dashboard at an interval" \
  "--socket /s/srtop.sock --live-source --dashboard --process-history 900 --refresh-interval-ms 2000" \
  /s/srtop.sock --refresh-interval-ms 2000
launched "--no-dashboard is the R1 window" "--socket /s/srtop.sock --live-source" /s/srtop.sock --no-dashboard
launched "--no-dashboard at an interval, either order" "--socket /s/srtop.sock --live-source --refresh-interval-ms 2000" \
  /s/srtop.sock --refresh-interval-ms 2000 --no-dashboard
refused "no socket is refused"
refused "another option is refused" /s/srtop.sock --actions dry-run
refused "--no-dashboard twice is refused" /s/srtop.sock --no-dashboard --no-dashboard
refused "an interval twice is refused" /s/srtop.sock --refresh-interval-ms 1000 --refresh-interval-ms 2000
refused "an interval without its value is refused" /s/srtop.sock --refresh-interval-ms

# PR #156 review: summarize.py's E3(c) alignment with a device name holding an underscore, and a
# series label it has no counter for. The fixture is a published run (e2e3-metrics-0-r2) with its
# interface renamed from enp39s0 to eth_prod in its record and in its box-side reads.
echo "== summarize.py E3(c) alignment"
SUMMARIZE=$RDASH_DIR/summarize.py
RUN=$RDASH_DIR/../srui-process-explorer-plan/docs/process-explorer/evidence/PX-073-G06/native/e2e3-metrics-0-r2
alignment_row() { grep -E "^\| e2e3-metrics-0-r2 \| [0-9]+ \| " "$1" | tail -1; }
fixture() { # DIR [extra series token]
  mkdir -p "$1"
  python3 -I - "$RUN" "$1" "${2:-}" <<'PY'
import json, sys
run, out, extra = sys.argv[1], sys.argv[2], sys.argv[3]
record = json.load(open(run + ".json", encoding="utf-8"))
m = record["measurements"]
m["E3_first_network_series"] = m["E3_first_network_series"].replace("enp39s0", "eth_prod") + ((" " + extra) if extra else "")
json.dump(record, open(out + "/e2e3-metrics-0-r2.json", "w", encoding="utf-8"))
with open(run + ".e3-first.jsonl", encoding="ascii") as source, open(out + "/e2e3-metrics-0-r2.e3-first.jsonl", "w", encoding="ascii") as sink:
    sink.write(source.read().replace('"enp39s0"', '"eth_prod"'))
PY
}
expected=$(python3 -I "$SUMMARIZE" "$(dirname "$RUN")" 2>/dev/null | alignment_row /dev/stdin)
fixture "$ROOT/underscore"
if python3 -I "$SUMMARIZE" "$ROOT/underscore" >"$ROOT/underscore.md" 2>"$ROOT/underscore.err" \
  && [ -n "$expected" ] && [ "$(alignment_row "$ROOT/underscore.md")" = "$expected" ]; then
  pass "an interface named eth_prod aligns exactly as enp39s0 did"
else
  fail "an interface named eth_prod: expected '$expected', got '$(alignment_row "$ROOT/underscore.md")' ($(cat "$ROOT/underscore.err"))"
fi
fixture "$ROOT/unknown" "odd_series_label|1797825494.054|0.00|-"
if python3 -I "$SUMMARIZE" "$ROOT/unknown" >"$ROOT/unknown.md" 2>"$ROOT/unknown.err" \
  && grep -q "odd_series_label not re-checkable (no counter for this series).*| not re-checkable |" <<<"$(alignment_row "$ROOT/unknown.md")" \
  && grep -q "no counter for series odd_series_label" "$ROOT/unknown.err"; then
  pass "a series label with no counter is not re-checkable, said, and the summary completes"
else
  fail "an unknown series label: $(alignment_row "$ROOT/unknown.md") ($(cat "$ROOT/unknown.err"))"
fi

echo "rdash selftest: $CASES case(s), $FAILURES failure(s)"
[ "$FAILURES" -eq 0 ]
