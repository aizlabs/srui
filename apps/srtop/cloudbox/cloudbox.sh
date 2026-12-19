#!/usr/bin/env bash
# The EC2 counterpart of apps/srtop/devbox/devbox.sh: a throwaway Debian 12 VM that runs srtop
# against a real kernel's /proc and serves it through the ordinary srui-ssh-bridge subsystem, with
# the same SSH-coordinate contract as the devbox (host, port 22, user srui, identity, known_hosts).
#
#   cloudbox.sh up [--name N]          launch box N (spot by default), wait until it is reachable
#   cloudbox.sh deploy [--name N]      git archive $SRTOP_CLOUDBOX_REV, build --locked on the box,
#                                      install, (re)start srtop as srui   (alias: build)
#   cloudbox.sh env [--name N]         the box's coordinates as SRTOP_R0_* exports
#   cloudbox.sh get FIELD [--name N]   one coordinate or state value, raw (host, key, ...)
#   cloudbox.sh status [--name N]      instance state, market, spot interruption, srtop
#   cloudbox.sh info [--name N]        the environment record: type, AMI, kernel, CPUs, memory, price
#   cloudbox.sh ssh [--name N] [CMD]   a shell (or CMD) as srui
#   cloudbox.sh spawn [--name N] SECONDS [COUNT]    sleepers inside the box
#   cloudbox.sh workers [--name N] SECONDS          PX-025's bounded workers, as devbox.sh workers
#   cloudbox.sh restart-srtop [--name N]            stop srtop and start a new one on the same socket
#   cloudbox.sh client [--name N]      build and launch the macOS client at the box
#   cloudbox.sh exec [-d] [-u USER] N CMD...        docker-exec-compatible: what SRTOP_R0_DOCKER calls
#   cloudbox.sh logs N                 the box's sshd journal (what `docker logs` is for the devbox)
#   cloudbox.sh down [--name N]        terminate the instance, delete its SG, key pair and local state
#   cloudbox.sh sweep [--all]          remove Project=srui-cloudbox resources past ExpiresAt (or all),
#                                      orphan SGs and key pairs, and stale local state
#   cloudbox.sh list                   every Project=srui-cloudbox instance in the region
#
# State (keypair, known_hosts, instance record) lives outside every checkout, in
# $SRTOP_CLOUDBOX_STATE/<name>. Only resources tagged Project=srui-cloudbox are ever modified.
set -euo pipefail

CLOUDBOX_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd "$CLOUDBOX_DIR/../../.." && pwd)
SELF="$CLOUDBOX_DIR/cloudbox.sh"

STATE_ROOT=${SRTOP_CLOUDBOX_STATE:-$HOME/.codex/srtop-cloudbox}
REGION=${SRTOP_CLOUDBOX_REGION:-us-east-1}
INSTANCE_TYPE=${SRTOP_CLOUDBOX_TYPE:-c7i.xlarge}
AMI_PARAM=${SRTOP_CLOUDBOX_AMI_PARAM:-/aws/service/debian/release/12/latest/amd64}
MARKET=${SRTOP_CLOUDBOX_MARKET:-spot}
TTL_MIN=${SRTOP_CLOUDBOX_TTL_MIN:-180}
VOLUME_GB=${SRTOP_CLOUDBOX_VOLUME_GB:-20}
REV=${SRTOP_CLOUDBOX_REV:-HEAD}
SRTOP_ARGS=${SRTOP_ARGS:---live-source --refresh-interval-ms 1000}
PROJECT=srui-cloudbox
ADMIN="admin"          # the Debian AMI's provisioning account (sudo); srtop never runs as it
SOCKET=/home/srui/run/srtop.sock
export AWS_PAGER=""

die() { echo "cloudbox: $*" >&2; exit 1; }
note() { echo "cloudbox: $*" >&2; }

case "$MARKET" in spot|on-demand) ;; *) die "SRTOP_CLOUDBOX_MARKET is spot or on-demand, not $MARKET" ;; esac
case "$TTL_MIN" in ''|*[!0-9]*) die "SRTOP_CLOUDBOX_TTL_MIN is whole minutes" ;; esac
[ "$TTL_MIN" -ge 15 ] && [ "$TTL_MIN" -le 720 ] || die "SRTOP_CLOUDBOX_TTL_MIN must be 15..720"
case "$VOLUME_GB" in ''|*[!0-9]*) die "SRTOP_CLOUDBOX_VOLUME_GB is whole GiB" ;; esac
case "$SRTOP_ARGS" in *[!A-Za-z0-9\ ._=,-]*) die "SRTOP_ARGS holds characters other than [A-Za-z0-9 ._=,-]" ;; esac

# aws with the region pinned and its error output masked: no account ID or ARN reaches a log.
awsc() {
  local err rc=0
  err=$(mktemp "${TMPDIR:-/tmp}/cloudbox-aws.XXXXXX")
  aws --region "$REGION" --no-cli-pager "$@" 2>"$err" || rc=$?
  [ -s "$err" ] && mask <"$err" >&2
  rm -f "$err"
  return "$rc"
}
mask() { sed -E 's/arn:aws[A-Za-z0-9:/._+=,@-]*/<arn>/g; s/[0-9]{12}/<account>/g'; }

# Teardown distinguishes "AWS says it is not there" from "AWS could not be asked": only the first
# may ever lead to deleting local state or keys. aws_try runs one call, stdout passed through, and
# returns 0 on success, 3 on the API's own NotFound codes, 1 on anything else (expired credentials,
# no network, throttling, a denied call); the masked error text is left in AWS_ERR.
AWS_ERR=""
aws_try() {
  local err rc=0
  err=$(mktemp "${TMPDIR:-/tmp}/cloudbox-aws.XXXXXX")
  aws --region "$REGION" --no-cli-pager "$@" 2>"$err" || rc=$?
  AWS_ERR=$(mask <"$err")
  rm -f "$err"
  [ "$rc" -ne 0 ] || return 0
  case "$AWS_ERR" in
    *'(InvalidInstanceID.NotFound)'*|*'(InvalidGroup.NotFound)'*|*'(InvalidKeyPair.NotFound)'*|*'(InvalidSpotInstanceRequestID.NotFound)'*) return 3 ;;
  esac
  return 1
}
# A read-only lookup: prints the result ("None" and NotFound as nothing) and returns 0, or prints
# the error and returns 1 when the lookup itself failed. Callers treat 1 as "unknown", never "gone".
lookup() {
  local outf out rc=0
  outf=$(mktemp "${TMPDIR:-/tmp}/cloudbox-out.XXXXXX")
  aws_try "$@" >"$outf" || rc=$?
  out=$(cat "$outf")
  rm -f "$outf"
  case "$rc" in
    0) ;;
    3) out="" ;;
    *) printf 'cloudbox: AWS lookup failed: %s\n' "${AWS_ERR:-aws exited $rc}" >&2; return 1 ;;
  esac
  [ "$out" != None ] || out=""
  [ -z "$out" ] || printf '%s\n' "$out"
}
# Prints the state of the tagged instance ID (nothing if AWS has no tagged instance by that ID).
tagged_instance_state() {
  lookup ec2 describe-instances --instance-ids "$1" --filters "Name=tag:Project,Values=$PROJECT" \
    --query 'Reservations[].Instances[].State.Name' --output text
}

valid_name() { case "$1" in ''|-*|*[!a-z0-9-]*) return 1 ;; esac; [ "${#1}" -le 24 ]; }

# --- per-box state: KEY=VALUE lines, read with a parser, never sourced ---------------------------
box_dir() { echo "$STATE_ROOT/$NAME"; }
state_get() { # FIELD -> value or empty
  local file line
  file="$(box_dir)/instance"
  [ -f "$file" ] || return 0
  while IFS= read -r line; do
    case "$line" in "$1="*) printf '%s\n' "${line#*=}"; return 0 ;; esac
  done <"$file"
}
state_set() { # FIELD VALUE
  local file tmp
  file="$(box_dir)/instance"
  tmp="$file.tmp"
  touch "$file"
  grep -v "^$1=" "$file" >"$tmp" || true
  printf '%s=%s\n' "$1" "$2" >>"$tmp"
  mv "$tmp" "$file"
}
KEY() { echo "$(box_dir)/id_ed25519"; }
KNOWN_HOSTS() { echo "$(box_dir)/known_hosts"; }

# Every command about an existing box talks to the region the box was created in, whatever
# SRTOP_CLOUDBOX_REGION says now: a NotFound from the wrong region must never read as "gone".
use_box_region() {
  local saved
  saved=$(state_get region)
  [ -n "$saved" ] || return 0
  [[ "$saved" =~ ^[a-z]{2}(-[a-z]+)+-[0-9]+$ ]] || die "box $NAME records an invalid region: $saved"
  [ "$saved" = "$REGION" ] || note "box $NAME lives in $saved; using that region"
  REGION=$saved
}

require_host() {
  HOST=$(state_get host)
  [[ "$HOST" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || die "box $NAME has no address; run: cloudbox.sh up --name $NAME"
  [ -s "$(KNOWN_HOSTS)" ] || die "box $NAME has no known_hosts"
}

ssh_opts() {
  printf '%s\n' -F /dev/null -i "$(KEY)" -o IdentitiesOnly=yes -o "UserKnownHostsFile=$(KNOWN_HOSTS)" \
    -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes -o UpdateHostKeys=no \
    -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o LogLevel=ERROR
}
# ssh as USER to the box; remaining arguments are one remote command line, already quoted.
box_ssh() {
  local user=$1 opts=() o
  shift
  while IFS= read -r o; do opts+=("$o"); done < <(ssh_opts)
  # shellcheck disable=SC2029 # the remote command line is built with quote_words on purpose
  ssh "${opts[@]}" "$user@$HOST" "$@"
}
# Every word shell-quoted for the remote bash: no remote eval of an unquoted value.
quote_words() { local out="" w; for w in "$@"; do out+="$(printf '%q' "$w") "; done; printf '%s' "$out"; }
# Runs the bash script on stdin as root on the box, with ARGS as its positional parameters.
root_script() { box_ssh "$ADMIN" "sudo -n bash -s -- $(quote_words "$@")"; }

parse_name() { # sets NAME and REST from [--name N] ARGS...
  NAME=${SRTOP_CLOUDBOX_NAME:-default}
  REST=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --name) [ $# -ge 2 ] || die "--name needs a value"; NAME=$2; shift 2 ;;
      --name=*) NAME=${1#--name=}; shift ;;
      *) REST+=("$1"); shift ;;
    esac
  done
  valid_name "$NAME" || die "box names are 1-24 of [a-z0-9-]: $NAME"
}

# --- up -----------------------------------------------------------------------------------------
user_data() { # PUBKEY TTL
  cat <<EOF
#!/bin/bash
# srui-cloudbox first boot (root). Hard TTL first, so a box that fails later still ends itself.
set -euo pipefail
shutdown -h +$2 'srui-cloudbox TTL reached; the instance terminates on shutdown'
mkdir -p /var/lib/srui-cloudbox /etc/srui-cloudbox
echo "SRUI-CLOUDBOX-HOSTKEY \$(cut -d' ' -f1,2 /etc/ssh/ssh_host_ed25519_key.pub)" | tee /dev/console
useradd -m -s /bin/bash srui
usermod -p '*' srui
install -d -m 700 -o srui -g srui /home/srui/.ssh /home/srui/run
printf '%s\n' '$1' >/home/srui/.ssh/authorized_keys
chown srui:srui /home/srui/.ssh/authorized_keys
chmod 600 /home/srui/.ssh/authorized_keys
cat >/etc/ssh/sshd_config.d/10-srui-cloudbox.conf <<'CONF'
# srui-cloudbox: public keys only; admin provisions, srui runs srtop and its one subsystem.
PermitRootLogin no
PasswordAuthentication no
KbdInteractiveAuthentication no
PubkeyAuthentication yes
AllowUsers $ADMIN srui
X11Forwarding no
AllowTcpForwarding no
AllowAgentForwarding no
Subsystem srui /usr/local/bin/srui-ssh-bridge --socket $SOCKET
CONF
sshd -t
systemctl reload ssh
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -y -q --no-install-recommends build-essential pkg-config curl ca-certificates procps htop=3.2.2-2
touch /var/lib/srui-cloudbox/ready
echo 'SRUI-CLOUDBOX-READY' | tee /dev/console
EOF
}

# Prints "SUBNET AZ" for each default-for-AZ subnet of the default VPC whose AZ offers the type.
candidate_subnets() {
  local vpc azs
  vpc=$(awsc ec2 describe-vpcs --filters Name=is-default,Values=true --query 'Vpcs[0].VpcId' --output text)
  [[ "$vpc" == vpc-* ]] || die "no default VPC in $REGION"
  echo "$vpc" >"$(box_dir)/.vpc"
  azs=$(awsc ec2 describe-instance-type-offerings --location-type availability-zone \
    --filters "Name=instance-type,Values=$INSTANCE_TYPE" --query 'InstanceTypeOfferings[].Location' --output text)
  awsc ec2 describe-subnets --filters "Name=vpc-id,Values=$vpc" Name=default-for-az,Values=true \
    --query 'Subnets[].[SubnetId,AvailabilityZone]' --output text \
    | while read -r subnet az; do
        case " $(echo "$azs" | tr '\t' ' ') " in *" $az "*) echo "$subnet $az" ;; esac
      done | sort -k2
}

# One run-instances attempt. Prints the instance ID; returns 3 for a capacity/spot refusal worth
# retrying elsewhere, 1 for anything else.
run_instance() { # MARKET SUBNET AMI ROOTDEV SG KEYNAME EXPIRES
  local market=$1 subnet=$2 ami=$3 rootdev=$4 sg=$5 keyname=$6 expires=$7 err out rc=0 tags market_opts=()
  tags="{Key=Project,Value=$PROJECT},{Key=Name,Value=$PROJECT-$NAME},{Key=CloudboxName,Value=$NAME},{Key=ExpiresAt,Value=$expires}"
  if [ "$market" = spot ]; then
    market_opts=(--instance-market-options 'MarketType=spot,SpotOptions={SpotInstanceType=one-time,InstanceInterruptionBehavior=terminate}')
    tags_spec=("ResourceType=instance,Tags=[$tags]" "ResourceType=volume,Tags=[$tags]" "ResourceType=spot-instances-request,Tags=[$tags]")
  else
    tags_spec=("ResourceType=instance,Tags=[$tags]" "ResourceType=volume,Tags=[$tags]")
  fi
  err=$(mktemp "${TMPDIR:-/tmp}/cloudbox-run.XXXXXX")
  out=$(aws --region "$REGION" --no-cli-pager ec2 run-instances \
    --image-id "$ami" --instance-type "$INSTANCE_TYPE" --count 1 --key-name "$keyname" \
    --network-interfaces "DeviceIndex=0,SubnetId=$subnet,Groups=$sg,AssociatePublicIpAddress=true,DeleteOnTermination=true" \
    --block-device-mappings "DeviceName=$rootdev,Ebs={VolumeSize=$VOLUME_GB,VolumeType=gp3,DeleteOnTermination=true}" \
    --instance-initiated-shutdown-behavior terminate \
    --metadata-options 'HttpTokens=required,HttpEndpoint=enabled,HttpPutResponseHopLimit=1' \
    --user-data "file://$(box_dir)/user-data" \
    ${market_opts[@]+"${market_opts[@]}"} \
    --tag-specifications "${tags_spec[@]}" \
    --query 'Instances[0].InstanceId' --output text 2>"$err") || rc=$?
  if [ "$rc" -ne 0 ]; then
    mask <"$err" >&2
    if grep -Eq 'InsufficientInstanceCapacity|InsufficientCapacity|SpotMaxPriceTooLow|capacity-not-available|MaxSpotInstanceCountExceeded|Unsupported' "$err"; then
      rm -f "$err"; return 3
    fi
    rm -f "$err"; return 1
  fi
  rm -f "$err"
  echo "$out"
}

cmd_up() {
  local dir existing ami rootdev ip suffix keyname sg expires subnets subnet az id market tried started
  dir=$(box_dir)
  [ ! -f "$dir/instance" ] || die "box $NAME already has state in $dir; run: cloudbox.sh down --name $NAME"
  existing=$(awsc ec2 describe-instances --filters "Name=tag:Project,Values=$PROJECT" "Name=tag:CloudboxName,Values=$NAME" \
    Name=instance-state-name,Values=pending,running,stopping,stopped --query 'Reservations[].Instances[].InstanceId' --output text)
  [ -z "$existing" ] || die "an instance tagged CloudboxName=$NAME already runs ($existing); cloudbox.sh sweep --all removes it"
  started=$(date +%s)
  mkdir -p "$dir"
  chmod 700 "$STATE_ROOT" "$dir"
  ssh-keygen -q -t ed25519 -N '' -C "srtop-cloudbox-$NAME" -f "$(KEY)"
  state_set name "$NAME"
  state_set region "$REGION"

  # From here on, any failure tears down whatever this run created.
  trap 'rc=$?; if [ "$rc" -ne 0 ]; then note "up failed; tearing down $NAME"; cmd_down || true; fi' EXIT

  ami=$(awsc ssm get-parameter --name "$AMI_PARAM" --query Parameter.Value --output text)
  [[ "$ami" == ami-* ]] || die "no AMI at $AMI_PARAM"
  rootdev=$(awsc ec2 describe-images --image-ids "$ami" --query 'Images[0].RootDeviceName' --output text)
  ip=$(curl -fsS --max-time 10 https://checkip.amazonaws.com | tr -d '[:space:]')
  [[ "$ip" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || die "could not determine this host's public IPv4 address"
  suffix=$(od -An -N4 -tx1 /dev/urandom | tr -d ' \n')
  keyname="$PROJECT-$NAME-$suffix"
  expires=$(date -u -v+"${TTL_MIN}"M +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -d "+$TTL_MIN minutes" +%Y-%m-%dT%H:%M:%SZ)
  state_set ami "$ami"
  state_set type "$INSTANCE_TYPE"
  state_set expires_at "$expires"

  awsc ec2 import-key-pair --key-name "$keyname" --public-key-material "fileb://$(KEY).pub" \
    --tag-specifications "ResourceType=key-pair,Tags=[{Key=Project,Value=$PROJECT},{Key=Name,Value=$PROJECT-$NAME},{Key=ExpiresAt,Value=$expires}]" \
    --query KeyName --output text >/dev/null
  state_set key_name "$keyname"

  subnets=$(candidate_subnets)
  [ -n "$subnets" ] || die "no default subnet in $REGION offers $INSTANCE_TYPE"
  sg=$(awsc ec2 create-security-group --group-name "$keyname" --vpc-id "$(cat "$dir/.vpc")" \
    --description "srui-cloudbox $NAME: ssh from one operator address" \
    --tag-specifications "ResourceType=security-group,Tags=[{Key=Project,Value=$PROJECT},{Key=Name,Value=$PROJECT-$NAME},{Key=ExpiresAt,Value=$expires}]" \
    --query GroupId --output text)
  [[ "$sg" == sg-* ]] || die "create-security-group returned no ID"
  state_set sg_id "$sg"
  awsc ec2 authorize-security-group-ingress --group-id "$sg" \
    --ip-permissions "IpProtocol=tcp,FromPort=22,ToPort=22,IpRanges=[{CidrIp=$ip/32,Description=srui-cloudbox operator}]" \
    --query Return --output text >/dev/null

  user_data "$(cut -d' ' -f1,2 "$(KEY).pub")" "$TTL_MIN" >"$dir/user-data"

  # Spot first unless on-demand was asked for; every AZ before falling back.
  id="" tried=""
  for market in $MARKET on-demand; do
    [ "$market" = on-demand ] && [ -n "$id" ] && break
    case " $tried " in *" $market "*) continue ;; esac
    tried="$tried $market"
    while read -r subnet az; do
      note "launching $INSTANCE_TYPE ($market) in $az"
      if id=$(run_instance "$market" "$subnet" "$ami" "$rootdev" "$sg" "$keyname" "$expires"); then
        break
      else
        rc=$?; id=""
        [ "$rc" -eq 3 ] || die "run-instances failed"
        note "$market capacity refused in $az"
      fi
    done <<<"$subnets"
    [ -n "$id" ] && break
  done
  [[ "$id" == i-* ]] || die "no capacity for $INSTANCE_TYPE in any default subnet of $REGION, spot or on-demand"
  state_set instance_id "$id"
  state_set market "$market"
  [ "$market" = "$MARKET" ] || note "spot capacity was refused everywhere; fell back to on-demand"
  note "instance $id ($market) launched; waiting for it to run"
  awsc ec2 wait instance-running --instance-ids "$id"
  read -r HOST az < <(awsc ec2 describe-instances --instance-ids "$id" \
    --query 'Reservations[0].Instances[0].[PublicIpAddress,Placement.AvailabilityZone]' --output text)
  [[ "$HOST" =~ ^[0-9]{1,3}(\.[0-9]{1,3}){3}$ ]] || die "instance $id has no public IPv4 address"
  state_set host "$HOST"
  state_set az "$az"

  # The host key comes from the instance's console through the authenticated EC2 API, never from
  # the network (no trust on first use).
  local console key="" deadline=$((SECONDS + 600))
  while [ "$SECONDS" -lt "$deadline" ]; do
    console=$(awsc ec2 get-console-output --instance-id "$id" --latest --output text --query Output 2>/dev/null || true)
    key=$(printf '%s\n' "$console" | tr -d '\r' | sed -n 's/.*SRUI-CLOUDBOX-HOSTKEY \(ssh-ed25519 [A-Za-z0-9+\/=]*\).*/\1/p' | tail -1)
    [ -n "$key" ] && break
    sleep 10
  done
  [[ "$key" =~ ^ssh-ed25519\ [A-Za-z0-9+/=]+$ ]] || die "the box's host key never reached its console"
  printf '%s %s\n' "$HOST" "$key" >"$(KNOWN_HOSTS)"

  deadline=$((SECONDS + 600))
  until box_ssh "$ADMIN" 'test -f /var/lib/srui-cloudbox/ready' 2>/dev/null; do
    if box_ssh "$ADMIN" 'cloud-init status 2>/dev/null | grep -q error' 2>/dev/null; then
      box_ssh "$ADMIN" 'sudo -n tail -n 40 /var/log/cloud-init-output.log' >&2 || true
      die "first-boot provisioning failed"
    fi
    [ "$SECONDS" -lt "$deadline" ] || die "box never finished first-boot provisioning"
    sleep 10
  done
  trap - EXIT
  note "box $NAME up in $(( $(date +%s) - started ))s: $INSTANCE_TYPE $market in $az, $ami, expires $expires"
  note "next: cloudbox.sh deploy --name $NAME"
}

# --- deploy -------------------------------------------------------------------------------------
rust_toolchain() {
  [ -n "${SRTOP_CLOUDBOX_RUST:-}" ] && { echo "$SRTOP_CLOUDBOX_RUST"; return; }
  # The devbox Dockerfile's pinned build image names its rustc; the VM builds with the same one.
  sed -n 's/.*(rustc \([0-9][0-9.]*\) .*/\1/p' "$REPO_ROOT/apps/srtop/devbox/Dockerfile" | head -1
}

cmd_deploy() {
  local revision toolchain started
  require_host
  started=$(date +%s)
  revision=$(git -C "$REPO_ROOT" rev-parse --verify --quiet "$REV^{commit}") || die "no such revision: $REV"
  toolchain=$(rust_toolchain)
  [[ "$toolchain" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "could not read the devbox's rustc version"
  note "deploying $revision to $NAME, rustc $toolchain"
  # git archive, not the working tree: no .git, no target/, no keys on the box.
  git -C "$REPO_ROOT" archive --format=tar "$revision" -- apps/srtop server-rust protocol | gzip -c \
    | box_ssh "$ADMIN" 'rm -rf ~/srui-src && mkdir -p ~/srui-src && tar -xzf - -C ~/srui-src'
  box_ssh "$ADMIN" "bash -s -- $(quote_words "$toolchain")" <<'BUILD'
set -euo pipefail
tc=$1
if [ ! -x "$HOME/.cargo/bin/rustup" ]; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y -q --profile minimal --default-toolchain "$tc" --no-modify-path >/dev/null
fi
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR="$HOME/srui-target"
rustup toolchain install "$tc" --profile minimal >/dev/null
cd "$HOME/srui-src"
cargo "+$tc" build -q --release --locked --manifest-path apps/srtop/Cargo.toml
cargo "+$tc" build -q --release --locked --manifest-path apps/srtop/demo/Cargo.toml
cargo "+$tc" build -q --release --locked --manifest-path server-rust/Cargo.toml -p srui-ssh-bridge
rustc "+$tc" --version
BUILD
  root_script "$revision" "$SRTOP_ARGS" <<'INSTALL'
set -euo pipefail
revision=$1 args=$2
t=~admin/srui-target/release   # deploy's build, as the provisioning account
for bin in srtop srui-ssh-bridge srtop-demo srtop-demo-worker; do
  install -m 0755 "$t/$bin" "/usr/local/bin/$bin"
done
printf '%s\n' "$revision" >/etc/srui-cloudbox/revision
printf '%s\n' "$args" >/etc/srui-cloudbox/srtop-args
INSTALL
  state_set revision "$revision"
  state_set srtop_args "$SRTOP_ARGS"
  start_srtop
  note "deployed $revision to $NAME in $(( $(date +%s) - started ))s"
}

# Stops any srtop (only processes named exactly srtop, owned by srui) and starts one, exactly as
# the devbox entrypoint does, with the arguments recorded by the last deploy.
start_srtop() {
  root_script "$SOCKET" <<'START'
set -euo pipefail
set -f
socket=$1
args=$(cat /etc/srui-cloudbox/srtop-args)
for pid in $(pgrep -u srui -x srtop || true); do kill -TERM "$pid"; done
for _ in $(seq 1 50); do [ -S "$socket" ] || break; sleep 0.2; done
[ ! -S "$socket" ] || { echo "the stopped srtop's socket is still there" >&2; exit 1; }
# shellcheck disable=SC2086
setsid -f setpriv --reuid=srui --regid=srui --init-groups \
  /usr/local/bin/srtop --socket "$socket" $args >>/var/log/srtop.log 2>&1 </dev/null
for _ in $(seq 1 50); do [ -S "$socket" ] && break; sleep 0.2; done
[ -S "$socket" ] || { echo 'srtop never bound its socket:' >&2; tail -n 20 /var/log/srtop.log >&2; exit 1; }
echo "srtop listening on $socket (args: $args)"
START
}

# --- the docker-exec-compatible shim ------------------------------------------------------------
# `cloudbox.sh exec [-d] [-u USER] NAME CMD...` behaves as `docker exec` does for the devbox: CMD
# runs on the box as root (or USER) with SRTOP_ARGS in its environment; -d returns at once.
cmd_exec() {
  local detach="" user="" args remote
  while [ $# -gt 0 ]; do
    case "$1" in
      -d) detach=1; shift ;;
      -u) [ $# -ge 2 ] || die "exec -u needs a user"; user=$2; shift 2 ;;
      -i|-t|-it|-ti) shift ;;
      --) shift; break ;;
      -*) die "exec: unsupported option $1" ;;
      *) break ;;
    esac
  done
  [ $# -ge 2 ] || die "usage: cloudbox.sh exec [-d] [-u USER] NAME CMD..."
  NAME=$1; shift
  valid_name "$NAME" || die "bad box name: $NAME"
  use_box_region
  case "$user" in ''|srui|root) ;; *) die "exec -u: only srui or root" ;; esac
  require_host
  args=$(state_get srtop_args)
  [ -n "$args" ] || args=$SRTOP_ARGS
  remote="cd / && sudo -n"
  [ -n "$user" ] && remote+=" -u $user"
  remote+=" -- env SRTOP_ARGS=$(printf '%q' "$args")"
  if [ -n "$detach" ]; then
    remote+=" setsid -f $(quote_words "$@") </dev/null >/dev/null 2>&1"
  else
    remote+=" $(quote_words "$@")"
  fi
  box_ssh "$ADMIN" "$remote" </dev/null
}

cmd_logs() {
  [ $# -ge 1 ] && { NAME=$1; valid_name "$NAME" || die "bad box name"; }
  use_box_region
  require_host
  box_ssh "$ADMIN" 'sudo -n journalctl -b -u ssh.service --no-pager -o short-iso' </dev/null
}

# --- the rest -----------------------------------------------------------------------------------
cmd_env() {
  require_host
  printf 'export SRTOP_CLOUDBOX_NAME=%q\n' "$NAME"
  printf 'export SRTOP_R0_DEVBOX_HOST=%q\n' "$HOST"
  printf 'export SRTOP_R0_DEVBOX_PORT=22\n'
  printf 'export SRTOP_R0_DEVBOX_KEY=%q\n' "$(KEY)"
  printf 'export SRTOP_R0_DEVBOX_KNOWN_HOSTS=%q\n' "$(KNOWN_HOSTS)"
  printf 'export SRTOP_R0_DOCKER=%q\n' "$SELF"
  printf 'export SRTOP_R0_DEVBOX_CONTAINER=%q\n' "$NAME"
  printf '# instance %s market %s type %s az %s expires %s revision %s\n' "$(state_get instance_id)" \
    "$(state_get market)" "$(state_get type)" "$(state_get az)" "$(state_get expires_at)" "$(state_get revision)"
}

cmd_get() {
  [ ${#REST[@]} -eq 1 ] || die "usage: cloudbox.sh get FIELD [--name N]"
  case "${REST[0]}" in
    host) require_host; echo "$HOST" ;;
    port) echo 22 ;;
    user) echo srui ;;
    key) KEY ;;
    known_hosts) KNOWN_HOSTS ;;
    docker) echo "$SELF" ;;
    container) echo "$NAME" ;;
    instance_id|market|type|az|ami|expires_at|revision|region|sg_id|key_name) state_get "${REST[0]}" ;;
    *) die "unknown field ${REST[0]}" ;;
  esac
}

# Prints "state reason lifecycle" for the box's instance, or nothing when AWS has no tagged
# instance by that ID; returns 1 when the lookup failed.
instance_state() {
  local id
  id=$(state_get instance_id)
  [ -n "$id" ] || return 0
  lookup ec2 describe-instances --instance-ids "$id" --filters "Name=tag:Project,Values=$PROJECT" \
    --query 'Reservations[].Instances[].[State.Name,StateReason.Code,InstanceLifecycle]' --output text
}

cmd_status() {
  local st reason lifecycle notice found
  [ -f "$(box_dir)/instance" ] || die "no box named $NAME"
  found=$(instance_state) || die "could not look up box $NAME's instance; its state is unknown (local state kept)"
  read -r st reason lifecycle <<<"$found" || true
  [ "$lifecycle" != None ] || lifecycle=""
  echo "box: $NAME instance $(state_get instance_id) state ${st:-unknown} market $(state_get market) (lifecycle ${lifecycle:-normal}) type $(state_get type) az $(state_get az) expires $(state_get expires_at) revision $(state_get revision)"
  if [ "$reason" = Server.SpotInstanceTermination ]; then
    echo "SPOT INTERRUPTED: EC2 reclaimed $NAME (Server.SpotInstanceTermination). Any run on it is incomplete and must be retried on a new box; never count it."
    return 2
  fi
  [ "$st" = running ] || return 3
  require_host
  # shellcheck disable=SC2016 # expands on the box
  notice=$(box_ssh "$ADMIN" 't=$(curl -fsS -m 3 -X PUT -H "X-aws-ec2-metadata-token-ttl-seconds: 60" http://169.254.169.254/latest/api/token) && curl -fsS -m 3 -H "X-aws-ec2-metadata-token: $t" http://169.254.169.254/latest/meta-data/spot/instance-action || true' </dev/null 2>/dev/null || true)
  if [ -n "$notice" ]; then
    echo "SPOT INTERRUPTION NOTICE: $notice. Any run on $NAME is incomplete and must be retried on a new box; never count it."
    return 2
  fi
  box_ssh "$ADMIN" 'uptime; pgrep -a -u srui -x srtop || echo "srtop: not running"; if sudo -n test -S /home/srui/run/srtop.sock; then echo "socket: present"; else echo "socket: absent"; fi' </dev/null
}

cmd_info() {
  local az price
  require_host
  az=$(state_get az)
  price=$(awsc ec2 describe-spot-price-history --instance-types "$(state_get type)" --availability-zone "$az" \
    --product-descriptions Linux/UNIX --start-time "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    --query 'SpotPriceHistory[0].SpotPrice' --output text 2>/dev/null || echo unknown)
  echo "region: $REGION az: $az"
  echo "instance: $(state_get instance_id) type $(state_get type) market $(state_get market) ami $(state_get ami) expires $(state_get expires_at)"
  echo "spot_price_usd_per_hour_now: $price"
  echo "revision: $(state_get revision)"
  box_ssh "$ADMIN" 'bash -s' <<'INFO'
echo "kernel: $(uname -a)"
echo "os: $(. /etc/os-release && echo "$PRETTY_NAME") debian_version $(cat /etc/debian_version)"
echo "cpus: $(nproc) model: $(sed -n 's/^model name[[:space:]]*: //p' /proc/cpuinfo | head -1)"
echo "mem_kib: $(awk '/MemTotal/ {print $2}' /proc/meminfo)"
echo "packages: $(dpkg-query -W -f '${Package}=${Version} ' openssh-server procps htop)"
echo "binaries: $(sha256sum /usr/local/bin/srtop /usr/local/bin/srui-ssh-bridge 2>/dev/null | awk '{printf "%s=%s ", $2, $1}')"
echo "srtop_args: $(cat /etc/srui-cloudbox/srtop-args 2>/dev/null)"
echo "processes: $(ps -e --no-headers | wc -l)"
INFO
}

cmd_ssh() { require_host; box_ssh srui "$@"; }

cmd_spawn() {
  local seconds=${1:-30} count=${2:-1}
  case "$seconds$count" in *[!0-9]*) die "spawn takes whole numbers" ;; esac
  "$SELF" exec -d -u srui "$NAME" sh -c "for i in \$(seq 1 $count); do sleep $seconds & done; wait"
  echo "cloudbox: spawned $count sleeper(s) of ${seconds}s"
}

cmd_workers() {
  local seconds=${1:-60}
  case "$seconds" in ''|*[!0-9]*) die "workers takes whole seconds, 1 to 60" ;; esac
  [ "$seconds" -ge 1 ] && [ "$seconds" -le 60 ] || die "workers takes whole seconds, 1 to 60"
  "$SELF" exec -d -u srui "$NAME" /usr/local/bin/srtop-demo workers --duration-ms "$((seconds * 1000))" \
    --cpu-threads 1 --memory-mib 64 --threads 16 --short-lived 64 \
    --short-lived-interval-ms "$((seconds * 1000 / 64))" --short-lived-lifetime-ms 500
  echo "cloudbox: bounded demonstration workers started for ${seconds}s"
}

cmd_client() {
  require_host
  swift build --package-path "$REPO_ROOT/client-macos" --product RendererDemoApp
  exec "$REPO_ROOT/client-macos/.build/debug/RendererDemoApp" \
    --ssh "$HOST" --port 22 --user srui --subsystem srui \
    --identity "$(KEY)" --known-hosts "$(KNOWN_HOSTS)"
}

# Returns 0 once the security group is deleted or AWS confirms no tagged group by that ID exists;
# 1 when that cannot be established. Retries while its interface is still being released.
delete_sg() { # SG
  local sg=$1 tagged rc
  tagged=$(lookup ec2 describe-security-groups --group-ids "$sg" --filters "Name=tag:Project,Values=$PROJECT" \
    --query 'SecurityGroups[].GroupId' --output text) || { note "could not look up security group $sg; kept"; return 1; }
  [ "$tagged" = "$sg" ] || { note "security group $sg is gone or not ours; skipped"; return 0; }
  for _ in $(seq 1 30); do
    rc=0
    aws_try ec2 delete-security-group --group-id "$sg" >/dev/null || rc=$?
    case "$rc" in
      0|3) note "deleted security group $sg"; return 0 ;;
    esac
    case "$AWS_ERR" in
      *DependencyViolation*) sleep 5 ;;
      *) note "could not delete security group $sg: $AWS_ERR"; return 1 ;;
    esac
  done
  note "security group $sg is still in use; cloudbox.sh sweep removes it later"
  return 1
}

# Returns 0 once the key pair is deleted or AWS confirms no tagged key pair by that name exists;
# 1 when that cannot be established.
delete_key() { # KEYNAME
  local kn=$1 tagged rc=0
  tagged=$(lookup ec2 describe-key-pairs --filters "Name=key-name,Values=$kn" "Name=tag:Project,Values=$PROJECT" \
    --query 'KeyPairs[].KeyName' --output text) || { note "could not look up key pair $kn; kept"; return 1; }
  [ "$tagged" = "$kn" ] || { note "key pair $kn is gone or not ours; skipped"; return 0; }
  aws_try ec2 delete-key-pair --key-name "$kn" >/dev/null || rc=$?
  case "$rc" in
    0|3) note "deleted key pair $kn" ;;
    *) note "could not delete key pair $kn: $AWS_ERR"; return 1 ;;
  esac
}

# Cancels the tagged, still open or active spot requests matching FILTER whose instance is gone.
# A one-time request stays `active` for a while after its instance terminates; cancelling it
# never touches an instance. Returns 1 if any lookup or cancel failed.
cancel_spot_requests() { # FILTER
  local sir iid st listed ok=0
  listed=$(lookup ec2 describe-spot-instance-requests --filters "$1" "Name=tag:Project,Values=$PROJECT" \
    Name=state,Values=open,active --query 'SpotInstanceRequests[].[SpotInstanceRequestId,InstanceId]' --output text) || return 1
  while read -r sir iid; do
    [ -n "$sir" ] || continue
    if [ -n "$iid" ] && [ "$iid" != None ]; then
      st=$(lookup ec2 describe-instances --instance-ids "$iid" --query 'Reservations[].Instances[].State.Name' --output text) \
        || { ok=1; continue; }
      case "$st" in pending|running|stopping|stopped|shutting-down) continue ;; esac
    fi
    if aws_try ec2 cancel-spot-instance-requests --spot-instance-request-ids "$sir" >/dev/null; then
      note "cancelled spot request $sir"
    else
      note "could not cancel spot request $sir: $AWS_ERR"; ok=1
    fi
  done <<<"$listed"
  return "$ok"
}

# down: local state and the key are removed only after AWS has confirmed that the instance is
# terminated (or that no tagged instance by its ID exists), and that its SG and key pair are gone.
# A lookup or call that fails leaves everything local in place and exits non-zero.
cmd_down() {
  local dir id sg kn st rc ok=1
  dir=$(box_dir)
  [ -d "$dir" ] || { note "no box named $NAME"; return 0; }
  id=$(state_get instance_id) sg=$(state_get sg_id) kn=$(state_get key_name)
  if [ -n "$id" ]; then
    st=$(tagged_instance_state "$id") \
      || { note "could not look up instance $id; nothing deleted, local state and key kept in $dir"; return 1; }
    case "$st" in
      "") note "no instance $id tagged Project=$PROJECT exists; not touched" ;;
      terminated) note "instance $id is already terminated" ;;
      *)
        rc=0
        aws_try ec2 terminate-instances --instance-ids "$id" --query 'TerminatingInstances[0].CurrentState.Name' --output text >/dev/null || rc=$?
        [ "$rc" -eq 0 ] || [ "$rc" -eq 3 ] \
          || { note "could not terminate $id: $AWS_ERR; local state and key kept in $dir"; return 1; }
        note "terminating $id; waiting"
        awsc ec2 wait instance-terminated --instance-ids "$id" || true
        st=$(tagged_instance_state "$id") \
          || { note "could not confirm $id terminated; local state and key kept in $dir"; return 1; }
        case "$st" in ""|terminated) ;; *) note "instance $id is $st, not terminated; local state and key kept in $dir"; return 1 ;; esac
        ;;
    esac
  fi
  if [ -n "$id" ]; then cancel_spot_requests "Name=instance-id,Values=$id" || ok=""; fi
  if [ -n "$sg" ]; then delete_sg "$sg" || ok=""; fi
  if [ -n "$kn" ]; then delete_key "$kn" || ok=""; fi
  if [ -n "$ok" ]; then
    case "$dir" in "$STATE_ROOT"/?*) rm -rf -- "$dir" ;; esac
    note "box $NAME down; local state removed"
  else
    note "box $NAME: some resources remain or could not be checked; local state and key kept in $dir; run cloudbox.sh down again"
    return 1
  fi
}

# shellcheck disable=SC2016 # JMESPath literals, not shell
cmd_list() {
  awsc ec2 describe-instances --filters "Name=tag:Project,Values=$PROJECT" \
    --query 'Reservations[].Instances[].[InstanceId,State.Name,InstanceType,InstanceLifecycle,Placement.AvailabilityZone,Tags[?Key==`Name`]|[0].Value,Tags[?Key==`ExpiresAt`]|[0].Value]' \
    --output text
}

# shellcheck disable=SC2016 # JMESPath literals, not shell
# sweep: every step that cannot ask AWS is a failure, never a skip. Local state is removed only for
# a box whose instance AWS reports terminated (or has no tagged instance by its ID) and whose SG
# and key pair are confirmed gone. Exits non-zero if anything could not be established.
cmd_sweep() {
  local all="" now id exp st kn sg ids=() dir name listed users enis failed="" rc
  [ "${REST[0]:-}" = --all ] && all=1
  now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  listed=$(lookup ec2 describe-instances --filters "Name=tag:Project,Values=$PROJECT" \
    Name=instance-state-name,Values=pending,running,stopping,stopped \
    --query 'Reservations[].Instances[].[InstanceId,State.Name,Tags[?Key==`ExpiresAt`]|[0].Value]' --output text) \
    || die "sweep: could not list tagged instances; nothing was changed"
  while read -r id st exp; do
    [ -n "$id" ] || continue
    if [ -n "$all" ] || [ -z "$exp" ] || [ "$exp" = None ] || [[ "$exp" < "$now" ]]; then
      note "terminating $id ($st, expires ${exp:-never})"
      rc=0
      aws_try ec2 terminate-instances --instance-ids "$id" --query 'TerminatingInstances[0].CurrentState.Name' --output text >/dev/null || rc=$?
      if [ "$rc" -eq 0 ]; then ids+=("$id"); else note "could not terminate $id: $AWS_ERR"; failed=1; fi
    fi
  done <<<"$listed"
  [ ${#ids[@]} -eq 0 ] || awsc ec2 wait instance-terminated --instance-ids "${ids[@]}" || failed=1
  cancel_spot_requests "Name=tag:Project,Values=$PROJECT" || failed=1
  # Key pairs no live tagged instance uses, and security groups no interface uses.
  if listed=$(lookup ec2 describe-key-pairs --filters "Name=tag:Project,Values=$PROJECT" --query 'KeyPairs[].KeyName' --output text); then
    for kn in $listed; do
      users=$(lookup ec2 describe-instances --filters "Name=key-name,Values=$kn" "Name=tag:Project,Values=$PROJECT" \
        Name=instance-state-name,Values=pending,running,shutting-down,stopping,stopped \
        --query 'Reservations[].Instances[].InstanceId' --output text) || { failed=1; continue; }
      [ -n "$users" ] || delete_key "$kn" || failed=1
    done
  else
    failed=1
  fi
  if listed=$(lookup ec2 describe-security-groups --filters "Name=tag:Project,Values=$PROJECT" --query 'SecurityGroups[].GroupId' --output text); then
    for sg in $listed; do
      enis=$(lookup ec2 describe-network-interfaces --filters "Name=group-id,Values=$sg" \
        --query 'NetworkInterfaces[].NetworkInterfaceId' --output text) || { failed=1; continue; }
      if [ -z "$enis" ]; then delete_sg "$sg" || failed=1; else note "security group $sg is still attached; kept"; fi
    done
  else
    failed=1
  fi
  # Local state whose instance AWS confirms is gone.
  if [ -d "$STATE_ROOT" ]; then
    for dir in "$STATE_ROOT"/*/; do
      [ -d "$dir" ] || continue
      name=$(basename "$dir")
      valid_name "$name" || continue
      NAME=$name
      # Only this region's boxes: a lookup here says nothing about a box elsewhere.
      if [ "$(state_get region)" != "$REGION" ]; then
        note "box $name lives in region $(state_get region); kept (sweep with SRTOP_CLOUDBOX_REGION set to it)"
        continue
      fi
      id=$(state_get instance_id)
      st=""
      if [ -n "$id" ]; then
        st=$(tagged_instance_state "$id") \
          || { note "could not look up $name's instance $id; its local state and key are kept"; failed=1; continue; }
      fi
      case "$st" in ""|terminated) ;; *) continue ;; esac
      sg=$(state_get sg_id) kn=$(state_get key_name)
      if [ -n "$sg" ]; then delete_sg "$sg" || { failed=1; continue; }; fi
      if [ -n "$kn" ]; then delete_key "$kn" || { failed=1; continue; }; fi
      rm -rf -- "${STATE_ROOT:?}/$name"
      note "removed local state of $name"
    done
  fi
  [ -z "$failed" ] || die "sweep incomplete: some AWS lookups or deletions failed (see above); local state of unconfirmed boxes was kept"
}

usage() { sed -n '2,25p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 1; }

command -v aws >/dev/null || die "the AWS CLI v2 is required"
sub=${1:-}
[ $# -gt 0 ] && shift
case "$sub" in
  exec) cmd_exec "$@" ;;
  logs) NAME=${SRTOP_CLOUDBOX_NAME:-default}; cmd_logs "$@" ;;
  up|deploy|build|env|get|status|info|ssh|spawn|workers|restart-srtop|client|down|sweep|list)
    parse_name "$@"
    case "$sub" in up|sweep|list) ;; *) use_box_region ;; esac
    case "$sub" in
      up) cmd_up ;;
      deploy|build) cmd_deploy ;;
      env) cmd_env ;;
      get) cmd_get ;;
      status) cmd_status ;;
      info) cmd_info ;;
      ssh) cmd_ssh ${REST[@]+"${REST[@]}"} ;;
      spawn) cmd_spawn ${REST[@]+"${REST[@]}"} ;;
      workers) cmd_workers ${REST[@]+"${REST[@]}"} ;;
      restart-srtop) require_host; start_srtop ;;
      client) cmd_client ;;
      down) cmd_down ;;
      sweep) cmd_sweep ;;
      list) cmd_list ;;
    esac
    ;;
  *) usage ;;
esac
