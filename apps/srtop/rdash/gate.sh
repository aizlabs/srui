#!/usr/bin/env bash
# PX-073-G02: the R-Dashboard release gate's harness (dashboard.md section 11) on two EC2
# cloudboxes (apps/srtop/cloudbox): box A is the section 11.1 "named VM" both tools run on, box B
# the second host (two-host isolation) and the peer the `net` workload comes from.
#
#   gate.sh up                      launch A and B (cloudbox.sh up; spot unless SRTOP_CLOUDBOX_MARKET)
#   gate.sh deploy                  deploy $SRTOP_RDASH_REV to both with the gate's srtop arguments,
#                                   install box_helper.py, fetch the pinned btop into A (its digest
#                                   checked against dashboard.md section 2), and let B reach A on
#                                   the transfer ports (A's tagged security group, B's /32 only)
#   gate.sh install                 copy box_helper.py to both boxes again (after a change)
#   gate.sh env                     the environment record (versions, hardware, RTT) on stdout
#   gate.sh native LABEL [K=V...]   one native run of ProcessExplorerDashboardGateTests; K=V set
#                                   PX073G02_* (RTT_MS, RATE, PROFILE, INTERVAL_MS, TASKS, WINDOW)
#   gate.sh matrix [quick] [--list] the published run set, 33 runs (about 3.5 hours; quick: one run
#                                   of each profile; --list prints the runs and starts nothing)
#   gate.sh btop                    btop's side: encrypted SSH bytes, its terminal stream and its
#                                   CPU and memory under E1's workload, at 1 s and 2 s
#   gate.sh rtt                     PX-027's payload-versus-transport RTT matrix of the session
#   gate.sh isolation               two windows, two hosts: nothing crosses (native)
#   gate.sh session                 the person's keyboard and VoiceOver session (CHECKLIST.md)
#   gate.sh audit                   privacy-audit every evidence file
#   gate.sh down                    `cloudbox.sh down` both, `sweep`, and the describe-* proof
#
# Evidence: $SRUI_RDASH_EVIDENCE_DIR (default a new directory under ${TMPDIR:-/tmp}). Each box's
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

evidence_dir() {
  if [ -z "$EVIDENCE" ]; then
    EVIDENCE=$(mktemp -d "${TMPDIR:-/tmp}/srui-rdash.XXXXXX")
  fi
  mkdir -p "$EVIDENCE"
  echo "$EVIDENCE"
}

get() { "$CLOUDBOX" get "$1" --name "$2"; }

# The tagged instance's private address, read through the EC2 API with the project tag filter.
private_ip() {
  aws ec2 describe-instances --region "$(get region "$1")" --instance-ids "$(get instance_id "$1")" \
    --filters Name=tag:Project,Values=srui-cloudbox --query 'Reservations[].Instances[].PrivateIpAddress' --output text
}

set_args() { # BOX ARGS: srtop's recorded arguments, then a fresh srtop with them
  "$CLOUDBOX" exec "$1" sh -c 'printf "%s\n" "$1" >/etc/srui-cloudbox/srtop-args' sh "$2"
  "$CLOUDBOX" restart-srtop --name "$1" >/dev/null
}

cmd_up() {
  local box
  for box in "$A" "$B"; do
    SRTOP_CLOUDBOX_TTL_MIN=${SRTOP_CLOUDBOX_TTL_MIN:-480} "$CLOUDBOX" up --name "$box"
  done
}

cmd_deploy() {
  local box sg ip
  for box in "$A" "$B"; do
    SRTOP_CLOUDBOX_REV=$REV SRTOP_ARGS="$GATE_ARGS --refresh-interval-ms 1000" "$CLOUDBOX" deploy --name "$box"
  done
  cmd_install
  "$CLOUDBOX" ssh --name "$A" python3 -I /home/srui/rdash/box_helper.py fetch-btop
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
  for box in "$A" "$B"; do
    "$CLOUDBOX" ssh --name "$box" 'umask 077 && mkdir -p rdash/log && cat >rdash/box_helper.py' <"$RDASH_DIR/box_helper.py"
    "$CLOUDBOX" ssh --name "$box" python3 -I /home/srui/rdash/box_helper.py now >/dev/null
  done
}

cmd_env() {
  local out
  out=$(evidence_dir)/environment.txt
  {
    echo "date_utc: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "revision_under_test: $(git -C "$REPO_ROOT" rev-parse "$REV")"
    echo "srtop_args: $GATE_ARGS --refresh-interval-ms 1000|2000 (per run)"
    for box in "$A" "$B"; do
      echo "--- box $box"
      "$CLOUDBOX" info --name "$box" | grep -v '^instance:' || true
      echo "market: $(get market "$box") type: $(get type "$box") az: $(get az "$box")"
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
    echo "baseline_rtt_tcp_connect_ms: $(baseline_rtt "$(get host "$A")")"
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

# One native run: PX073G02_* from the arguments, srtop restarted fresh at the run's interval.
cmd_native() {
  local label=$1 dir log status interval=1000 kv
  shift
  dir=$(evidence_dir)/native
  mkdir -p "$dir"
  local -a env_args=(
    PX073G02_CLOUDBOX="$CLOUDBOX" PX073G02_BOX="$A" PX073G02_PEER="$B"
    PX073G02_HOST="$(get host "$A")" PX073G02_KEY="$(get key "$A")" PX073G02_KNOWN_HOSTS="$(get known_hosts "$A")"
    PX073G02_PRIVATE_IP="$(private_ip "$A")" PX073G02_RELAY="$RELAY" PX073G02_EVIDENCE="$dir" PX073G02_LABEL="$label"
  )
  for kv in "$@"; do
    case "$kv" in
      INTERVAL_MS=*) interval=${kv#*=} ;;
      RTT_MS=*|RATE=*|PROFILE=*|TASKS=*|WINDOW=*) ;;
      *) die "unknown run setting $kv" ;;
    esac
    env_args+=("PX073G02_$kv")
  done
  env_args+=(PX073G02_INTERVAL_MS="$interval")
  set_args "$A" "$GATE_ARGS --refresh-interval-ms $interval"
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
# set matches the published one. `--list` prints the runs and starts nothing.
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
  host=$(get host "$A") key=$(get key "$A") kh=$(get known_hosts "$A")
  "$CLOUDBOX" ssh --name "$A" python3 -I /home/srui/rdash/box_helper.py stop >/dev/null || true
  for interval in 1000 2000; do
    for rep in 1 2 3; do
      local tag="btop-${interval}ms-r$rep"
      fifo=$dir/.$tag.relay.in out=$dir/$tag.relay.out
      rm -f "$fifo"
      mkfifo "$fifo"
      "$RELAY" tcp-relay --upstream "$host:22" --rtt-ms 0 <"$fifo" >"$out" 2>"$dir/$tag.relay.err" &
      local relay_pid=$!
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
  local dir
  dir=$(evidence_dir)/rtt
  mkdir -p "$dir/ssh-logs"
  set_args "$A" "$GATE_ARGS --refresh-interval-ms 1000"
  "$RELAY" showcase rtt --docker "$CLOUDBOX" --container "$A" --host "$(get host "$A")" --port 22 \
    --host-key-alias "$(get host "$A")" --key "$(get key "$A")" --known-hosts "$(get known_hosts "$A")" \
    --logs "$dir/ssh-logs" --out "$dir/rtt.md" --interval-ms 1000 --runs 3 --warmup-ms 1000 \
    --duration-ms 5000 --workloads busy --rtts 0,100,300,600
}

cmd_isolation() {
  local dir log status
  dir=$(evidence_dir)/isolation
  mkdir -p "$dir"
  log=$dir/isolation.log
  # Fresh srtops: a session keeps an earlier client's filter and selection.
  set_args "$A" "$GATE_ARGS --refresh-interval-ms 1000"
  set_args "$B" "$GATE_ARGS --refresh-interval-ms 1000"
  set +e
  env PX073G02_CLOUDBOX="$CLOUDBOX" PX073G02_BOX="$A" PX073G02_PEER="$B" \
    PX073G02_HOST="$(get host "$A")" PX073G02_KEY="$(get key "$A")" PX073G02_KNOWN_HOSTS="$(get known_hosts "$A")" \
    PX073G02_PEER_HOST="$(get host "$B")" PX073G02_PEER_KEY="$(get key "$B")" PX073G02_PEER_KNOWN_HOSTS="$(get known_hosts "$B")" \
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
  local dir files=()
  dir=$(evidence_dir)
  while IFS= read -r file; do files+=("$file"); done < <(find "$dir" -type f ! -name '.*' | sort)
  "$REPO_ROOT/apps/srtop/r1/privacy-audit.sh" "${files[@]}"
}

# Ends both boxes and proves it: every describe-* filtered on the project tag, in the region.
cmd_down() {
  local box status=0 region=$SRTOP_CLOUDBOX_REGION
  for box in "$A" "$B"; do
    if [ -d "${SRTOP_CLOUDBOX_STATE:-$HOME/.codex/srtop-cloudbox}/$box" ]; then
      region=$(get region "$box" 2>/dev/null || echo "$region")
      "$CLOUDBOX" down --name "$box" || status=1
    fi
  done
  SRTOP_CLOUDBOX_REGION=$region "$CLOUDBOX" sweep || status=1
  local filter=Name=tag:Project,Values=srui-cloudbox
  echo "--- tagged Project=srui-cloudbox in $region after down and sweep"
  # shellcheck disable=SC2016 # a JMESPath literal, not a shell expansion
  echo "instances (not terminated): $(aws ec2 describe-instances --region "$region" --filters "$filter" \
    Name=instance-state-name,Values=pending,running,stopping,stopped,shutting-down \
    --query 'Reservations[].Instances[].[InstanceId,Tags[?Key==`Name`]|[0].Value]' --output text | tr '\n' ' ')"
  echo "security groups: $(aws ec2 describe-security-groups --region "$region" --filters "$filter" --query 'SecurityGroups[].GroupId' --output text)"
  echo "key pairs: $(aws ec2 describe-key-pairs --region "$region" --filters "$filter" --query 'KeyPairs[].KeyName' --output text)"
  echo "volumes: $(aws ec2 describe-volumes --region "$region" --filters "$filter" --query 'Volumes[].VolumeId' --output text)"
  echo "spot requests (open/active): $(aws ec2 describe-spot-instance-requests --region "$region" --filters "$filter" \
    Name=state,Values=open,active --query 'SpotInstanceRequests[].SpotInstanceRequestId' --output text)"
  return "$status"
}

command=${1:-}
[ $# -gt 0 ] && shift
case "$command" in
  up) cmd_up ;;
  deploy) cmd_deploy ;;
  install) cmd_install ;;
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
  *) sed -n '2,27p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
