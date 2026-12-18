#!/usr/bin/env bash
# Offline tests of cloudbox.sh's teardown rule: local state and keys are removed only after AWS
# positively confirms the box is gone, never because AWS could not be asked. A PATH shim stands in
# for `aws`, so no AWS account, credential or network is involved.
#
#   apps/srtop/cloudbox/selftest.sh [CLOUDBOX_SH]    exit 0 when every case passes
#
# Cases, each against a fresh fake state directory holding box `x` (instance record, private key,
# known_hosts):
#   fail       every aws call fails (expired credentials)  -> down, sweep and status exit non-zero,
#                                                             state and key byte-identical, no
#                                                             terminate/delete/cancel call made
#   terminate  the instance is running, terminate fails    -> down exits non-zero, state intact,
#                                                             no delete call made
#   sgfail     instance gone, SG lookup fails              -> down and sweep exit non-zero, state intact
#   notfound   the API answers NotFound for the instance    -> down exits 0 and removes the state
#              and SG, the key pair list is empty             (the positive control)
#   regional   box x lives in us-west-2, where it runs;     -> sweep from us-east-1 keeps x; down
#              us-east-1 answers NotFound for everything      talks to us-west-2 only, terminates,
#                                                             then removes the state
set -euo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
CLOUDBOX=${1:-$HERE/cloudbox.sh}
WORK=$(mktemp -d "${TMPDIR:-/tmp}/cloudbox-selftest.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/bin"

# The shim: SHIM_MODE picks the behavior; every call is appended to SHIM_LOG.
cat >"$WORK/bin/aws" <<'SHIM'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$SHIM_LOG"
args=" $* "
notfound() { echo "An error occurred ($1) when calling the $2 operation: not found" >&2; exit 254; }
case "$SHIM_MODE" in
  fail)
    echo 'Unable to locate credentials. You can configure credentials by running "aws configure".' >&2
    exit 255 ;;
  terminate)
    case "$args" in
      *" describe-instances "*"--instance-ids"*) echo running ;;
      *" terminate-instances "*) echo 'An error occurred (RequestExpired) when calling the TerminateInstances operation: Request has expired.' >&2; exit 254 ;;
      *) echo 'An error occurred (RequestExpired) when calling the operation: Request has expired.' >&2; exit 254 ;;
    esac ;;
  sgfail)
    case "$args" in
      *" describe-instances "*"--instance-ids"*) notfound InvalidInstanceID.NotFound DescribeInstances ;;
      *" describe-spot-instance-requests "*|*" describe-key-pairs "*) exit 0 ;;
      *" describe-instances "*) exit 0 ;;
      *" describe-security-groups "*) echo 'Could not connect to the endpoint URL: "https://ec2.us-east-1.amazonaws.com/"' >&2; exit 255 ;;
      *) exit 0 ;;
    esac ;;
  regional)
    case "$args" in
      *" --region us-west-2 "*)
        case "$args" in
          *" describe-instances "*"--instance-ids"*) if [ -e "$SHIM_LOG.terminated" ]; then echo terminated; else echo running; fi ;;
          *" terminate-instances "*) touch "$SHIM_LOG.terminated"; echo shutting-down ;;
          *" describe-security-groups "*"--group-ids"*) notfound InvalidGroup.NotFound DescribeSecurityGroups ;;
        esac ;;
      *" describe-instances "*"--instance-ids"*) notfound InvalidInstanceID.NotFound DescribeInstances ;;
      *" describe-security-groups "*"--group-ids"*) notfound InvalidGroup.NotFound DescribeSecurityGroups ;;
    esac
    exit 0 ;;
  notfound)
    case "$args" in
      *" describe-instances "*"--instance-ids"*) notfound InvalidInstanceID.NotFound DescribeInstances ;;
      *" describe-security-groups "*"--group-ids"*) notfound InvalidGroup.NotFound DescribeSecurityGroups ;;
      *" describe-"*) exit 0 ;;
      *) exit 0 ;;
    esac ;;
esac
exit 0
SHIM
chmod 755 "$WORK/bin/aws"

pass=0 fail=0
ok() { echo "PASS $*"; pass=$((pass + 1)); }
bad() { echo "FAIL $*"; fail=$((fail + 1)); }

# A fresh state root with box x; prints its digest (every file's name and content).
fresh_state() { # ROOT [REGION]
  local dir=$1/x region=${2:-us-east-1}
  rm -rf "$1" "$WORK/log.terminated"
  mkdir -p "$dir"
  chmod 700 "$1" "$dir"
  printf '%s\n' name=x "region=$region" instance_id=i-0123456789abcdef0 sg_id=sg-0123456789abcdef0 \
    key_name=srui-cloudbox-x-deadbeef host=203.0.113.10 market=spot >"$dir/instance"
  printf 'not a real key, a placeholder for the selftest\n' >"$dir/id_ed25519"
  printf '203.0.113.10 ssh-ed25519 AAAAplaceholder\n' >"$dir/known_hosts"
}
digest() { (cd "$1" && find . -type f | sort | while read -r f; do printf '%s ' "$f"; cksum <"$f"; done); }

run() { # MODE SUBCOMMAND... ; sets RC, OUT
  local mode=$1
  shift
  : >"$WORK/log"
  RC=0
  OUT=$(PATH="$WORK/bin:$PATH" SHIM_MODE=$mode SHIM_LOG="$WORK/log" SRTOP_CLOUDBOX_STATE="$WORK/state" \
    TMPDIR="$WORK" "$CLOUDBOX" "$@" 2>&1) || RC=$?
}
deletions() { grep -Ec ' (delete-security-group|delete-key-pair|cancel-spot-instance-requests) ' "$WORK/log" || true; }
terminations() { grep -c ' terminate-instances ' "$WORK/log" || true; }

expect_kept() { # LABEL MODE SUBCOMMAND...
  local label=$1 before after
  shift
  fresh_state "$WORK/state"
  before=$(digest "$WORK/state")
  run "$@"
  after=$( [ -d "$WORK/state" ] && digest "$WORK/state" || echo gone)
  if [ "$RC" -eq 0 ]; then bad "$label: exit 0, expected non-zero"; else ok "$label: exit $RC"; fi
  if [ "$before" = "$after" ]; then ok "$label: state and key byte-identical"; else bad "$label: local state changed"; fi
  if [ "$(deletions)" -eq 0 ]; then ok "$label: no delete/cancel call"; else bad "$label: $(deletions) delete/cancel call(s)"; fi
  # Only the terminate case may reach terminate-instances (and it fails there).
  if [ "$1" = terminate ] || [ "$(terminations)" -eq 0 ]; then ok "$label: terminate calls as expected ($(terminations))"; else bad "$label: $(terminations) terminate call(s)"; fi
  printf '%s\n' "$OUT" | sed 's/^/    | /'
}

expect_kept "down, AWS unreachable" fail down --name x
expect_kept "sweep, AWS unreachable" fail sweep
expect_kept "sweep --all, AWS unreachable" fail sweep --all
expect_kept "status, AWS unreachable" fail status --name x
expect_kept "down, terminate fails" terminate down --name x
expect_kept "down, SG lookup fails" sgfail down --name x
expect_kept "sweep, SG lookup fails" sgfail sweep

# Positive control: AWS answers that the instance and SG do not exist; the state goes.
fresh_state "$WORK/state"
run notfound down --name x
if [ "$RC" -eq 0 ] && [ ! -e "$WORK/state/x" ]; then ok "down, AWS confirms gone: exit 0, state removed"; else bad "down, AWS confirms gone: exit $RC, state $( [ -e "$WORK/state/x" ] && echo kept || echo removed)"; fi
printf '%s\n' "$OUT" | sed 's/^/    | /'
fresh_state "$WORK/state"
run notfound sweep
if [ "$RC" -eq 0 ] && [ ! -e "$WORK/state/x" ]; then ok "sweep, AWS confirms gone: exit 0, state removed"; else bad "sweep, AWS confirms gone: exit $RC"; fi
printf '%s\n' "$OUT" | sed 's/^/    | /'

# A box in another region: sweep (default us-east-1) must keep it; down must use its region.
fresh_state "$WORK/state" us-west-2
before=$(digest "$WORK/state")
run regional sweep
after=$(digest "$WORK/state")
if [ "$before" = "$after" ] && [ "$(deletions)" -eq 0 ] && [ "$(terminations)" -eq 0 ]; then
  ok "sweep from us-east-1 keeps the us-west-2 box (exit $RC)"
else
  bad "sweep from us-east-1 touched the us-west-2 box (exit $RC)"
fi
printf '%s\n' "$OUT" | sed 's/^/    | /'
fresh_state "$WORK/state" us-west-2
run regional down --name x
if [ "$RC" -eq 0 ] && [ ! -e "$WORK/state/x" ] && [ "$(terminations)" -eq 1 ] \
  && ! grep -q -- '--region us-east-1 ' "$WORK/log"; then
  ok "down uses the box's region: terminated in us-west-2, no us-east-1 call, state removed"
else
  bad "down with a us-west-2 box: exit $RC, terminations $(terminations), us-east-1 calls $(grep -c -- '--region us-east-1 ' "$WORK/log" || true)"
fi
printf '%s\n' "$OUT" | sed 's/^/    | /'

echo "selftest: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
