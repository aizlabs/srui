# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Branch and worktree discipline

Before any repository file write, check `git status --short --branch`, `git branch --show-current`, and `git worktree list`. This applies to code, documentation, instructions, generated files, formatting, and test artifacts.

- Never change any file in a checkout on `main`; never stage or commit directly on `main`.
- Create a new task branch, normally `codex/<task>`, in a dedicated worktree based on the intended `origin/main` revision before making changes. Continue there for edits, generation, builds, and tests.
- Do not switch branches in the shared main checkout or reuse another task's worktree without explicit authorization. Preserve unrelated changes and other worktrees.
- Commit and push the task branch, then open a pull request. Main changes only through merged pull requests; do not merge locally into main or push directly to main.
- If this task already has edits in the main checkout, first preserve them in the task worktree and verify the transfer. Restore only this task's known edits when authorized; never discard someone else's work.

## What this is

SRUI (Semantic Remote UI) replicates application UI *meaning* and authoritative state to a native local renderer instead of streaming pixels. The server owns the semantic tree; the client applies atomic transactions and renders with the platform toolkit (AppKit today).

`SRUI_Semantic_Remote_UI_Design_v0.6.md` (repo root, 2370 lines) is the **authoritative specification**. Code, docs, and tests cite it by section (`§12.1`, `§26`, …), and those citations are load-bearing: when changing behavior, find the cited section first and keep the citation accurate. `spec/*.md` are mostly stubs pointing back to the design doc; `spec/registries.md` and `protocol/README.md` have real content.

## Build, test, lint

Three toolchains, three roots. CI (`.github/workflows/ci.yml`) keeps the full merge gate. Local pre-push checks are selected from the pushed diff; see [.githooks/README.md](.githooks/README.md). Run the affected component checks and required ticket-specific evidence locally; the commands below are a menu, not a requirement to rerun every unchanged package.

```bash
# Rust workspace (server) — from server-rust/
# `--all-targets` without `--workspace` builds the default members, which are the production
# crates. `benchmark-driver` is a workspace member but not a default member, so CI tests it
# separately; keep both commands green.
cargo test --all-targets
cargo clippy --all-targets -- -D warnings                # CI gates on clean lint
cargo test -p srui-benchmark-driver                      # the §31 driver, excluded above
cargo test -p srui-semantic-tree --test store_test      # one integration test file
cargo test -p srui-semantic-tree apply_transaction       # one test by name substring
cargo fmt -p srui-sessiond                              # format only the crate you changed
```

Never run `cargo fmt --all` (or bare `cargo fmt`) from `server-rust/`. That workspace has eleven members; `--all` rewrites every crate and dirties files you did not touch. Format with `cargo fmt -p <crate>` (repeat `-p` for each crate you edited).

# Swift client — from client-macos/
swift build
swift test
swift test --filter FramingStreamDecoderTests            # one XCTest class
swift test --filter DirtyClassifierTests                 # one swift-testing suite

# Portable logical-channel scheduler (Linux-safe nested package; no AppKit)
swift test --package-path client-macos/LogicalChannelScheduling
bash scripts/parse-changed-swift.sh                      # syntax-only; no type checking
bash scripts/check-logical-channel-scheduling-imports.sh
bash scripts/check-test-process-stdio.sh                 # no test may leak the binary's stdio
bash scripts/run-swift-tests.sh                          # `swift test` under a wedge watchdog
# CI and the pre-push hook run it as two processes, so the AppKit renderer tests cannot starve
# the time-bound session and Process Explorer suites on the shared main thread:
bash scripts/run-swift-tests.sh --skip '^RendererAppKitTests\.'
bash scripts/run-swift-tests.sh --filter '^RendererAppKitTests\.'
bash scripts/reap-test-servers.sh --dry-run              # leaked fixture servers and /tmp sockets
bash scripts/test_reap_test_servers.sh                   # the reaper's selection-rule tests
bash scripts/test_assert_swift_test_run_complete.sh      # the run-accounting wrapper's exit status
bash scripts/test-ci-review-gate-identity.sh             # the review gate's identity and verdict rules

# §31 benchmark drivers — the Swift package is nested and resolved on its own
swift test --disable-automatic-resolution --package-path client-macos/Benchmarks -c release

# Python registry tooling — from repo root (uv, per uv.lock)
uv sync --extra dev
uv run python protocol/validate_registry.py
uv run pytest protocol/tests                             # `pytest` alone also runs benchmarks/tests
uv run pytest protocol/tests/test_validate_registry.py::test_name
uv run python benchmarks/generate_metric_contract.py --check   # generated metric descriptors
uv run pytest benchmarks/tests
```

## Protocol changes: the codegen contract

`protocol/srui.proto` and `protocol/registry.yaml` are the single sources of truth, consumed by three languages through **different** paths:

- **Rust proto** — generated at build time by `server-rust/protocol/build.rs` (`prost-build` + vendored `protoc`). Not committed.
- **Rust registry tables** — generated by `server-rust/semantic-tree/build.rs`, which parses `../../protocol/registry.yaml` and **asserts exact counts** (27 node types, 38 properties, 15 enums, 11 events, 13 operations). Adding a registry entry without updating those asserts fails the build.
- **Swift** — `client-macos/Protocol/srui.pb.swift` and `client-macos/SemanticModel/RegistryTables.swift` are **committed generated files**. The shared scheduling cycle is generated into `client-macos/LogicalChannelScheduling/Sources/LogicalChannelScheduling/LogicalChannelPolicy.generated.swift`. Regenerate with `./protocol/generate_proto.sh` (runs `protoc` + `protoc-gen-swift`, then `protocol/generate_swift_registry.py` and `protocol/generate_logical_channel_policy.py`). CI re-runs it and fails on any `git diff`.

Node `tier`, `category` and the `emits` matrix are registry-owned and must never be restated by hand in a test fixture. Suites 2, 5 and 12 read them from the tables already generated into `RegistryTables.swift` and `server-rust/semantic-tree`'s build output, rather than from a second generated oracle.

After touching either source file:

```bash
./protocol/generate_proto.sh
uv run python protocol/validate_registry.py
cargo test --manifest-path server-rust/Cargo.toml
swift test --package-path client-macos
```

## Conformance suites (§32)

`protocol/conformance-vectors/suites/manifest.json` is the machine-readable index of the twelve §32 suites: where each suite's fixtures live, **exactly** how many there are, which commands run it, and which scenarios are documented gaps. Run them with `scripts/run-conformance` (`--suite <id|slug>`, `--implementation rust|swift`).

Vector counts are asserted exactly — not as a floor — by the Rust loader (`server-rust/semantic-tree/tests/common/mod.rs`), the Swift loader (`client-macos/Tests/SemanticModelTests/ConformanceManifest.swift`) and `protocol/tests/test_conformance_manifest.py`. Adding or removing a fixture without updating the manifest in the same commit fails the build. A declared gap that turns out to be *closed* also fails, so a suite cannot stay labelled `GAP` after the work lands.

`protocol/conformance-vectors/expected.json` is the cross-language oracle: file names, SHA-256s, exact hex bytes, and expected decoded fields. Rust (`server-rust/protocol/tests/conformance_test.rs`), Swift (`client-macos/Tests/SRUITests/`), and Python (`protocol/tests/`) all assert against it — decode, encode-from-scratch, and roundtrip must be bit-identical. Never hand-edit a `.bin` fixture; regenerate deliberately (`SRUI_WRITE_FIXTURES=1 cargo run -p srui-protocol --bin generate_fixtures` from `server-rust/protocol/`, which refuses to run without that env var) and update `expected.json` in the same commit.

## Architecture

### Server (`server-rust/`, cargo workspace, edition 2021)

Dependency direction is strictly one-way: `protocol` → `semantic-tree` → {`journal`, `sdk`} → `sessiond`.

- `protocol` — prost-generated messages, varint length-delimited `framing.rs` (16 MiB `DEFAULT_MAX_FRAME_SIZE`, §26), tokio-util `codec.rs` behind the default `async-codec` feature.
- `semantic-tree` — the core. `ids/` (NodeId, TypeRef, PropertyRef, namespace 0), `value/` (typed `Value`, tuples, small records), `store/` (nodes + `StoreLimits`), `transaction/` (operations, atomic apply), `model.rs` (windowed list/table models), `capability.rs` (profile negotiation), `wire.rs` (encode/decode bridging protobuf ↔ core types).
- `journal` — bounded `VecDeque` of committed transactions (1024 default) for reconnect replay instead of full snapshots (§18, §21).
- `event-dedupe` — bounded per-client sliding window over event IDs (§18.2, §32.4).
- `sessiond` — the long-lived daemon: `session.rs` (authoritative state, transaction broadcast, resume) + `connection.rs` (handshake with timeout, per-connection loop).
- `ssh-bridge` — ephemeral proxy invoked as an SSH subsystem, forwarding stdio to the `sessiond` unix socket (§20.1). **stdout is the binary protocol stream**; all logging must go to stderr.
- `sdk` — ergonomic server-side builders and `PropertyRef`/`TypeRef` constants for app authors; `examples/counter/` is the reference consumer.
- `pty`, `resources` — bounded terminal/PTY streaming and content-addressed resource delivery.

### Client (`client-macos/`, SwiftPM, swift-tools 6.0, macOS 14+)

Layering is enforced by CI, not just convention:

- **`SemanticModel` must never `import AppKit` or `Cocoa`.** CI greps for it and fails the build. It holds `SemanticStore`, `TransactionApplier` (all-or-nothing apply, monotonic `Revision`, §26 limit pre-checks), `Model`, `Value`, `Ids`, and generated `RegistryTables.swift`.
- `Protocol` — `srui.pb.swift`, `WireConversions.swift` (protobuf ↔ SemanticModel), `Framing.swift`/`Decoder.swift` (streaming frame decode with the same limits as Rust).
- `LogicalChannelScheduling` — nested Swift package with the platform-neutral weighted scheduler (`LogicalChannelClass`, 24-slot cycle). Linux CI builds and tests this package alone; `TransportSSH` depends on it.
- `RendererAppKit` — the only AppKit-touching layer. `DirtyClassifier` splits each operation into content / appearance / layout / a11y / resource / structure-affecting classes (§23) so scalar property sets mutate views in place and only structural ops rebuild; `RenderRegistry` maps NodeId → view handles; `ControlFactory`/`LayoutRenderer` build the native tree.
- `TransportSSH`, `Session`, `Collections`, `Text`, `Terminal`, `Resources`, `Accessibility` — declared targets. `TransportSSH` owns sockets/SSH; it imports `LogicalChannelScheduling` rather than duplicating the scheduler.
- `Export` (AppKit-free, CI-grepped) builds, encodes and writes a local, user-initiated collection export (PX-094); its Save panel and File-menu command live in `ConnectionManager`.
- Tests mix XCTest (`SemanticModelTests`, `SRUITests`) and swift-testing (`RendererAppKitTests`, `TransactionApplierConcurrencyTests`). Follow whichever framework the file you're editing already uses.

### Invariants worth internalizing

- A transaction advances `base_revision` → `base_revision + 1` and is all-or-nothing: any failing operation discards the whole transaction with no observable side effects on either side.
- Commits are state-consistency boundaries, **not** render frames — the renderer paces drawing independently (§12.2).
- Every decode path enforces §26 limits (frame size, node count, tree depth, string length, ops per transaction, items per model op). New decode paths need the same enforcement plus a negative test; `protocol/conformance-vectors/malformed*` exist for this.
- Unknown *required* semantics must fail explicitly rather than degrade silently (§4 inv. 13).

## Conventions

- Rust format/lint: `cargo fmt -p <crate>` and `cargo clippy -p <crate> --all-targets -- -D warnings`. Do not `cargo fmt --all`.
- Rust module docs open with a `//!` block listing the spec sections implemented; keep that list current when a module gains or loses responsibility.
- Swift files carry an equivalent header comment, plus the AppKit prohibition note in `SemanticModel`.
- `benchmarks/` contains the §31 native benchmark drivers, orchestration, and committed report. `examples/coding-agent-demo`, `examples/process-monitor`, and `examples/counter` are executable reference applications.
- A Swift test that spawns a process **must** set both `standardOutput` and `standardError` before `run()`. `swift-test` reads the test binary's stdout/stderr through pipes and returns only on EOF, so a server that inherits them and outlives the binary wedges the whole run with every test already passed and nothing printed. `scripts/check-test-process-stdio.sh` enforces this; `SSHTestSupport.launchSSHD`/`terminate` are the sshd choke point (sshd re-execs itself, so only shell-level redirection survives).
- A run that wedges or is killed never reaches its fixtures' `defer`, so the fixture servers (`counter`, `srui-sessiond`, `coding-agent-demo`, `srtop`) survive, reparent to init, and keep holding their `/tmp/srui-*` socket directories forever — hundreds of them accumulate across worktrees. `scripts/reap-test-servers.sh` kills fixture processes that are both orphaned (`ppid 1`) and older than 30 minutes (`SRUI_REAP_AGE_MINUTES`) and removes socket directories that hold nothing but unix sockets (or nothing at all) and are neither named on a live command line nor holding a socket some live process has bound (`lsof -U`); anything with a live parent belongs to a running test and is never touched, and neither is a daemon serving the default runtime socket — `$XDG_RUNTIME_DIR/srui-sessiond.sock` where that variable is set, and `${TMPDIR:-/tmp}/srui-$uid/srui-sessiond.sock` where it is not (`unix_security::default_socket_path`; there is no `srui-$uid` component in the first form, which is why the reaper also spares a socket by that *file name* wherever it lives) — because a deliberately detached `srui-sessiond` also reads as `ppid 1`. The socket-only rule is why the directories the SSH integration tests leak (`/tmp/srui-persist-*`, `/tmp/srui-live-*` and friends, which hold `sessiond.sock` beside `host_key` and the rest of an sshd fixture) are never collected: an automatic `rm -rf` that deletes private key material is the worse trade, so clear those by hand. Where `lsof` is unavailable that rule cannot be enforced, so the sweep kills nothing unless no socket exists in a default runtime directory. Only binaries inside this repository's main checkout or one of its linked worktrees (`git worktree list`) are reapable at all, so `/usr/local/bin/srui-sessiond` and a sibling project's `target/debug` build are never signalled — and an orphan from a worktree that has since been deleted now survives every sweep and must be killed by hand. `scripts/run-swift-tests.sh` and `apps/srtop/test.sh` sweep before they start; run it by hand (`--dry-run` first) after a bare `swift test` wedges or you ^C one. `scripts/test_reap_test_servers.sh` tests its selection rules. A killed orphan counts as gone once it is absent from the process table *or* a zombie: `kill -0` succeeds for a zombie, and whether one is reaped in microseconds or never is up to pid 1 (launchd reaps; a container running a plain shell as init does not).
- The `mcp__lc__edit` tool preserves mtimes and SwiftPM keys off mtime, so `touch` any edited Swift file before `swift test` or you will verify a stale binary.
