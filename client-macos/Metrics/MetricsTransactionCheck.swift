//
// MetricsTransactionCheck.swift
// Metrics
//
// Capable-client profile rules S, G, D, T and U in the normative evaluation order (PX-071
// `metrics-profile.md` sections 10.1-10.3), a line-for-line port of the Rust SDK's
// `srui_sdk::metrics::validate::TransactionCheck`, so Rust and Swift report the same
// `metrics_profile_violation:<rule>` for any content (spec 10.3). For every operation it runs the
// profile operation rules against the replica before the operation (step 1.1), then the generic
// store apply every client runs (step 1.2, §13, §26), then the profile counts (step 1.3); at the
// end of the transaction it runs the end rules (steps 2 and 3).
//
// Two facts cannot be read from a store: series ids used earlier in the session (D1) and the
// number of `SeriesGraph` nodes ever created (S4). They live in a `MetricsLedger` that a successful
// check returns and the caller keeps for the next transaction.
//
// Normative requirement: this target must NEVER import AppKit or Cocoa (spec 10.4).
//

import Foundation
import SemanticModel

// MARK: - Ledger

/// A set of u64 ids stored as disjoint, non-adjacent inclusive intervals, so monotonically assigned
/// series ids cost one entry however many a session creates (D1 "never reused").
public struct IdIntervals: Equatable, Sendable {
    /// Sorted by `lowerBound`; disjoint and non-adjacent.
    private var ranges: [ClosedRange<UInt64>] = []

    public init() {}

    /// Index of the last range whose lower bound is <= id, if any.
    private func floorIndex(_ id: UInt64) -> Int? {
        var lo = 0
        var hi = ranges.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if ranges[mid].lowerBound <= id { lo = mid + 1 } else { hi = mid }
        }
        return lo == 0 ? nil : lo - 1
    }

    public func contains(_ id: UInt64) -> Bool {
        guard let index = floorIndex(id) else { return false }
        return ranges[index].contains(id)
    }

    /// Inserts `id`, merging adjacent intervals.
    public mutating func insert(_ id: UInt64) {
        if contains(id) { return }
        let left = floorIndex(id)
        let joinsLeft = left.map { ranges[$0].upperBound &+ 1 == id && ranges[$0].upperBound != .max } ?? false
        let rightIndex = (left ?? -1) + 1
        let joinsRight = rightIndex < ranges.count && id != .max && ranges[rightIndex].lowerBound == id + 1
        switch (joinsLeft, joinsRight) {
        case (true, true):
            let merged = ranges[left!].lowerBound...ranges[rightIndex].upperBound
            ranges.replaceSubrange(left!...rightIndex, with: [merged])
        case (true, false):
            ranges[left!] = ranges[left!].lowerBound...id
        case (false, true):
            ranges[rightIndex] = id...ranges[rightIndex].upperBound
        case (false, false):
            ranges.insert(id...id, at: rightIndex)
        }
    }

    /// Number of stored intervals (memory, not ids).
    public var intervalCount: Int { ranges.count }

    /// Every id of `self` and of `other`, coalesced: O((n + m) log(n + m)).
    public func union(_ other: IdIntervals) -> IdIntervals {
        let all = (ranges + other.ranges).sorted { $0.lowerBound < $1.lowerBound }
        var out: [ClosedRange<UInt64>] = []
        out.reserveCapacity(all.count)
        for range in all {
            if let last = out.last, last.upperBound == .max || range.lowerBound <= last.upperBound + 1 {
                out[out.count - 1] = last.lowerBound...Swift.max(last.upperBound, range.upperBound)
            } else {
                out.append(range)
            }
        }
        var merged = IdIntervals()
        merged.ranges = out
        return merged
    }
}

/// Session-lifetime facts the rules need and a store does not hold (D1, S4).
public struct MetricsLedger: Equatable, Sendable {
    /// Every descriptor item id a `SeriesSet` has held in this session, as far as this client saw.
    public var usedSeriesIDs = IdIntervals()
    /// `SeriesGraph` nodes created in this session, as far as this client saw.
    public var graphsCreated = 0

    public init() {}

    /// The history of one session observed in two parts: every series id either saw stays used,
    /// and the lifetime graph count is the larger one (a lower bound of the truth, never above it).
    public func merging(_ other: MetricsLedger) -> MetricsLedger {
        var merged = MetricsLedger()
        merged.usedSeriesIDs = usedSeriesIDs.union(other.usedSeriesIDs)
        merged.graphsCreated = Swift.max(graphsCreated, other.graphsCreated)
        return merged
    }

    /// The ledger a client can reconstruct from a replica it did not watch being built: the graphs
    /// and series ids it holds. A client never learns history it was not sent (spec 10.2).
    public init(seededFrom store: SemanticStore, namespace ns: MetricsNamespace) {
        for node in MetricsStoreAccess.nodesInIDOrder(store, ofType: ns.seriesGraph) {
            graphsCreated += 1
            if let set = node.getProperty(.modelRef)?.asUnsignedInt,
               let model = store.getModel(ModelId(set)), model.modelType == ns.seriesSet {
                for (_, item) in model.iterCachedItems() {
                    usedSeriesIDs.insert(item.itemID.value)
                }
            }
        }
    }
}

// MARK: - Errors

/// Why a transaction was refused: a profile rule, or a generic failure every client reaches
/// without the profile (§12.1, §26). `opIndex` is the operation the check failed at; end-rule
/// refusals report the transaction's last operation.
public enum MetricsCheckError: Error, Equatable, Sendable, CustomStringConvertible {
    case profile(MetricsViolation, opIndex: Int)
    case generic(StoreError, opIndex: Int)

    public var rule: MetricsRule? {
        if case .profile(let violation, _) = self { return violation.rule }
        return nil
    }

    public var opIndex: Int {
        switch self {
        case .profile(_, let index), .generic(_, let index): return index
        }
    }

    public var description: String {
        switch self {
        case .profile(let violation, _): return violation.description
        case .generic(let error, _): return error.description
        }
    }
}

// MARK: - Store access helpers

enum MetricsStoreAccess {
    /// Every node of the store, or those of one type, in ascending id order. Every node is a root
    /// or a descendant of one.
    static func nodesInIDOrder(_ store: SemanticStore, ofType type: TypeRef? = nil) -> [Node] {
        // The ids are sorted, not the nodes: this runs for every commit, and a node is far larger.
        var ids: [UInt64] = []
        ids.reserveCapacity(store.nodeCount)
        var pending = store.rootIDs
        while let id = pending.popLast() {
            guard let node = store.getNode(id) else { continue }
            if type == nil || node.nodeType == type { ids.append(id.value) }
            pending.append(contentsOf: node.orderedChildren)
        }
        ids.sort()
        return ids.compactMap { store.getNode(NodeId($0)) }
    }

    /// A model's held items in index order (the whole contents of a dense model).
    static func heldItems(_ store: SemanticStore, _ id: ModelId) -> [ModelItem] {
        store.getModel(id)?.iterCachedItems().map(\.1) ?? []
    }
}

func metricsUInt(_ value: Value?) -> UInt64? {
    if case .unsignedInt(let u)? = value { return u }
    return nil
}

func metricsString(_ value: Value?) -> String? {
    if case .string(let s)? = value { return s }
    return nil
}

func metricsFloat(_ value: Value?) -> Double? {
    if case .float64(let f)? = value { return f }
    return nil
}

private func textIn(_ value: Value?, _ lo: Int, _ hi: Int) -> Bool {
    guard let s = metricsString(value) else { return false }
    return (lo...hi).contains(s.utf8.count)
}

/// `^[a-z0-9][a-z0-9._:/-]{0,63}$` (spec 5.6).
func isMetricsKey(_ s: String) -> Bool {
    let bytes = Array(s.utf8)
    func firstOK(_ b: UInt8) -> Bool { (b >= 0x61 && b <= 0x7A) || (b >= 0x30 && b <= 0x39) }
    guard !bytes.isEmpty, bytes.count <= 64, firstOK(bytes[0]) else { return false }
    return bytes.dropFirst().allSatisfy { b in
        firstOK(b) || b == UInt8(ascii: ".") || b == UInt8(ascii: "_") || b == UInt8(ascii: ":")
            || b == UInt8(ascii: "/") || b == UInt8(ascii: "-")
    }
}

private func modelType(_ store: SemanticStore, _ id: UInt64?) -> TypeRef? {
    id.flatMap { store.getModel(ModelId($0))?.modelType }
}

/// A value kind of spec 4.2's table (S2).
enum MetricsValueKind {
    case string, uint, float, record, list, enumToken

    func matches(_ value: Value) -> Bool {
        switch (self, value) {
        case (.string, .string), (.uint, .unsignedInt), (.float, .float64), (.record, .record),
             (.list, .list), (.enumToken, .enumToken):
            return true
        default:
            return false
        }
    }

    var name: String {
        switch self {
        case .string: return "string"
        case .uint: return "uint64"
        case .float: return "float64"
        case .record: return "small record"
        case .list: return "list"
        case .enumToken: return "enum token"
        }
    }
}

/// The tabled kind of a property admitted on a profile node (spec 4.2); `nil` for properties no
/// profile node admits.
func metricsPropertyKind(_ ns: MetricsNamespace, _ property: PropertyRef) -> MetricsValueKind? {
    if property == .label || property == .valueDescription { return .string }
    if property == .visibility { return .enumToken }
    if property == .modelRef { return .uint }
    guard property.namespaceID == ns.id else { return nil }
    typealias P = MetricsPropertyID
    switch property.localID {
    case P.unit, P.metricState, P.axisIntent, P.denominator, P.subjectKey, P.subjectLabel,
         P.seriesKey, P.seriesLabel, P.seriesAxis, P.sampleKind:
        return .string
    case P.metricValue, P.rangeMin, P.rangeMax:
        return .float
    case P.sampleUnixMs, P.intervalMs, P.epochUnixMs, P.windowMs, P.samplesModel:
        return .uint
    case P.primaryAxis, P.secondaryAxis:
        return .record
    case P.sampleModels:
        return .list
    default:
        return nil
    }
}

/// A parsed `AxisSpec` (G2).
public struct MetricsAxis: Equatable, Sendable {
    public let unit: MetricsUnit
    public let intent: MetricsAxisIntent
    /// `range_max` of a `share` axis (its `range_min` is exactly 0.0).
    public let rangeMax: Double?
}

private func fail<T>(_ rule: MetricsRule, _ detail: String) throws -> T {
    throw MetricsViolation(rule, detail)
}

/// Parses an `AxisSpec` record (G2).
func parseMetricsAxis(_ ns: MetricsNamespace, _ value: Value) throws -> MetricsAxis {
    guard case .record(let record) = value, record.typeRef == ns.axisSpec else {
        return try fail(.G2, "an axis is an AxisSpec record")
    }
    typealias P = MetricsPropertyID
    let allowed: Set<PropertyRef> = [
        ns.property(P.unit), ns.property(P.axisIntent), ns.property(P.rangeMin), ns.property(P.rangeMax),
    ]
    var seen = Set<PropertyRef>()
    for property in record.properties {
        if !allowed.contains(property.property) || !seen.insert(property.property).inserted {
            return try fail(.G2, "property \(property.property) not admitted here")
        }
    }
    func get(_ local: UInt32) -> Value? {
        record.properties.first { $0.property == ns.property(local) }?.value
    }
    if get(P.unit) == nil || get(P.axisIntent) == nil {
        return try fail(.G2, "an AxisSpec has a unit and an intent")
    }
    guard let unit = metricsString(get(P.unit)).flatMap(MetricsUnit.init(rawValue:)) else {
        return try fail(.G2, "unknown unit")
    }
    guard let intent = metricsString(get(P.axisIntent)).flatMap(MetricsAxisIntent.init(rawValue:)) else {
        return try fail(.G2, "unknown axis intent")
    }
    let hasRange = get(P.rangeMin) != nil || get(P.rangeMax) != nil
    if intent == .share {
        if let lo = metricsFloat(get(P.rangeMin)), let hi = metricsFloat(get(P.rangeMax)),
           lo == 0, lo.sign == .plus, hi.isFinite, hi > 0, hi <= MetricsProfile.maxAbsValue {
            return MetricsAxis(unit: unit, intent: intent, rangeMax: hi)
        }
        return try fail(.G2, "a share axis needs range_min 0.0 and a finite range_max > 0")
    }
    if hasRange {
        return try fail(.G2, "a \(intent.rawValue) axis has no range")
    }
    return MetricsAxis(unit: unit, intent: intent, rangeMax: nil)
}

/// T3 / U2: the sign bit decides for non-negative axes (`-0.0` included, spec 5.5); a share above
/// its range is refused, not clamped.
func checkMetricsDomain(_ value: Double, _ axis: MetricsAxis, _ rule: MetricsRule) throws {
    if (axis.intent == .share || axis.intent == .zeroBased) && value.sign == .minus {
        try fail(rule, "negative value \(value) on a \(axis.intent.rawValue) axis") as Void
    }
    if let max = axis.rangeMax, value > max {
        try fail(rule, "value \(value) above range_max \(max)") as Void
    }
}

/// Slot -> bound series id for every graph (D4's bindings).
private func slotBindings(_ store: SemanticStore, _ ns: MetricsNamespace) -> [ModelId: ItemId] {
    var out: [ModelId: ItemId] = [:]
    for node in MetricsStoreAccess.nodesInIDOrder(store, ofType: ns.seriesGraph) {
        guard let set = metricsUInt(node.getProperty(.modelRef)) else { continue }
        for item in MetricsStoreAccess.heldItems(store, ModelId(set)) {
            if let slot = metricsUInt(item.getProperty(ns.property(MetricsPropertyID.samplesModel))) {
                out[ModelId(slot)] = item.itemID
            }
        }
    }
    return out
}

// MARK: - The check

/// One transaction's profile check (spec 10.3). Create it against the replica before the first
/// operation, pass every operation through `apply`, then call `finish`. A refusal is latched: every
/// later `apply` and `finish` returns it.
public struct MetricsTransactionCheck {
    public let namespace: MetricsNamespace
    public private(set) var ledger: MetricsLedger
    /// Slot -> series id bound to it when the transaction began (D4).
    private let bindingBefore: [ModelId: ItemId]
    /// Slot -> series id bound to it after the latest operation (D4).
    private var bindingNow: [ModelId: ItemId]
    /// Items written to each `SampleSeries` in this transaction since the slot last lost or changed
    /// a binding (D4: anything else is old; PX-072 verification round 1 F6).
    private var fresh: [ModelId: Set<ItemId>] = [:]
    public private(set) var failed: MetricsCheckError?
    private var nextIndex = 0

    public init(store: SemanticStore, namespace: MetricsNamespace, ledger: MetricsLedger) {
        self.namespace = namespace
        self.ledger = ledger
        let bindings = slotBindings(store, namespace)
        self.bindingBefore = bindings
        self.bindingNow = bindings
    }

    /// Applies one operation: profile operation rules, generic apply, profile counts (10.3 step 1).
    public mutating func apply(
        _ op: StoreOperation,
        to store: inout SemanticStore,
        checkpoints: ModelTreeCheckpoints? = nil
    ) throws {
        if let failed { throw failed }
        let index = nextIndex
        nextIndex += 1
        do {
            do {
                try beforeOp(store, op)
            } catch let violation as MetricsViolation {
                throw MetricsCheckError.profile(violation, opIndex: index)
            }
            do {
                try op.apply(to: &store)
                try checkpoints?.check(store, afterOperation: index)
            } catch let error as StoreError {
                throw MetricsCheckError.generic(error, opIndex: index)
            } catch {
                throw MetricsCheckError.generic(.operationError("\(error)"), opIndex: index)
            }
            do {
                try afterOp(store, op)
            } catch let violation as MetricsViolation {
                throw MetricsCheckError.profile(violation, opIndex: index)
            }
            if ledger.usedSeriesIDs.intervalCount > MetricsProfile.maxLedgerIntervals {
                throw MetricsCheckError.generic(
                    .operationError(
                        "metrics profile ledger limit: more than \(MetricsProfile.maxLedgerIntervals) "
                            + "disjoint series-id ranges in this session"
                    ),
                    opIndex: index
                )
            }
        } catch let error as MetricsCheckError {
            failed = error
            throw error
        }
    }

    /// Runs the transaction-end rules (10.3 steps 2 and 3) and returns the ledger to keep.
    public func finish(_ store: SemanticStore) throws -> MetricsLedger {
        if let failed { throw failed }
        do {
            try MetricsEndRules(
                ns: namespace,
                store: store,
                bindingBefore: bindingBefore,
                fresh: fresh
            ).run()
        } catch let violation as MetricsViolation {
            throw MetricsCheckError.profile(violation, opIndex: Swift.max(0, nextIndex - 1))
        }
        return ledger
    }

    /// Applies a whole transaction to `store` and checks it, with the same per-operation generic
    /// checks `TransactionApplier` runs (§12.1, §26). On refusal `store` holds a partial apply and
    /// must be discarded (apply to a staging copy).
    public static func applyAll(
        store: inout SemanticStore,
        namespace: MetricsNamespace,
        ledger: MetricsLedger,
        operations: [StoreOperation]
    ) -> Result<MetricsLedger, MetricsCheckError> {
        var check = MetricsTransactionCheck(store: store, namespace: namespace, ledger: ledger)
        let checkpoints = ModelTreeCheckpoints(operations)
        do {
            for op in operations {
                try check.apply(op, to: &store, checkpoints: checkpoints)
            }
            // The end-of-commit column-list length check, as `TransactionApplier` runs it.
            if let refusal = checkpoints.finish(store) {
                return .failure(.generic(refusal.error, opIndex: refusal.opIndex))
            }
            return .success(try check.finish(store))
        } catch let error as MetricsCheckError {
            return .failure(error)
        } catch {
            return .failure(.generic(.operationError("\(error)"), opIndex: 0))
        }
    }

    // MARK: Step 1.1 and 1.3

    private func isModel(_ store: SemanticStore, _ id: ModelId, _ type: TypeRef) -> Bool {
        store.getModel(id)?.modelType == type
    }

    private func checkImmutable(_ store: SemanticStore, _ id: NodeId, _ property: PropertyRef) throws {
        let immutable: [PropertyRef] = [
            namespace.property(MetricsPropertyID.epochUnixMs),
            namespace.property(MetricsPropertyID.sampleModels),
            .modelRef,
        ]
        if store.getNode(id)?.nodeType == namespace.seriesGraph, immutable.contains(property) {
            try fail(.S3, "\(property) of a SeriesGraph is immutable") as Void
        }
    }

    /// 10.3 step 1.1: profile operation rules against the replica before the operation.
    private func beforeOp(_ store: SemanticStore, _ op: StoreOperation) throws {
        switch op {
        case .createNode(_, let nodeType, _, _, _):
            if nodeType == namespace.seriesGraph, ledger.graphsCreated >= MetricsProfile.maxGraphsPerSession {
                try fail(.S4, "a session creates at most 16 SeriesGraph nodes in its lifetime") as Void
            }
        case .setProperty(let id, let property, _), .clearProperty(let id, let property):
            try checkImmutable(store, id, property)
        case .batchPropertySet(let id, let properties):
            for property in properties {
                try checkImmutable(store, id, property.property)
            }
        case .createModel(_, let type, let itemCount):
            if type == namespace.sampleSeries, itemCount > MetricsProfile.maxSamplesPerSeries {
                try fail(.T6, "a SampleSeries is created with more than 900 positions") as Void
            }
            if type == namespace.seriesSet, itemCount > UInt64(MetricsProfile.maxSeriesPerGraph) {
                try fail(.D1, "a SeriesSet is created with more than 18 positions") as Void
            }
        case .modelInsert(let id, _, _), .modelDelete(let id, _, _, _), .modelUpdate(let id, _, _),
             .modelResetRange(let id, _, _, _):
            if isModel(store, id, namespace.sampleSeries) {
                try sampleOpRules(store, id, op)
            } else if isModel(store, id, namespace.seriesSet) {
                try seriesSetOpRules(store, id, op)
            }
        default:
            break
        }
    }

    /// D4 bookkeeping: a slot that loses or changes its binding forgets its fresh items.
    private mutating func trackBindings(_ store: SemanticStore) {
        let now = slotBindings(store, namespace)
        for (slot, series) in bindingNow where now[slot] != series {
            fresh.removeValue(forKey: slot)
        }
        bindingNow = now
    }

    /// 10.3 step 1.3: profile counts after the operation; ledger and fresh-item bookkeeping.
    private mutating func afterOp(_ store: SemanticStore, _ op: StoreOperation) throws {
        if case .createNode(_, let nodeType, _, _, _) = op {
            if nodeType == namespace.seriesGraph {
                ledger.graphsCreated += 1
                trackBindings(store)
            }
            return
        }
        if case .deleteNode = op {
            trackBindings(store)
            return
        }
        guard let id = op.modelID, let model = store.getModel(id) else { return }
        if model.modelType == namespace.sampleSeries {
            switch op {
            case .modelInsert(_, _, let items), .modelResetRange(_, _, let items, _):
                fresh[id, default: []].formUnion(items.map(\.itemID))
            default:
                break
            }
            if model.itemCount > MetricsProfile.maxSamplesPerSeries {
                try fail(.T6, "more than 900 samples at an operation boundary") as Void
            }
        } else if model.modelType == namespace.seriesSet {
            for (_, item) in model.iterCachedItems() {
                ledger.usedSeriesIDs.insert(item.itemID.value)
            }
            if model.itemCount > UInt64(MetricsProfile.maxSeriesPerGraph) {
                try fail(.D1, "more than 18 series in one graph") as Void
            }
            trackBindings(store)
        }
    }

    private func seriesSetOpRules(_ store: SemanticStore, _ id: ModelId, _ op: StoreOperation) throws {
        guard let model = store.getModel(id) else { return }
        typealias P = MetricsPropertyID
        let mutable: Set<PropertyRef> = [
            namespace.property(P.seriesLabel), namespace.property(P.subjectLabel),
            namespace.property(P.denominator), namespace.property(P.intervalMs),
        ]
        switch op {
        case .modelUpdate(_, let index, let items):
            // D3: an update keeps the series id and the item value and changes, adds or removes
            // only series_label, subject_label, denominator and interval_ms.
            for (offset, item) in items.enumerated() {
                let old: ModelItem?
                if let base = index {
                    old = model.getItemByIndex(base &+ UInt64(offset))
                } else {
                    old = model.getItemById(item.itemID)
                }
                guard let old else { continue } // the generic update reports it
                if item.itemID != old.itemID {
                    try fail(.D3, "a descriptor update keeps its series id") as Void
                }
                if item.value != old.value {
                    try fail(.D3, "a descriptor update keeps its item value") as Void
                }
                let changed = Set(old.properties.keys).union(item.properties.keys)
                    .filter { !mutable.contains($0) && old.properties[$0] != item.properties[$0] }
                    .sorted()
                if let property = changed.first {
                    try fail(.D3, "\(property) cannot change in a descriptor update") as Void
                }
            }
        case .modelDelete(_, _, let count, let itemIds):
            if !itemIds.isEmpty || (count ?? 0) < 1 {
                try fail(.T5, "series descriptors are deleted by index and a count of at least 1") as Void
            }
        case .modelInsert(_, _, let items):
            try noSeriesIDReuse(model, items)
        case .modelResetRange(_, let start, let items, let total):
            try checkFill(model, start, items, total)
            try noSeriesIDReuse(model, items)
        default:
            break
        }
    }

    private func noSeriesIDReuse(_ model: Model, _ items: [ModelItem]) throws {
        for item in items where ledger.usedSeriesIDs.contains(item.itemID.value) && !model.containsItem(item.itemID) {
            try fail(.D1, "series id \(item.itemID.value) was used before in this session") as Void
        }
    }
}

/// T5 fill form: `total_count` 0, at least one item, every written position inside the count and
/// not held (the snapshot exporter's `CREATE_MODEL item_count n` + `RESET_RANGE`).
private func checkFill(_ model: Model, _ start: UInt64, _ items: [ModelItem], _ total: UInt64?) throws {
    let (end, overflow) = start.addingReportingOverflow(UInt64(items.count))
    let fills = (total ?? 0) == 0
        && !items.isEmpty
        && !overflow
        && end <= model.itemCount
        && (start..<end).allSatisfy { !model.containsIndex($0) }
    if !fills {
        try fail(.T5, "MODEL_RESET_RANGE only fills positions a sized model does not hold") as Void
    }
}

private func sampleOpRules(_ store: SemanticStore, _ id: ModelId, _ op: StoreOperation) throws {
    guard let model = store.getModel(id) else { return }
    func neighbours(_ before: UInt64?, _ after: UInt64) -> (ModelItem?, ModelItem?) {
        (before.flatMap { model.getItemByIndex($0) }, model.getItemByIndex(after))
    }
    switch op {
    case .modelInsert(_, let index, let items):
        if index != model.itemCount {
            try fail(.T5, "samples are only appended") as Void
        }
        let (left, right) = neighbours(index == 0 ? nil : index - 1, index)
        try checkSampleSequence(left, items, right)
    case .modelDelete(_, let index, let count, let itemIds):
        if !itemIds.isEmpty || (index ?? 0) != 0 || (count ?? 0) < 1 {
            try fail(.T5, "samples are only evicted from the front by index and count") as Void
        }
    case .modelUpdate:
        try fail(.T5, "a published sample is immutable") as Void
    case .modelResetRange(_, let start, let items, let total):
        try checkFill(model, start, items, total)
        let (after, _) = start.addingReportingOverflow(UInt64(items.count))
        let (left, right) = neighbours(start == 0 ? nil : start - 1, after)
        try checkSampleSequence(left, items, right)
    default:
        break
    }
}

/// T1, T2, T4 over the written items and their held neighbours, in item order.
private func checkSampleSequence(_ left: ModelItem?, _ items: [ModelItem], _ right: ModelItem?) throws {
    var sequence: [ModelItem] = []
    if let left { sequence.append(left) }
    sequence.append(contentsOf: items)
    if let right { sequence.append(right) }
    var prev: ModelItem?
    for item in sequence {
        let offset = item.itemID.value
        if offset >= MetricsProfile.maxOffset {
            try fail(.T1, "offset \(offset) outside [0, 2^40)") as Void
        }
        if let prev, offset <= prev.itemID.value {
            try fail(.T1, "offsets must strictly increase") as Void
        }
        if !item.properties.isEmpty {
            try fail(.T2, "sample items carry no properties") as Void
        }
        switch item.value {
        case .float64(let f):
            if !f.isFinite || Swift.abs(f) > MetricsProfile.maxAbsValue {
                try fail(.T2, "sample value must be finite and |v| <= 1e18") as Void
            }
        case .unsignedInt(let code):
            if GapReason(rawValue: code) == nil {
                try fail(.T2, "unknown gap reason code \(code)") as Void
            }
            if let prev, prev.value == .unsignedInt(code) {
                try fail(.T4, "consecutive gap items with the same reason") as Void
            }
        default:
            try fail(.T2, "value \(item.value) is neither a float64 sample nor a gap reason") as Void
        }
        prev = item
    }
}

// MARK: - Transaction-end rules (10.3 steps 2 and 3)

private struct MetricsEndRules {
    let ns: MetricsNamespace
    let store: SemanticStore
    let bindingBefore: [ModelId: ItemId]
    let fresh: [ModelId: Set<ItemId>]

    private func isProfileModel(_ type: TypeRef) -> Bool {
        type == ns.seriesSet || type == ns.sampleSeries
    }

    // lc-debt: every checked transaction costs O(models + nodes + retained profile items), as in
    // the Rust SDK's `End::run`: T7/S3 walk every model, every node is visited (S2), S3 rescans the
    // nodes once per graph, and T3/T6 walk every held sample (up to 16 x 18 x 900). The staging
    // validator skips transactions that cannot affect the profile; upgrade path: check only the
    // models and nodes the transaction touched plus the graphs that own them.
    func run() throws {
        let modelIDs = store.modelIDs.sorted()
        for id in modelIDs {
            guard let model = store.getModel(id) else { continue }
            if isProfileModel(model.modelType), UInt64(model.cachedItemCount) != model.itemCount {
                try fail(.T7, "profile model \(id.value) is not dense at the end of the transaction") as Void
            }
        }

        let nodes = MetricsStoreAccess.nodesInIDOrder(store)
        // What S3 asks every graph: the other nodes that name a model.
        let referencing = nodes.filter { $0.nodeType != ns.seriesGraph && $0.getProperty(.modelRef) != nil }
        var owned: [ModelId: NodeId] = [:]
        var gauges = 0
        for node in nodes {
            let type = node.nodeType
            if type.namespaceID == ns.id {
                switch type.localID {
                case MetricsTypeID.gauge:
                    gauges += 1
                    try gauge(node)
                case MetricsTypeID.seriesGraph:
                    try graph(node, referencing: referencing, owned: &owned)
                default:
                    try fail(.S2, "\(type) is not a profile node type") as Void
                }
            } else if let property = node.properties.keys.filter({ $0.namespaceID == ns.id }).min() {
                try fail(.S2, "profile property \(property) on a standard node \(node.id.value)") as Void
            }
        }

        if gauges > MetricsProfile.maxGauges {
            try fail(.S4, "more than 64 Gauge nodes") as Void
        }
        for id in modelIDs {
            guard let model = store.getModel(id) else { continue }
            if isProfileModel(model.modelType), owned[id] == nil, model.itemCount > 0 {
                try fail(.S3, "profile model \(id.value) holds items but no graph owns it") as Void
            }
        }
    }

    private func checkProps(
        _ properties: [PropertyRef: Value],
        allowed: [PropertyRef],
        required: [PropertyRef],
        rule: MetricsRule
    ) throws {
        if let property = properties.keys.sorted().first(where: { !allowed.contains($0) }) {
            try fail(rule, "property \(property) not admitted here") as Void
        }
        if let property = required.first(where: { properties[$0] == nil }) {
            try fail(rule, "required property \(property) missing") as Void
        }
    }

    /// S2 "value kinds as tabled" for a profile node's admitted properties, in property order.
    private func checkKinds(_ properties: [PropertyRef: Value]) throws {
        for property in properties.keys.sorted() {
            guard let value = properties[property], let kind = metricsPropertyKind(ns, property) else { continue }
            if !kind.matches(value) {
                try fail(.S2, "\(property) is a \(kind.name), got \(value)") as Void
            }
        }
    }

    private func descendantsAreStandard(_ root: NodeId) -> Bool {
        var stack = [root]
        while let id = stack.popLast() {
            guard let node = store.getNode(id) else { continue }
            if node.nodeType.namespaceID == ns.id { return false }
            stack.append(contentsOf: node.orderedChildren)
        }
        return true
    }

    /// S1: exactly one child of the section 8 shape; standard widgets only.
    private func fallbackShape(_ node: Node) throws {
        guard node.orderedChildren.count == 1, let child = store.getNode(node.orderedChildren[0]) else {
            return try fail(.S1, "a profile node has exactly one fallback child")
        }
        if !descendantsAreStandard(child.id) {
            try fail(.S1, "a fallback holds standard widgets only") as Void
        }
        if node.nodeType == ns.seriesGraph {
            if child.nodeType != .table || !child.orderedChildren.isEmpty {
                try fail(.S1, "a SeriesGraph fallback is one Table") as Void
            }
            if modelType(store, metricsUInt(child.getProperty(.modelRef))) != .table {
                try fail(.S1, "the fallback Table is backed by a standard Table model") as Void
            }
            return
        }
        if child.nodeType == .text, child.orderedChildren.isEmpty { return }
        if child.nodeType == .row || child.nodeType == .column {
            let kinds = child.orderedChildren.compactMap { store.getNode($0)?.nodeType }
            if kinds == [.text, .progress] { return }
        }
        try fail(.S1, "a Gauge fallback is a Text, or a Row/Column of exactly Text then Progress") as Void
    }

    private func labels(_ props: [PropertyRef: Value]) throws {
        if !textIn(props[.label], 1, MetricsProfile.maxLabelBytes) {
            try fail(.G1, "label must be 1..64 bytes") as Void
        }
        if !textIn(props[.valueDescription], 1, MetricsProfile.maxSummaryBytes) {
            try fail(.G1, "value_description must be 1..512 bytes") as Void
        }
    }

    private func gauge(_ node: Node) throws {
        typealias P = MetricsPropertyID
        let props = node.properties
        func get(_ local: UInt32) -> Value? { props[ns.property(local)] }
        let allowed: [PropertyRef] = [
            ns.property(P.primaryAxis), ns.property(P.metricState), ns.property(P.metricValue),
            ns.property(P.denominator), ns.property(P.sampleUnixMs), ns.property(P.intervalMs),
            ns.property(P.subjectKey), ns.property(P.subjectLabel), .label, .valueDescription, .visibility,
        ]
        let required: [PropertyRef] = [
            ns.property(P.primaryAxis), ns.property(P.metricState), ns.property(P.intervalMs),
            ns.property(P.subjectKey), ns.property(P.subjectLabel), .label, .valueDescription,
        ]
        try checkProps(props, allowed: allowed, required: required, rule: .S2)
        try checkKinds(props)
        try fallbackShape(node)
        let axis = try parseMetricsAxis(ns, get(P.primaryAxis) ?? .null)
        guard let state = metricsString(get(P.metricState)).flatMap(MetricsState.init(rawValue:)) else {
            return try fail(.U1, "unknown metric_state")
        }
        let hasValue = get(P.metricValue) != nil
        if state == .ok, !hasValue {
            try fail(.U1, "state ok carries a value") as Void
        }
        let mayKeepValue = state == .ok || state == .stale || state == .collectorError
        if !mayKeepValue, hasValue {
            try fail(.U1, "state \(state.rawValue) carries no value (never zero)") as Void
        }
        if hasValue {
            guard let value = metricsFloat(get(P.metricValue)),
                  value.isFinite, Swift.abs(value) <= MetricsProfile.maxAbsValue else {
                return try fail(.U2, "metric_value must be a finite float64")
            }
            try checkMetricsDomain(value, axis, .U2)
            if metricsUInt(get(P.sampleUnixMs)) == nil {
                try fail(.U1, "a value carries its sample_unix_ms") as Void
            }
        } else if get(P.sampleUnixMs) != nil {
            try fail(.U1, "sample_unix_ms only accompanies a value") as Void
        }
        if !(metricsUInt(get(P.intervalMs)).map {
            (MetricsProfile.minIntervalMs...MetricsProfile.maxIntervalMs).contains($0)
        } ?? false) {
            try fail(.U1, "interval_ms outside [50, 300000]") as Void
        }
        if !(metricsString(get(P.subjectKey)).map(isMetricsKey) ?? false) {
            try fail(.U1, "subject_key grammar") as Void
        }
        if !textIn(get(P.subjectLabel), 1, MetricsProfile.maxSubjectLabelBytes) {
            try fail(.U1, "subject_label must be 1..64 bytes") as Void
        }
        if get(P.denominator) != nil, !textIn(get(P.denominator), 1, MetricsProfile.maxDenominatorBytes) {
            try fail(.U1, "denominator must be 1..64 bytes") as Void
        }
        try labels(props)
    }

    private func graph(_ node: Node, referencing: [Node], owned: inout [ModelId: NodeId]) throws {
        typealias P = MetricsPropertyID
        let props = node.properties
        func get(_ local: UInt32) -> Value? { props[ns.property(local)] }
        let allowed: [PropertyRef] = [
            ns.property(P.epochUnixMs), ns.property(P.windowMs), ns.property(P.primaryAxis),
            ns.property(P.secondaryAxis), ns.property(P.sampleModels), .modelRef, .label,
            .valueDescription, .visibility,
        ]
        let required: [PropertyRef] = [
            ns.property(P.epochUnixMs), ns.property(P.windowMs), ns.property(P.primaryAxis),
            ns.property(P.sampleModels), .modelRef, .label, .valueDescription,
        ]
        try checkProps(props, allowed: allowed, required: required, rule: .S2)
        try checkKinds(props)
        try fallbackShape(node)
        if !(metricsUInt(get(P.epochUnixMs)).map { $0 > 0 } ?? false) {
            try fail(.G1, "epoch_unix_ms is a positive uint64") as Void
        }
        guard let window = metricsUInt(get(P.windowMs)),
              (MetricsProfile.minWindowMs...MetricsProfile.maxWindowMs).contains(window) else {
            return try fail(.G1, "window_ms outside [1000, 900000]")
        }
        try labels(props)
        let primary = try parseMetricsAxis(ns, get(P.primaryAxis) ?? .null)
        let secondary = try get(P.secondaryAxis).map { try parseMetricsAxis(ns, $0) }

        let setRaw = metricsUInt(props[.modelRef])
        guard modelType(store, setRaw) == ns.seriesSet, let setRaw else {
            return try fail(.S3, "model_ref names a SeriesSet model")
        }
        let set = ModelId(setRaw)
        let rawSlots: [UInt64?]
        if case .list(let values)? = get(P.sampleModels) {
            rawSlots = values.map { metricsUInt($0) }
        } else {
            rawSlots = []
        }
        let distinct = Set(rawSlots)
        if rawSlots.count != MetricsProfile.slotsPerGraph
            || distinct.count != MetricsProfile.slotsPerGraph
            || rawSlots.contains(where: { modelType(store, $0) != ns.sampleSeries }) {
            try fail(.S3, "sample_models lists exactly 18 distinct SampleSeries models") as Void
        }
        let slots = rawSlots.compactMap { $0 }.map { ModelId($0) }
        let mine = [set] + slots
        for model in mine {
            if let other = owned.updateValue(node.id, forKey: model) {
                try fail(.S3, "model \(model.value) is owned by graph \(other.value) too") as Void
            }
        }
        let mineSet = Set(mine)
        for other in referencing {
            if let model = metricsUInt(other.getProperty(.modelRef)), mineSet.contains(ModelId(model)) {
                try fail(.S3, "a graph's models are referenced by that graph only") as Void
            }
        }

        // Descriptors, in SeriesSet order: D1 then D2 for each.
        let descriptors = MetricsStoreAccess.heldItems(store, set)
        var bound: [ModelId: (ItemId, MetricsAxis)] = [:]
        var keys = Set<String>()
        let descriptorAllowed: [PropertyRef] = [
            P.seriesKey, P.seriesLabel, P.seriesAxis, P.samplesModel, P.sampleKind, P.intervalMs,
            P.subjectKey, P.subjectLabel, P.unit, P.denominator,
        ].map { ns.property($0) }
        let descriptorRequired = Array(descriptorAllowed.prefix(9))
        for descriptor in descriptors {
            func dget(_ local: UInt32) -> Value? { descriptor.properties[ns.property(local)] }
            if !descriptor.value.isNull {
                try fail(.D1, "a descriptor's item value is null") as Void
            }
            try checkProps(descriptor.properties, allowed: descriptorAllowed, required: descriptorRequired, rule: .D1)
            guard let key = metricsString(dget(P.seriesKey)), isMetricsKey(key) else {
                return try fail(.D1, "series_key grammar")
            }
            if !keys.insert(key).inserted {
                try fail(.D1, "series_key \(key) twice in one graph") as Void
            }
            if !textIn(dget(P.seriesLabel), 1, MetricsProfile.maxSeriesLabelBytes) {
                try fail(.D1, "series_label must be 1..32 bytes") as Void
            }
            if !(metricsString(dget(P.subjectKey)).map(isMetricsKey) ?? false) {
                try fail(.D1, "subject_key grammar") as Void
            }
            if !textIn(dget(P.subjectLabel), 1, MetricsProfile.maxSubjectLabelBytes) {
                try fail(.D1, "subject_label must be 1..64 bytes") as Void
            }
            if dget(P.denominator) != nil, !textIn(dget(P.denominator), 1, MetricsProfile.maxDenominatorBytes) {
                try fail(.D1, "denominator must be 1..64 bytes") as Void
            }
            if !(metricsUInt(dget(P.intervalMs)).map {
                (MetricsProfile.minIntervalMs...MetricsProfile.maxIntervalMs).contains($0)
            } ?? false) {
                try fail(.D1, "interval_ms outside [50, 300000]") as Void
            }
            if metricsString(dget(P.sampleKind)).flatMap(MetricsSampleKind.init(rawValue:)) == nil {
                try fail(.D1, "sample_kind is instant or interval") as Void
            }
            // D1 (the slot) before D2 (axis and unit): spec 10.3 "each descriptor, D1 then D2".
            guard let slotRaw = metricsUInt(dget(P.samplesModel)),
                  slots.contains(ModelId(slotRaw)), bound[ModelId(slotRaw)] == nil else {
                return try fail(.D1, "samples_model is a distinct slot of this graph")
            }
            let axis: MetricsAxis
            switch metricsString(dget(P.seriesAxis)) {
            case "primary"?:
                axis = primary
            case "secondary"? where secondary != nil:
                axis = secondary!
            default:
                return try fail(.D2, "series_axis names no axis of this graph")
            }
            guard let unit = metricsString(dget(P.unit)).flatMap(MetricsUnit.init(rawValue:)) else {
                return try fail(.D2, "unknown unit")
            }
            if unit != axis.unit {
                try fail(.D2, "series unit differs from its axis unit") as Void
            }
            bound[ModelId(slotRaw)] = (descriptor.itemID, axis)
        }
        var cells = Set<String>()
        for descriptor in descriptors {
            let label = metricsString(descriptor.properties[ns.property(P.seriesLabel)]) ?? ""
            if !cells.insert(MetricsFormat.seriesCell(label)).inserted {
                try fail(.D1, "fallback Series cells must be distinct within a graph") as Void
            }
        }

        // Slots in sample_models order: D4, T3, T6 (age).
        for slot in slots {
            let samples = MetricsStoreAccess.heldItems(store, slot)
            guard let (series, axis) = bound[slot] else {
                if !samples.isEmpty {
                    try fail(.D4, "unbound slot \(slot.value) holds samples") as Void
                }
                continue
            }
            if bindingBefore[slot] != series {
                // D4: a rebound slot holds only items appended after its previous binding ended.
                let freshItems = fresh[slot] ?? []
                if samples.contains(where: { !freshItems.contains($0.itemID) }) {
                    try fail(.D4, "slot \(slot.value) rebound without being emptied") as Void
                }
            }
            for item in samples {
                if case .float64(let value) = item.value {
                    try checkMetricsDomain(value, axis, .T3)
                }
            }
            if let first = samples.first, let newestItem = samples.last {
                let newest = newestItem.itemID.value
                if newest >= window, first.itemID.value < newest - window {
                    try fail(.T6, "a sample older than newest - window_ms is retained") as Void
                }
            }
        }
    }
}
