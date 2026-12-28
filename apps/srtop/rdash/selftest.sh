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
#
# PX-073-G09, checklist-session.sh end to end with fakes (gate.sh, cloudbox.sh, the relay, the
# client and aws; the real ssh-config-alias.sh and lock.sh in a throwaway HOME and state root):
# answers given by flag or variable read nothing from stdin; every workload's box_helper.py
# arguments pass box_helper.py's own argument checks (and one past a bound is refused); a normal
# end, SIGHUP and SIGKILL of the session each leave nothing behind (SIGKILL: the watchdog takes the
# launched boxes down, quits the client, restores ~/.ssh/config and removes only that session's
# locks); a record whose session and watchdog both died is offered at the next start
# (--recover-only, --recover yes|no), and a lock another live holder has is never removed. PR #158
# review: SIGKILL (watchdog, and watchdog plus --recover-only) or SIGTERM while a delayed
# `gate.sh up` runs: the up's process group ends before `down`, and no box is launched afterwards.
# Bash 3.2 compatible. Exit 0 only if every case passes.
# shellcheck disable=SC2016 # the fakes' scripts are written literally, their expansions are theirs
set -uo pipefail

RDASH_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CHECK=$RDASH_DIR/client-check.sh
SESSION=$RDASH_DIR/checklist-session.sh
ROOT=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash-selftest.XXXXXX")
ROOT=$(cd "$ROOT" && pwd -P)
# Ends whatever a session case left running (its fake client and relay, its watchdog), then
# removes only this run's own directory.
cleanup() {
  local file pid
  for file in "$ROOT"/state*/.rdash-sessions/session-*; do
    case "$file" in *.log|*.new) continue ;; esac
    [ -f "$file" ] || continue
    while IFS= read -r pid; do
      kill -KILL "$pid" 2>/dev/null
    done < <(sed -n -E 's/^(pid|client_pid|relay_pid|watchdog_pid)=//p' "$file" 2>/dev/null)
  done
  pkill -KILL -f "$ROOT/" 2>/dev/null
  rm -rf "$ROOT"
}
trap cleanup EXIT
# A session that ended early must fail its case, not kill this run on the next command written to it.
trap '' PIPE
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

# PX-073-G09: the answer given by SRUI_RDASH_ANSWER_CLIENT (checklist-session.sh --client).
for given in yes no; do
  setup "$OLD_REV"
  OUT=$(PATH="$ROOT/bin:$PATH" SRUI_RDASH_INSTALLER=srui-r1-install.sh FAKE_CALLS=$CALLS FAKE_PREFIX=$PREFIX \
    FAKE_INSTALL_REVISION=$HEAD_REV SRUI_RDASH_ANSWER_CLIENT=$given bash "$CHECK" "$PREFIX" "$HEAD_REV" < /dev/null 2>&1)
  STATUS=$?
  if [ "$given" = yes ]; then
    expect "SRUI_RDASH_ANSWER_CLIENT=yes, no stdin: update runs once, exit 0, the answer shown" \
      sh -c '[ "$1" = 0 ] && [ "$2" = update ] && case "$3" in *"[y/N] yes (given)"*) true ;; *) false ;; esac' _ "$STATUS" "$(calls)" "$OUT"
  else
    expect "SRUI_RDASH_ANSWER_CLIENT=no: nothing installed, exit 3" sh -c '[ "$1" = 3 ] && [ -z "$2" ]' _ "$STATUS" "$(calls)"
  fi
done
setup "$OLD_REV"
OUT=$(PATH="$ROOT/bin:$PATH" SRUI_RDASH_INSTALLER=srui-r1-install.sh FAKE_CALLS=$CALLS FAKE_PREFIX=$PREFIX \
  FAKE_INSTALL_REVISION=$HEAD_REV SRUI_RDASH_ANSWER_CLIENT=maybe bash "$CHECK" "$PREFIX" "$HEAD_REV" < /dev/null 2>&1)
STATUS=$?
expect "SRUI_RDASH_ANSWER_CLIENT=maybe is refused, nothing installed" sh -c '[ "$1" = 2 ] && [ -z "$2" ]' _ "$STATUS" "$(calls)"

# ---------------------------------------------------------------------------------------------
echo "== checklist-session.sh (PX-073-G09)"
REPO_HEAD=$(git -C "$RDASH_DIR" rev-parse HEAD)
F=$ROOT/fake
mkdir -p "$F/bin" "$F/interp" "$F/target/release"
# Interpreters reached through links named as the real processes, so `ps -o comm=` reads
# srtop-demo and RendererDemoApp as it does for the real relay and client.
ln -s /bin/bash "$F/interp/srtop-demo"
ln -s /bin/bash "$F/interp/RendererDemoApp"
# gate.sh: records its arguments; `down` fails while FAKE_GATE_DOWN_FAILS is set.
# With FAKE_UP_DELAY, `up` launches its boxes one after the other, each a resource file made after
# that delay (PR #158 review: an `up` that outlives the session); `down` removes them.
printf '%s\n' '#!/bin/bash' 'echo "$*" >> "$FAKE_DIR/gate-calls"' \
  '[ "$1" = down ] && [ -n "${FAKE_GATE_DOWN_FAILS:-}" ] && exit 1' \
  'if [ "$1" = up ]; then shift; for box; do sleep "${FAKE_UP_DELAY:-0}"; : > "$FAKE_DIR/resource-$box"; mkdir -p "$SRTOP_CLOUDBOX_STATE/$box"; echo "instance_id=i-$box-$$-$RANDOM" > "$SRTOP_CLOUDBOX_STATE/$box/instance"; done; fi' \
  'if [ "$1" = down ]; then shift; for box; do rm -f "$FAKE_DIR/resource-$box"; rm -rf "$SRTOP_CLOUDBOX_STATE/$box"; done; fi' 'exit 0' > "$F/bin/gate.sh"
# cloudbox.sh: a host, a region, an instance id; `exec` records the box and the helper's arguments.
printf '%s\n' '#!/bin/bash' 'case "$1 $2" in' \
  '  "get host") echo 192.0.2.10 ;;' '  "get region") echo eu-central-1 ;;' '  "get instance_id") echo i-0123456789abcdef0 ;;' \
  '  "exec -d") shift 4; box=$1; shift 4; echo "$box $*" >> "$FAKE_DIR/helper-calls" ;;' \
  '  *) echo "$*" >> "$FAKE_DIR/cloudbox-calls" ;;' 'esac' > "$F/bin/cloudbox.sh"
printf '%s\n' '#!/bin/bash' 'echo 10.0.0.5' > "$F/bin/aws"
# The relay: ready, then one line per command on its input, until the input closes.
printf '%s\n' "#!$F/interp/srtop-demo" 'echo "ready port=40123 upstream=$3"' \
  'while read -r line; do echo "relay: $line at $(date +%s)"; done' > "$F/target/release/srtop-demo"
chmod 755 "$F/bin/gate.sh" "$F/bin/cloudbox.sh" "$F/bin/aws" "$F/target/release/srtop-demo"

sn=0
# new_session: a fresh HOME (with a ~/.ssh/config to restore), state root and client prefix.
new_session() {
  sn=$((sn + 1))
  SH=$ROOT/home-$sn SST=$ROOT/state-$sn SP=$ROOT/prefix-s$sn FAKE_DIR=$ROOT/fake-$sn
  mkdir -p "$SH/.ssh" "$SST" "$SP/bin" "$SP/current" "$FAKE_DIR" "$ROOT/tmp-$sn"
  chmod 700 "$SH/.ssh"
  printf 'Host a\n  User x\n' > "$SH/.ssh/config"
  CONFIG_BEFORE=$(shasum -a 256 "$SH/.ssh/config" | awk '{print $1}')
  printf 'revision=%s\n' "$REPO_HEAD" > "$SP/current/MANIFEST"
  printf '%s\n' "#!$F/interp/RendererDemoApp" 'echo "$*" >> "$FAKE_DIR/client-calls"' \
    'while :; do sleep 1; done' > "$SP/bin/srui-client"
  chmod 755 "$SP/bin/srui-client"
  : > "$FAKE_DIR/gate-calls"
  : > "$FAKE_DIR/helper-calls"
}
# session_env COMMAND...: COMMAND under this case's fakes.
session_env() {
  HOME=$SH SRTOP_CLOUDBOX_STATE=$SST SRUI_R1_PREFIX=$SP FAKE_DIR=$FAKE_DIR TMPDIR=$ROOT/tmp-$sn \
    CARGO_TARGET_DIR=$F/target SRUI_RDASH_GATE=$F/bin/gate.sh SRUI_RDASH_CLOUDBOX=$F/bin/cloudbox.sh \
    PATH="$F/bin:$PATH" SRUI_RDASH_ANSWER_CLIENT='' SRUI_RDASH_ANSWER_ALIAS='' SRUI_RDASH_ANSWER_RECOVER='' "$@"
}
# start_session ARGS...: the session in the background, reading commands from a FIFO kept open on
# fd 3 (as a runner would), its output in $SOUT; sets SPID.
start_session() {
  SOUT=$ROOT/session-$sn.out
  rm -f "$ROOT/cmd-$sn"
  mkfifo "$ROOT/cmd-$sn"
  # exec: the background job's pid is the session's own.
  # shellcheck disable=SC2086 # VAR=VALUE words, split on purpose
  session_env exec env ${SESSION_EXTRA_ENV:-} bash "$SESSION" "$@" < "$ROOT/cmd-$sn" > "$SOUT" 2>&1 &
  SPID=$!
  exec 3> "$ROOT/cmd-$sn"
}
say_to_session() { printf '%s\n' "$@" >&3; }
end_input() { exec 3>&-; }
wait_for() { # SECONDS COMMAND...: 0 once COMMAND succeeds
  local tries=$(($1 * 10))
  shift
  while [ "$tries" -gt 0 ]; do "$@" && return 0; sleep 0.1; tries=$((tries - 1)); done
  return 1
}
prompted_for_commands() { grep -q 'session> ' "$SOUT" 2>/dev/null; }
is_gone() { ! kill -0 "$1" 2>/dev/null; }
record_of() { echo "$SST/.rdash-sessions/session-$1"; }
recorded() { sed -n "s/^$2=//p" "$(record_of "$1")" 2>/dev/null; }
config_restored() { [ "$(shasum -a 256 "$SH/.ssh/config" | awk '{print $1}')" = "$CONFIG_BEFORE" ]; }
no_locks() { [ -z "$(ls -d "$SST"/.rdash-*.lock 2>/dev/null)" ]; }
# What a finished session must leave: the boxes it launched down, the config as it was, no lock,
# no record, no client.
left_nothing() { # PID CLIENT_PID
  grep -qx 'down rdash-a rdash-b' "$FAKE_DIR/gate-calls" && config_restored && no_locks \
    && [ ! -e "$(record_of "$1")" ] && is_gone "$2"
}

# 1. A whole session driven without a terminal: answers by flag, commands on a FIFO.
new_session
start_session --yes
wait_for 20 prompted_for_commands
client=$(recorded "$SPID" client_pid)
watchdog=$(recorded "$SPID" watchdog_pid)
ok=1; grep -q 'Add it? \[y/N\] yes (given)' "$SOUT" && grep -q '^# >>> srui-r1 checklist alias' "$SH/.ssh/config" \
  && [ -n "$client" ] && kill -0 "$client" 2>/dev/null && [ -n "$watchdog" ] && kill -0 "$watchdog" 2>/dev/null && ok=0
check_status() { if [ "$2" -eq 0 ]; then pass "$1"; else fail "$1"; sed 's/^/  | /' "$SOUT" | tail -30; fi; }
check_status "session --yes: the alias added with no question read, the client and the watchdog running" "$ok"
ok=1; [ "$(ps -o pgid= -p "$watchdog" | tr -d ' ')" != "$(ps -o pgid= -p "$SPID" | tr -d ' ')" ] && ok=0
check_status "session: the watchdog is in its own process group" "$ok"
say_to_session busy trend disk net cut fallback
wait_for 20 grep -q 'reopened without the metrics profile' "$SOUT"
say_to_session 'done'
end_input
wait "$SPID"
status=$?
fallback_client=$(sed -n 2p "$FAKE_DIR/client-calls")
ok=1; [ "$status" -eq 0 ] && left_nothing "$SPID" "$client" && grep -q 'relay: cut' "$SOUT" \
  && [ "$fallback_client" = "--decline-profile io.github.aizlabs.srui.metrics/1" ] && ok=0
check_status "session --yes, commands then done: exit 0, launched boxes down, config restored, no lock, no record, client quit" "$ok"
check_status "session: its watchdog ends with it and removes its own log" \
  "$(wait_for 10 is_gone "$watchdog" && [ ! -e "$(record_of "$SPID").log" ] && echo 0 || echo 1)"
expect_calls="up rdash-a rdash-b|deploy rdash-a rdash-b|build|down rdash-a rdash-b"
STATUS=$status OUT=$(cat "$SOUT")
expect "session: gate.sh was asked for up, deploy, build and down, in that order" \
  test "$(tr '\n' '|' < "$FAKE_DIR/gate-calls" | sed 's/|$//')" = "$expect_calls"

# 2. The workloads' arguments, through box_helper.py's own checks (its workload functions
#    replaced by recorders), and one past a bound refused by the same checks.
helper_check() { # FILE: "BOX ARGS..." lines; prints one verdict per line
  python3 -I - "$RDASH_DIR" "$1" <<'PY'
import sys
sys.path.insert(0, sys.argv[1])
import box_helper as h
h.own_group = lambda: None
h.logged_failure = lambda what, action: action()
for name in ("busy", "trend", "idle", "disk", "net_recv", "net_send", "background", "sampler", "usage"):
    setattr(h, name, lambda *args, _name=name: None)
for line in open(sys.argv[2]):
    argv = line.split()[1:]
    try:
        h.main(argv)
        print("accepted", " ".join(argv))
    except SystemExit as refusal:
        print("refused", " ".join(argv), refusal.code)
PY
}
verdicts=$(helper_check "$FAKE_DIR/helper-calls" 2>&1)
# shellcheck disable=SC2001 # every line indented, not one substitution
sed 's/^/  /' <<<"$verdicts"
ok=1; [ "$(grep -c '^accepted ' <<<"$verdicts")" -eq 5 ] && ! grep -q '^refused' <<<"$verdicts" \
  && grep -q '^accepted busy rdash-b-[0-9]* 120$' <<<"$verdicts" \
  && grep -q '^accepted trend rdash-t-[0-9]* 180 10$' <<<"$verdicts" && ok=0
STATUS=$ok OUT=$verdicts
expect "workloads: busy 120 s, trend 180 s, disk, net-recv and net-send all within box_helper.py's bounds" test "$ok" -eq 0
printf '%s\n' 'rdash-a trend rdash-t-1 181 10' 'rdash-a busy rdash-b-1 121' 'rdash-a disk 1025 8 48' > "$ROOT/past-bounds"
verdicts=$(helper_check "$ROOT/past-bounds" 2>/dev/null)
OUT=$verdicts
expect "workloads: the same check refuses trend 181 s, busy 121 s and disk 1025 MiB" test "$(grep -c '^refused ' <<<"$verdicts")" -eq 3

# 3. --alias no ends the session at once and still takes down what it launched.
new_session
session_env bash "$SESSION" --client yes --alias no < /dev/null > "$ROOT/alias-no.out" 2>&1
status=$?
SOUT=$ROOT/alias-no.out OUT=$(cat "$ROOT/alias-no.out") STATUS=$status
expect "session --alias no: exit 1, 'not added', boxes down, config unchanged, no lock or record" \
  sh -c '[ "$1" = 1 ] && grep -q "not added; nothing was changed" "$2" && grep -qx "down rdash-a rdash-b" "$3"' _ "$status" "$SOUT" "$FAKE_DIR/gate-calls"
no_records() { [ -z "$(ls "$SST/.rdash-sessions" 2>/dev/null)" ]; }
check_status "  and nothing left: config, locks, records (the watchdog's log gone with it)" \
  "$(config_restored && no_locks && wait_for 10 no_records && echo 0 || echo 1)"
new_session
session_env bash "$SESSION" --alias maybe < /dev/null > "$ROOT/alias-bad.out" 2>&1
STATUS=$? OUT=$(cat "$ROOT/alias-bad.out")
expect "session --alias maybe: refused before anything starts" sh -c '[ "$1" = 1 ] && [ ! -s "$2" ]' _ "$STATUS" "$FAKE_DIR/gate-calls"

# 4. SIGHUP (a closed Terminal): the session's own teardown runs.
new_session
start_session --yes
wait_for 20 prompted_for_commands
client=$(recorded "$SPID" client_pid)
kill -HUP "$SPID"
wait "$SPID"
status=$?
end_input
check_status "session SIGHUP: exit 129 and nothing left (boxes down, config, locks, record, client)" \
  "$([ "$status" -eq 129 ] && left_nothing "$SPID" "$client" && echo 0 || echo 1)"

# 5. SIGKILL (a runner killing it at any point): no trap runs; the watchdog takes everything down.
new_session
start_session --yes
wait_for 20 prompted_for_commands
client=$(recorded "$SPID" client_pid)
watchdog=$(recorded "$SPID" watchdog_pid)
kill -KILL "$SPID"
wait "$SPID" 2>/dev/null
end_input
ok=1; wait_for 30 left_nothing "$SPID" "$client" && wait_for 10 is_gone "$watchdog" && ok=0
check_status "session SIGKILL: the watchdog takes the launched boxes down, quits the client, restores the config, removes the locks and the record" "$ok"
[ "$ok" -eq 0 ] || sed 's/^/  log| /' "$(record_of "$SPID").log" 2>/dev/null
check_status "session SIGKILL: the watchdog's log is kept for the next start" "$([ -s "$(record_of "$SPID").log" ] && echo 0 || echo 1)"
session_env bash "$SESSION" --recover-only < /dev/null > "$ROOT/after-kill.out" 2>&1
status=$?
check_status "the next start reports the watchdog's work once and removes its log" \
  "$([ "$status" -eq 0 ] && grep -q 'its watchdog took down what it left' "$ROOT/after-kill.out" && [ ! -e "$(record_of "$SPID").log" ] && echo 0 || echo 1)"

# 6. SIGKILL of the session and its watchdog: the record stays; the next start offers it.
new_session
start_session --yes
wait_for 20 prompted_for_commands
client=$(recorded "$SPID" client_pid)
kill -KILL "$(recorded "$SPID" watchdog_pid)" "$SPID"
wait "$SPID" 2>/dev/null
end_input
sleep 1
ok=1; [ -f "$(record_of "$SPID")" ] && ! no_locks && ! config_restored && ok=0
check_status "session and watchdog SIGKILLed: the record, the locks and the alias are left" "$ok"
session_env bash "$SESSION" --recover-only < /dev/null > "$ROOT/recover-eof.out" 2>&1
check_status "--recover-only with no answer (stdin at its end): asked, nothing taken down" \
  "$(grep -q 'Take them down now? \[y/N\]' "$ROOT/recover-eof.out" && [ -f "$(record_of "$SPID")" ] && ! grep -q '^down' "$FAKE_DIR/gate-calls" && echo 0 || echo 1)"
# gate.sh down failing: the record and the locks stay, for another try.
session_env env FAKE_GATE_DOWN_FAILS=1 bash "$SESSION" --recover-only --recover yes < /dev/null > "$ROOT/recover-fail.out" 2>&1
status=$?
SOUT=$ROOT/recover-fail.out
check_status "--recover yes when gate.sh down fails: exit non-zero, the record and the box locks stay for another try" \
  "$([ "$status" -ne 0 ] && [ -f "$(record_of "$SPID")" ] && [ -d "$SST/.rdash-rdash-a.lock" ] && echo 0 || echo 1)"
# A lock some other live process holds is not the dead session's: it is never removed.
rm -rf "$SST/.rdash-rdash-b.lock"
mkdir "$SST/.rdash-rdash-b.lock" && echo $$ > "$SST/.rdash-rdash-b.lock/pid"
session_env bash "$SESSION" --recover-only --recover yes < /dev/null > "$ROOT/recover-yes.out" 2>&1
status=$?
SOUT=$ROOT/recover-yes.out
ok=1; [ "$status" -eq 0 ] && [ "$(tail -1 "$FAKE_DIR/gate-calls")" = 'down rdash-a' ] && config_restored && is_gone "$client" \
  && [ ! -e "$(record_of "$SPID")" ] && [ ! -e "$SST/.rdash-rdash-a.lock" ] && [ -f "$SST/rdash-b/instance" ] \
  && [ "$(cat "$SST/.rdash-rdash-b.lock/pid" 2>/dev/null)" = $$ ] && ok=0
check_status "--recover-only --recover yes with box B now locked by another live run: only A down (B untouched), client quit, config restored, record and its lock removed, the other lock kept" "$ok"
rm -rf "$SST/.rdash-rdash-b.lock"
session_env bash "$SESSION" --recover-only < /dev/null > "$ROOT/recover-none.out" 2>&1
status=$?
check_status "--recover-only afterwards: nothing left, nothing asked" \
  "$([ "$status" -eq 0 ] && grep -q 'no session left anything behind' "$ROOT/recover-none.out" && ! grep -q 'y/N' "$ROOT/recover-none.out" && echo 0 || echo 1)"
# A box found up is never taken down by a recovery.
new_session
mkdir -p "$SST/rdash-b" && echo i-0 > "$SST/rdash-b/instance"
start_session --yes
wait_for 20 prompted_for_commands
kill -KILL "$(recorded "$SPID" watchdog_pid)" "$SPID"
wait "$SPID" 2>/dev/null
end_input
sleep 1
session_env bash "$SESSION" --recover-only --recover yes < /dev/null > "$ROOT/recover-reused.out" 2>&1
check_status "recovery takes down only the box the session launched (down rdash-a), never the one found up" \
  "$([ "$(grep '^down' "$FAKE_DIR/gate-calls")" = 'down rdash-a' ] && grep -q 'left running as found: *rdash-b' "$ROOT/recover-reused.out" && echo 0 || echo 1)"

# 7. A normal end whose gate.sh down fails: the record and locks stay; the watchdog tries again
#    (and fails the same way here); the next start finishes the job.
new_session
SESSION_EXTRA_ENV=FAKE_GATE_DOWN_FAILS=1 start_session --yes
wait_for 20 prompted_for_commands
watchdog=$(recorded "$SPID" watchdog_pid)
say_to_session 'done'
end_input
wait "$SPID"
status=$?
SOUT=$(record_of "$SPID").log
ok=1; [ "$status" -eq 0 ] && wait_for 15 is_gone "$watchdog" && [ -f "$(record_of "$SPID")" ] && ! no_locks \
  && [ "$(grep -c '^down' "$FAKE_DIR/gate-calls")" -eq 2 ] && config_restored && ok=0
check_status "teardown with gate.sh down failing: record and locks kept, the watchdog tried down again" "$ok"
session_env bash "$SESSION" --recover-only --recover yes < /dev/null > "$ROOT/recover-after-fail.out" 2>&1
status=$?
SOUT=$ROOT/recover-after-fail.out
check_status "  then --recover-only --recover yes: down again, record, log and locks removed" \
  "$([ "$status" -eq 0 ] && [ "$(grep -c '^down' "$FAKE_DIR/gate-calls")" -eq 3 ] && no_locks && no_records && echo 0 || echo 1)"

# 8. PR #158 review: SIGKILL while `gate.sh up` runs. The up (4 s per box) must not outlive the
#    recovery: the watchdog ends its process group before `down`, so no box is launched after it,
#    and the record goes only once the group is gone.
resources() { ls "$FAKE_DIR"/resource-* 2>/dev/null; }
up_running() { pgrep -f "$F/bin/gate.sh up" >/dev/null; }
new_session
SESSION_EXTRA_ENV=FAKE_UP_DELAY=4 start_session --yes
# Killed once box A is launched (its state written) and while B's launch is under way.
wait_for 20 test -f "$SST/rdash-a/instance"
setup=$(recorded "$SPID" setup_pid)
kill -KILL "$SPID"
wait "$SPID" 2>/dev/null
end_input
ok=1; [ -n "$setup" ] && wait_for 60 sh -c '[ ! -e "$1" ]' _ "$(record_of "$SPID")" && ! up_running && ok=0
up_at_removal=$(up_running && echo running || echo gone)
sleep 9   # past the end of the up it interrupted
SOUT=$(record_of "$SPID").log
ok2=1; [ "$ok" -eq 0 ] && [ -z "$(resources)" ] && [ "$(grep '^down' "$FAKE_DIR/gate-calls")" = 'down rdash-a' ] && [ ! -e "$SST/rdash-b" ] \
  && no_locks && grep -q 'stopping its unfinished setup' "$SOUT" && ok2=0
check_status "SIGKILL during gate.sh up: the watchdog ends the up first (it was $up_at_removal when the record went), no box is launched after down, record and locks removed" "$ok2"
# SIGTERM during gate.sh up: the session's own teardown ends the up before its down.
new_session
SESSION_EXTRA_ENV=FAKE_UP_DELAY=4 start_session --yes
wait_for 20 grep -q '^up' "$FAKE_DIR/gate-calls"
kill -TERM "$SPID"
wait "$SPID"
status=$?
end_input
up_after=$(up_running && echo running || echo gone)
sleep 9
check_status "SIGTERM during gate.sh up: exit 143, the up ended by the teardown (it is $up_after), no box launched afterwards, nothing left" \
  "$([ "$status" -eq 143 ] && [ "$up_after" = gone ] && [ -z "$(resources)" ] && no_locks && wait_for 10 no_records && echo 0 || echo 1)"
# The same with the watchdog killed too: the next start's recovery ends the up first.
new_session
SESSION_EXTRA_ENV=FAKE_UP_DELAY=4 start_session --yes
wait_for 20 grep -q '^up' "$FAKE_DIR/gate-calls"
kill -KILL "$(recorded "$SPID" watchdog_pid)" "$SPID"
wait "$SPID" 2>/dev/null
end_input
session_env bash "$SESSION" --recover-only --recover yes < /dev/null > "$ROOT/recover-mid-up.out" 2>&1
status=$?
SOUT=$ROOT/recover-mid-up.out
up_after=$(up_running && echo running || echo gone)
sleep 9
check_status "--recover-only after a SIGKILL during gate.sh up: the up ended first (it is $up_after), no box launched afterwards, record removed" \
  "$([ "$status" -eq 0 ] && [ "$up_after" = gone ] && [ -z "$(resources)" ] && no_records && no_locks && echo 0 || echo 1)"

# 9. PR #158 review round 3: a stale record never takes down a box another run owns now.
# killed_session: a session up to its prompt, then it and its watchdog SIGKILLed (record left).
killed_session() {
  new_session
  start_session --yes
  wait_for 20 prompted_for_commands
  KILLED_CLIENT=$(recorded "$SPID" client_pid)
  kill -KILL "$(recorded "$SPID" watchdog_pid)" "$SPID"
  wait "$SPID" 2>/dev/null
  end_input
  sleep 1
  : > "$FAKE_DIR/gate-calls"
}
recover_yes() { session_env bash "$SESSION" --recover-only --recover yes < /dev/null > "$1" 2>&1; }
# (a) Codex's case: `gate.sh unlock` and a new run on the same names; both locks are the new run's.
killed_session
ok=1; grep -q "^instances= *rdash-a=i-rdash-a-[0-9]*-[0-9]* rdash-b=i-rdash-b-" "$(record_of "$SPID")" && ok=0
check_status "the record holds the instance id each launch made" "$ok"
for box in rdash-a rdash-b; do rm -rf "$SST/.rdash-$box.lock"; mkdir "$SST/.rdash-$box.lock"; echo $$ > "$SST/.rdash-$box.lock/pid"; done
recover_yes "$ROOT/recover-owned-a.out"
status=$?
SOUT=$ROOT/recover-owned-a.out
ok=1; [ "$status" -eq 0 ] && ! grep -q '^down' "$FAKE_DIR/gate-calls" && [ -f "$SST/rdash-a/instance" ] && [ -f "$SST/rdash-b/instance" ] \
  && [ "$(cat "$SST/.rdash-rdash-a.lock/pid")" = $$ ] && [ "$(cat "$SST/.rdash-rdash-b.lock/pid")" = $$ ] \
  && [ ! -e "$(record_of "$SPID")" ] && grep -q 'another run' "$SOUT" && is_gone "$KILLED_CLIENT" && ok=0
check_status "stale record, both boxes now locked by another live run: no gate.sh down, their state and locks untouched, the record dropped" "$ok"
rm -rf "$SST"/.rdash-*.lock
# (b) `gate.sh unlock` (no lock), box A relaunched by someone else (another instance id), B still its own.
killed_session
rm -rf "$SST"/.rdash-*.lock
echo "instance_id=i-someone-else" > "$SST/rdash-a/instance"
recover_yes "$ROOT/recover-owned-b.out"
status=$?
SOUT=$ROOT/recover-owned-b.out
ok=1; [ "$status" -eq 0 ] && [ "$(grep '^down' "$FAKE_DIR/gate-calls")" = 'down rdash-b' ] && [ -f "$SST/rdash-a/instance" ] \
  && [ ! -e "$SST/rdash-b" ] && no_locks && [ ! -e "$(record_of "$SPID")" ] && grep -q 'not proven the instance' "$SOUT" && ok=0
check_status "stale record, no locks, box A relaunched as another instance: only B (still its instance) down, A untouched, the recovery's own lock released" "$ok"
# (c) the same with no lock and both instances its own: both down (the normal path after an unlock).
killed_session
rm -rf "$SST"/.rdash-*.lock
recover_yes "$ROOT/recover-owned-c.out"
status=$?
SOUT=$ROOT/recover-owned-c.out
check_status "stale record, no locks, both still its instances: down rdash-a rdash-b, no lock left" \
  "$([ "$status" -eq 0 ] && [ "$(grep '^down' "$FAKE_DIR/gate-calls")" = 'down rdash-a rdash-b' ] && no_locks && no_records && echo 0 || echo 1)"
# (d) its srtop-devbox block replaced by another session's: the late cleanup leaves that one alone.
killed_session
other_state=$(mktemp -d "$ROOT/other-alias.XXXXXX")
HOME=$SH bash "$RDASH_DIR/../r1/ssh-config-alias.sh" remove "$(recorded "$SPID" alias_state)" >/dev/null 2>&1
cp -R "$(recorded "$SPID" alias_state)" "$ROOT/alias-saved-$sn" 2>/dev/null
HOME=$SH bash "$RDASH_DIR/../r1/ssh-config-alias.sh" add "$other_state" 51999 "$SST/rdash-a" 192.0.2.99 >/dev/null 2>&1
other_config=$(shasum -a 256 "$SH/.ssh/config" | awk '{print $1}')
# The dead session's alias state as it was when it died (the remove above emptied it).
rm -rf "$(recorded "$SPID" alias_state)"
mkdir -p "$(recorded "$SPID" alias_state)"
printf 'present\n' > "$(recorded "$SPID" alias_state)/config.state"
printf 'Host a\n  User x\n' > "$(recorded "$SPID" alias_state)/config.original"
echo 0 > "$(recorded "$SPID" alias_state)/config.expected-sha256"
sed 's/51999/40123/; s/192.0.2.99/192.0.2.10/' "$other_state/block" > "$(recorded "$SPID" alias_state)/block"
recover_yes "$ROOT/recover-owned-d.out"
status=$?
SOUT=$ROOT/recover-owned-d.out
check_status "stale record whose srtop-devbox block was replaced by another session's: that block is kept byte for byte" \
  "$([ "$status" -eq 0 ] && [ "$(shasum -a 256 "$SH/.ssh/config" | awk '{print $1}')" = "$other_config" ] && grep -q 'not the one this state added' "$SOUT" && echo 0 || echo 1)"
HOME=$SH bash "$RDASH_DIR/../r1/ssh-config-alias.sh" remove "$other_state" >/dev/null 2>&1

echo "rdash selftest: $CASES case(s), $FAILURES failure(s)"
[ "$FAILURES" -eq 0 ]
