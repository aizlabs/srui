//
// MetricsStagingValidator.swift
// Metrics
//
// The capable client's apply-time check for `io.github.aizlabs.srui.metrics/1` (PX-071
// `metrics-profile.md` section 10.2): installed on the session's `TransactionApplier` only while
// the profile is negotiated and mapped (N2), it replays every transaction that can affect the
// profile through `MetricsTransactionCheck` on a staging copy of the committed replica, in the
// section 10.3 order, and refuses the whole transaction with `metrics_profile_violation:<rule>`
// (§4 inv. 13, §12.1, §26). The ledger (D1 series ids, S4 graphs) advances only for transactions
// that commit.
//
// Normative requirement: this target must NEVER import AppKit or Cocoa.
//

import Foundation
import SemanticModel

public final class MetricsStagingValidator: TransactionStagingValidator, @unchecked Sendable {
    public let namespace: MetricsNamespace

    // `@unchecked Sendable`: every mutable field below is read and written under `lock`.
    private let lock = NSLock()
    private var committedLedger: MetricsLedger
    private var snapshotsContinueHistory: Bool
    private var replayCount = 0
    private var skipCount = 0

    /// Starts from the ledger the client can reconstruct from `store` (spec 10.2: a client checks
    /// what it was sent; history from before it attached is the server's alone).
    ///
    /// `continuesSessionHistory` says whether that ledger is the history of the session the next
    /// resync snapshot belongs to: `true` for a same-session resume or resync, `false` for a fresh
    /// session or a replacement, whose first snapshot then replaces the ledger.
    public init(
        namespace: MetricsNamespace,
        seededFrom store: SemanticStore = SemanticStore(),
        continuesSessionHistory: Bool = false
    ) {
        self.namespace = namespace
        self.committedLedger = MetricsLedger(seededFrom: store, namespace: namespace)
        self.snapshotsContinueHistory = continuesSessionHistory
    }

    /// Whether a resync snapshot merges into this ledger (same session) rather than replacing it.
    public var continuesSessionHistory: Bool {
        lock.lock()
        defer { lock.unlock() }
        return snapshotsContinueHistory
    }

    /// Marks the ledger as the history of the session being resumed (same session, same
    /// namespace): later resync snapshots of it merge instead of replacing what was observed.
    public func continueSession() {
        lock.lock()
        snapshotsContinueHistory = true
        lock.unlock()
    }

    /// The ledger of every committed transaction this validator admitted.
    public var ledger: MetricsLedger {
        lock.lock()
        defer { lock.unlock() }
        return committedLedger
    }

    /// Transactions replayed through the profile check, and transactions skipped as unable to
    /// affect the profile (cost evidence; never read by the check itself).
    public var counts: (replayed: Int, skipped: Int) {
        lock.lock()
        defer { lock.unlock() }
        return (replayCount, skipCount)
    }

    public func check(
        before: SemanticStore,
        operations: [StoreOperation],
        replacingReplica: Bool
    ) -> Result<TransactionStagingAdmission?, TxnError> {
        lock.lock()
        let start = replacingReplica ? MetricsLedger() : committedLedger
        let mustReplay = replacingReplica
            || Self.mayAffectProfile(before: before, operations: operations, namespace: namespace)
        if mustReplay { replayCount += 1 } else { skipCount += 1 }
        lock.unlock()
        guard mustReplay else {
            return .success(nil)
        }

        var staged = before.cloneStaging()
        switch MetricsTransactionCheck.applyAll(
            store: &staged,
            namespace: namespace,
            ledger: start,
            operations: operations
        ) {
        case .success(let next):
            return .success(TransactionStagingAdmission { [weak self] in
                self?.install(next, fromSnapshot: replacingReplica)
            })
        case .failure(.profile(let violation, let index)):
            return .failure(.opFailed(opIndex: index, source: .operationError(violation.description)))
        case .failure(.generic(let error, let index)):
            return .failure(.opFailed(opIndex: index, source: error))
        }
    }

    /// A live transaction's ledger replaces the committed one (it was computed from it). A snapshot
    /// is replayed from an empty ledger, because it re-creates every graph and series it holds;
    /// within the same session its ledger is merged into the observed history (series ids stay
    /// used, the lifetime graph count never decreases), and otherwise it starts the history.
    private func install(_ ledger: MetricsLedger, fromSnapshot: Bool) {
        lock.lock()
        if fromSnapshot && snapshotsContinueHistory {
            committedLedger = committedLedger.merging(ledger)
        } else {
            committedLedger = ledger
        }
        if fromSnapshot { snapshotsContinueHistory = true }
        lock.unlock()
    }

    /// Whether a transaction on `before` can change anything a profile rule reads. A `false` answer
    /// is only given for transactions made entirely of
    ///
    /// - model operations on existing (or earlier created) models whose type is not a profile type,
    ///   and `CREATE_MODEL` of a non-profile type: they cannot change a profile model, a model's
    ///   type (S1's "backed by a standard Table model", S3's slot types) or any node;
    /// - property writes on an existing standard node outside every profile node's subtree, of a
    ///   property outside the profile namespace other than `model_ref`: S2 (profile property on a
    ///   standard node), S1 (fallback shape) and S3 (`model_ref` references) are the only rules
    ///   that read a standard node, and none of them reads such a property there.
    ///
    /// Node creation, deletion and moves always replay. The committed replica already holds every
    /// rule (each earlier transaction was judged), so a skipped transaction leaves every rule
    /// holding and the ledger unchanged.
    public static func mayAffectProfile(
        before: SemanticStore,
        operations: [StoreOperation],
        namespace ns: MetricsNamespace
    ) -> Bool {
        var created: [ModelId: TypeRef] = [:]
        func plainStandardWrite(_ id: NodeId, _ property: PropertyRef) -> Bool {
            guard property.namespaceID != ns.id, property != .modelRef,
                  let node = before.getNode(id), node.nodeType.namespaceID != ns.id else {
                return false
            }
            var parent = node.parentID
            var steps = 0
            while let current = parent {
                guard let ancestor = before.getNode(current), steps <= before.nodeCount else { return false }
                if ancestor.nodeType.namespaceID == ns.id { return false }
                parent = ancestor.parentID
                steps += 1
            }
            return true
        }
        for op in operations {
            switch op {
            case .createModel(let id, let type, _):
                if type.namespaceID == ns.id { return true }
                created[id] = type
            case .modelInsert(let id, _, _), .modelDelete(let id, _, _, _), .modelUpdate(let id, _, _),
                 .modelResetRange(let id, _, _, _):
                guard let type = before.getModel(id)?.modelType ?? created[id] else { return true }
                if type.namespaceID == ns.id { return true }
            case .setProperty(let id, let property, _), .clearProperty(let id, let property):
                if !plainStandardWrite(id, property) { return true }
            case .batchPropertySet(let id, let properties):
                for property in properties where !plainStandardWrite(id, property.property) {
                    return true
                }
            case .createNode, .deleteNode, .moveNode, .reorderChildren:
                return true
            }
        }
        return false
    }
}
