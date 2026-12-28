#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
# This runs `swift test` directly, so nothing reaps the srtop/sessiond fixtures a wedged or
# interrupted run leaves behind. Sweep the previous run's orphans first; never fail the suite for it.
scripts/reap-test-servers.sh || echo "note: pre-test sweep failed; continuing" >&2
cargo test --locked --manifest-path apps/srtop/Cargo.toml
cargo build --locked --manifest-path apps/srtop/Cargo.toml
# PX-025: the demonstration workers, the delay relay and the latency scenarios are their own
# package (srtop's must stay free of process control); the scenarios drive the srtop just built.
cargo test --locked --manifest-path apps/srtop/demo/Cargo.toml --no-fail-fast
cargo build --locked --manifest-path apps/srtop/demo/Cargo.toml
cargo build --locked --manifest-path server-rust/Cargo.toml -p srui-ssh-bridge
# PX-008's release gate runs the counter example through the same generic client as the explorer.
cargo build --locked --manifest-path examples/counter/Cargo.toml
swift test --package-path client-macos --filter ProcessExplorerShellTests
# PX-026: the automation tests' strict listener diff runs only alone in its test process (a full
# run's other suites open listeners of their own); the static check holds either way.
bash scripts/run-px026-isolated-endpoint-check.sh
bash scripts/check-client-no-listener-api.sh
# PX-026-G01: the R1 package scripts' self-tests: the privacy audit's planted secrets, the user-owned
# install/update/rollback/uninstall, and the clean-account walkthrough's sandboxed dry run. No build,
# no Docker, no SSH; the live R1 checks against the devbox are apps/srtop/r1/live-checks.sh.
bash apps/srtop/r1/selftest.sh
# PX-073-G05: checklist-session.sh's client check asks before it installs or updates the client.
# PX-073-G09: the session end to end with fakes: answers given up front, workloads within
# box_helper.py's bounds, and nothing left behind after a normal end, SIGHUP or SIGKILL.
bash apps/srtop/rdash/selftest.sh
# PX-025: local versus remote latency at 0/100/300/600 ms RTT, and wire bytes versus render cadence.
swift test --package-path client-macos --filter ProcessExplorerLatencyTests
