//
// TransactionApplier.swift
// SemanticModel
//
// Atomic transaction execution engine and monotonic revision tracking (§12, §12.1, §12.2, §18, §26).
// Platform-neutral: NEVER import AppKit or Cocoa in this file.
//
// Architectural Invariants (§4):
// - §12 Persistent Object Graph: The semantic UI graph persists across transactions; mutations
//   are incremental rather than full-document resends.
// - §12.1 Revisions and Transactions: Transactions are all-or-nothing atomic units advancing
//   monotonically from base_revision to new_revision = base_revision + 1. If any operation
//   within a transaction fails, the entire transaction is discarded and the store is left in its
//   exact pre-transaction state without observable side effects.
// - §12.2 Commits Are Not Frames: Commits establish semantic state-consistency boundaries, not
//   display render cues or repaint pacing. The client/renderer independently schedules drawing.
// - §18 Reconnect & Tracking: The client tracks `lastAppliedRevision` across applied commits.
// - §26 Operational Limits: Transactions pre-check and enforce safety limits, including
//   max_transaction_operations, prior to applying mutations.
// - §4 inv. 13 / §11: an opt-in `TransactionStagingValidator` (none by default) lets a negotiated
//   extension profile refuse a transaction that breaks its apply-time rules before it is staged,
//   as a whole-transaction failure; its admission runs only once the transaction has committed
//   (PX-073, `io.github.aizlabs.srui.metrics/1`).
//

import Foundation

// MARK: - Revision (§12.1)

/// Monotonically increasing committed semantic state revision (§12.1).
///
/// A revision counter is scoped to a session and never decreases or repeats.
public struct Revision: Hashable, Equatable, Comparable, Sendable, CustomStringConvertible, ExpressibleByIntegerLiteral {
    /// Initial session revision (0).
    public static let initial = Revision(0)
    public static let INITIAL = Revision(0)

    /// Raw 64-bit unsigned revision counter.
    public let value: UInt64

    public init(_ value: UInt64) {
        self.value = value
    }

    public init(integerLiteral value: UInt64) {
        self.value = value
    }

    /// Returns the next monotonically increasing revision (`self.value + 1`).
    ///
    /// Traps on overflow. Use `checkedNext` for any revision that came off the wire: a decoded
    /// frame may claim `UInt64.max`, which has no successor.
    public var next: Revision {
        Revision(value + 1)
    }

    /// Returns the next revision, or `nil` when this one is exhausted (`UInt64.max`).
    ///
    /// A revision counter never repeats, so `UInt64.max` is the end of a session's sequence rather
    /// than a wrap point: wrapping would hand out a revision the session already used (§12.1).
    public var checkedNext: Revision? {
        value == UInt64.max ? nil : Revision(value + 1)
    }

    public var description: String {
        "Revision(\(value))"
    }

    public static func < (lhs: Revision, rhs: Revision) -> Bool {
        lhs.value < rhs.value
    }
}

// MARK: - Transaction Error (§12.1, §26)

/// Errors returned when validating or applying a semantic transaction (§12.1, §26).
public enum TxnError: Error, Equatable, Sendable, CustomStringConvertible {
    /// Base revision does not match the store's current committed revision.
    case staleBaseRevision(expected: Revision, actual: Revision)
    /// New revision is not strictly monotonic (`expected != actual`).
    case invalidNewRevision(expected: Revision, actual: Revision)
    /// Base revision is `UInt64.max`, which has no successor: no transaction can extend it (§12.1).
    case revisionExhausted(base: Revision)
    /// Transaction exceeds the configured maximum operations limit (§26).
    case maxOperationsExceeded(limit: Int, actual: Int)
    /// An operation within the transaction failed during application.
    case opFailed(opIndex: Int, source: StoreError)
    /// Wire transaction payload decoding or conversion failed.
    case wireError(String)

    public var description: String {
        switch self {
        case .staleBaseRevision(let expected, let actual):
            return "stale base revision: store committed revision is \(expected), transaction base is \(actual)"
        case .invalidNewRevision(let expected, let actual):
            return "invalid new revision: expected \(expected) (base + 1), but got \(actual)"
        case .revisionExhausted(let base):
            return "revision exhausted: base revision \(base) has no successor"
        case .maxOperationsExceeded(let limit, let actual):
            return "transaction operations limit exceeded: \(actual) ops exceeds max limit of \(limit) (§26)"
        case .opFailed(let opIndex, let source):
            return "operation at index \(opIndex) failed: \(source)"
        case .wireError(let msg):
            return "wire transaction error: \(msg)"
        }
    }

    /// Returns the canonical conformance error code for this transaction error, if applicable (§32).
    public var conformanceCode: String? {
        switch self {
        case .staleBaseRevision: return "stale_base_revision"
        case .invalidNewRevision: return "invalid_new_revision"
        case .revisionExhausted: return "revision_exhausted"
        case .maxOperationsExceeded: return "max_operations_exceeded"
        case .opFailed(_, let source): return source.conformanceCode
        case .wireError: return nil
        }
    }
}

// MARK: - Transaction Record (§12.1, §16)

/// An atomic transaction envelope advancing the store from `baseRevision` to `newRevision` (§12.1, §16).
public struct Transaction: Equatable, Sendable {
    /// Committed revision on which this transaction is based.
    public var baseRevision: Revision
    /// Target revision produced upon successful commit (`baseRevision + 1`).
    public var newRevision: Revision
    /// Ordered list of mutation operations to apply atomically.
    public var operations: [Operation]
    /// Optional scheduling and transport priority class (§16).
    public var priority: UInt32

    /// Constructs a standard transaction advancing from `baseRevision` to `baseRevision + 1`.
    public init(
        baseRevision: Revision,
        operations: [Operation]
    ) {
        self.baseRevision = baseRevision
        self.newRevision = baseRevision.next
        self.operations = operations
        self.priority = 0
    }

    /// Constructs a transaction with explicit target revision and priority.
    public init(
        baseRevision: Revision,
        newRevision: Revision,
        operations: [Operation],
        priority: UInt32 = 0
    ) {
        self.baseRevision = baseRevision
        self.newRevision = newRevision
        self.operations = operations
        self.priority = priority
    }

    /// Returns `true` if all operations in this transaction are scalar `setProperty` mutations (§7.6, §20.2).
    public var isCoalesceable: Bool {
        !operations.isEmpty && operations.allSatisfy(\.isScalarSetProperty)
    }
}

// MARK: - Transaction Applier (§12.1, §18, §22)

/// The authoritative transactional mutation gateway for `SemanticStore` (§12.1, §18, §22).
///
/// `TransactionApplier` enforces all-or-nothing atomic execution, revision advancement,
/// and tracks `lastAppliedRevision` (§18).
/// Atomically captured semantic state and its corresponding applied revision.
public struct TransactionSnapshot: Equatable, Sendable {
    public let store: SemanticStore
    public let revision: Revision

    public init(store: SemanticStore, revision: Revision) {
        self.store = store
        self.revision = revision
    }
}

/// A resync snapshot rebuilt off-lock and ready to publish (§18, §20.2, §22.2).
public struct PreparedResyncSnapshot: Sendable {
    fileprivate let store: SemanticStore
    fileprivate let revision: Revision
    fileprivate let admission: TransactionStagingAdmission?

    /// Immutable rebuilt state exposed only for validation before publication.
    public var storeForValidation: SemanticStore {
        store
    }

    fileprivate init(store: SemanticStore, revision: Revision, admission: TransactionStagingAdmission?) {
        self.store = store
        self.revision = revision
        self.admission = admission
    }
}

// MARK: - Opt-in staging validators (§4 inv. 13, §11, §12.1)

/// What a `TransactionStagingValidator` hands back for a transaction it accepts: work to run once,
/// after that transaction has committed (never for a refused or failed one).
public struct TransactionStagingAdmission: Sendable {
    private let admit: @Sendable () -> Void

    public init(_ admit: @escaping @Sendable () -> Void) {
        self.admit = admit
    }

    func run() {
        admit()
    }
}

/// An opt-in check a negotiated extension profile runs over a transaction before it is staged, so
/// a capable client refuses content that breaks the profile's apply-time rules as a whole-
/// transaction apply failure (§4 inv. 13, §12.1, §26 "malformed tree operations fail the
/// transaction"). PX-073 uses it for `io.github.aizlabs.srui.metrics/1` (metrics-profile.md 10.2).
///
/// A `TransactionApplier` without a validator behaves exactly as before; a validator is installed
/// only while the profile it enforces is negotiated.
public protocol TransactionStagingValidator: AnyObject, Sendable {
    /// Judges `operations` against `before`, the committed replica (an empty store with the same
    /// limits for a resync snapshot, `replacingReplica`). Return a failure to refuse the whole
    /// transaction, or an optional admission to run after it commits.
    func check(
        before: SemanticStore,
        operations: [Operation],
        replacingReplica: Bool
    ) -> Result<TransactionStagingAdmission?, TxnError>
}

/// Synchronous transaction gateway whose mutable state is protected by `lock`.
///
/// The `@unchecked Sendable` conformance is justified by locking every read and write of
/// `_store` and `_lastAppliedRevision`. New mutable state must use the same lock.
public final class TransactionApplier: @unchecked Sendable {
    private let lock = NSLock()
    private var _store: SemanticStore
    private var _lastAppliedRevision: Revision
    private var _stagingValidator: TransactionStagingValidator?

    /// The negotiated profile's opt-in staging validator, or `nil` (the default: no extra check).
    public var stagingValidator: TransactionStagingValidator? {
        get {
            lock.lock()
            defer { lock.unlock() }
            return _stagingValidator
        }
        set {
            lock.lock()
            defer { lock.unlock() }
            _stagingValidator = newValue
        }
    }

    /// A thread-safe copy of the underlying semantic store replica.
    public var store: SemanticStore {
        lock.lock()
        defer { lock.unlock() }
        return _store
    }

    /// A thread-safe copy of the latest committed revision.
    public var lastAppliedRevision: Revision {
        lock.lock()
        defer { lock.unlock() }
        return _lastAppliedRevision
    }

    /// Atomically returns the store and revision from the same committed state.
    public var currentSnapshot: TransactionSnapshot {
        lock.lock()
        defer { lock.unlock() }
        return TransactionSnapshot(
            store: _store,
            revision: _lastAppliedRevision
        )
    }

    /// Constructs a `TransactionApplier` wrapping an existing `SemanticStore`.
    public init(store: SemanticStore = SemanticStore()) {
        self._store = store
        self._lastAppliedRevision = store.revision
    }

    /// Constructs a `TransactionApplier` with specified limits and initial revision.
    public init(limits: StoreLimits, initialRevision: Revision = .initial) {
        self._store = SemanticStore(limits: limits, revision: initialRevision)
        self._lastAppliedRevision = initialRevision
    }

    /// Executes operations speculatively against a staged clone of the store.
    ///
    /// The caller must hold `lock`; this method accesses backing storage directly to avoid
    /// recursively acquiring the non-recursive `NSLock`.
    private func applyStaged(
        operations: [Operation],
        newRevision: Revision
    ) -> Result<Revision, TxnError> {
        let maxOps = _store.limits.maxTransactionOperations
        if operations.count > maxOps {
            return .failure(.maxOperationsExceeded(limit: maxOps, actual: operations.count))
        }

        var admission: TransactionStagingAdmission?
        if let validator = _stagingValidator {
            switch validator.check(before: _store, operations: operations, replacingReplica: false) {
            case .failure(let error):
                return .failure(error)
            case .success(let accepted):
                admission = accepted
            }
        }

        let checkpoints = ModelTreeCheckpoints(operations)
        var staged = _store.cloneStaging()
        for (idx, op) in operations.enumerated() {
            do {
                try op.apply(to: &staged)
                try checkpoints.check(staged, afterOperation: idx)
            } catch let error as StoreError {
                return .failure(.opFailed(opIndex: idx, source: error))
            } catch {
                return .failure(.opFailed(opIndex: idx, source: .operationError(error.localizedDescription)))
            }
        }
        if let refusal = checkpoints.finish(staged) {
            return .failure(.opFailed(opIndex: refusal.opIndex, source: refusal.error))
        }

        _store.commitStaging(staged, newRevision: newRevision)
        _lastAppliedRevision = newRevision
        admission?.run()
        return .success(newRevision)
    }

    /// Applies a sequence of mutation operations as an atomic transaction advancing from `baseRevision` to `baseRevision + 1` (§12.1).
    ///
    /// Semantics (§12.1, §26):
    /// 1. Rejects if `baseRevision` does not match the store's current committed revision (`TxnError.staleBaseRevision`).
    /// 2. Enforces `maxTransactionOperations` limit as a pre-check (`TxnError.maxOperationsExceeded`).
    /// 3. Applies all operations speculatively to a private staging copy of the store.
    /// 4. If any operation fails, the entire transaction is discarded with zero visible side-effects or partial changes on the store.
    /// 5. On full success, atomically commits staged mutations and advances the revision.
    public func apply(
        baseRevision: Revision,
        operations: [Operation]
    ) -> Result<Revision, TxnError> {
        lock.lock()
        defer { lock.unlock() }

        let currentRevision = _store.revision
        if baseRevision != currentRevision {
            return .failure(
                .staleBaseRevision(expected: currentRevision, actual: baseRevision)
            )
        }
        // A replica's revision can be set from a snapshot, so the store may legitimately sit at a
        // revision with no successor; refuse rather than trap (§12.1).
        guard let newRevision = baseRevision.checkedNext else {
            return .failure(.revisionExhausted(base: baseRevision))
        }

        return applyStaged(
            operations: operations,
            newRevision: newRevision
        )
    }

    /// Applies an authoritative commit, validating its base and target revisions.
    ///
    /// Accepts only `newRevision == baseRevision.next`. A coalesced delivery span belongs to
    /// `applyDelivered(record:)` and a resync snapshot to `applySnapshot(record:)` (§12.1).
    public func apply(record: Transaction) -> Result<Revision, TxnError> {
        applyCommitted(record: record).map(\.revision)
    }

    /// Applies an authoritative commit and atomically returns the committed snapshot.
    ///
    /// Callers that must hand the renderer a store matching exactly the transaction they just
    /// applied MUST use this instead of `apply(record:)` followed by a separate `currentSnapshot`
    /// read: those are two distinct critical sections, and an interleaved commit between them
    /// would pair a transaction with a store from a later revision (§22.2).
    public func applyCommitted(record: Transaction) -> Result<TransactionSnapshot, TxnError> {
        lock.lock()
        defer { lock.unlock() }

        guard let expected = record.baseRevision.checkedNext else {
            return .failure(.revisionExhausted(base: record.baseRevision))
        }
        guard record.newRevision == expected else {
            return .failure(
                .invalidNewRevision(expected: expected, actual: record.newRevision)
            )
        }

        return applyValidated(record: record)
    }

    /// Applies one frame of the live stream, and atomically returns the committed snapshot
    /// (§12.1, §20.4).
    ///
    /// This is the entry point for streamed transactions. A frame is either an authoritative commit
    /// (`newRevision == baseRevision.next`) or a coalesced scalar delta standing in for a run of
    /// them (`newRevision > baseRevision.next`, `record.isCoalesceable`). Both are legal for a
    /// replica and neither is authoritative, which is why they share an entry point; a span that is
    /// neither form is rejected rather than guessed at.
    ///
    /// A resync snapshot is deliberately not accepted here — its shape is indistinguishable from a
    /// replayed first transaction, so it may only be applied from explicit protocol context via
    /// `applySnapshot(record:)` (§18).
    public func applyDelivered(record: Transaction) -> Result<TransactionSnapshot, TxnError> {
        lock.lock()
        defer { lock.unlock() }

        // Classification happens on decoded input, so it must survive an exhausted base revision:
        // `baseRevision.next` would trap before either form could be rejected (§12.1).
        guard let expected = record.baseRevision.checkedNext else {
            return .failure(.revisionExhausted(base: record.baseRevision))
        }
        let isCommit = record.newRevision == expected
        let isDelta = record.newRevision > expected && record.isCoalesceable
        guard isCommit || isDelta else {
            return .failure(
                .invalidNewRevision(expected: expected, actual: record.newRevision)
            )
        }

        return applyValidated(record: record)
    }

    /// Applies a record whose delivery form has already been validated. Caller holds `lock`.
    private func applyValidated(record: Transaction) -> Result<TransactionSnapshot, TxnError> {
        let currentRevision = _store.revision
        if record.baseRevision != currentRevision {
            return .failure(
                .staleBaseRevision(
                    expected: currentRevision,
                    actual: record.baseRevision
                )
            )
        }

        return applyStaged(
            operations: record.operations,
            newRevision: record.newRevision
        ).map { _ in
            TransactionSnapshot(store: _store, revision: _lastAppliedRevision)
        }
    }

    /// Replaces the entire local replica from a resync snapshot transaction (§20.2).
    ///
    /// Snapshot transactions carry `base_revision == 0` and reconstruct the full tree at
    /// `new_revision`, regardless of the client's current revision.
    ///
    /// This bypasses the normal `base_revision` continuity check, so it MUST only be driven by an
    /// explicit `SERVER RESYNC_REQUIRED` (§18). Inferring "this is a snapshot" from
    /// `base_revision == 0` alone would let a stale or duplicated copy of the initial transaction
    /// wipe a live replica.
    public func applySnapshot(record: Transaction) -> Result<Revision, TxnError> {
        applyResyncSnapshot(record: record).map(\.revision)
    }

    /// Applies a resync snapshot and atomically returns the committed snapshot (§18, §20.2, §22.2).
    public func applyResyncSnapshot(record: Transaction) -> Result<TransactionSnapshot, TxnError> {
        prepareResyncSnapshot(record: record).flatMap(publishResyncSnapshot)
    }

    /// Rebuilds a resync snapshot off-lock, ready for `publishResyncSnapshot` (§18, §20.2, §22.2).
    ///
    /// A snapshot replaces the whole replica, so nothing but the store limits and the monotonic
    /// revision guard depends on current state: the rebuild — up to the §26 node limit — runs
    /// without the lock, and only the swap in `publishResyncSnapshot` is serialized. A caller that
    /// must decide whether the snapshot is still current therefore holds its own latch across the
    /// swap alone instead of across the entire rebuild (§22.2).
    public func prepareResyncSnapshot(
        record: Transaction
    ) -> Result<PreparedResyncSnapshot, TxnError> {
        lock.lock()
        let limits = _store.limits
        let lastAppliedRevision = _lastAppliedRevision
        let validator = _stagingValidator
        lock.unlock()

        guard record.baseRevision == .initial else {
            return .failure(
                .staleBaseRevision(expected: .initial, actual: record.baseRevision)
            )
        }

        // §12.1: committed revisions are monotonically increasing and never repeat downwards.
        // A snapshot may re-state the revision we already hold, but must never regress it.
        guard record.newRevision >= lastAppliedRevision else {
            return .failure(
                .invalidNewRevision(
                    expected: lastAppliedRevision,
                    actual: record.newRevision
                )
            )
        }

        let maxOps = limits.maxTransactionOperations
        if record.operations.count > maxOps {
            return .failure(.maxOperationsExceeded(limit: maxOps, actual: record.operations.count))
        }

        var admission: TransactionStagingAdmission?
        if let validator {
            switch validator.check(
                before: SemanticStore(limits: limits, revision: .initial),
                operations: record.operations,
                replacingReplica: true
            ) {
            case .failure(let error):
                return .failure(error)
            case .success(let accepted):
                admission = accepted
            }
        }

        let checkpoints = ModelTreeCheckpoints(record.operations)
        var staged = SemanticStore(limits: limits, revision: .initial)
        for (idx, op) in record.operations.enumerated() {
            do {
                try op.apply(to: &staged)
                try checkpoints.check(staged, afterOperation: idx)
            } catch let error as StoreError {
                return .failure(.opFailed(opIndex: idx, source: error))
            } catch {
                return .failure(
                    .opFailed(opIndex: idx, source: .operationError(error.localizedDescription))
                )
            }
        }
        if let refusal = checkpoints.finish(staged) {
            return .failure(.opFailed(opIndex: refusal.opIndex, source: refusal.error))
        }

        var committed = SemanticStore(limits: limits, revision: .initial)
        committed.commitStaging(staged, newRevision: record.newRevision)
        return .success(
            PreparedResyncSnapshot(store: committed, revision: record.newRevision, admission: admission)
        )
    }

    /// Publishes a prepared snapshot as the replica and returns the committed snapshot (§18, §22.2).
    public func publishResyncSnapshot(
        _ prepared: PreparedResyncSnapshot
    ) -> Result<TransactionSnapshot, TxnError> {
        lock.lock()
        defer { lock.unlock() }

        // Re-checked under the lock: another commit may have advanced the replica while this
        // snapshot was being rebuilt, and a snapshot must never regress the committed revision.
        guard prepared.revision >= _lastAppliedRevision else {
            return .failure(
                .invalidNewRevision(
                    expected: _lastAppliedRevision,
                    actual: prepared.revision
                )
            )
        }

        _store = prepared.store
        _lastAppliedRevision = prepared.revision
        prepared.admission?.run()
        return .success(TransactionSnapshot(store: _store, revision: _lastAppliedRevision))
    }

    /// Discards the replica for a session that will be renegotiated from scratch (§18).
    ///
    /// This is the one sanctioned way to regress the committed revision, and only a caller that
    /// has abandoned the session the replica mirrored may use it: a revision-zero `SERVER WELCOME`
    /// carries no snapshot, so nothing else will ever overwrite a tree inherited from a session
    /// that no longer exists. Every other path — including `applyResyncSnapshot` — keeps the
    /// monotonic revision guard of §12.1.
    public func resetReplica() {
        lock.lock()
        defer { lock.unlock() }
        _store = SemanticStore(limits: _store.limits, revision: .initial)
        _lastAppliedRevision = .initial
    }
}
