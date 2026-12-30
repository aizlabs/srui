# SRUI Protocol Wire Schema

Protobuf wire encoding and code generation for the SRUI semantic protocol (Design Doc v0.6 §6.5, §13, §15, §16, §18).

---

## Files & Layout

| File / Directory | Purpose |
|---|---|
| [`srui.proto`](srui.proto) | Authoritative Protobuf wire schema |
| [`registry.yaml`](registry.yaml) | Canonical namespace-0 ID registry (monotonically assigned IDs) |
| [`generate_proto.sh`](generate_proto.sh) | Portable cross-platform code generation script |
| [`conformance-vectors/expected.json`](conformance-vectors/expected.json) | Canonical JSON specification for golden binary fixtures and expected field values |
| [`conformance-vectors/*.bin`](conformance-vectors/) | Fixed binary golden fixtures for cross-language wire checks |

---

## Dual Codegen Architecture & Unified Developer Workflow

### What to run when `srui.proto` or `registry.yaml` changes:

Run the single top-level generation and validation script:

```bash
# 1. Regenerate Swift code
./protocol/generate_proto.sh

# 2. Run full triple-oracle validation and test suite
uv run python protocol/validate_registry.py
cargo test --manifest-path server-rust/Cargo.toml
swift test --package-path client-macos
```

### Why this dual strategy was chosen:

- **Rust (`prost` + `build.rs`)**:
  Rust types are generated automatically at build time in `server-rust/protocol/build.rs` using `prost-build` with `protoc-bin-vendored`.
  *Rationale*: Self-contained, zero external build dependencies, integrated with `cargo:rerun-if-changed`, keeps generated code out of git.

- **Swift (`SwiftProtobuf` + committed `srui.pb.swift`)**:
  Swift types live in `client-macos/Protocol/srui.pb.swift` and are compiled via `SwiftProtobuf`.
  *Rationale*: Keeps `swift build` and `swift test` self-contained without requiring host-level `protoc` or SwiftPM plugin sandboxing issues in diverse IDE and CI environments.

- **CI Freshness Guard**:
  CI automatically verifies that committed `srui.pb.swift` is fresh and in sync with `srui.proto` via `./protocol/generate_proto.sh && git diff --exit-code client-macos/Protocol/srui.pb.swift`.

---

## Canonical Conformance Vectors (`expected.json`)

To prevent assertion drift across languages, [`protocol/conformance-vectors/expected.json`](conformance-vectors/expected.json) is the single source of truth for:
- Binary file names, SHA-256 hashes, exact hex bytes, and byte lengths.
- Expected decoded structure and field values.

Tests in **Rust** (`server-rust/protocol/tests/conformance_test.rs`), **Swift** (`client-macos/Tests/SRUITests.swift`), and **Python** (`protocol/tests/test_validate_registry.py`) all read `expected.json` and assert:
1. **Decode Conformance**: Decoded messages match `expected.json` field-for-field.
2. **Encode Conformance**: Messages constructed from scratch in Rust and Swift serialize to bit-for-bit identical binary bytes matching `expected.json["hex"]`.
3. **Roundtrip Re-encode**: Decoded messages re-encode to the exact golden fixture bytes.

The event vectors include a canonical whole-value `TEXT_EDIT` and two protobuf-valid envelopes
that semantic conversion must reject: `TEXT_EDIT` with `edit_seq == 0`, and a non-text event
with `edit_seq != 0`. This distinguishes framing/protobuf conformance from the §18.3 event
invariant.

---

## Standard Registry & Operation Wire Tags

- **Standard Enums**: `StandardEnum` type IDs $1 \ldots 15$ match `registry.yaml` enums $1 \ldots 15$. On the wire, `EnumValue` carries `(enum_id, value_id)`. Enum 13 `SplitAxis` (`side_by_side`, `stacked`) is the value of property 35 `split_axis`, admitted only on a `Split`; a value outside it is refused on every decode path (`malformed_split_axis_unknown_value.bin`, PX-070-G02). Enum 14 `ColumnSensitivity` (`public`, `sensitive`) is the entry type of property 37 `column_sensitivities`, which with property 36 `column_units` (unit tokens from a closed set) is a list parallel to `columns`, admitted only on a `Table` or `Tree`; a malformed list is refused on every decode path (`malformed_column_*.bin`, PX-094-G01), and a commit that sets or clears `columns` must also set or clear each list the node keeps (`column_metadata_not_restated`). Enum 15 `Icon` (13 semantic icons, `pause` … `disclosure_closed`) is the value of property 38 `icon`, admitted only on a `Button` or `Toggle`; a value outside it is refused on every decode path (`malformed_icon_unknown_value.bin`, PX-016-G02).
- **Operations & Commit**: `Operation` oneof field tags $1 \ldots 13$ map 1:1 with numeric operation IDs in `StandardOperation` and `registry.yaml`, including `CommitOp commit = 5`.
- **Transactions**: The `Transaction` envelope (`base_revision` → `new_revision`) defines atomic commit boundaries.

---

## Resume Responses and Session Continuity (§18)

`CLIENT RESUME` is answered by exactly one of two messages, and the client may not replay pending
events or allocate new ones until one of them arrives.

| Response | Meaning | Client obligation |
|---|---|---|
| `ServerResumeOk{session_id, replay_from_revision, last_processed_event_seq}` | The exact requested incarnation survived and its journal still covers the gap. | Apply the frontier, then replay remaining pending events with their original `event_id`/`event_seq` before any new event. |
| `ServerResyncRequired{session_id, snapshot_revision, reason, continuity, last_processed_event_seq}` | A full snapshot is required. | Depends on `continuity`. |

`SessionContinuity` is carried **only on `ServerResyncRequired`**: `SERVER RESUME_OK` is
`SAME_SESSION` by construction, and its `session_id` MUST exactly equal the requested one, so a
separate field there would be redundant state a peer could contradict. Both responses report
`last_processed_event_seq`, the server's contiguous settled frontier for the bound client.

- `SESSION_CONTINUITY_SAME_SESSION` — the incarnation survived but the journal no longer covers
  the gap; `session_id` still equals the requested one. The client applies the frontier, may
  replay remaining pending events, discards its replica, and applies the snapshot.
- `SESSION_CONTINUITY_REPLACED` — the requested incarnation is gone; `session_id` is the
  replacement token. The client abandons every unresolved event and pending text edit without
  replaying any of them, resets its outbox to the reported frontier, and applies the snapshot.
- `SESSION_CONTINUITY_UNSPECIFIED` (or any unrecognized value) is a required-semantics failure
  (§4 inv. 13): the client fails the session rather than assuming either outcome.

### Snapshots larger than one frame (protocol extension, PX-004-G01)

This delivery form is a **protocol extension** introduced by PX-004-G01; it is not text of the
read-only v0.6 design. The design's §18 *Snapshot delivery form* defines a snapshot as one
`base_revision = 0` transaction in the transaction envelope and does not define splitting it. The
extension keeps every rule of that form for the reassembled snapshot and is grounded in what the
design does define: §12.1 (a transaction is applied atomically and an incomplete one is discarded),
§18 (handshake negotiation evolves through additive protobuf fields) and §26 (finite frame and
operation limits that are never raised).

A snapshot is one `base_revision = 0 → new_revision = snapshot_revision` transaction applied
wholesale. When its single envelope would exceed the §26 frame limit it travels in several
consecutive `Transaction` envelopes instead; the frame limit itself is never raised.

- `ClientLimits.max_snapshot_parts` (re-advertised on every HELLO and RESUME) bounds how many
  envelopes the client stages for one snapshot. Zero/absent means one: a legacy client is never
  sent a split snapshot.
- `ServerWelcome.snapshot_parts` (catch-up) and `ServerResyncRequired.snapshot_parts` (resync)
  announce how many envelopes follow. Zero/absent means one, so a snapshot that fits a frame keeps
  the legacy bytes exactly. Every envelope carries `base_revision = 0` and
  `new_revision = snapshot_revision` and at least one operation.
- The client stages the envelopes and applies their operations, concatenated in arrival order, as
  one snapshot after the last one: no partially applied snapshot is ever visible, and a lost
  connection discards the staged envelopes like any incomplete transaction. Any other
  transaction while envelopes are outstanding, a revision mismatch, or a staged total above
  `max_transaction_operations` fails the session.
- The server measures the encoded snapshot before writing anything. If it cannot be delivered —
  more operations than the smaller of the server's and the client's advertised
  `max_transaction_operations`, one operation larger than a frame, or more
  envelopes than the client stages — it sends `ServerHandshakeRefused{reason =
  SNAPSHOT_UNDELIVERABLE, detail}` instead of WELCOME/RESYNC_REQUIRED and closes. `detail` is bounded
  by the client's `max_string_length`; a client discards an oversized detail unread (as its decode
  paths reject any oversized string) and still reports the refusal. A reconnect with
  the same limits reproduces the refusal, so the client surfaces it rather than retrying.

### Incompatible clients are refused, not silently closed (PX-026-G02)

§18 requires a server to fail closed when a HELLO or RESUME `core_version` is absent or
incompatible (compatibility is decided on `major.minor`, §15) or when the offer does not satisfy
the session's required profiles. `srui-sessiond` fails closed by sending the same
`ServerHandshakeRefused` message, with the existing `reason = UNSPECIFIED` and a diagnostic
`detail`, and then closing. No proto, registry or enum value changes.

- The refusal is the only frame on the connection. Both checks run before the connection is
  subscribed and before any WELCOME, RESUME_OK, RESYNC_REQUIRED, snapshot, replay, resource or
  Terminal frame is written (§18).
- `detail` is short, fixed in form, and bounded to 256 bytes. It names only versions and
  profiles: `unsupported core protocol version 1.5.0 (this server serves 0.5)` or
  `client offer does not satisfy required profiles: [org.srui.standard-widgets/1]`.
  - The client's own `core_version` is echoed as at most 32 characters. Any character outside
    `[A-Za-z0-9.+_-]` becomes `?`, and an absent version reads `(none)`.
  - The profile list names the server's missing required profiles, at most 8 of them followed
    by `+N more`. It never echoes the client's offer.
- Every other handshake failure still closes without a frame: timeout, EOF, malformed framing,
  an unexpected first message, an invalid `client_instance_id` or resume map, a server
  namespace misconfiguration, and internal errors.
- Compatibility:
  - Clients since PX-004-G01 already decode `ServerHandshakeRefused` and fail with
    `handshakeRefused` instead of reconnecting. They show `server refused the handshake: reason 0:
    <detail>`; since PX-026-G02 the client drops the `reason 0:` prefix for `UNSPECIFIED`.
  - A client older than PX-004-G01 cannot decode the message as a refusal. It still ends on the
    same close it sees today.

---

## Native text editing (§18.3, §22.6)

`TEXT_EDIT` travels on the existing `Event` transport. Immediate glyph, caret, selection, IME,
clipboard, and spellcheck feedback stay in the platform text system; SRUI does not add a
spellcheck protocol.

**Whole-value encoding.** Each committed local edit carries the current string in
`arguments[TEXT]`. There is no delta encoding in v0.1.

**`edit_seq`.** A positive `Event.edit_seq` is required on `TEXT_EDIT` and MUST be zero on every
other event type. The sequence is monotonic per `(session_id, client_instance_id, node_id)`. The
client increments it for every committed local edit; coalescing may skip values. Global
`event_seq` is allocated only when a coalesced edit enters the outbox, so `event_seq` stays
contiguous even when `edit_seq` has gaps. `edit_seq == 0` is absent on the wire.

**Resume.** `ClientResume.pending_text_edits` lists every assigned, unacknowledged `TEXT_EDIT`
(`event_id`, `event_seq`, `node_id`, `edit_seq`). `SERVER RESUME_OK` ignores that list: the client
replays assigned events byte-for-byte, then promotes the newest coalesced unsent draft.

**Forced same-session resync.** Before capturing the snapshot, the server settles each declared
text-event identity in the event-deduplication window (so removing them cannot open a global
`event_seq` gap), records discard watermarks, and echoes the exact refs in
`ServerResyncRequired.discarded_text_edits`. The client verifies the echo, selectively removes
those text events, marks their global sequences settled, discards unsent drafts, replays only
ordinary pending events, then applies the snapshot. A missing or mismatched echo fails closed.
Replacement resync (`SESSION_CONTINUITY_REPLACED`) abandons every old event and text-edit
sequence; both sequence spaces restart with the new incarnation.

---

## Terminal compatibility profile (§21, §21.2)

`org.srui.terminal/1` is a negotiated extension profile, not a Namespace 0 widget.
Local type ID `1` inside the session-assigned namespace is `Terminal`. The stream
ID equals that node's `NodeId`. Clients MUST read the numeric namespace from
`ServerWelcome.extension_namespaces` and MUST NOT assume it is `1`.

| Envelope | Direction | Notes |
|---|---|---|
| `TerminalData` | Server → client | `byte_offset` is the absolute offset of `data[0]`. The resumable next offset is `byte_offset + data.size()` with checked `uint64` arithmetic. Empty frames are forbidden. |
| `TerminalInput` | Client → server | Raw PTY bytes. Bounded by 65536 bytes. |
| `TerminalResize` | Client → server | `columns`/`rows` in `[1, 512]`; pixel dimensions in `[0, 16384]`. |
| `TerminalResyncRequired` | Server → client | `resume_at_offset` is where subsequent live data begins. Reasons distinguish retention loss, an offset ahead of the server, and a connected subscriber falling behind. |

`ClientResume.terminal_stream_offsets` is independent of `pending_text_edits` and
is capped at 256 entries. `TerminalResyncRequired` must not enter the semantic
`ServerResyncRequired` path. Wrong-direction terminal messages are protocol
errors. Terminal envelopes are legal only after successful terminal-profile
negotiation.

A session that emits a Terminal node marks `org.srui.terminal/1` required because
v1 has no semantic fallback. Direct PTYs survive SRUI network detachment, but
there is no automatic `tmux` redraw after the replay ring is lost.

---

## Event Settlement (§18.2)

`ServerEventAck.session_id` is **required and non-empty** on every acknowledgement. It names the
incarnation that settled the event and is what lets a client refuse an ack minted by an expired
incarnation or by a connection that is still draining. An ack that omits it can never retire an
intent, so the event would stay pending forever — replayed on every retry, answered `DUPLICATE`,
never settled — until the contiguous send window is exhausted. A client that receives one fails the
session explicitly rather than degrading silently (§4 inv. 13).

`ServerEventAck.settled_event_seq` identifies the exact positive sequence slot settled by an ack;
`last_processed_event_seq` remains only the contiguous cumulative frontier. This distinction lets a
`REJECTED` ack carry a bounded marker instead of reflecting an oversized `event_id` while still
removing an out-of-order event from the retry set. Zero is accepted only as the legacy omitted
value, in which case settlement requires an exact `event_id` match.
