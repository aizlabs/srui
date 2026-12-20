#!/usr/bin/env bash
# PX-073-G02: the R-Dashboard release gate's harness (dashboard.md section 11) on two EC2
# cloudboxes (apps/srtop/cloudbox): box A is the section 11.1 "named VM" both tools run on, box B
# the second host (two-host isolation) and the peer the `net` workload comes from.
#
#   gate.sh up [BOX...]             launch A and B, or the BOXes named (each A or B; cloudbox.sh up,
#                                   spot unless SRTOP_CLOUDBOX_MARKET); a box already up is left as is
#   gate.sh deploy [BOX...]         deploy $SRTOP_RDASH_REV to them with the gate's srtop arguments,
#                                   install box_helper.py, fetch the pinned btop into A if A is
#                                   among them (its digest checked against dashboard.md section 2),
#                                   and let B reach A on the transfer ports (A's tagged security
#                                   group, B's /32 only; both must be up)
#   gate.sh install [BOX...]        copy box_helper.py to them again (after a change)
#   gate.sh configure [BOX...]      check boxes that are already up for the gate: the revision
#                                   deployed is $SRTOP_RDASH_REV's, srtop runs with the gate's
#                                   arguments (restarted with them if not), the pinned btop is on A
#   gate.sh unlock BOX...           remove a box's lock whose holder no longer runs (never another)
#   gate.sh env                     the environment record (versions, hardware, RTT) on stdout
#   gate.sh native LABEL [K=V...]   one native run of ProcessExplorerDashboardGateTests; K=V set
#                                   PX073G02_* (RTT_MS, RATE, PROFILE, INTERVAL_MS, TASKS, WINDOW);
#                                   PROFILE=fallback is the client launched with
#                                   --decline-profile io.github.aizlabs.srui.metrics/1 (PX-073-G05)
#   gate.sh matrix [quick] [--list] the published run set, 33 runs (about 3.5 hours; quick: one run
#                                   of each profile; --list prints the runs and starts nothing)
#   gate.sh btop                    btop's side: encrypted SSH bytes, its terminal stream and its
#                                   CPU and memory under E1's workload, at 1 s and 2 s
#   gate.sh rtt                     PX-027's payload-versus-transport RTT matrix of the session
#   gate.sh isolation               two windows, two hosts: nothing crosses (native)
#   gate.sh session                 the person's keyboard and VoiceOver session (CHECKLIST.md)
#   gate.sh audit                   privacy-audit every evidence file
#   gate.sh down [BOX...]           `cloudbox.sh down` both (or the BOXes named), `sweep`, and the
#                                   describe-* proof
#
# Every command that changes or uses a box holds that box's lock (lock.sh, in cloudbox.sh's state
# directory) for its duration, so two gates, or a gate and a checklist session, never share a box.
# A box is used only once its deployed revision is $SRTOP_RDASH_REV's and srtop runs with the
# gate's arguments: set SRTOP_RDASH_REV to the deployed revision, or deploy again, if HEAD moved.
#
# Evidence: $SRUI_RDASH_EVIDENCE_DIR (default a new directory under ${TMPDIR:-/tmp}, made once per
# command and named on stderr: a matrix's runs all land in it). Each box's
# state stays in cloudbox.sh's own directory, outside the checkout; ssh never reads ~/.ssh. On the
# box everything runs as the unprivileged `srui` account; `root` is used only by cloudbox.sh's own
# provisioning and to write srtop's argument file. Run `gate.sh down` after every use, whatever
# happened: it ends both boxes, sweeps, and lists what is left tagged Project=srui-cloudbox.
set -euo pipefail

RDASH_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd "$RDASH_DIR/../../.." && pwd)
CLOUDBOX=$REPO_ROOT/apps/srtop/cloudbox/cloudbox.sh
A=${SRTOP_RDASH_A:-rdash-a}
B=${SRTOP_RDASH_B:-rdash-b}
export SRTOP_CLOUDBOX_REGION=${SRTOP_CLOUDBOX_REGION:-eu-central-1}
REV=${SRTOP_RDASH_REV:-HEAD}
EVIDENCE=${SRUI_RDASH_EVIDENCE_DIR:-}
# The gate's srtop: the dashboard, process history at its 15-minute maximum, and the dry-run
# executor so E2(d) and E4 can show that no action applies to historical, stale or replaced
# data (dry-run sends no signal).
GATE_ARGS="--live-source --dashboard --process-history 900 --actions dry-run"
TRANSFER_PORTS=47300-47301
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO_ROOT/apps/srtop/demo/target}
RELAY=$TARGET_DIR/release/srtop-demo

die() { echo "gate: $*" >&2; exit 1; }
note() { echo "gate: $*" >&2; }

# Waits for PID at most SECONDS, then ends it (TERM, KILL 5 s later): no wait in this script
# outlasts its workload (PR #151 review).
wait_bounded() { # PID SECONDS WHAT
  local pid=$1 left=$2
  while kill -0 "$pid" 2>/dev/null && [ "$left" -gt 0 ]; do sleep 1; left=$((left - 1)); done
  if kill -0 "$pid" 2>/dev/null; then
    note "$3 still running after $2 s; ended"
    kill "$pid" 2>/dev/null || true
    sleep 5
    kill -9 "$pid" 2>/dev/null || true
  fi
  wait "$pid" 2>/dev/null || true
}

[ "$(id -u)" -ne 0 ] || die "run as your own user, never as root"

# The evidence root, made once in this shell before any command that writes evidence runs
# (PR #151 review: made inside `$(evidence_dir)`, the default was a new directory per call, lost
# with the subshell, so a matrix scattered its runs). evidence_dir only prints it.
init_evidence() {
  if [ -z "$EVIDENCE" ]; then
    EVIDENCE=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash.XXXXXX")
    note "evidence goes to $EVIDENCE (set SRUI_RDASH_EVIDENCE_DIR to choose)"
  fi
  mkdir -p "$EVIDENCE"
}
evidence_dir() {
  [ -n "$EVIDENCE" ] || die "internal: the evidence directory was not initialised"
  echo "$EVIDENCE"
}

# One lock per box (lock.sh, shared with checklist-session.sh): a command takes the lock of every
# box it uses, so no two runs or sessions share a box. A gate.sh started under a lock (the
# checklist session) inherits it through SRTOP_RDASH_LOCK for the boxes it holds.
STATE_ROOT=${SRTOP_CLOUDBOX_STATE:-$HOME/.codex/srtop-cloudbox}
# shellcheck source=apps/srtop/rdash/lock.sh
. "$RDASH_DIR/lock.sh"
lock_boxes() { # BOX...
  rdash_lock "$@" || die "not run: a box it uses is locked (see above)"
}

# What this shell started and must end, whatever ends it (an error, ^C): btop's relay and ssh,
# their FIFOs, and the lock.
CLEAN_PIDS=() CLEAN_FILES=()
cleanup() {
  local pid file
  for pid in ${CLEAN_PIDS[@]+"${CLEAN_PIDS[@]}"}; do kill "$pid" 2>/dev/null || true; done
  for file in ${CLEAN_FILES[@]+"${CLEAN_FILES[@]}"}; do rm -f "$file"; done
  rdash_unlock
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

get() { "$CLOUDBOX" get "$1" --name "$2"; }

# The full revision SRTOP_RDASH_REV names, and the one deployed on BOX.
wanted_revision() { git -C "$REPO_ROOT" rev-parse --verify --quiet "$REV^{commit}" || die "no such revision: $REV"; }
check_revision() { # BOX
  local want got
  want=$(wanted_revision) || return 1
  got=$("$CLOUDBOX" exec "$1" cat /etc/srui-cloudbox/revision) || { note "could not read the revision deployed on $1"; return 1; }
  [ "$got" = "$want" ] || { note "box $1 runs revision $got, not $want ($REV): run gate.sh deploy, or set SRTOP_RDASH_REV=$got"; return 1; }
}

# The arguments the one srtop on BOX (owned by srui) runs with, after its socket.
running_args() { # BOX
  local lines
  lines=$("$CLOUDBOX" ssh --name "$1" 'pgrep -a -u srui -x srtop') || { note "no srtop runs on $1"; return 1; }
  [ "$(printf '%s\n' "$lines" | wc -l | tr -d ' ')" = 1 ] || { note "more than one srtop on $1: $lines"; return 1; }
  printf '%s\n' "$lines" | sed -E 's/^[0-9]+ [^ ]*srtop --socket [^ ]+ //'
}

# The tagged instance's private address, read through the EC2 API with the project tag filter.
private_ip() {
  aws ec2 describe-instances --region "$(get region "$1")" --instance-ids "$(get instance_id "$1")" \
    --filters Name=tag:Project,Values=srui-cloudbox --query 'Reservations[].Instances[].PrivateIpAddress' --output text
}

# BOX ARGS: srtop's recorded arguments, a fresh srtop with them, and proof that it runs with
# them. Explicit statuses throughout: it also runs where errexit is off (a matrix's `|| ...`).
set_args() {
  "$CLOUDBOX" exec "$1" sh -c 'printf "%s\n" "$1" >/etc/srui-cloudbox/srtop-args' sh "$2" || return 1
  "$CLOUDBOX" restart-srtop --name "$1" >/dev/null || return 1
  local got
  got=$(running_args "$1") || return 1
  [ "$got" = "$2" ] || { note "srtop on $1 runs with '$got', not '$2'"; return 1; }
}

# A box that is up already, made ready for the gate (the checklist session's reuse path): the
# revision checked, srtop restarted with the gate's arguments unless it runs with them already,
# the helper installed, btop present on A.
cmd_configure() {
  local box want="$GATE_ARGS --refresh-interval-ms 1000" got
  # Every revision first: a refusal changes nothing on any box.
  for box in "${BOXES[@]}"; do
    check_revision "$box" || die "box $box is not ready for the gate"
  done
  for box in "${BOXES[@]}"; do
    got=$(running_args "$box" || true)
    if [ "$got" != "$want" ]; then
      note "srtop on $box runs with '${got:-nothing}'; restarting it with '$want'"
      set_args "$box" "$want" || die "could not give srtop on $box the gate's arguments"
    fi
  done
  cmd_install
  if picked "$A"; then
    "$CLOUDBOX" ssh --name "$A" 'test -x rdash/btop' || die "no btop on $A: run gate.sh deploy $A"
  fi
  note "ready: ${BOXES[*]} at revision $(wanted_revision), srtop $want"
}

# The boxes a box command acts on: those named (each A or B), or both.
BOXES=()
pick_boxes() {
  local box
  BOXES=()
  [ $# -gt 0 ] || set -- "$A" "$B"
  for box in "$@"; do
    [ "$box" = "$A" ] || [ "$box" = "$B" ] || die "$box is neither box A ($A) nor box B ($B)"
    picked "$box" || BOXES+=("$box")
  done
}
picked() { local box; for box in ${BOXES[@]+"${BOXES[@]}"}; do [ "$box" != "$1" ] || return 0; done; return 1; }
# Whether cloudbox.sh has a box by that name (what its `up` refuses to launch again).
is_up() { [ -f "$STATE_ROOT/$1/instance" ]; }

cmd_up() {
  local box
  for box in "${BOXES[@]}"; do
    if is_up "$box"; then
      note "box $box is up already; not launched again"
      continue
    fi
    SRTOP_CLOUDBOX_TTL_MIN=${SRTOP_CLOUDBOX_TTL_MIN:-480} "$CLOUDBOX" up --name "$box"
  done
}

cmd_deploy() {
  local box sg ip
  if ! is_up "$A" || ! is_up "$B"; then die "deploy needs both boxes up (B reaches A's transfer ports): run gate.sh up"; fi
  for box in "${BOXES[@]}"; do
    SRTOP_CLOUDBOX_REV=$REV SRTOP_ARGS="$GATE_ARGS --refresh-interval-ms 1000" "$CLOUDBOX" deploy --name "$box"
  done
  cmd_install
  if picked "$A"; then
    "$CLOUDBOX" ssh --name "$A" python3 -I /home/srui/rdash/box_helper.py fetch-btop
  fi
  # B may reach A's transfer ports, from B's own address only, on A's tagged group.
  sg=$(get sg_id "$A")
  ip=$(private_ip "$B")
  [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || die "no private address for $B: $ip"
  [ -n "$(aws ec2 describe-security-groups --region "$(get region "$A")" --group-ids "$sg" \
      --filters Name=tag:Project,Values=srui-cloudbox --query 'SecurityGroups[].GroupId' --output text)" ] \
    || die "$sg is not tagged Project=srui-cloudbox; not touched"
  aws ec2 authorize-security-group-ingress --region "$(get region "$A")" --group-id "$sg" \
    --ip-permissions "IpProtocol=tcp,FromPort=${TRANSFER_PORTS%-*},ToPort=${TRANSFER_PORTS#*-},IpRanges=[{CidrIp=$ip/32,Description=srui-rdash-transfer}]" \
    >/dev/null 2>&1 || note "the transfer rule on $sg already exists (or could not be added)"
}

# The helper, as srui, into a directory only srui can enter.
cmd_install() {
  local box
  for box in "${BOXES[@]}"; do
    "$CLOUDBOX" ssh --name "$box" 'umask 077 && mkdir -p rdash/log && cat >rdash/box_helper.py' <"$RDASH_DIR/box_helper.py"
    "$CLOUDBOX" ssh --name "$box" python3 -I /home/srui/rdash/box_helper.py now >/dev/null
  done
}

cmd_env() {
  local out revision host market type az
  out=$(evidence_dir)/environment.txt
  # Values computed before the record is written, so a failed lookup ends the command instead of
  # leaving an empty field (a substitution inside echo's arguments cannot fail the script).
  revision=$(wanted_revision)
  host=$(get host "$A")
  {
    echo "date_utc: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "revision_under_test: $revision"
    echo "srtop_args: $GATE_ARGS --refresh-interval-ms 1000|2000 (per run)"
    for box in "$A" "$B"; do
      echo "--- box $box"
      "$CLOUDBOX" info --name "$box" | sed '/^instance:/d'
      market=$(get market "$box") type=$(get type "$box")
      az=$(get az "$box")
      echo "market: $market type: $type az: $az"
    done
    echo "--- btop on $A"
    "$CLOUDBOX" ssh --name "$A" 'sha256sum rdash/btop | cut -c1-64; rdash/btop --version | head -1'
    echo "--- client"
    echo "mac_model: $(sysctl -n hw.model) cpu: $(sysctl -n machdep.cpu.brand_string) ncpu: $(sysctl -n hw.ncpu) mem_bytes: $(sysctl -n hw.memsize)"
    echo "macos: $(sw_vers -productVersion) ($(sw_vers -buildVersion)) $(uname -m)"
    echo "display: $(system_profiler SPDisplaysDataType 2>/dev/null | grep -E 'Resolution|Refresh|UI Looks' | sed 's/^ *//' | tr '\n' ' ')"
    echo "swift: $(swift --version 2>/dev/null | head -1)"
    echo "client_ssh: $(ssh -V 2>&1)"
    echo "relay: $RELAY sha256 $(shasum -a 256 "$RELAY" | cut -c1-64)"
    echo "baseline_rtt_tcp_connect_ms: $(baseline_rtt "$host")"
  } | sed 's/[[:space:]]*$//' >"$out"
  cat "$out"
}

baseline_rtt() { # HOST: min / median / max TCP connect time to port 22, 15 tries
  python3 -I - "$1" <<'PY'
import socket, statistics, sys, time
times = []
for _ in range(15):
    s = socket.socket()
    s.settimeout(5)  # each try bounded (PR #151 review)
    start = time.perf_counter()
    try:
        s.connect((sys.argv[1], 22))
        times.append((time.perf_counter() - start) * 1000)
    except OSError:
        pass
    finally:
        s.close()
    time.sleep(0.1)
print(f"{min(times):.1f} / {statistics.median(times):.1f} / {max(times):.1f}" if times else "no answer in 15 tries of 5 s")
PY
}

build() {
  cargo build --release --locked --manifest-path "$REPO_ROOT/apps/srtop/demo/Cargo.toml" --bin srtop-demo >&2
  [ -x "$RELAY" ] || die "no srtop-demo at $RELAY"
  swift build --package-path "$REPO_ROOT/client-macos" --build-tests >&2
}

# A's connection details for the native tests, each looked up on its own so a failed lookup
# fails the run instead of passing an empty value (inside one `env` command line it could not).
box_env() { # BOX PREFIX
  local host key known
  host=$(get host "$1") && key=$(get key "$1") && known=$(get known_hosts "$1") || return 1
  [ -n "$host" ] && [ -n "$key" ] && [ -n "$known" ] || { note "box $1 has no host, key or known_hosts"; return 1; }
  printf '%s\n' "PX073G02_${2}HOST=$host" "PX073G02_${2}KEY=$key" "PX073G02_${2}KNOWN_HOSTS=$known"
}

# One native run: PX073G02_* from the arguments, srtop restarted fresh at the run's interval.
# Explicit statuses throughout: in a matrix it runs under `||`, where errexit is off.
cmd_native() {
  local label=$1 dir log status interval=1000 kv ip line
  shift
  dir=$(evidence_dir)/native
  mkdir -p "$dir" || return 1
  local -a env_args=(PX073G02_CLOUDBOX="$CLOUDBOX" PX073G02_BOX="$A" PX073G02_PEER="$B"
                     PX073G02_RELAY="$RELAY" PX073G02_EVIDENCE="$dir" PX073G02_LABEL="$label")
  while IFS= read -r line; do env_args+=("$line"); done < <(box_env "$A" "" || echo FAILED)
  [[ " ${env_args[*]} " != *" FAILED "* ]] || { note "$label: box $A's connection details could not be read"; return 1; }
  ip=$(private_ip "$A") || { note "$label: no private address for $A"; return 1; }
  [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || { note "$label: no private address for $A: $ip"; return 1; }
  env_args+=(PX073G02_PRIVATE_IP="$ip")
  for kv in "$@"; do
    case "$kv" in
      INTERVAL_MS=*) interval=${kv#*=} ;;
      RTT_MS=*|RATE=*|PROFILE=*|TASKS=*|WINDOW=*) ;;
      *) die "unknown run setting $kv" ;;
    esac
    env_args+=("PX073G02_$kv")
  done
  env_args+=(PX073G02_INTERVAL_MS="$interval")
  check_revision "$A" || { note "$label: not run"; return 1; }
  set_args "$A" "$GATE_ARGS --refresh-interval-ms $interval" || { note "$label: srtop could not be restarted with the run's arguments; not run"; return 1; }
  "$CLOUDBOX" status --name "$A" >/dev/null || die "box $A was interrupted; the run would not count"
  log=$dir/$label.log
  note "native run $label: $*"
  set +e
  env "${env_args[@]}" swift test --skip-build --package-path "$REPO_ROOT/client-macos" \
    --filter 'ProcessExplorerDashboardGateTests/dashboardEvaluationTasks' >"$log" 2>&1
  status=$?
  set -e
  grep -E '^PX-073-G02 gate (evidence|measurement|summary)' "$log" >"$dir/$label.evidence.txt" || true
  grep -q "PX-073-G02 gate summary ($label)" "$log" || { note "$label did not reach its summary"; status=1; }
  # A spot interruption makes the run incomplete, whatever the test said.
  "$CLOUDBOX" status --name "$A" >/dev/null || { note "box $A was interrupted during $label; never count it"; status=1; }
  note "native run $label: exit $status; $(grep 'gate summary' "$log" || echo 'no summary')"
  return "$status"
}

# The published run set (verification round 2): at least three runs per condition (section 11.1),
# labelled as in R-Dashboard.md. Since verification round 1 every E4 run lists two owned rows, so
# the e1e4-* runs exercise E4(b)'s selection too; the three e4sel-* runs at 0 ms are kept so the
# set matches the published one. `--list` prints the runs and starts nothing. The fallback runs
# (PROFILE=fallback) are the client launched with --decline-profile io.github.aizlabs.srui.metrics/1
# (PX-073-G05).
matrix_runs() { # MODE: one run per line, LABEL then its settings
  if [ "$1" = quick ]; then
    echo "quick-metrics-0 RTT_MS=0 TASKS=E1,E2,E3,E4"
    echo "quick-fallback-0 RTT_MS=0 PROFILE=fallback TASKS=E1,E2,E3,E4"
    return
  fi
  local rtt rep suffix
  echo "full-metrics-0-long RTT_MS=0 TASKS=E1,E2,E3,E4,E4long"
  for rtt in 0 100 300 600; do
    for rep in 1 2 3; do echo "e1e4-metrics-$rtt-r$rep RTT_MS=$rtt TASKS=E1,E4"; done
  done
  for rep in 1 2 3; do echo "e4sel-metrics-0-r$rep RTT_MS=0 TASKS=E1,E4"; done
  for rep in 2 3; do echo "e2e3-metrics-0-r$rep RTT_MS=0 TASKS=E2,E3"; done
  for rep in 1 2 3; do
    suffix=$([ "$rep" -eq 1 ] || echo "-r$rep")
    echo "full-fallback-0$suffix RTT_MS=0 PROFILE=fallback TASKS=E1,E2,E3,E4"
    echo "full-fallback-300$suffix RTT_MS=300 PROFILE=fallback TASKS=E1,E2,E3,E4"
    echo "full-metrics-0-2s$suffix RTT_MS=0 INTERVAL_MS=2000 TASKS=E1,E2,E3,E4"
    echo "full-metrics-100-compact$suffix RTT_MS=100 WINDOW=compact TASKS=E1,E2,E3,E4"
    echo "e1e4-metrics-100-128k$suffix RTT_MS=100 RATE=131072 TASKS=E1,E4"
  done
}

cmd_matrix() {
  local mode=published list="" failures=0 line
  local -a words
  for arg in "$@"; do
    case "$arg" in
      quick|published) mode=$arg ;;
      --list) list=1 ;;
      *) die "matrix takes [quick|published] [--list]" ;;
    esac
  done
  if [ -n "$list" ]; then
    matrix_runs "$mode"
    return 0
  fi
  # The list arrives on fd 3 and every run's stdin is /dev/null, so no run can consume the list
  # (a run that did would end the matrix early and look like success).
  while IFS= read -r line <&3; do
    read -r -a words <<<"$line"
    cmd_native "${words[@]}" </dev/null || failures=$((failures + 1))
  done 3< <(matrix_runs "$mode")
  note "matrix $mode: $failures run(s) failed"
  [ "$failures" -eq 0 ]
}

# btop's side of section 11.4 under E1's workload (200 sleepers and one busy worker), over SSH
# through the same relay at 0 ms added: the encrypted bytes each way, the terminal stream's
# bytes, and btop's CPU and resident memory over 60 s. Observations, never pass/fail.
cmd_btop() {
  local dir interval host key kh fifo out port start end usage
  dir=$(evidence_dir)/btop
  mkdir -p "$dir"
  host=$(get host "$A")
  key=$(get key "$A")
  kh=$(get known_hosts "$A")
  # The btop deploy fetched (and digest-checked); without it every figure below would be an ssh
  # error's.
  "$CLOUDBOX" ssh --name "$A" 'test -x rdash/btop' || die "no btop on $A: run gate.sh deploy"
  "$CLOUDBOX" ssh --name "$A" python3 -I /home/srui/rdash/box_helper.py stop >/dev/null || true
  for interval in 1000 2000; do
    for rep in 1 2 3; do
      local tag="btop-${interval}ms-r$rep"
      fifo=$dir/.$tag.relay.in out=$dir/$tag.relay.out
      rm -f "$fifo"
      mkfifo "$fifo"
      "$RELAY" tcp-relay --upstream "$host:22" --rtt-ms 0 <"$fifo" >"$out" 2>"$dir/$tag.relay.err" &
      local relay_pid=$!
      CLEAN_PIDS+=("$relay_pid") CLEAN_FILES+=("$fifo")
      exec 7>"$fifo"
      for _ in $(seq 1 50); do grep -q '^ready' "$out" 2>/dev/null && break; sleep 0.1; done
      port=$(sed -n 's/^ready port=\([0-9]*\) .*/\1/p' "$out")
      [ -n "$port" ] || die "the relay did not start"
      "$CLOUDBOX" exec -d -u srui "$A" python3 -I /home/srui/rdash/box_helper.py background 120
      "$CLOUDBOX" exec -d -u srui "$A" python3 -I /home/srui/rdash/box_helper.py busy "rdash-btop-$rep" 110
      sleep 3
      # btop on a fixed 120x40 terminal at the interval, its keyboard a pipe kept open.
      local keys=$dir/.$tag.keys
      rm -f "$keys"
      mkfifo "$keys"
      # ssh's own pid is kept (the pipeline's $! is wc's), so a btop that does not quit on `q`
      # can be ended.
      local ssh_pidfile=$dir/.$tag.ssh.pid
      ( ssh -F /dev/null -tt -p "$port" -i "$key" -o IdentitiesOnly=yes -o "UserKnownHostsFile=$kh" \
        -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes -o UpdateHostKeys=no -o BatchMode=yes \
        -o "HostKeyAlias=$host" -o Ciphers=chacha20-poly1305@openssh.com -o Compression=no -o LogLevel=ERROR \
        srui@127.0.0.1 "stty cols 120 rows 40 && exec env TERM=xterm-256color LANG=C.UTF-8 LC_ALL=C.UTF-8 /home/srui/rdash/btop -u $interval" \
        <"$keys" 2>"$dir/$tag.ssh.err" & echo $! >"$ssh_pidfile"; wait ) | wc -c >"$dir/$tag.tty-bytes" &
      local ssh_pid=$!
      CLEAN_PIDS+=("$ssh_pid") CLEAN_FILES+=("$keys" "$ssh_pidfile")
      # ssh itself too, once it has written its pid (an error before then leaves no ssh).
      for _ in $(seq 1 50); do [ -s "$ssh_pidfile" ] && break; sleep 0.1; done
      [ -s "$ssh_pidfile" ] && CLEAN_PIDS+=("$(cat "$ssh_pidfile")")
      exec 8>"$keys"
      sleep 10
      echo traffic >&7; sleep 0.3; start=$(grep '^traffic' "$out" | tail -1)
      local tty_start
      tty_start=$(date +%s)
      usage=$("$CLOUDBOX" exec -u srui "$A" python3 -I /home/srui/rdash/box_helper.py usage "/home/srui/rdash/log/$tag-usage.json" 60 btop srtop srui-ssh-bridge)
      echo traffic >&7; sleep 0.3; end=$(grep '^traffic' "$out" | tail -1)
      local tty_end
      tty_end=$(date +%s)
      printf 'q' >&8
      exec 8>&-
      # btop quits on `q`; past 20 s its ssh is ended, which ends the pipeline.
      wait_bounded "$(cat "$ssh_pidfile")" 20 "btop's ssh ($tag)"
      wait_bounded "$ssh_pid" 10 "btop's output pipeline ($tag)"
      exec 7>&-
      # The relay ends when its input closes.
      wait_bounded "$relay_pid" 10 "the relay ($tag)"
      rm -f "$fifo" "$keys" "$ssh_pidfile"
      # All ended and reaped: nothing for the exit handler to signal (a pid kept past here could
      # name an unrelated process by then).
      CLEAN_PIDS=() CLEAN_FILES=()
      {
        echo "tag: $tag interval_ms: $interval terminal: 120x40 window_s: $((tty_end - tty_start))"
        echo "relay_at_window_start: $start"
        echo "relay_at_window_end: $end"
        echo "tty_bytes_whole_session: $(tr -d ' ' <"$dir/$tag.tty-bytes")"
        echo "usage: $usage"
      } >"$dir/$tag.txt"
      cat "$dir/$tag.txt"
      "$CLOUDBOX" ssh --name "$A" python3 -I /home/srui/rdash/box_helper.py stop >/dev/null || true
      sleep 5
    done
  done
}

# PX-027's RTT matrix of the SRUI session against the dashboard srtop on A, through the counting
# relay (srtop-demo showcase, now able to address a cloudbox).
cmd_rtt() {
  local dir host key kh
  dir=$(evidence_dir)/rtt
  mkdir -p "$dir/ssh-logs"
  check_revision "$A" || die "box $A is not ready for the gate"
  set_args "$A" "$GATE_ARGS --refresh-interval-ms 1000" || die "srtop on $A could not be given the gate's arguments"
  host=$(get host "$A")
  key=$(get key "$A")
  kh=$(get known_hosts "$A")
  "$RELAY" showcase rtt --docker "$CLOUDBOX" --container "$A" --host "$host" --port 22 \
    --host-key-alias "$host" --key "$key" --known-hosts "$kh" \
    --logs "$dir/ssh-logs" --out "$dir/rtt.md" --interval-ms 1000 --runs 3 --warmup-ms 1000 \
    --duration-ms 5000 --workloads busy --rtts 0,100,300,600
}

cmd_isolation() {
  local dir log status
  dir=$(evidence_dir)/isolation
  mkdir -p "$dir"
  log=$dir/isolation.log
  # Fresh srtops: a session keeps an earlier client's filter and selection.
  local box line
  local -a env_args=()
  for box in "$A" "$B"; do check_revision "$box" || die "box $box is not ready for the gate"; done
  for box in "$A" "$B"; do
    set_args "$box" "$GATE_ARGS --refresh-interval-ms 1000" || die "srtop on $box could not be given the gate's arguments"
  done
  while IFS= read -r line; do env_args+=("$line"); done < <(box_env "$A" "" && box_env "$B" PEER_ || echo FAILED)
  [[ " ${env_args[*]} " != *" FAILED "* ]] || die "the boxes' connection details could not be read"
  set +e
  env PX073G02_CLOUDBOX="$CLOUDBOX" PX073G02_BOX="$A" PX073G02_PEER="$B" "${env_args[@]}" \
    PX073G02_RELAY="$RELAY" PX073G02_EVIDENCE="$dir" PX073G02_LABEL=isolation \
    swift test --skip-build --package-path "$REPO_ROOT/client-macos" \
    --filter 'ProcessExplorerDashboardGateTests/twoHostsKeepSelectionHistoryAndIntentApart' >"$log" 2>&1
  status=$?
  set -e
  grep -E '^PX-073-G02 (gate|isolation)' "$log" >"$dir/isolation.evidence.txt" || true
  grep -q 'PX-073-G02 isolation summary' "$log" || status=1
  note "isolation: exit $status"
  return "$status"
}

cmd_session() {
  exec "$RDASH_DIR/checklist-session.sh"
}

cmd_audit() {
  local dir files=() listing
  # An audit of a new, empty default directory would pass having read nothing.
  [ -n "${SRUI_RDASH_EVIDENCE_DIR:-}" ] || die "audit reads SRUI_RDASH_EVIDENCE_DIR; set it to the evidence to audit"
  EVIDENCE=$SRUI_RDASH_EVIDENCE_DIR
  dir=$(evidence_dir)
  listing=$(find "$dir" -type f ! -name '.*' | sort) || die "could not list $dir"
  while IFS= read -r file; do [ -z "$file" ] || files+=("$file"); done <<<"$listing"
  [ ${#files[@]} -gt 0 ] || die "no evidence files under $dir"
  "$REPO_ROOT/apps/srtop/r1/privacy-audit.sh" "${files[@]}"
}

# Ends both boxes (or the ones named) and proves it: every describe-* filtered on the project
# tag, in the region.
cmd_down() {
  local box status=0 region=$SRTOP_CLOUDBOX_REGION
  for box in "${BOXES[@]}"; do
    if [ -d "${SRTOP_CLOUDBOX_STATE:-$HOME/.codex/srtop-cloudbox}/$box" ]; then
      region=$(get region "$box" 2>/dev/null || echo "$region")
      "$CLOUDBOX" down --name "$box" || status=1
    fi
  done
  SRTOP_CLOUDBOX_REGION=$region "$CLOUDBOX" sweep || status=1
  local filter=Name=tag:Project,Values=srui-cloudbox found
  echo "--- tagged Project=srui-cloudbox in $region after down and sweep"
  # Each lookup's failure is said, and fails the command: an empty answer from a failed call must
  # never read as "nothing left" (PR #151 review).
  tagged() { # LABEL AWS-ARGS...
    local label=$1
    shift
    if found=$(aws "$@" --region "$region" --output text); then
      echo "$label: $(printf '%s' "$found" | tr '\n' ' ')"
    else
      echo "$label: LOOKUP FAILED (not proven empty)"
      status=1
    fi
  }
  # shellcheck disable=SC2016 # a JMESPath literal, not a shell expansion
  tagged "instances (not terminated)" ec2 describe-instances --filters "$filter" \
    Name=instance-state-name,Values=pending,running,stopping,stopped,shutting-down \
    --query 'Reservations[].Instances[].[InstanceId,Tags[?Key==`Name`]|[0].Value]'
  tagged "security groups" ec2 describe-security-groups --filters "$filter" --query 'SecurityGroups[].GroupId'
  tagged "key pairs" ec2 describe-key-pairs --filters "$filter" --query 'KeyPairs[].KeyName'
  tagged "volumes" ec2 describe-volumes --filters "$filter" --query 'Volumes[].VolumeId'
  tagged "spot requests (open/active)" ec2 describe-spot-instance-requests --filters "$filter" \
    Name=state,Values=open,active --query 'SpotInstanceRequests[].SpotInstanceRequestId'
  return "$status"
}

command=${1:-}
[ $# -gt 0 ] && shift
# The evidence root is made here, in this shell, before any command that writes evidence; the
# boxes are locked before any command that changes or uses them. `down` is never locked (it is
# the way out), `session` locks in the session script itself.
case "$command" in
  env|native|btop|rtt|isolation) init_evidence ;;
  matrix) case " $* " in *" --list "*) ;; *) init_evidence ;; esac ;;
esac
case "$command" in
  up|deploy|install|configure|down) pick_boxes "$@" ;;
esac
case "$command" in
  up|deploy|install|configure) lock_boxes "${BOXES[@]}" ;;
  native|isolation) lock_boxes "$A" "$B" ;;
  btop|rtt) lock_boxes "$A" ;;
  matrix) case " $* " in *" --list "*) ;; *) lock_boxes "$A" "$B" ;; esac ;;
esac
case "$command" in
  up) cmd_up ;;
  deploy) cmd_deploy ;;
  install) cmd_install ;;
  configure) cmd_configure ;;
  unlock) [ $# -ge 1 ] || die "unlock needs the boxes whose locks to remove"; mkdir -p "$STATE_ROOT"; rdash_unlock_stale "$@" ;;
  env) cmd_env ;;
  build) build ;;
  native) [ $# -ge 1 ] || die "native needs a LABEL"; cmd_native "$@" ;;
  matrix) cmd_matrix "$@" ;;
  btop) cmd_btop ;;
  rtt) cmd_rtt ;;
  isolation) cmd_isolation ;;
  session) cmd_session ;;
  audit) cmd_audit ;;
  down) cmd_down ;;
  *) sed -n '2,43p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
