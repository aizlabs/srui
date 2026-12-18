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
    /// How long one all-rows retrieval may take in total. Windows not reached by then are listed
    /// as missing (`time_limit`).
    public var totalTimeout: Duration

    public init(
        maxRows: Int,
        maxBytes: Int,
        pageSize: UInt64,
        pageTimeout: Duration,
        totalTimeout: Duration
    ) {
        self.maxRows = max(0, maxRows)
        self.maxBytes = max(0, maxBytes)
        self.pageSize = max(1, pageSize)
        self.pageTimeout = pageTimeout
        self.totalTimeout = totalTimeout
    }

    /// The bounds the export command uses: 100,000 rows, 64 MiB, 512-row windows, 3 s per window,
    /// 60 s in total.
    public static let standard = CollectionExportLimits(
        maxRows: 100_000,
        maxBytes: 64 * 1024 * 1024,
        pageSize: 512,
        pageTimeout: .seconds(3),
        totalTimeout: .seconds(60)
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
    /// The collection was removed or bound another model while rows were being gathered.
    case collectionChanged(NodeId)
    /// The encoded file would exceed `CollectionExportLimits.maxBytes`.
    case tooLarge(limit: Int)
    /// The session cannot send range requests now.
    case sessionInactive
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
        case .tooLarge(let limit):
            return "the export would be larger than \(limit) bytes; nothing was written"
        case .sessionInactive:
            return "the session is not connected, so no rows can be requested"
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
    /// Rows in index order.
    public let rows: [CollectionExportRow]
    /// The model's row count at the last snapshot read.
    public let itemCount: UInt64
    public let firstRevision: UInt64
    public let lastRevision: UInt64
    /// Index ranges in `0..<itemCount` this capture does not hold.
    public let missing: [CollectionExportMissingRange]
    /// Rows whose item had already been gathered at another index (the collection moved rows
    /// between two windows); the first one is kept.
    public let duplicateRowsDropped: Int

    /// Whether every row of the collection is held.
    public var isComplete: Bool { missing.isEmpty && duplicateRowsDropped == 0 }
}

/// Gathers one collection's rows from successive replica snapshots (§6.3, §8).
///
/// Rows are copied as each window is read, so a row the cache later evicts stays in the export.
/// Every read checks that the collection still binds the same model and declares the same
/// columns; otherwise the cells would no longer line up with the columns the user chose.
public struct CollectionExportGatherer: Sendable {
    public let collection: ExportableCollection
    public let scope: CollectionExportScope
    public let limits: CollectionExportLimits
    private var rowsByIndex: [UInt64: CollectionExportRow] = [:]
    private var seenItems: Set<ItemId> = []
    private var duplicates = 0
    private var givenUp: [(range: Range<UInt64>, reason: CollectionExportMissingRange.Reason)] = []
    /// The next index an all-rows retrieval considers.
    private var cursor: UInt64 = 0
    public private(set) var itemCount: UInt64
    public private(set) var firstRevision: UInt64
    public private(set) var lastRevision: UInt64

    /// Starts from `store` at `revision`, refusing a node that is not a collection and, when
    /// `expectedColumns` is given, a collection whose declared columns differ from them.
    public init(
        store: SemanticStore,
        revision: UInt64,
        nodeID: NodeId,
        scope: CollectionExportScope,
        limits: CollectionExportLimits,
        expectedColumns: [CollectionExportColumn]?
    ) throws {
        let collection = try ExportableCollection.describe(nodeID, in: store)
        if let expectedColumns, expectedColumns != collection.columns {
            throw CollectionExportError.columnsChanged(nodeID)
        }
        self.collection = collection
        self.scope = scope
        self.limits = limits
        self.itemCount = collection.itemCount
        self.firstRevision = revision
        self.lastRevision = revision
        try absorb(store: store, revision: revision, window: nil)
    }

    /// The indices an export may hold: `0 ..< min(itemCount, maxRows)`.
    public var rowBound: UInt64 {
        min(itemCount, UInt64(limits.maxRows))
    }

    /// How many rows are gathered.
    public var gatheredCount: Int { rowsByIndex.count }

    /// Copies the rows `store` holds in `window` (every cached row when `nil`) that are inside
    /// `rowBound` and not yet gathered.
    public mutating func absorb(store: SemanticStore, revision: UInt64, window: Range<UInt64>?) throws {
        let nodeID = collection.nodeID
        guard let node = store.getNode(nodeID), node.nodeType == collection.nodeType,
              node.modelRef == collection.modelID,
              let model = store.getModel(collection.modelID) else {
            throw CollectionExportError.collectionChanged(nodeID)
        }
        if ExportableCollection.declaredColumns(of: node) != collection.columns {
            throw CollectionExportError.columnsChanged(nodeID)
        }
        itemCount = model.itemCount
        lastRevision = max(lastRevision, revision)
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
        guard rowsByIndex[index] == nil else { return }
        guard seenItems.insert(item.itemID).inserted else {
            duplicates += 1
            return
        }
        rowsByIndex[index] = CollectionExportRow(
            index: index,
            itemID: item.itemID,
            value: item.value,
            depth: collection.nodeType == .tree ? item.getProperty(.treeDepth)?.asUnsignedInt : nil
        )
    }

    /// Whether every index of `window` inside `rowBound` is gathered.
    public func holds(_ window: Range<UInt64>) -> Bool {
        let upper = min(window.upperBound, rowBound)
        var index = window.lowerBound
        while index < upper {
            if rowsByIndex[index] == nil { return false }
            index += 1
        }
        return true
    }

    /// The next window an all-rows retrieval requests: from the first index at or after the
    /// cursor that is not gathered, up to `pageSize` rows, stopping before the next gathered row
    /// or `rowBound`. `nil` when nothing is left to request. Advances the cursor past it, so each
    /// window is requested at most once.
    public mutating func nextMissingWindow() -> Range<UInt64>? {
        let bound = rowBound
        while cursor < bound, rowsByIndex[cursor] != nil {
            cursor += 1
        }
        guard cursor < bound else { return nil }
        let start = cursor
        let limit = min(bound, start &+ limits.pageSize)
        var end = start + 1
        while end < limit, rowsByIndex[end] == nil {
            end += 1
        }
        cursor = end
        return start..<end
    }

    /// Records that `window`'s missing rows will not be gathered, and why.
    public mutating func giveUp(on window: Range<UInt64>, reason: CollectionExportMissingRange.Reason) {
        givenUp.append((window, reason))
    }

    /// Records that nothing from the cursor to `rowBound` will be gathered, and why.
    public mutating func giveUpRemaining(reason: CollectionExportMissingRange.Reason) {
        let bound = rowBound
        if cursor < bound {
            givenUp.append((cursor..<bound, reason))
            cursor = bound
        }
    }

    /// The capture: gathered rows in index order and every index range of `0..<itemCount` they
    /// do not cover, each with its reason.
    public func finish() -> CollectionExportCapture {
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
        let fallback: CollectionExportMissingRange.Reason = scope == .loadedRows ? .notLoaded : .notDelivered
        // lc-debt: one pass over every index below the row bound (at most `maxRows`, 100,000); a
        // sorted interval set would make it proportional to the gaps instead.
        var index: UInt64 = 0
        while index < bound {
            if rowsByIndex[index] == nil {
                let reason = givenUp.last(where: { $0.range.contains(index) })?.reason ?? fallback
                note(index, reason)
            }
            index += 1
        }
        if itemCount > bound {
            missing.append(CollectionExportMissingRange(start: bound, count: itemCount - bound, reason: .rowLimit))
        }
        let rows = rowsByIndex.keys.sorted().compactMap { rowsByIndex[$0] }
        return CollectionExportCapture(
            collection: collection,
            scope: scope,
            rowLimit: limits.maxRows,
            rows: rows,
            itemCount: itemCount,
            firstRevision: firstRevision,
            lastRevision: lastRevision,
            missing: missing,
            duplicateRowsDropped: duplicates
        )
    }
}
