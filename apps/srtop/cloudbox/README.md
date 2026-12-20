# srtop EC2 cloudbox

The cloud counterpart of the [Docker devbox](../devbox/README.md): a throwaway Debian 12 VM
on EC2 that runs `srtop` against a real kernel's `/proc` (its own, not a container's PID
namespace) and serves it through the ordinary `srui-ssh-bridge` SSH subsystem. It is the
"named VM" of the dashboard design (§11.1) and the second host for two-host isolation checks.
Nothing in CI runs it; it costs money while it runs, and it ends itself.

It keeps the devbox's SSH-coordinate contract: host, port 22, user `srui`, a per-box
identity and `known_hosts` in a state directory outside every checkout
(`$HOME/.codex/srtop-cloudbox/<name>`). `cloudbox.sh` also stands in for `docker` in the
native suites (`cloudbox.sh exec [-d] [-u srui] NAME CMD...`, `cloudbox.sh logs NAME`), so the
existing devbox checks run against the VM unchanged.

## Use it

```sh
aws sts get-caller-identity >/dev/null                      # credentials for the account
apps/srtop/cloudbox/cloudbox.sh up --name a                 # ~1 min: key pair, SG, spot instance
SRTOP_CLOUDBOX_REV=origin/main apps/srtop/cloudbox/cloudbox.sh deploy --name a   # ~3-5 min build
apps/srtop/cloudbox/cloudbox.sh status --name a
apps/srtop/cloudbox/cloudbox.sh client --name a             # the macOS client at the box

# The devbox checks, pointed at the box (it must already run the srtop under test):
SRTOP_BOX=cloudbox SRTOP_CLOUDBOX_NAME=a apps/srtop/devbox/r0-scenario.sh
SRTOP_BOX=cloudbox SRTOP_CLOUDBOX_NAME=a apps/srtop/r1/live-checks.sh

# Anything else that reads SRTOP_R0_*: print the coordinates (shell-quoted)
apps/srtop/cloudbox/cloudbox.sh env --name a

apps/srtop/cloudbox/cloudbox.sh down --name a               # terminate, delete SG + key pair + state
apps/srtop/cloudbox/cloudbox.sh sweep                       # anything tagged and expired, orphans
```

`up --name b` starts a second, independent box (own key, SG, instance, state) for two-host
isolation. `spawn`, `workers`, `restart-srtop` and `ssh` behave as the devbox's do.
`info` prints the environment record for evidence: region, AZ, type, market, current spot
price, AMI, kernel, CPUs, memory, package and binary versions.

## Knobs

| Variable | Default | Meaning |
| --- | --- | --- |
| `SRTOP_CLOUDBOX_STATE` | `$HOME/.codex/srtop-cloudbox` | per-box state root (key, known_hosts, instance record) |
| `SRTOP_CLOUDBOX_NAME` | `default` | box name when `--name` is not given |
| `SRTOP_CLOUDBOX_REGION` | `us-east-1` | region; default VPC and its default subnets |
| `SRTOP_CLOUDBOX_TYPE` | `c7i.xlarge` | x86_64, CPU-only, non-burstable (burst credits would distort measurements) |
| `SRTOP_CLOUDBOX_MARKET` | `spot` | `spot` or `on-demand` |
| `SRTOP_CLOUDBOX_TTL_MIN` | `180` | hard lifetime in minutes (15-720) |
| `SRTOP_CLOUDBOX_AMI_PARAM` | `/aws/service/debian/release/12/latest/amd64` | SSM parameter naming the AMI |
| `SRTOP_CLOUDBOX_VOLUME_GB` | `20` | gp3 root volume, deleted with the instance |
| `SRTOP_CLOUDBOX_REV` | `HEAD` | revision `deploy` archives and builds |
| `SRTOP_CLOUDBOX_RUST` | rustc pinned in `../devbox/Dockerfile` | toolchain `deploy` builds with |
| `SRTOP_ARGS` | `--live-source --refresh-interval-ms 1000` | srtop flags recorded by `deploy` |

## How it is wired

- **Launch.** A fresh ed25519 key pair per box, imported as an EC2 key pair; a dedicated
  security group in the default VPC allowing TCP 22 only from the operator's current public
  IPv4 /32; IMDSv2 required; a 20 GiB gp3 root volume deleted on termination. Instance, volume,
  SG, key pair (and spot request) are tagged `Project=srui-cloudbox`,
  `Name=srui-cloudbox-<name>`, `ExpiresAt=<UTC>`.
- **Spot by default** (`one-time`, interruption = terminate, no max price, so capped at the
  on-demand price). On a capacity refusal (`InsufficientInstanceCapacity`,
  `SpotMaxPriceTooLow`, `capacity-not-available`, ...) `up` tries the other AZs of the default
  VPC that offer the type, then falls back to on-demand, and records the market actually used
  (`env`, `status`, `info`).
- **Spot interruptions.** `status` reports one plainly and exits 2: the instance terminated with
  `Server.SpotInstanceTermination`, or the box's IMDS `spot/instance-action` notice is set.
  `r0-scenario.sh` and `live-checks.sh` check it after a cloudbox run. **A run interrupted that
  way is incomplete: retry it on a new box; never count it.**
- **Closing.** `instance-initiated-shutdown-behavior=terminate` plus `shutdown -h +TTL` as the
  first line of user-data: a forgotten box terminates itself. `down` terminates the instance,
  waits, deletes its SG and key pair, and removes local state. `sweep` finds only resources
  tagged `Project=srui-cloudbox`: instances past `ExpiresAt` (all with `--all`), then key pairs
  no live tagged instance uses and SGs no interface uses (a box that ended itself, or a spot
  box EC2 reclaimed, leaves both), then local state whose instance is gone. Every terminate and
  delete first re-reads the resource with the tag filter; untagged resources are never touched.
  Local state and the private key are removed only after AWS positively confirms the instance
  is terminated (or that no tagged instance by its ID exists) and its SG and key pair are gone.
  A lookup that fails (expired credentials, no network, throttling) is a failure, never "gone":
  `down`, `sweep` and `status` then exit non-zero and keep everything local.
  Every command about an existing box uses the region recorded at `up`, whatever
  `SRTOP_CLOUDBOX_REGION` says now, and `sweep` only judges local boxes of its own region.
  `apps/srtop/cloudbox/selftest.sh` checks this offline with an `aws` shim.
- **Trust.** The host key reaches `known_hosts` through the authenticated EC2 API
  (`get-console-output`, where first boot prints it), never by `ssh-keyscan`. Every ssh runs with
  `-F /dev/null`, `StrictHostKeyChecking=yes`, `BatchMode=yes` and the box's own files only.
- **Accounts.** First boot creates `srui` (passwordless but unlocked, as in the devbox), installs
  the box key for it, and adds an sshd drop-in: public keys only, `AllowUsers admin srui`, no
  forwarding, and `Subsystem srui srui-ssh-bridge --socket /home/srui/run/srtop.sock` (the
  devbox's `sshd_config`). `admin` (the AMI's account, sudo) only provisions and serves
  `cloudbox.sh exec` as root; srtop and its bridge run as `srui`, started as the devbox's
  entrypoint starts them, logging to `/var/log/srtop.log`.
- **Build.** `deploy` streams `git archive $SRTOP_CLOUDBOX_REV -- apps/srtop server-rust protocol`
  (no `.git`, no `target/`, no keys) and builds on the box with `cargo build --release --locked`,
  using the rustc the devbox Dockerfile pins (rustup, minimal profile), the same three builds
  as the Dockerfile. It installs srtop, srui-ssh-bridge, srtop-demo and srtop-demo-worker in
  `/usr/local/bin`, writes the revision to `/etc/srui-cloudbox/revision`, and restarts srtop.
  `r0-scenario.sh`/`live-checks.sh` refuse a box whose deployed revision differs from the one
  under test in srtop's sources.
- **Logs.** AWS error output is masked (account IDs and ARNs) before it is printed; nothing
  writes credentials, account IDs or private keys into the repository or the logs.

## Limitations

- `showcase-measure.sh` is not wired to the cloudbox (it builds and restarts the devbox between
  arms). `srtop-demo showcase` itself addresses a cloudbox since PX-073-G02 (`--docker
  cloudbox.sh --container NAME --host IP --port 22 --host-key-alias IP`), and the R-Dashboard
  gate's harness (`../rdash/gate.sh rtt`) runs its RTT matrix that way. Over an internet path the
  relay's RTT is added to the path's own, which the gate records per run
  ([../rdash/README.md](../rdash/README.md), dashboard.md A13).
- The box's process list is a whole Debian VM's (about 100 processes), not the devbox's short
  container list.
- The operator's public IP is pinned at `up`; a box is unreachable after it changes (`down`
  and `up` again).
- The spot-interruption paths of `status` (StateReason and IMDS notice) have not seen a real
  interruption; the instance-initiated-shutdown path (the TTL) has.

## Evidence

First live run, 2026-12-18, from this branch, srtop deployed from origin/main `423b16be`:

- Environment (both boxes identical but for host): us-east-1a, c7i.xlarge **spot**
  (spot price $0.0653/h; on-demand about $0.1785/h), AMI `ami-00649353006b77f65` (Debian 12.15),
  kernel `Linux 6.1.0-59-cloud-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.1.195-1 (2026-12-16) x86_64`,
  4 vCPU Intel Xeon Platinum 8488C, 7,982,400 KiB memory, openssh-server 1:9.2p1-2+deb12u10,
  procps 2:4.0.2-3, htop 3.2.2-2, rustc 1.99.1 (58cf8f9c3); about 130 processes at rest. The
  two boxes built byte-identical srtop and srui-ssh-bridge binaries.
- Timings: `up` 55-57 s (to first-boot provisioning done); `deploy` 93-97 s on a fresh box
  (rustup and the three `--locked` release builds); `down` 23-26 s; `sweep` 12 s.
- `SRTOP_BOX=cloudbox r0-scenario.sh` (native `ProcessExplorerDevboxScenarioTests`): passed on
  box a (worker appeared 2.4 s after the spawn, gone after 9.4 s; 131 rows) and on box b while a
  was up (3.7 s / 9.5 s; 127 rows).
- `SRTOP_BOX=cloudbox live-checks.sh`: 6 of 7 passed (compatibility both ways, unknown and
  changed host keys, unauthorized key, drop/resume and replacement via `exec`-restarted srtop,
  command-line privacy; privacy audit PASS). The seventh,
  `theLivePackageOffersNoProcessChangingActionAndIsLabelledAndKeyboardOperable`, fails on
  origin/main whatever the host: it expects `Sort by PID` where PX-009's `sort_button_label`
  announces the active column as `Sort by PID ↑`.
- Two hosts at once: boxes a and b answered as `srui` concurrently; a sleeper spawned in b was
  visible in b (1) and not in a (0).
- Closing: b ended itself through `shutdown -h now` (StateReason
  `Client.InstanceInitiatedShutdown`, the TTL path; its `ScheduledShutdown` was set for
  `ExpiresAt`) and left its SG and key pair, which `sweep` deleted; a and two re-check boxes (c, d:
  `up`, `deploy`, `status` with the final script) went through `down`. Afterwards `describe-instances` showed every tagged instance `terminated`, and
  `describe-security-groups`, `describe-key-pairs`, `describe-volumes` and open/active
  `describe-spot-instance-requests` on `tag:Project=srui-cloudbox` returned 0. The account's two
  untagged instances stayed `stopped`.
- Cost: about 36 instance-minutes of spot c7i.xlarge plus public IPv4 and gp3, roughly $0.05.
