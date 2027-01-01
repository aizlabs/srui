//
// MetricsValidatorTests.swift
// MetricsTests
//
// The capable client's apply-time check for `io.github.aizlabs.srui.metrics/1` on the real
// `TransactionApplier` path (`metrics-profile.md` 10.2): refusals are whole-transaction apply
// failures carrying `metrics_profile_violation:<rule>` with no side effect, the ledger advances only
// for committed transactions, resync snapshots are judged from an empty replica, the skip predicate
// never skips a transaction a full replay would refuse, an applier without the validator is
// unchanged, and the section 10.3 order holds for content that breaks several rules. AppKit-free.
//

import Foundation
import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing

private let ns = MetricsFixtures.namespace

private func ruleOf(_ store: SemanticStore, _ ops: [StoreOperation], ledger: MetricsLedger = MetricsLedger()) -> MetricsRule? {
    var staged = store.cloneStaging()
    switch MetricsTransactionCheck.applyAll(store: &staged, namespace: ns, ledger: ledger, operations: ops) {
    case .success:
        return nil
    case .failure(let error):
        guard let rule = error.rule else {
            Issue.record("generic, not a profile rule: \(error)")
            return nil
        }
        return rule
    }
}

private func caseOps(_ fixture: String, _ name: String) throws -> [StoreOperation] {
    try MetricsFixtures.operations(MetricsFixtures.caseNamed(MetricsFixtures.load(fixture), name)["ops"])
}

private func cpuDescriptor(_ id: UInt64, slot: UInt64, unit: String) -> ModelItem {
    func p(_ local: UInt32) -> PropertyRef { ns.property(local) }
    return ModelItem(itemID: ItemId(id), value: .null, properties: [
        (p(17), .string("host/x\(id)")), (p(18), .string("X\(id)")), (p(19), .string("primary")),
        (p(20), .unsignedInt(slot)), (p(21), .string("interval")), (p(9), .unsignedInt(1000)),
        (p(10), .string("host")), (p(11), .string("host")), (p(1), .string(unit)),
    ])
}

private func applier(on store: SemanticStore, validated: Bool) -> (TransactionApplier, MetricsStagingValidator?) {
    let applier = TransactionApplier(store: store)
    guard validated else { return (applier, nil) }
    let validator = MetricsStagingValidator(namespace: ns, seededFrom: store)
    applier.stagingValidator = validator
    return (applier, validator)
}

@Suite("Metrics capable-client validator (PX-073)")
struct MetricsValidatorTests {
    @Test("A refused transaction fails the applier as a whole with the rule ID and no side effect")
    func refusalIsAWholeTransactionApplyFailure() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("05-window-bounds.json")
        let ops = try caseOps("05-window-bounds.json", "append-at-cap-without-eviction")

        let (capable, validator) = applier(on: store, validated: true)
        let before = capable.currentSnapshot
        let result = capable.apply(baseRevision: before.revision, operations: ops)
        guard case .failure(.opFailed(_, .operationError(let message))) = result else {
            Issue.record("expected a metrics refusal, got \(result)")
            return
        }
        #expect(message.hasPrefix("metrics_profile_violation:T6"), "\(message)")
        #expect(capable.currentSnapshot == before, "a refused transaction leaves the replica and revision untouched")
        #expect(validator?.ledger == MetricsLedger(seededFrom: store, namespace: ns))

        // A base client (no validator) applies the same transaction under the generic rules.
        let (base, _) = applier(on: store, validated: false)
        guard case .success = base.apply(baseRevision: before.revision, operations: ops) else {
            Issue.record("the base client accepts generically valid profile content")
            return
        }
    }

    @Test("The ledger advances only for committed transactions; refusals and failures leave it")
    func ledgerAdvancesOnlyOnCommit() throws {
        let (store, setupLedger) = try MetricsFixtures.capableSetupState("05-window-bounds.json")
        let (capable, validator) = applier(on: store, validated: true)
        let validatorLedger = try #require(validator).ledger
        #expect(validatorLedger.graphsCreated == setupLedger.graphsCreated)

        // The 17th graph is refused (S4) and the ledger is unchanged.
        let seventeenth = try caseOps("05-window-bounds.json", "seventeenth-graph-in-a-session")
        let sixteenth = try caseOps("05-window-bounds.json", "sixteenth-graph-in-a-session")
        let refusedRevision = capable.lastAppliedRevision
        if case .success = capable.apply(baseRevision: refusedRevision, operations: seventeenth) {
            Issue.record("a 17th graph must be refused")
        }
        #expect(validator?.ledger == validatorLedger)

        // A generically failing transaction (stale base revision never reaches the validator; a
        // duplicate node id does) leaves it too.
        let duplicate: [StoreOperation] = [.createNode(id: NodeId(1), nodeType: .text, parentID: nil, childIndex: nil, properties: [Property]())]
        if case .success = capable.apply(baseRevision: refusedRevision, operations: duplicate) {
            Issue.record("a duplicate node id must fail generically")
        }
        #expect(validator?.ledger == validatorLedger)

        // The graphs up to the 16th commit and each counts exactly once; then a 17th is refused.
        let created = sixteenth.filter {
            if case .createNode(_, let type, _, _, _) = $0 { return type == ns.seriesGraph }
            return false
        }.count
        guard case .success = capable.apply(baseRevision: refusedRevision, operations: sixteenth) else {
            Issue.record("a 16th graph is accepted")
            return
        }
        #expect(validator?.ledger.graphsCreated == validatorLedger.graphsCreated + created)
        #expect(validator?.ledger.graphsCreated == MetricsProfile.maxGraphsPerSession)
    }

    @Test("A resync snapshot is judged from an empty replica and resets the ledger to its content")
    func snapshotsAreJudgedFromEmpty() throws {
        let fixture = try MetricsFixtures.load("01-negotiated-cpu-graph.json")
        let setup = try MetricsFixtures.setupTransactions(fixture)
        let snapshotOps = setup.flatMap { $0 }
        let applier = TransactionApplier()
        let validator = MetricsStagingValidator(namespace: ns)
        applier.stagingValidator = validator

        let good = Transaction(baseRevision: .initial, newRevision: Revision(7), operations: snapshotOps)
        guard case .success = applier.applyResyncSnapshot(record: good) else {
            Issue.record("a valid snapshot is accepted")
            return
        }
        #expect(validator.ledger.graphsCreated == 1)
        #expect(validator.ledger.usedSeriesIDs.contains(1))

        // A snapshot whose fill leaves a sample with properties is refused (T2) and not published.
        var bad = snapshotOps
        bad.append(.modelInsert(id: ModelId(101), index: 5, items: [
            ModelItem(itemID: ItemId(5000), value: .float64(1), properties: [(PropertyRef.label, .string("x"))]),
        ]))
        let before = applier.currentSnapshot
        let refused = applier.applyResyncSnapshot(record: Transaction(baseRevision: .initial, newRevision: Revision(8), operations: bad))
        guard case .failure(.opFailed(_, .operationError(let message))) = refused else {
            Issue.record("expected a refusal, got \(refused)")
            return
        }
        #expect(message.hasPrefix("metrics_profile_violation:T2"), "\(message)")
        #expect(applier.currentSnapshot == before)
        #expect(validator.ledger.graphsCreated == 1)
    }

    @Test("An applier without a validator behaves exactly as before on every fixture transaction")
    func noValidatorChangesNothing() throws {
        for name in try MetricsFixtures.names() {
            let fixture = try MetricsFixtures.load(name)
            var plain = SemanticStore()
            for ops in try MetricsFixtures.setupTransactions(fixture) {
                let applier = TransactionApplier(store: plain)
                guard case .success = applier.apply(baseRevision: plain.revision, operations: ops) else {
                    Issue.record("\(name): setup applies generically")
                    return
                }
                var direct = plain
                _ = direct.applyTransaction(baseRevision: plain.revision, operations: ops)
                #expect(applier.store == direct, "\(name): an unvalidated applier equals the generic store")
                plain = applier.store
            }
        }
    }

    @Test("Profile operation rules are reported before the generic checks of the same operation")
    func operationRulesPrecedeGenericChecks() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        let slot = ModelId(101)
        // A total_count-0 reset over a held sample is T5, not a generic success.
        #expect(ruleOf(store, [.modelResetRange(id: slot, startIndex: 0, items: [ModelItem(itemID: ItemId(0), value: .float64(1))], totalCount: 0)]) == .T5)
        // An offset equal to its held neighbour is T1, ahead of the generic duplicate id.
        #expect(ruleOf(store, [.modelInsert(id: slot, index: 5, items: [ModelItem(itemID: ItemId(4000), value: .float64(1))])]) == .T1)
        var base = store
        if case .success = base.applyTransaction(baseRevision: store.revision, operations: [
            .modelInsert(id: slot, index: 5, items: [ModelItem(itemID: ItemId(4000), value: .float64(1))]),
        ]) {
            Issue.record("a base client reaches the generic duplicate-id failure")
        }
        // -0.0 on a share axis is refused by the sign bit (T3), +0.0 is accepted.
        let append = { (v: Double) -> [StoreOperation] in
            [.modelInsert(id: slot, index: 5, items: [ModelItem(itemID: ItemId(5000), value: .float64(v))])]
        }
        #expect(ruleOf(store, append(-0.0)) == .T3)
        #expect(ruleOf(store, append(0.0)) == nil)
        #expect(ruleOf(store, append(100.0)) == nil)
        #expect(ruleOf(store, append(100.000001)) == .T3)
        #expect(ruleOf(store, append(.nan)) == .T2)
    }

    @Test("Each descriptor reports D1 before D2")
    func descriptorReportsD1BeforeD2() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        let insert = { (item: ModelItem) -> [StoreOperation] in [.modelInsert(id: ModelId(100), index: 1, items: [item])] }
        #expect(ruleOf(store, insert(cpuDescriptor(9, slot: 101, unit: "bytes"))) == .D1)
        #expect(ruleOf(store, insert(cpuDescriptor(9, slot: 101, unit: "percent"))) == .D1)
        #expect(ruleOf(store, insert(cpuDescriptor(9, slot: 102, unit: "bytes"))) == .D2)
        #expect(ruleOf(store, insert(cpuDescriptor(9, slot: 102, unit: "percent"))) == nil)
    }

    @Test("A graph's models are referenced by that graph only (S3), wherever the other node stands")
    func anotherNodeMayNotNameAGraphsModel() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        let root = try #require(store.rootIDs.first)
        for (id, model) in [(UInt64(7), UInt64(100)), (9000, 101), (9000, 118)] where store.getNode(NodeId(id)) == nil {
            func table(_ model: UInt64) -> StoreOperation {
                .createNode(id: NodeId(id), nodeType: .table, parentID: root, properties: [
                    Property(property: .modelRef, value: .unsignedInt(model))])
            }
            #expect(ruleOf(store, [table(model)]) == .S3, "node \(id) names model \(model)")
            #expect(ruleOf(store, [table(119)]) == nil, "the fallback's own model is not the graph's")
        }
    }

    @Test("A rebound slot keeps no sample of its previous series (D4 interpretation of PX-072)")
    func reboundSlotKeepsNoOldSample() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        let slot = ModelId(101)
        let append = { (offset: UInt64) -> StoreOperation in
            .modelInsert(id: slot, index: 0, items: [ModelItem(itemID: ItemId(offset), value: .float64(1))])
        }
        let unbind = StoreOperation.modelDelete(id: ModelId(100), index: 0, count: 1, itemIds: [])
        let empty = { (count: UInt64) -> StoreOperation in .modelDelete(id: slot, index: 0, count: count, itemIds: []) }
        let rebind = StoreOperation.modelInsert(id: ModelId(100), index: 0, items: [cpuDescriptor(2, slot: 101, unit: "percent")])
        let fallbackRows = StoreOperation.modelDelete(id: ModelId(119), index: 0, count: 5, itemIds: [])
        #expect(ruleOf(store, [empty(5), append(5000), unbind, rebind, fallbackRows]) == .D4)
        #expect(ruleOf(store, [unbind, empty(5), rebind, append(9000), fallbackRows]) == nil)
        // Rebinding without emptying: the old samples remain under the new series.
        #expect(ruleOf(store, [unbind, rebind, fallbackRows]) == .D4)
    }

    @Test("A refusal is latched: every later operation and the end report the first refusal")
    func refusalsAreLatched() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        var staged = store.cloneStaging()
        var check = MetricsTransactionCheck(store: staged, namespace: ns, ledger: MetricsLedger())
        let update = StoreOperation.modelUpdate(id: ModelId(101), index: 0, items: [ModelItem(itemID: ItemId(0), value: .float64(1))])
        #expect(throws: MetricsCheckError.self) { try check.apply(update, to: &staged) }
        let fine = StoreOperation.setProperty(id: NodeId(10), property: .label, value: .string("CPU"))
        do {
            try check.apply(fine, to: &staged)
            Issue.record("a latched check refuses every later operation")
        } catch let error as MetricsCheckError {
            #expect(error.rule == .T5)
        }
        #expect(throws: MetricsCheckError.self) { _ = try check.finish(staged) }
    }

    @Test("Series ids are never reused within the session the client saw (D1)")
    func seriesIDsAreNeverReused() throws {
        let (store, ledger) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        let slot = ModelId(101)
        let removeAndReadd: [StoreOperation] = [
            .modelDelete(id: ModelId(100), index: 0, count: 1, itemIds: []),
            .modelDelete(id: slot, index: 0, count: 5, itemIds: []),
            .modelDelete(id: ModelId(119), index: 0, count: 5, itemIds: []),
            .modelInsert(id: ModelId(100), index: 0, items: [cpuDescriptor(1, slot: 101, unit: "percent")]),
        ]
        // In one transaction the id is still held at the insert's operation boundary? No: it was
        // deleted first, so the ledger (which saw id 1 at setup) refuses its reuse.
        #expect(ruleOf(store, removeAndReadd, ledger: ledger) == .D1)
        var fresh = removeAndReadd
        fresh[3] = .modelInsert(id: ModelId(100), index: 0, items: [cpuDescriptor(2, slot: 101, unit: "percent")])
        #expect(ruleOf(store, fresh, ledger: ledger) == nil)
    }

    @Test("Length and interval limits refuse exactly one past the bound (G1, U1)")
    func limitsRefuseExactlyPastTheBound() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("07-unsupported-client-fallback.json")
        let gauge = NodeId(40)
        let graph = NodeId(10)
        func set(_ node: NodeId, _ property: PropertyRef, _ value: Value) -> [StoreOperation] {
            [.setProperty(id: node, property: property, value: value)]
        }
        for node in [gauge, graph] {
            #expect(ruleOf(store, set(node, .label, .string(String(repeating: "l", count: 64)))) == nil)
            #expect(ruleOf(store, set(node, .label, .string(String(repeating: "l", count: 65)))) == .G1)
            #expect(ruleOf(store, set(node, .label, .string(""))) == .G1)
            #expect(ruleOf(store, set(node, .valueDescription, .string(String(repeating: "d", count: 512)))) == nil)
            #expect(ruleOf(store, set(node, .valueDescription, .string(String(repeating: "d", count: 513)))) == .G1)
        }
        let interval = ns.property(MetricsPropertyID.intervalMs)
        #expect(ruleOf(store, set(gauge, interval, .unsignedInt(49))) == .U1)
        #expect(ruleOf(store, set(gauge, interval, .unsignedInt(50))) == nil)
        #expect(ruleOf(store, set(gauge, interval, .unsignedInt(300_000))) == nil)
        #expect(ruleOf(store, set(gauge, interval, .unsignedInt(300_001))) == .U1)
        let window = ns.property(MetricsPropertyID.windowMs)
        #expect(ruleOf(store, set(graph, window, .unsignedInt(999))) == .G1)
        #expect(ruleOf(store, set(graph, window, .unsignedInt(900_000))) == nil)
        #expect(ruleOf(store, set(graph, window, .unsignedInt(900_001))) == .G1)
    }

    @Test("A repeated gap reason is refused right after a gap at offset 0 (T4)")
    func repeatedGapAfterOffsetZero() throws {
        let (store, _) = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json")
        let gap = { (offset: UInt64, reason: GapReason) in ModelItem(itemID: ItemId(offset), value: .unsignedInt(reason.rawValue)) }
        // Slot 102 is unbound: the per-operation T4 is reported before the end-of-transaction D4.
        #expect(ruleOf(store, [.modelInsert(id: ModelId(102), index: 0, items: [gap(0, .warmingUp), gap(1000, .warmingUp)])]) == .T4)
        #expect(ruleOf(store, [.modelInsert(id: ModelId(102), index: 0, items: [gap(0, .warmingUp), gap(1000, .stale)])]) == .D4)
        // Fixture 01's own series starts with a warming_up gap at offset 0.
        var emptied = store
        _ = emptied.applyTransaction(baseRevision: store.revision, operations: [
            .modelDelete(id: ModelId(101), index: 1, count: 4, itemIds: []),
        ])
        #expect(emptied.getModel(ModelId(101))?.itemCount == 1)
        #expect(ruleOf(emptied, [.modelInsert(id: ModelId(101), index: 1, items: [gap(1000, .warmingUp)])]) == .T4)
    }

    @Test("A same-session snapshot merges into the observed history; a fresh session's first snapshot replaces it")
    func snapshotLedgerContinuity() throws {
        let setup = try MetricsFixtures.setupTransactions(try MetricsFixtures.load("01-negotiated-cpu-graph.json"))
        // The same graph with no series: what a snapshot taken after series 1 was removed holds.
        let emptied = setup.flatMap { $0 }.filter { op in
            if case .modelInsert(let id, _, _) = op { return ![100, 101, 119].contains(id.value) }
            return true
        }
        var outcomes: [Bool: MetricsLedger] = [:]
        for continues in [true, false] {
            let applier = TransactionApplier()
            let validator = MetricsStagingValidator(namespace: ns)
            applier.stagingValidator = validator
            for ops in setup {
                guard case .success = applier.apply(baseRevision: applier.lastAppliedRevision, operations: ops) else {
                    Issue.record("setup commits")
                    return
                }
            }
            #expect(validator.ledger.usedSeriesIDs.contains(1) && validator.ledger.graphsCreated == 1)
            if continues { validator.continueSession() }
            let snapshot = Transaction(baseRevision: .initial, newRevision: applier.lastAppliedRevision.next, operations: emptied)
            guard case .success = applier.applyResyncSnapshot(record: snapshot) else {
                Issue.record("the snapshot is accepted")
                return
            }
            #expect(validator.continuesSessionHistory, "after a snapshot the ledger is the current session's")
            outcomes[continues] = validator.ledger
            let reuse = applier.apply(baseRevision: applier.lastAppliedRevision, operations: [
                .modelInsert(id: ModelId(100), index: 0, items: [cpuDescriptor(1, slot: 101, unit: "percent")]),
            ])
            if continues {
                guard case .failure(.opFailed(_, .operationError(let message))) = reuse else {
                    Issue.record("series id 1 was used earlier in this session: \(reuse)")
                    continue
                }
                #expect(message.hasPrefix("metrics_profile_violation:D1"), "\(message)")
            } else if case .failure(let error) = reuse {
                Issue.record("a fresh session has no history of series 1: \(error)")
            }
        }
        #expect(outcomes[true]?.usedSeriesIDs.contains(1) == true && outcomes[true]?.graphsCreated == 1)
        #expect(outcomes[false]?.usedSeriesIDs.contains(1) == false && outcomes[false]?.graphsCreated == 1)
    }

    @Test("Ledgers merge by union of series ids and the larger graph count")
    func ledgersMerge() {
        var a = MetricsLedger()
        var b = MetricsLedger()
        for id: UInt64 in [1, 2, 3, 10] { a.usedSeriesIDs.insert(id) }
        for id: UInt64 in [4, 5, 11, .max] { b.usedSeriesIDs.insert(id) }
        a.graphsCreated = 3
        b.graphsCreated = 2
        let merged = a.merging(b)
        #expect(merged.graphsCreated == 3)
        #expect([1, 2, 3, 4, 5, 10, 11, UInt64.max].allSatisfy { merged.usedSeriesIDs.contains($0) })
        #expect(!merged.usedSeriesIDs.contains(6) && !merged.usedSeriesIDs.contains(12))
        #expect(merged.usedSeriesIDs.intervalCount == 3, "1-5, 10-11 and max coalesce")
        #expect(b.merging(a) == merged)
    }

    @Test("Id intervals merge and never forget")
    func idIntervalsMerge() {
        var ids = IdIntervals()
        for id: UInt64 in [1, 2, 3, 10, 5, 4] { ids.insert(id) }
        #expect(ids.intervalCount == 2)
        #expect((1...5).allSatisfy { ids.contains($0) })
        #expect(!ids.contains(6) && !ids.contains(0) && ids.contains(10))
        for id: UInt64 in 6..<10 { ids.insert(id) }
        #expect(ids.intervalCount == 1)
        ids.insert(.max)
        ids.insert(.max - 1)
        #expect(ids.contains(.max) && ids.intervalCount == 2)
        ids.insert(0)
        #expect(ids.contains(0) && ids.intervalCount == 2)
    }
}

// MARK: - Skip predicate differential

private struct XorShift {
    var state: UInt64
    mutating func next() -> UInt64 {
        state ^= state << 13
        state ^= state >> 7
        state ^= state << 17
        return state
    }
    mutating func below(_ n: Int) -> Int { Int(next() % UInt64(n)) }
}

@Suite("Metrics staging validator skip predicate (PX-073)")
struct MetricsSkipPredicateTests {
    private static func randomOp(_ rng: inout XorShift, _ store: SemanticStore) -> StoreOperation {
        let nodeIDs = [1, 10, 11, 20, 21, 40, 41, 42, 43, 99, 500].map { NodeId(UInt64($0)) }
        let modelIDs = [100, 101, 102, 118, 119, 200, 201, 219, 300, 900].map { ModelId(UInt64($0)) }
        let properties: [PropertyRef] = [
            .label, .valueDescription, .text, .modelRef, .visibility, .accessibleDescription,
            ns.property(3), ns.property(13), ns.property(12), PropertyRef(namespaceID: 7, localID: 1),
        ]
        let values: [Value] = [.string("x"), .unsignedInt(119), .unsignedInt(100), .float64(1), .float64(-1), .null,
                               .enumToken(.visibilityHidden)]
        let types: [TypeRef] = [.text, .table, .row, .progress, ns.gauge, ns.seriesGraph, ns.type(9)]
        let node = nodeIDs[rng.below(nodeIDs.count)]
        let model = modelIDs[rng.below(modelIDs.count)]
        let property = properties[rng.below(properties.count)]
        let value = values[rng.below(values.count)]
        let item = ModelItem(itemID: ItemId(UInt64(rng.below(20_000))), value: [Value.float64(2), .unsignedInt(2), .null, .list(["a", "b", "c"])][rng.below(4)])
        switch rng.below(11) {
        case 0, 1: return .setProperty(id: node, property: property, value: value)
        case 2: return .clearProperty(id: node, property: property)
        case 3: return .batchPropertySet(id: node, properties: [Property(property: property, value: value)])
        case 4: return .createNode(id: NodeId(UInt64(1000 + rng.below(50))), nodeType: types[rng.below(types.count)], parentID: nodeIDs[rng.below(nodeIDs.count)], childIndex: nil, properties: [Property]())
        case 5: return .deleteNode(id: node)
        case 6: return .moveNode(id: node, newParentID: nodeIDs[rng.below(nodeIDs.count)], newChildIndex: nil)
        case 7: return .modelInsert(id: model, index: store.getModel(model)?.itemCount ?? 0, items: [item])
        case 8: return .modelDelete(id: model, index: 0, count: UInt64(1 + rng.below(2)), itemIds: [])
        case 9: return .modelUpdate(id: model, index: 0, items: [item])
        default: return .createModel(id: ModelId(UInt64(2000 + rng.below(50))), modelType: [TypeRef.table, ns.sampleSeries, ns.seriesSet][rng.below(3)], itemCount: 0)
        }
    }

    @Test("Every skipped transaction is one a full replay accepts with the ledger unchanged")
    func skippedTransactionsAreAlwaysAccepted() throws {
        var rng = XorShift(state: 0x9E37_79B9_7F4A_7C15)
        var skipped = 0
        var replayed = 0
        var genericFailures = 0
        for name in ["01-negotiated-cpu-graph.json", "04-gaps-and-staleness.json", "05-window-bounds.json", "07-unsupported-client-fallback.json", "08-independent-panels.json"] {
            let (store, ledger) = try MetricsFixtures.capableSetupState(name)
            for _ in 0..<6_000 {
                let ops = (0...rng.below(3)).map { _ in Self.randomOp(&rng, store) }
                var generic = store.cloneStaging()
                if (try? generic.apply(ops)) == nil {
                    genericFailures += 1
                    continue
                }
                var staged = store.cloneStaging()
                let full = MetricsTransactionCheck.applyAll(store: &staged, namespace: ns, ledger: ledger, operations: ops)
                if MetricsStagingValidator.mayAffectProfile(before: store, operations: ops, namespace: ns) {
                    replayed += 1
                    continue
                }
                skipped += 1
                guard case .success(let next) = full else {
                    Issue.record("\(name): skipped a transaction a capable client refuses: \(ops) -> \(full)")
                    continue
                }
                #expect(next == ledger, "\(name): a skipped transaction leaves the ledger unchanged")
            }
        }
        print("metrics skip differential: skipped=\(skipped) replayed=\(replayed) genericFailures=\(genericFailures)")
        #expect(skipped > 500)
        #expect(replayed > 1_000)
    }
}
