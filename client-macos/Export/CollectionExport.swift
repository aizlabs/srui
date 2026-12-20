//
// CollectionExport.swift
// Export
//
// A local, user-initiated export of one collection's materialized semantic data (PX-094).
// Platform-neutral: NEVER import AppKit or Cocoa in this target.
//
// Spec sections implemented:
// - §6.3 State ownership: the client's collection replica is a cache and may be partial. An
//   export states the scope it was asked for, which rows it holds and which index ranges it does
//   not, and never presents a partial cache as the whole collection.
// - §8 Collections: rows are read from the collection model by index. Item IDs are identities
//   scoped to one session's model and are stated with that scope. An all-rows export fetches the
//   windows the cache lacks only through the normal bounded `ClientModelRangeRequest` path
//   (`SessionController.captureCollectionForExport`), never through another channel.
// - §26 Client attack surface: the server cannot choose a path or start an export. Units and
//   sensitivity come only from `column_units` and `column_sensitivities` (PX-094-G01), never from
//   heading or cell text. A column with no declared sensitivity is excluded unless the user ticks
//   it, and a sensitive one is redacted unless the user ticks it for this export only.
//
// Only `List`, `Table` and `Tree` are exportable. `Text` and every other node type are refused.
//

import Foundation
import SemanticModel

/// Which rows an export asks for (§6.3, §8).
public enum CollectionExportScope: String, Codable, CaseIterable, Sendable {
    /// Only the rows the client already holds. Nothing is requested from the server.
    case loadedRows = "loaded_rows"
    /// Every row up to `CollectionExportLimits.maxRows`. Missing windows are requested by the
    /// normal bounded range path; any that do not arrive are listed as missing.
    case allRows = "all_rows"
}

/// The file format of an export.
public enum CollectionExportFormat: String, Codable, CaseIterable, Sendable {
    case csv
    case json

    /// The file name extension the format is saved under.
    public var fileExtension: String { rawValue }
}

/// The bounds of one export (§26). Each bound is tested at and past its value.
public struct CollectionExportLimits: Equatable, Sendable {
    /// The most rows one export holds: the client's own per-model cache bound
    /// (`StoreLimits.maxCachedItemsPerModel`'s default). Rows past it are listed as missing
    /// (`row_limit`) and are never requested.
    public var maxRows: Int
    /// The most bytes one encoded file may hold. A larger export is refused and nothing is
    /// written; it is never cut short silently.
    public var maxBytes: Int
    /// The rows one range request asks for. At most one request is outstanding at a time.
    public var pageSize: UInt64
    /// How long one requested window may take to arrive. A window that does not arrive stops
    /// retrieval: it and every later window are listed as missing (`not_delivered`).
    public var pageTimeout: Duration
    /// How long one all-rows retrieval may take in total, sends included. Windows not reached by
    /// then are listed as missing (`time_limit`).
    public var totalTimeout: Duration
    /// How many all-rows rounds may run: after a round in which the collection's structure
    /// changed, the indices left without a row are requested again, at most this many rounds in
    /// all (PX-094 verification F1).
    public var maxRounds: Int

    public init(
        maxRows: Int,
        maxBytes: Int,
        pageSize: UInt64,
        pageTimeout: Duration,
        totalTimeout: Duration,
        maxRounds: Int = 3
    ) {
        self.maxRows = max(0, maxRows)
        self.maxBytes = max(0, maxBytes)
        self.pageSize = max(1, pageSize)
        self.pageTimeout = pageTimeout
        self.totalTimeout = totalTimeout
        self.maxRounds = max(1, maxRounds)
    }

    /// The bounds the export command uses: 100,000 rows, 64 MiB, 512-row windows, 3 s per window,
    /// 60 s in total, 3 rounds.
    public static let standard = CollectionExportLimits(
        maxRows: 100_000,
        maxBytes: 64 * 1024 * 1024,
        pageSize: 512,
        pageTimeout: .seconds(3),
        totalTimeout: .seconds(60),
        maxRounds: 3
    )
}

/// Why an export failed. Nothing is written for any of them.
public enum CollectionExportError: Error, Equatable, Sendable, CustomStringConvertible {
    /// The node does not exist.
    case nodeNotFound(NodeId)
    /// The node is not a `List`, `Table` or `Tree`; `Text` is never exported.
    case notACollection(NodeId)
    /// The collection binds no model.
    case noModel(NodeId)
    /// The collection's columns or their declarations changed after the user chose what to
    /// include, so the ticks no longer name the same columns.
    case columnsChanged(NodeId)
    /// The collection was removed while rows were being gathered.
    case collectionChanged(NodeId)
    /// The collection is bound to another model than the one the user chose (its `model_ref`
    /// changed after the choice or while rows were gathered), so the choice and any sensitive
    /// column consent would apply to other data (Codex review, PR #149).
    case collectionRebound(NodeId)
    /// The encoded file would exceed `CollectionExportLimits.maxBytes`.
    case tooLarge(limit: Int)
    /// The session cannot send range requests now.
    case sessionInactive
    /// The session was replaced or resynchronized while rows were being gathered (its ID,
    /// incarnation or inspection epoch changed, or the revision went back), so the rows could
    /// belong to two sessions (PX-094 verification F2).
    case sessionChanged
    /// The connection to the pinned session was lost while rows were being gathered, and nothing
    /// took its place (PX-094 verification round 3, W4).
    case connectionLost
    /// The destination is not a writable file location.
    case invalidDestination(String)
    /// Writing the file failed; nothing was left at the destination.
    case writeFailed(String)

    public var description: String {
        switch self {
        case .nodeNotFound(let id):
            return "collection \(id.value) no longer exists"
        case .notACollection(let id):
            return "node \(id.value) is not a list, table or tree; only collections are exported"
        case .noModel(let id):
            return "collection \(id.value) has no model to export"
        case .columnsChanged(let id):
            return "the columns of collection \(id.value) changed after they were chosen; choose them again"
        case .collectionChanged(let id):
            return "collection \(id.value) changed while its rows were being gathered"
        case .collectionRebound:
            return "the collection changed after you chose it; nothing was written"
        case .tooLarge(let limit):
            return "the export would be larger than \(limit) bytes; nothing was written"
        case .sessionInactive:
            return "the session is not connected, so no rows can be requested"
        case .sessionChanged:
            return "the session was replaced or resynchronized during the export; nothing was written"
        case .connectionLost:
            return "the connection was lost during the export; nothing was written"
        case .invalidDestination(let reason):
            return "the destination cannot be written: \(reason)"
        case .writeFailed(let reason):
            return "the file could not be written: \(reason)"
        }
    }
}

/// One column of an exportable collection, as the collection declares it (PX-094-G01).
public struct CollectionExportColumn: Equatable, Sendable {
    /// The column's position in each row's cell list.
    public let index: Int
    /// The published heading, or `nil` when the collection publishes none for this position.
    public let heading: String?
    public let unit: ColumnUnitDeclaration
    public let sensitivity: ColumnSensitivityDeclaration

    public init(
        index: Int,
        heading: String?,
        unit: ColumnUnitDeclaration,
        sensitivity: ColumnSensitivityDeclaration
    ) {
        self.index = index
        self.heading = heading
        self.unit = unit
        self.sensitivity = sensitivity
    }

    /// The heading shown to the user and written to the file: the published one, or
    /// `column N` (1-based) when none is published.
    public var displayHeading: String {
        heading ?? "column \(index + 1)"
    }

    /// The unit as written to a file: a `column_units` token, or `undeclared`.
    public var unitToken: String {
        switch unit {
        case .undeclared: return "undeclared"
        case .declared(let unit): return unit.token
        }
    }

    /// The sensitivity as written to a file: `public`, `sensitive` or `undeclared`.
    public var sensitivityToken: String {
        switch sensitivity {
        case .undeclared: return "undeclared"
        case .public: return "public"
        case .sensitive: return "sensitive"
        }
    }
}

/// What an export does with one column (user decisions of 2026-12-18).
public enum CollectionExportColumnDisposition: String, Codable, CaseIterable, Sendable {
    /// Declared public: exported.
    case included
    /// Declared sensitive and ticked by the user for this export only: exported.
    case includedSensitive = "included_sensitive"
    /// Declares no sensitivity and ticked by the user: exported, and recorded as undeclared.
    case includedUndeclared = "included_undeclared"
    /// Declared sensitive and not ticked: the heading is kept, every cell is withheld.
    case redacted
    /// Declares no sensitivity and not ticked: the column is left out entirely.
    case excluded

    /// The disposition of `column` given the user's ticks. A tick only ever widens the kind it
    /// was given for: a sensitive tick never includes an undeclared column, and the reverse.
    public static func of(
        _ column: CollectionExportColumn,
        includeSensitive: Bool,
        includeUndeclared: Bool
    ) -> Self {
        switch column.sensitivity {
        case .public: return .included
        case .sensitive: return includeSensitive ? .includedSensitive : .redacted
        case .undeclared: return includeUndeclared ? .includedUndeclared : .excluded
        }
    }

    /// Whether the column appears in the file's table (with its cells or with redacted cells).
    public var appearsInTable: Bool { self != .excluded }

    /// Whether the column's cell values are written.
    public var writesCells: Bool {
        self == .included || self == .includedSensitive || self == .includedUndeclared
    }
}

/// A collection the user may export, read from one replica snapshot.
public struct ExportableCollection: Equatable, Sendable {
    public let nodeID: NodeId
    public let nodeType: TypeRef
    /// The collection's `label`, if any; server text, shown and written as data only.
    public let label: String?
    public let modelID: ModelId
    /// The model's logical row count.
    public let itemCount: UInt64
    /// How many of those rows the client holds now.
    public let cachedRowCount: Int
    /// The collection's declared columns. A `List` has one column, whose heading, unit and
    /// sensitivity are undeclared.
    public let columns: [CollectionExportColumn]

    public init(
        nodeID: NodeId,
        nodeType: TypeRef,
        label: String?,
        modelID: ModelId,
        itemCount: UInt64,
        cachedRowCount: Int,
        columns: [CollectionExportColumn]
    ) {
        self.nodeID = nodeID
        self.nodeType = nodeType
        self.label = label
        self.modelID = modelID
        self.itemCount = itemCount
        self.cachedRowCount = cachedRowCount
        self.columns = columns
    }

    /// `list`, `table` or `tree`.
    public var nodeTypeName: String {
        switch nodeType {
        case .table: return "table"
        case .tree: return "tree"
        default: return "list"
        }
    }

    /// Whether `type` is exportable: `List`, `Table` or `Tree` only.
    public static func isExportable(_ type: TypeRef) -> Bool {
        type == .list || type == .table || type == .tree
    }

    /// Every exportable collection bound to a model, in tree order.
    public static func all(in store: SemanticStore) -> [ExportableCollection] {
        var found: [ExportableCollection] = []
        for root in store.rootIDs {
            for id in store.subtreeNodeIDs(rootedAt: root) ?? [] {
                if let collection = try? describe(id, in: store) {
                    found.append(collection)
                }
            }
        }
        return found
    }

    /// The collection `nodeID` names in `store`.
    public static func describe(_ nodeID: NodeId, in store: SemanticStore) throws -> ExportableCollection {
        guard let node = store.getNode(nodeID) else {
            throw CollectionExportError.nodeNotFound(nodeID)
        }
        guard isExportable(node.nodeType) else {
            throw CollectionExportError.notACollection(nodeID)
        }
        guard let modelID = node.modelRef, let model = store.getModel(modelID) else {
            throw CollectionExportError.noModel(nodeID)
        }
        return ExportableCollection(
            nodeID: nodeID,
            nodeType: node.nodeType,
            label: node.getProperty(.label)?.asString,
            modelID: modelID,
            itemCount: model.itemCount,
            cachedRowCount: model.cachedItemCount,
            columns: declaredColumns(of: node)
        )
    }

    /// One column per declared column of a `Table` or `Tree` (PX-094-G01's `columnMetadata`,
    /// with an index past a list's end undeclared), or one undeclared column for a `List`.
    static func declaredColumns(of node: Node) -> [CollectionExportColumn] {
        guard node.nodeType != .list else {
            return [CollectionExportColumn(index: 0, heading: nil, unit: .undeclared, sensitivity: .undeclared)]
        }
        var headings: [Value] = []
        if case .list(let published)? = node.getProperty(.columns) {
            headings = published
        }
        return columnMetadata(of: node).enumerated().map { index, metadata in
            CollectionExportColumn(
                index: index,
                heading: index < headings.count ? headings[index].asString : nil,
                unit: metadata.unit,
                sensitivity: metadata.sensitivity
            )
        }
    }
}

/// What the user chose in the export command (an explicit, local action).
public struct CollectionExportSelection: Equatable, Sendable {
    public let nodeID: NodeId
    /// The model the collection was bound to when the user chose it. The capture refuses a
    /// collection bound to any other model (`collectionRebound`), before gathering and on every
    /// read (Codex review, PR #149).
    public let modelID: ModelId
    /// The columns as the user saw them when ticking. The export is refused if the collection's
    /// declared columns differ at capture, so a tick can never land on another column.
    public let columnsSeen: [CollectionExportColumn]
    public var scope: CollectionExportScope
    public var format: CollectionExportFormat
    /// Indices of sensitive columns the user ticked for this export only.
    public var includeSensitive: Set<Int>
    /// Indices of undeclared columns the user ticked.
    public var includeUndeclared: Set<Int>

    public init(
        collection: ExportableCollection,
        scope: CollectionExportScope,
        format: CollectionExportFormat,
        includeSensitive: Set<Int> = [],
        includeUndeclared: Set<Int> = []
    ) {
        self.nodeID = collection.nodeID
        self.modelID = collection.modelID
        self.columnsSeen = collection.columns
        self.scope = scope
        self.format = format
        self.includeSensitive = includeSensitive
        self.includeUndeclared = includeUndeclared
    }

    /// The disposition of `column` under this selection.
    public func disposition(of column: CollectionExportColumn) -> CollectionExportColumnDisposition {
        .of(
            column,
            includeSensitive: includeSensitive.contains(column.index),
            includeUndeclared: includeUndeclared.contains(column.index)
        )
    }
}

/// A range of row indices an export does not hold, and why (§6.3).
public struct CollectionExportMissingRange: Codable, Equatable, Sendable {
    public enum Reason: String, Codable, CaseIterable, Sendable {
        /// A loaded-rows export: the client did not hold these rows.
        case notLoaded = "not_loaded"
        /// An all-rows export: requested, or not reached after a window failed to arrive.
        case notDelivered = "not_delivered"
        /// Past `CollectionExportLimits.maxRows`; never requested.
        case rowLimit = "row_limit"
        /// Not reached within `CollectionExportLimits.totalTimeout`.
        case timeLimit = "time_limit"
        /// The collection's structure changed while rows were gathered (a row inserted, removed
        /// or moved, or a gathered row left the client cache) and no row could be confirmed at
        /// this index within the rounds and time allowed (PX-094 verification F1).
        case structureChanged = "structure_changed"
    }

    public let start: UInt64
    public let count: UInt64
    public let reason: Reason

    public init(start: UInt64, count: UInt64, reason: Reason) {
        self.start = start
        self.count = count
        self.reason = reason
    }
}

/// One gathered row.
public struct CollectionExportRow: Equatable, Sendable {
    public let index: UInt64
    public let itemID: ItemId
    public let value: Value
    /// A `Tree` row's `tree_depth`, if it carries one.
    public let depth: UInt64?

    public init(index: UInt64, itemID: ItemId, value: Value, depth: UInt64?) {
        self.index = index
        self.itemID = itemID
        self.value = value
        self.depth = depth
    }
}

/// The rows an export gathered, and what it could not (§6.3).
public struct CollectionExportCapture: Equatable, Sendable {
    public let collection: ExportableCollection
    public let scope: CollectionExportScope
    public let rowLimit: Int
    /// The session the capture was pinned to when it started (PX-094 verification F2), if it is a
    /// well-formed ID. The file's source and identity scope name this session and no other.
    public let sessionID: String?
    /// Rows in index order, each at its item's index in the last replica snapshot read.
    public let rows: [CollectionExportRow]
    /// The model's row count at the last snapshot read.
    public let itemCount: UInt64
    public let firstRevision: UInt64
    public let lastRevision: UInt64
    /// Index ranges in `0..<itemCount` this capture does not hold.
    public let missing: [CollectionExportMissingRange]
    /// How many times a reconciliation found the collection's structure changed between windows:
    /// a row inserted, removed or moved, the row count changed, or a gathered row left the client
    /// cache (PX-094 verification F1).
    public let structuralChanges: Int

    /// Whether every row of the collection is held. Every held row was re-placed by its item's
    /// index in the last snapshot, so a complete capture is exactly that snapshot's rows.
    public var isComplete: Bool { missing.isEmpty }
}

/// Gathers one collection's rows from successive replica snapshots (§6.3, §8).
///
/// Rows are kept by item identity (`item_id`), never by index alone. Each window's rows are copied
/// as they arrive; `reconcile()` then re-places every kept row at its item's index in the latest
/// snapshot, the replica's own placement after every insert, delete and move it applied. A row
/// whose item the replica no longer holds (deleted, or evicted from the cache, so unconfirmable)
/// or that now sits at or past the row bound is dropped. So the rows a capture returns are one
/// consistent set, the latest snapshot's, and an index they do not cover is listed as missing;
/// an all-rows retrieval requests those again in a later round (`startNextRound`), within
/// `CollectionExportLimits.maxRounds` and the overall deadline (PX-094 verification F1).
///
/// Every read checks that the collection still binds the same model and declares the same
/// columns, and that revisions only advance: a lower revision means the replica was replaced, and
/// the capture is refused (`sessionChanged`, verification F2).
public struct CollectionExportGatherer: Sendable {
    public let collection: ExportableCollection
    public let scope: CollectionExportScope
    public let limits: CollectionExportLimits
    public let sessionID: String?
    private var rowsByItem: [ItemId: CollectionExportRow] = [:]
    private var itemAtIndex: [UInt64: ItemId] = [:]
    private var givenUp: [(range: Range<UInt64>, reason: CollectionExportMissingRange.Reason)] = []
    /// The next index an all-rows retrieval considers in this round.
    private var cursor: UInt64 = 0
    /// The latest snapshot read; `reconcile` and `finish` place rows by it.
    private var latest: SemanticStore
    /// The item count at the last reconciliation.
    private var reconciledItemCount: UInt64
    /// Whether a read found a gathered item at another index since the last reconciliation.
    private var movedSinceReconcile = false
    public private(set) var itemCount: UInt64
    public private(set) var firstRevision: UInt64
    public private(set) var lastRevision: UInt64
    public private(set) var structuralChanges = 0

    /// Starts from `store` at `revision`, refusing a node that is not a collection and, when
    /// `expectedColumns` is given, a collection whose declared columns differ from them.
    /// `sessionID` is the session the caller pinned; it is kept only when well formed.
    public init(
        store: SemanticStore,
        revision: UInt64,
        nodeID: NodeId,
        scope: CollectionExportScope,
        limits: CollectionExportLimits,
        expectedColumns: [CollectionExportColumn]?,
        expectedModelID: ModelId? = nil,
        sessionID: String? = nil
    ) throws {
        let collection = try ExportableCollection.describe(nodeID, in: store)
        if let expectedModelID, expectedModelID != collection.modelID {
            throw CollectionExportError.collectionRebound(nodeID)
        }
        if let expectedColumns, expectedColumns != collection.columns {
            throw CollectionExportError.columnsChanged(nodeID)
        }
        self.collection = collection
        self.scope = scope
        self.limits = limits
        self.sessionID = sessionID.flatMap(CollectionExportSource.wellFormedSessionID)
        self.itemCount = collection.itemCount
        self.reconciledItemCount = collection.itemCount
        self.firstRevision = revision
        self.lastRevision = revision
        self.latest = store
        try absorb(store: store, revision: revision, window: nil)
    }

    /// The indices an export may hold: `0 ..< min(itemCount, maxRows)`.
    public var rowBound: UInt64 {
        min(itemCount, UInt64(limits.maxRows))
    }

    /// How many rows are gathered.
    public var gatheredCount: Int { rowsByItem.count }

    /// Whether some index below the row bound holds no gathered row. Exact after `reconcile`.
    public var hasMissingRows: Bool { UInt64(itemAtIndex.count) < rowBound }

    /// Copies the rows `store` holds in `window` (every cached row when `nil`) that are inside
    /// `rowBound`, keyed by their item. Refuses a lower revision than one already read.
    public mutating func absorb(store: SemanticStore, revision: UInt64, window: Range<UInt64>?) throws {
        let nodeID = collection.nodeID
        guard revision >= lastRevision else {
            throw CollectionExportError.sessionChanged
        }
        guard let node = store.getNode(nodeID), node.nodeType == collection.nodeType else {
            throw CollectionExportError.collectionChanged(nodeID)
        }
        guard node.modelRef == collection.modelID else {
            throw CollectionExportError.collectionRebound(nodeID)
        }
        guard let model = store.getModel(collection.modelID) else {
            throw CollectionExportError.collectionChanged(nodeID)
        }
        if ExportableCollection.declaredColumns(of: node) != collection.columns {
            throw CollectionExportError.columnsChanged(nodeID)
        }
        itemCount = model.itemCount
        lastRevision = revision
        latest = store
        let bound = rowBound
        if let window {
            let lower = min(window.lowerBound, bound)
            let upper = min(window.upperBound, bound)
            var index = lower
            while index < upper {
                if let item = model.getItemByIndex(index) {
                    take(index: index, item: item)
                }
                index += 1
            }
        } else {
            for (index, item) in model.iterCachedItems() where index < bound {
                take(index: index, item: item)
            }
        }
    }

    private mutating func take(index: UInt64, item: ModelItem) {
        if let held = rowsByItem[item.itemID], held.index != index {
            // The item moved between two reads: a structural change, counted at the next
            // reconciliation.
            movedSinceReconcile = true
            if itemAtIndex[held.index] == item.itemID {
                itemAtIndex[held.index] = nil
            }
        }
        rowsByItem[item.itemID] = CollectionExportRow(
            index: index,
            itemID: item.itemID,
            value: item.value,
            // The model's own reading of `tree_depth`, exactly as the outline renderer shows it: a
            // non-negative signed or unsigned integer, 0 when absent (Codex review, PR #149).
            depth: collection.nodeType == .tree ? item.treeDepth : nil
        )
        itemAtIndex[index] = item.itemID
    }

    /// Whether every index of `window` inside `rowBound` holds a gathered row.
    public func holds(_ window: Range<UInt64>) -> Bool {
        let upper = min(window.upperBound, rowBound)
        var index = window.lowerBound
        while index < upper {
            if itemAtIndex[index] == nil { return false }
            index += 1
        }
        return true
    }

    /// The next window an all-rows retrieval requests in this round: from the first index at or
    /// after the cursor that holds no row, up to `pageSize` rows, stopping before the next held
    /// row or `rowBound`. `nil` when nothing is left. Advances the cursor past it, so each window
    /// is requested at most once per round.
    public mutating func nextMissingWindow() -> Range<UInt64>? {
        let bound = rowBound
        while cursor < bound, itemAtIndex[cursor] != nil {
            cursor += 1
        }
        guard cursor < bound else { return nil }
        let start = cursor
        let limit = min(bound, start &+ limits.pageSize)
        var end = start + 1
        while end < limit, itemAtIndex[end] == nil {
            end += 1
        }
        cursor = end
        return start..<end
    }

    /// Records that `window`'s missing rows will not be gathered this round, and why.
    public mutating func giveUp(on window: Range<UInt64>, reason: CollectionExportMissingRange.Reason) {
        givenUp.append((window, reason))
    }

    /// Records that nothing from the cursor to `rowBound` will be gathered this round, and why.
    public mutating func giveUpRemaining(reason: CollectionExportMissingRange.Reason) {
        let bound = rowBound
        if cursor < bound {
            givenUp.append((cursor..<bound, reason))
            cursor = bound
        }
    }

    /// Re-places every gathered row at its item's index in the latest snapshot and drops a row
    /// whose item that snapshot does not hold or that sits at or past `rowBound`. Returns, and
    /// counts in `structuralChanges`, whether any row moved or was dropped or the item count
    /// changed since the last reconciliation.
    @discardableResult
    public mutating func reconcile() -> Bool {
        // lc-debt: one pass over every gathered row (at most `maxRows`) per round, at most
        // `maxRounds` times; a model-level structure generation would make the check O(1).
        let model = latest.getModel(collection.modelID)
        let bound = rowBound
        var changed = itemCount != reconciledItemCount || movedSinceReconcile
        movedSinceReconcile = false
        var kept: [ItemId: CollectionExportRow] = [:]
        var placed: [UInt64: ItemId] = [:]
        kept.reserveCapacity(rowsByItem.count)
        for (id, row) in rowsByItem {
            guard let index = model?.indexOf(id), index < bound, placed[index] == nil else {
                changed = true
                continue
            }
            if index != row.index { changed = true }
            kept[id] = CollectionExportRow(index: index, itemID: id, value: row.value, depth: row.depth)
            placed[index] = id
        }
        if changed { structuralChanges += 1 }
        rowsByItem = kept
        itemAtIndex = placed
        reconciledItemCount = itemCount
        return changed
    }

    /// Starts another all-rows round over the indices still missing; the previous round's give-ups
    /// no longer apply.
    public mutating func startNextRound() {
        cursor = 0
        givenUp.removeAll()
    }

    /// The capture, reconciled with the latest snapshot: rows in index order and every index range
    /// of `0..<itemCount` they do not cover, each with its reason. An index with no give-up reason
    /// is `structure_changed` once the structure has changed during the capture.
    public func finish() -> CollectionExportCapture {
        var settled = self
        settled.reconcile()
        return settled.capture()
    }

    private func capture() -> CollectionExportCapture {
        let bound = rowBound
        var missing: [CollectionExportMissingRange] = []
        func note(_ index: UInt64, _ reason: CollectionExportMissingRange.Reason) {
            if let last = missing.last, last.reason == reason, last.start + last.count == index {
                missing[missing.count - 1] = CollectionExportMissingRange(
                    start: last.start, count: last.count + 1, reason: reason
                )
            } else {
                missing.append(CollectionExportMissingRange(start: index, count: 1, reason: reason))
            }
        }
        let fallback: CollectionExportMissingRange.Reason = structuralChanges > 0
            ? .structureChanged
            : (scope == .loadedRows ? .notLoaded : .notDelivered)
        // lc-debt: one pass over every index below the row bound (at most `maxRows`, 100,000); a
        // sorted interval set would make it proportional to the gaps instead.
        var index: UInt64 = 0
        while index < bound {
            if itemAtIndex[index] == nil {
                let reason = givenUp.last(where: { $0.range.contains(index) })?.reason ?? fallback
                note(index, reason)
            }
            index += 1
        }
        if itemCount > bound {
            missing.append(CollectionExportMissingRange(start: bound, count: itemCount - bound, reason: .rowLimit))
        }
        let rows = itemAtIndex.keys.sorted().compactMap { rowsByItem[itemAtIndex[$0]!] }
        return CollectionExportCapture(
            collection: collection,
            scope: scope,
            rowLimit: limits.maxRows,
            sessionID: sessionID,
            rows: rows,
            itemCount: itemCount,
            firstRevision: firstRevision,
            lastRevision: lastRevision,
            missing: missing,
            structuralChanges: structuralChanges
        )
    }
}
