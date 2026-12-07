//
// TransactionStagingValidatorTests.swift
// SemanticModelTests
//
// The opt-in `TransactionStagingValidator` slot of `TransactionApplier` (§4 inv. 13, §12.1, §18,
// §22.2), tested with a profile-neutral recording validator so these tests move with the hook if it
// becomes its own prerequisite ticket: a refusal leaves no trace, an admission runs once and only
// after its transaction committed, a snapshot is judged from an empty replica, and a prepared
// snapshot that loses the publish revision guard never runs its admission.
//

import Foundation
import SemanticModel
import Testing

private final class RecordingValidator: TransactionStagingValidator, @unchecked Sendable {
    struct Call {
        let beforeRevision: Revision
        let beforeNodeCount: Int
        let operationCount: Int
        let replacingReplica: Bool
    }

    // `@unchecked Sendable`: every field is read and written under `lock`.
    private let lock = NSLock()
    private var calls: [Call] = []
    private var admitted: [String] = []
    private let refuse: Bool

    init(refuse: Bool = false) {
        self.refuse = refuse
    }

    var recordedCalls: [Call] { lock.withLock { calls } }
    var admissions: [String] { lock.withLock { admitted } }

    func check(
        before: SemanticStore,
        operations: [StoreOperation],
        replacingReplica: Bool
    ) -> Result<TransactionStagingAdmission?, TxnError> {
        let label = "ops=\(operations.count) replacing=\(replacingReplica)"
        lock.withLock {
            calls.append(Call(
                beforeRevision: before.revision,
                beforeNodeCount: before.nodeCount,
                operationCount: operations.count,
                replacingReplica: replacingReplica
            ))
        }
        if refuse {
            return .failure(.opFailed(opIndex: 0, source: .operationError("refused by test validator")))
        }
        return .success(TransactionStagingAdmission { [weak self] in
            self?.lock.withLock { self?.admitted.append(label) }
        })
    }
}

private func textNode(_ id: UInt64) -> StoreOperation {
    .createNode(id: NodeId(id), nodeType: .text, parentID: nil, childIndex: nil, properties: [Property]())
}

@Suite("TransactionApplier staging validator slot")
struct TransactionStagingValidatorTests {
    @Test("A refusal fails the whole transaction with its error and leaves the replica untouched")
    func refusalLeavesNoTrace() {
        let applier = TransactionApplier()
        let validator = RecordingValidator(refuse: true)
        applier.stagingValidator = validator
        let before = applier.currentSnapshot
        let result = applier.apply(baseRevision: .initial, operations: [textNode(1), textNode(2)])
        guard case .failure(.opFailed(0, .operationError("refused by test validator"))) = result else {
            Issue.record("expected the validator's refusal, got \(result)")
            return
        }
        #expect(applier.currentSnapshot == before)
        #expect(validator.admissions.isEmpty)
        #expect(validator.recordedCalls.count == 1)
    }

    @Test("An admission runs once, after its transaction committed, never for a failed one")
    func admissionRunsOnlyAfterCommit() {
        let applier = TransactionApplier()
        let validator = RecordingValidator()
        applier.stagingValidator = validator
        guard case .success = applier.apply(baseRevision: .initial, operations: [textNode(1)]) else {
            Issue.record("an accepted transaction commits")
            return
        }
        #expect(validator.admissions == ["ops=1 replacing=false"])
        // Accepted by the validator, then fails generic staging: no admission.
        if case .success = applier.apply(baseRevision: Revision(1), operations: [textNode(1)]) {
            Issue.record("a duplicate node id fails generically")
        }
        #expect(validator.admissions.count == 1)
        #expect(applier.lastAppliedRevision == Revision(1))
        // A stale base never reaches the validator.
        let callsBefore = validator.recordedCalls.count
        _ = applier.apply(baseRevision: .initial, operations: [textNode(9)])
        #expect(validator.recordedCalls.count == callsBefore)
    }

    @Test("A resync snapshot is judged from an empty replica and admitted on publish")
    func snapshotIsJudgedFromEmpty() {
        let applier = TransactionApplier()
        _ = applier.apply(baseRevision: .initial, operations: [textNode(1), textNode(2)])
        let validator = RecordingValidator()
        applier.stagingValidator = validator
        let snapshot = Transaction(baseRevision: .initial, newRevision: Revision(4), operations: [textNode(7)])
        guard case .success(let prepared) = applier.prepareResyncSnapshot(record: snapshot) else {
            Issue.record("the snapshot prepares")
            return
        }
        let call = validator.recordedCalls.last
        #expect(call?.replacingReplica == true)
        #expect(call?.beforeNodeCount == 0 && call?.beforeRevision == .initial)
        #expect(validator.admissions.isEmpty, "preparing admits nothing")
        guard case .success = applier.publishResyncSnapshot(prepared) else {
            Issue.record("the snapshot publishes")
            return
        }
        #expect(validator.admissions == ["ops=1 replacing=true"])
    }

    @Test("A prepared snapshot that loses the publish revision guard never runs its admission")
    func refusedPublishAdmitsNothing() {
        let applier = TransactionApplier()
        let validator = RecordingValidator()
        applier.stagingValidator = validator
        let older = Transaction(baseRevision: .initial, newRevision: Revision(5), operations: [textNode(1)])
        let newer = Transaction(baseRevision: .initial, newRevision: Revision(6), operations: [textNode(2), textNode(3)])
        guard case .success(let stale) = applier.prepareResyncSnapshot(record: older),
              case .success = applier.applyResyncSnapshot(record: newer) else {
            Issue.record("both snapshots prepare and the newer one publishes")
            return
        }
        #expect(validator.admissions == ["ops=2 replacing=true"])
        let published = applier.currentSnapshot
        guard case .failure(.invalidNewRevision) = applier.publishResyncSnapshot(stale) else {
            Issue.record("the older snapshot loses the revision guard")
            return
        }
        #expect(applier.currentSnapshot == published)
        #expect(validator.admissions == ["ops=2 replacing=true"], "the refused snapshot's admission never ran")
    }

    @Test("Clearing the slot restores the unvalidated applier")
    func clearingTheSlotRestoresTheDefault() {
        let applier = TransactionApplier()
        applier.stagingValidator = RecordingValidator(refuse: true)
        #expect(applier.stagingValidator != nil)
        applier.stagingValidator = nil
        guard case .success = applier.apply(baseRevision: .initial, operations: [textNode(1)]) else {
            Issue.record("an applier without a validator applies generically")
            return
        }
    }
}
