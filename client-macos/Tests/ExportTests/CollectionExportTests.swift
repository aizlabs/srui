//
// CollectionExportTests.swift
// ExportTests
//
// PX-094: the generic export core (§6.3, §8, §26). Which nodes are exportable; the default
// exclusion of undeclared columns and redaction of sensitive ones, and the user's per-export ticks;
// partial-cache labels; the row and byte bounds at and past their values; CSV formula
// neutralization; the JSON round trip of units and identity scope; hostile labels in the
// suggested file name; and a write that lands only at the chosen destination.
//

import Foundation
import Testing
@testable import Export
import SemanticModel

private let surfaceID = NodeId(1)
private let declaredID = NodeId(10)
private let bareID = NodeId(11)
private let treeID = NodeId(12)
private let listID = NodeId(13)
private let textID = NodeId(14)
private let declaredModel = ModelId(100)
private let bareModel = ModelId(101)
private let treeModel = ModelId(102)
private let listModel = ModelId(103)

private func units(_ units: [ColumnUnit]) -> (PropertyRef, Value) {
    (.columnUnits, .list(units.map { .string($0.token) }))
}

private func sensitivities(_ items: [StandardColumnSensitivity]) -> (PropertyRef, Value) {
    (.columnSensitivities, .list(items.map { .enumToken($0.enumToken) }))
}

private func headings(_ names: [String]) -> (PropertyRef, Value) {
    (.columns, .list(names.map { .string($0) }))
}

private func row(_ id: UInt64, _ cells: [Value]) -> ModelItem {
    ModelItem(itemID: ItemId(id), value: .list(cells))
}

/// Planted canaries standing for argv, environment and undeclared content: no default export
/// may contain any of them.
private let argvCanary = "--flag=argv-canary-7f3a"
private let envCanary = "ENV_CANARY=env-canary-91c2"
private let undeclaredCanary = "undeclared-canary-55d0"
private let textCanary = "text-node-canary-0b1e"

/// A store holding:
/// - `declaredID`: a Table declaring `PID` (none, public), `Resident` (bytes, public),
///   `Command` (none, sensitive) and `CPU` (percent, public), with three rows;
/// - `bareID`: a Table without either list (every column undeclared), with two rows;
/// - `treeID`: a Tree with units only (sensitivity undeclared);
/// - `listID`: a List; `textID`: a Text.
private func fixtureStore(declaredItemCount: UInt64 = 3) throws -> SemanticStore {
    var store = SemanticStore()
    try store.createNode(id: surfaceID, nodeType: .surface)
    try store.createModel(id: declaredModel, modelType: .table, itemCount: declaredItemCount)
    try store.createModel(id: bareModel, modelType: .table, itemCount: 2)
    try store.createModel(id: treeModel, modelType: .tree, itemCount: 1)
    try store.createModel(id: listModel, modelType: .list, itemCount: 2)
    try store.createNode(id: declaredID, nodeType: .table, parentID: surfaceID, properties: [
        (.label, .string("Processes")),
        (.modelRef, .unsignedInt(declaredModel.value)),
        headings(["PID", "Resident", "Command", "CPU"]),
        units([.none, .bytes, .none, .percent]),
        sensitivities([.public, .public, .sensitive, .public]),
    ])
    try store.createNode(id: bareID, nodeType: .table, parentID: surfaceID, properties: [
        (.label, .string("Bare")),
        (.modelRef, .unsignedInt(bareModel.value)),
        headings(["Name", "Secret"]),
    ])
    try store.createNode(id: treeID, nodeType: .tree, parentID: surfaceID, properties: [
        (.modelRef, .unsignedInt(treeModel.value)),
        headings(["Name"]),
        units([.none]),
    ])
    try store.createNode(id: listID, nodeType: .list, parentID: surfaceID, properties: [
        (.modelRef, .unsignedInt(listModel.value)),
    ])
    try store.createNode(id: textID, nodeType: .text, parentID: surfaceID, properties: [
        (.text, .string(textCanary)),
    ])
    let declaredRows = (0..<min(declaredItemCount, 3)).map { index -> ModelItem in
        row(index + 1, [
            .unsignedInt(4100 + index), .string("\(index) KiB"),
            .string(index == 0 ? argvCanary : envCanary), .float64(12.5),
        ])
    }
    try store.modelResetRange(id: declaredModel, startIndex: 0, items: declaredRows, totalCount: nil)
    try store.modelResetRange(id: bareModel, startIndex: 0, items: [
        row(1, [.string("worker"), .string(undeclaredCanary)]),
        row(2, [.string("helper"), .string(undeclaredCanary)]),
    ], totalCount: nil)
    try store.modelResetRange(id: treeModel, startIndex: 0, items: [
        ModelItem(itemID: ItemId(9), value: .list([.string("root")]), properties: [
            .treeDepth: .unsignedInt(0), .descendantCount: .unsignedInt(0),
        ]),
    ], totalCount: nil)
    try store.modelResetRange(id: listModel, startIndex: 0, items: [
        ModelItem(itemID: ItemId(1), value: .string("alpha")),
        ModelItem(itemID: ItemId(2), value: .string("beta")),
    ], totalCount: nil)
    return store
}

private let source = CollectionExportSource(endpoint: "alice@build-host:22")
private let fixedDate = Date(timeIntervalSince1970: 1_800_000_000)

private func export(
    _ store: SemanticStore,
    _ nodeID: NodeId,
    scope: CollectionExportScope = .loadedRows,
    format: CollectionExportFormat = .csv,
    includeSensitive: Set<Int> = [],
    includeUndeclared: Set<Int> = [],
    limits: CollectionExportLimits = .standard
) throws -> (CollectionExportDocument, Data) {
    let collection = try ExportableCollection.describe(nodeID, in: store)
    let selection = CollectionExportSelection(
        collection: collection, scope: scope, format: format,
        includeSensitive: includeSensitive, includeUndeclared: includeUndeclared
    )
    let gatherer = try CollectionExportGatherer(
        store: store, revision: 7, nodeID: nodeID, scope: scope, limits: limits,
        expectedColumns: selection.columnsSeen, sessionID: "s-123"
    )
    let document = try CollectionExportDocument.make(
        capture: gatherer.finish(), selection: selection, source: source, capturedAt: fixedDate,
        maxBytes: limits.maxBytes
    )
    return (document, try CollectionExportEncoding.encode(document, as: format, maxBytes: limits.maxBytes))
}

private func text(_ data: Data) -> String {
    String(decoding: data, as: UTF8.self)
}

@Suite("Collection export core (PX-094)")
struct CollectionExportTests {
    @Test("Only List, Table and Tree are exportable; Text is never offered and is refused")
    func onlyCollectionsAreExportable() throws {
        let store = try fixtureStore()
        let offered = ExportableCollection.all(in: store)
        #expect(offered.map(\.nodeID) == [declaredID, bareID, treeID, listID])
        #expect(offered.map(\.nodeTypeName) == ["table", "table", "tree", "list"])
        #expect(throws: CollectionExportError.notACollection(textID)) {
            try ExportableCollection.describe(textID, in: store)
        }
        #expect(throws: CollectionExportError.notACollection(surfaceID)) {
            try ExportableCollection.describe(surfaceID, in: store)
        }
        #expect(throws: CollectionExportError.nodeNotFound(NodeId(999))) {
            try ExportableCollection.describe(NodeId(999), in: store)
        }
        for format in CollectionExportFormat.allCases {
            for collection in offered {
                let (_, data) = try export(store, collection.nodeID, format: format,
                                           includeSensitive: [0, 1, 2, 3], includeUndeclared: [0, 1, 2, 3])
                #expect(!text(data).contains(textCanary),
                        "the Text node's content reached an export of \(collection.nodeID)")
            }
        }
    }

    @Test("By default a sensitive column is redacted and an undeclared one excluded, and the header says so")
    func defaultsRedactAndExclude() throws {
        let store = try fixtureStore()
        for format in CollectionExportFormat.allCases {
            let (declared, declaredData) = try export(store, declaredID, format: format)
            #expect(declared.columns.map(\.disposition) == [.included, .included, .redacted, .included])
            #expect(declared.redactedColumns == [2])
            #expect(declared.excludedColumns.isEmpty && declared.includedSensitiveColumns.isEmpty)
            #expect(declared.rows.allSatisfy { $0.cells[2] == .null })
            #expect(declared.rows.first?.cells[0] == .unsigned(4100))
            let (bare, bareData) = try export(store, bareID, format: format)
            #expect(bare.columns.map(\.sensitivity) == ["undeclared", "undeclared"], "never public")
            #expect(bare.columns.map(\.disposition) == [.excluded, .excluded])
            #expect(bare.excludedColumns == [0, 1])
            #expect(bare.rows.allSatisfy { $0.cells.isEmpty })
            for data in [declaredData, bareData] {
                let body = text(data)
                #expect(!body.contains(argvCanary) && !body.contains("argv-canary"))
                #expect(!body.contains("env-canary") && !body.contains(undeclaredCanary))
            }
            if format == .csv {
                let body = text(declaredData)
                #expect(body.contains("\"#redacted_columns\",\"Command\"\r\n"))
                #expect(body.contains("\"#column\",\"2\",\"Command\",\"none\",\"sensitive\",\"redacted\"\r\n"))
                #expect(body.contains("\"#column\",\"1\",\"Resident\",\"bytes\",\"public\",\"included\"\r\n"))
                #expect(body.contains("\"[redacted]\""))
                #expect(text(bareData).contains("\"#excluded_columns\",\"Name\",\"Secret\"\r\n"))
                #expect(text(bareData).contains("\"index\",\"item_id\"\r\n"))
            }
        }
    }

    @Test("A tick includes only its own kind of column, for this export, and the file records it")
    func ticksIncludeForThisExportOnly() throws {
        let store = try fixtureStore()
        let (included, data) = try export(store, declaredID, format: .json, includeSensitive: [2])
        #expect(included.columns[2].disposition == .includedSensitive)
        #expect(included.includedSensitiveColumns == [2] && included.redactedColumns.isEmpty)
        #expect(included.rows.first?.cells[2] == .text(argvCanary))
        #expect(text(data).contains("\"included_sensitive_columns\" : [\n    2\n  ]"))
        // An undeclared tick on a sensitive column, and a sensitive tick on an undeclared one,
        // include nothing.
        let (crossed, _) = try export(store, declaredID, includeUndeclared: [2])
        #expect(crossed.columns[2].disposition == .redacted)
        let (bareCrossed, _) = try export(store, bareID, includeSensitive: [0, 1])
        #expect(bareCrossed.excludedColumns == [0, 1])
        let (bare, bareData) = try export(store, bareID, format: .csv, includeUndeclared: [0])
        #expect(bare.columns.map(\.disposition) == [.includedUndeclared, .excluded])
        #expect(bare.includedUndeclaredColumns == [0] && bare.excludedColumns == [1])
        #expect(bare.rows.map(\.cells) == [[.text("worker")], [.text("helper")]])
        #expect(text(bareData).contains("\"#included_undeclared_columns\",\"Name\"\r\n"))
        #expect(!text(bareData).contains(undeclaredCanary))
        // The next export starts from the defaults again: the ticks belong to one selection.
        let collection = try ExportableCollection.describe(declaredID, in: store)
        let fresh = CollectionExportSelection(collection: collection, scope: .loadedRows, format: .csv)
        #expect(fresh.includeSensitive.isEmpty && fresh.includeUndeclared.isEmpty)
    }

    @Test("A List exports one undeclared column; a Tree's rows carry their depth")
    func listsAndTrees() throws {
        let store = try fixtureStore()
        let (list, _) = try export(store, listID, includeUndeclared: [0])
        #expect(list.columns.map(\.heading) == [nil] && list.columns[0].unit == "undeclared")
        #expect(list.rows.map(\.cells) == [[.text("alpha")], [.text("beta")]])
        let (tree, data) = try export(store, treeID, includeUndeclared: [0])
        #expect(tree.columns.map(\.unit) == ["none"] && tree.columns.map(\.sensitivity) == ["undeclared"])
        #expect(tree.rows.first?.depth == 0)
        #expect(text(data).contains("\"index\",\"item_id\",\"depth\",\"Name\"\r\n"))
    }

    @Test("A partial cache is labelled partial with each missing range and why")
    func partialCacheIsLabelled() throws {
        var store = try fixtureStore(declaredItemCount: 10)
        try store.modelResetRange(id: declaredModel, startIndex: 7, items: [
            row(70, [.unsignedInt(1), .string("x"), .string("y"), .float64(1)]),
            row(80, [.unsignedInt(2), .string("x"), .string("y"), .float64(1)]),
        ], totalCount: nil)
        let (document, data) = try export(store, declaredID)
        #expect(!document.scope.complete && document.scope.itemCount == 10 && document.scope.exportedRows == 5)
        #expect(document.scope.missingRanges == [
            CollectionExportMissingRange(start: 3, count: 4, reason: .notLoaded),
            CollectionExportMissingRange(start: 9, count: 1, reason: .notLoaded),
        ])
        #expect(document.rows.map(\.index) == [0, 1, 2, 7, 8])
        let body = text(data)
        #expect(body.contains("\"#complete\",\"false\",\"item_count\",\"10\",\"exported_rows\",\"5\""))
        #expect(body.contains("\"#missing_ranges\",\"3+4 not_loaded\",\"9+1 not_loaded\"\r\n"))
        #expect(body.contains("\"#scope\",\"loaded_rows\",\"row_limit\",\"100000\"\r\n"))
        let (complete, _) = try export(try fixtureStore(), declaredID)
        #expect(complete.scope.complete && complete.scope.missingRanges.isEmpty)
    }

    @Test("The row bound holds at and past its value")
    func rowBound() throws {
        var limits = CollectionExportLimits.standard
        limits.maxRows = 3
        let (at, _) = try export(try fixtureStore(declaredItemCount: 3), declaredID, limits: limits)
        #expect(at.scope.complete && at.rows.count == 3)
        let (past, _) = try export(try fixtureStore(declaredItemCount: 4), declaredID, limits: limits)
        #expect(!past.scope.complete && past.rows.count == 3)
        #expect(past.scope.missingRanges == [CollectionExportMissingRange(start: 3, count: 1, reason: .rowLimit)])
        #expect(past.scope.rowLimit == 3)
        // Rows the client holds past the bound are not exported either.
        var cachedPast = try fixtureStore(declaredItemCount: 5)
        try cachedPast.modelResetRange(id: declaredModel, startIndex: 3, items: [
            row(40, [.unsignedInt(1), .string("x"), .string("y"), .float64(1)]),
            row(50, [.unsignedInt(2), .string("x"), .string("y"), .float64(1)]),
        ], totalCount: nil)
        let (bounded, _) = try export(cachedPast, declaredID, limits: limits)
        #expect(bounded.rows.map(\.index) == [0, 1, 2])
        #expect(bounded.scope.missingRanges == [CollectionExportMissingRange(start: 3, count: 2, reason: .rowLimit)])
        #expect(CollectionExportLimits.standard.maxRows == 100_000)
    }

    @Test("The byte bound holds at and past its value, and a refused export builds nothing", arguments: CollectionExportFormat.allCases)
    func byteBound(format: CollectionExportFormat) throws {
        let store = try fixtureStore()
        var limits = CollectionExportLimits.standard
        let (_, unbounded) = try export(store, declaredID, format: format, limits: limits)
        limits.maxBytes = unbounded.count
        let (_, at) = try export(store, declaredID, format: format, limits: limits)
        #expect(at == unbounded)
        limits.maxBytes = unbounded.count - 1
        #expect(throws: CollectionExportError.tooLarge(limit: unbounded.count - 1)) {
            _ = try export(store, declaredID, format: format, limits: limits)
        }
        #expect(CollectionExportLimits.standard.maxBytes == 64 * 1024 * 1024)
    }

    @Test("JSON is refused before encoding when its cell text alone passes the bound")
    func jsonRefusesEarly() throws {
        let store = try fixtureStore()
        let (document, _) = try export(store, declaredID, includeSensitive: [2])
        let cellBytes = document.rows.reduce(0) { sum, row in
            sum + row.cells.reduce(0) { inner, cell in
                if case .text(let text) = cell { return inner + text.utf8.count }
                return inner
            }
        }
        #expect(throws: CollectionExportError.tooLarge(limit: cellBytes - 1)) {
            _ = try CollectionExportEncoding.json(document, maxBytes: cellBytes - 1)
        }
    }

    @Test("A spreadsheet formula prefix is neutralized in every CSV field")
    func formulaNeutralization() throws {
        let hostile = [
            "=HYPERLINK(\"http://x\",\"y\")", "+1+1", "-2+3", "@SUM(A1:A2)", "\t=1", "\r=1", "\n=1",
            " =1", "\u{00A0}=1", "\u{200B}=1", "\u{FF1D}1", "\u{FF0B}1", "\u{FF0D}1", "\u{FF20}1",
            "=cmd|' /C calc'!A0", "\ttext", "\rtext",
        ]
        for cell in hostile {
            #expect(CollectionExportEncoding.neutralizedCSVField(cell) == "'" + cell, "\(cell.debugDescription)")
        }
        for inert in ["-12", "+3.5", "1e-3", "-0.5E+2", "plain", "a=b", "", "12 KiB", "'quoted"] {
            #expect(CollectionExportEncoding.neutralizedCSVField(inert) == inert, "\(inert.debugDescription)")
        }
        // A sign that does not begin a plain number is a formula leader.
        for signed in ["-1-1", "-", "+", "-.", "--1", "-1e5x", "+-1", "-1e"] {
            #expect(CollectionExportEncoding.neutralizedCSVField(signed) == "'" + signed, "\(signed.debugDescription)")
        }
        // In a file: hostile cells, a hostile heading and a hostile label all reach the file inert
        // and quoted, and a quote inside a cell cannot end its field.
        var store = SemanticStore()
        try store.createNode(id: surfaceID, nodeType: .surface)
        try store.createModel(id: declaredModel, modelType: .table, itemCount: UInt64(hostile.count + 1))
        try store.createNode(id: declaredID, nodeType: .table, parentID: surfaceID, properties: [
            (.label, .string("=EVIL()")),
            (.modelRef, .unsignedInt(declaredModel.value)),
            headings(["@heading"]),
            sensitivities([.public]),
        ])
        let items = hostile.enumerated().map { index, cell in row(UInt64(index + 1), [.string(cell)]) }
            + [row(99, [.string("a\",\"=1")])]
        try store.modelResetRange(id: declaredModel, startIndex: 0, items: items, totalCount: nil)
        let (_, data) = try export(store, declaredID)
        let body = text(data)
        #expect(body.contains("\"'=EVIL()\"") && body.contains("\"'@heading\""))
        for cell in hostile {
            let quoted = "\"'" + cell.replacingOccurrences(of: "\"", with: "\"\"") + "\""
            #expect(body.contains(quoted), "\(cell.debugDescription)")
        }
        #expect(body.contains("\"a\"\",\"\"=1\""))
        // No field of the file starts with a formula character outside its quotes.
        for line in body.components(separatedBy: "\r\n") where !line.isEmpty {
            #expect(line.hasPrefix("\""), "\(line.debugDescription)")
        }
    }

    @Test("A JSON export reads back with its units, sensitivities and identity scope intact")
    func jsonRoundTrip() throws {
        var store = try fixtureStore(declaredItemCount: 5)
        try store.modelResetRange(id: declaredModel, startIndex: 4, items: [
            row(UInt64.max, [.signedInt(-3), .string("ünicöde \"q\"\n"), .null, .float64(0.1)]),
        ], totalCount: nil)
        let (document, data) = try export(store, declaredID, format: .json, includeSensitive: [2])
        let decoded = try CollectionExportEncoding.decodeJSON(data)
        #expect(decoded == document)
        #expect(decoded.columns.map(\.unit) == ["none", "bytes", "none", "percent"])
        #expect(decoded.columns.map(\.sensitivity) == ["public", "public", "sensitive", "public"])
        #expect(decoded.identityScope.kind == "srui_model_item")
        #expect(decoded.identityScope.sessionID == "s-123" && decoded.identityScope.modelID == declaredModel.value)
        #expect(decoded.identityScope.statement.contains("not process"))
        #expect(decoded.rows.last?.itemID == String(UInt64.max))
        #expect(decoded.rows.last?.cells == [.integer(-3), .text("ünicöde \"q\"\n"), .null, .number(0.1)])
        #expect(decoded.rows.first?.cells.first == .unsigned(4100))
        #expect(CollectionExportDocument.Cell(.float64(2)) == .unsigned(2))
        #expect(CollectionExportDocument.Cell(.signedInt(5)) == .unsigned(5))
        #expect(CollectionExportDocument.Cell(.float64(.nan)) == .text("nan"))
        #expect(decoded.source == CollectionExportDocument.Source(
            endpoint: "alice@build-host:22", sessionID: "s-123", nodeID: declaredID.value,
            nodeType: "table", nodeLabel: "Processes", modelID: declaredModel.value
        ))
        #expect(decoded.capture.capturedAt == "2027-01-15T08:00:00.000Z")
        #expect(decoded.schema == "org.srui.collection-export" && decoded.schemaVersion == 1)
        #expect(!decoded.scope.complete && decoded.scope.missingRanges == [
            CollectionExportMissingRange(start: 3, count: 1, reason: .notLoaded),
        ])
        // Another schema version, or column lists that disagree with the columns, are refused.
        let json = text(data)
        let otherVersion = json.replacingOccurrences(of: "\"schema_version\" : 1", with: "\"schema_version\" : 2")
        #expect(otherVersion != json)
        #expect(throws: DecodingError.self) { _ = try CollectionExportEncoding.decodeJSON(Data(otherVersion.utf8)) }
        let hidden = json.replacingOccurrences(
            of: "\"included_sensitive_columns\" : [\n    2\n  ]", with: "\"included_sensitive_columns\" : [\n\n  ]"
        )
        #expect(hidden != json)
        #expect(throws: DecodingError.self) { _ = try CollectionExportEncoding.decodeJSON(Data(hidden.utf8)) }
    }

    @Test("The source keeps a well-formed session ID only and bounds the endpoint")
    func sourceLabels() {
        #expect(CollectionExportSource.wellFormedSessionID("=cmd|x") == nil)
        #expect(CollectionExportSource.wellFormedSessionID("a\nb") == nil)
        #expect(CollectionExportSource.wellFormedSessionID(String(repeating: "a", count: 129)) == nil)
        #expect(CollectionExportSource.wellFormedSessionID(String(repeating: "a", count: 128))?.count == 128)
        #expect(CollectionExportSource(endpoint: String(repeating: "h", count: 600)).endpoint?.count == 512)
        // A malformed pinned session ID never reaches the capture, so never the file.
        let store = try? fixtureStore()
        let gatherer = try? CollectionExportGatherer(
            store: store!, revision: 1, nodeID: declaredID, scope: .loadedRows, limits: .standard,
            expectedColumns: nil, sessionID: "=cmd|x"
        )
        #expect(gatherer?.finish().sessionID == nil)
    }

    @Test("Columns that changed after the user chose them refuse the export")
    func columnsChangedIsRefused() throws {
        var store = try fixtureStore()
        let collection = try ExportableCollection.describe(declaredID, in: store)
        let selection = CollectionExportSelection(collection: collection, scope: .loadedRows, format: .csv,
                                                  includeSensitive: [2])
        // The server moves Command to the front, restating both lists.
        try store.batchPropertySet(nodeID: declaredID, properties: [
            headings(["Command", "PID", "Resident", "CPU"]),
            units([.none, .none, .bytes, .percent]),
            sensitivities([.sensitive, .public, .public, .public]),
        ])
        #expect(throws: CollectionExportError.columnsChanged(declaredID)) {
            _ = try CollectionExportGatherer(store: store, revision: 8, nodeID: declaredID, scope: .loadedRows,
                                             limits: .standard, expectedColumns: selection.columnsSeen)
        }
        let moved = try CollectionExportGatherer(store: store, revision: 8, nodeID: declaredID, scope: .loadedRows,
                                                 limits: .standard, expectedColumns: nil)
        #expect(throws: CollectionExportError.columnsChanged(declaredID)) {
            _ = try CollectionExportDocument.make(capture: moved.finish(), selection: selection, source: source,
                                                  capturedAt: fixedDate, maxBytes: .max)
        }
    }

    /// A table of `columns` public columns whose `rows` rows are all empty: compact in the replica,
    /// and every cell is a padded null in the file.
    private func wideStore(columns: Int, rows: Int) throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surfaceID, nodeType: .surface)
        try store.createModel(id: declaredModel, modelType: .table, itemCount: UInt64(rows))
        try store.createNode(id: declaredID, nodeType: .table, parentID: surfaceID, properties: [
            (.modelRef, .unsignedInt(declaredModel.value)),
            headings((0..<columns).map { "c\($0)" }),
            sensitivities(Array(repeating: .public, count: columns)),
        ])
        var start = 0
        while start < rows {
            let end = min(rows, start + 10_000)
            try store.modelResetRange(id: declaredModel, startIndex: UInt64(start), items: (start..<end).map {
                ModelItem(itemID: ItemId(UInt64($0) + 1), value: .list([]))
            }, totalCount: nil)
            start = end
        }
        return store
    }

    private func wideDocument(_ store: SemanticStore, maxBytes: Int) throws -> CollectionExportDocument {
        let collection = try ExportableCollection.describe(declaredID, in: store)
        let selection = CollectionExportSelection(collection: collection, scope: .loadedRows, format: .json)
        let gatherer = try CollectionExportGatherer(
            store: store, revision: 1, nodeID: declaredID, scope: .loadedRows, limits: .standard,
            expectedColumns: selection.columnsSeen, expectedModelID: selection.modelID
        )
        return try CollectionExportDocument.make(
            capture: gatherer.finish(), selection: selection, source: source, capturedAt: fixedDate, maxBytes: maxBytes
        )
    }

    /// Codex review (PR #149, third thread): the byte budget is enforced before any row's cells are
    /// built. 1,000 empty columns × 20 rows need at least 20 × (8 + 3 × 1,000) = 60,160 bytes.
    @Test("The byte budget holds before any row's cells are built, at and past its bound")
    func budgetHoldsBeforeCellsAreBuilt() throws {
        #expect(CollectionExportDocument.minimumEncodedBytes(rows: 20, tableColumns: 1_000) == 60_160)
        #expect(CollectionExportDocument.minimumEncodedBytes(rows: Int.max, tableColumns: Int.max) == .max)
        let store = try wideStore(columns: 1_000, rows: 20)
        let at = try wideDocument(store, maxBytes: 60_160)
        #expect(at.rows.count == 20 && at.rows.allSatisfy { $0.cells.count == 1_000 && $0.cells.allSatisfy { $0 == .null } })
        #expect(throws: CollectionExportError.tooLarge(limit: 60_159)) {
            _ = try wideDocument(store, maxBytes: 60_159)
        }
        // The bound is a true lower bound: the encodings of the admitted document are larger.
        for format in CollectionExportFormat.allCases {
            let data = try CollectionExportEncoding.encode(at, as: format, maxBytes: .max)
            #expect(data.count >= 60_160, "\(format): \(data.count)")
        }
    }

    /// The same at scale: 1,000 columns × 10,000 empty rows (10 million padded cells, at least
    /// 30,080,000 bytes) against a 1 MiB budget is refused before any cell is built.
    @Test("A wide, tall, compact table is refused before it expands", .timeLimit(.minutes(1)))
    func wideTallTableIsRefusedEarly() throws {
        let store = try wideStore(columns: 1_000, rows: 10_000)
        #expect(throws: CollectionExportError.tooLarge(limit: 1 << 20)) {
            _ = try wideDocument(store, maxBytes: 1 << 20)
        }
    }

    /// An in-budget export is unchanged by the budget check.
    @Test("An in-budget export is the same with and without the budget")
    func inBudgetExportUnchanged() throws {
        let store = try fixtureStore()
        let collection = try ExportableCollection.describe(declaredID, in: store)
        let selection = CollectionExportSelection(collection: collection, scope: .loadedRows, format: .csv)
        let gatherer = try CollectionExportGatherer(
            store: store, revision: 1, nodeID: declaredID, scope: .loadedRows, limits: .standard,
            expectedColumns: selection.columnsSeen, expectedModelID: selection.modelID
        )
        let unbounded = try CollectionExportDocument.make(
            capture: gatherer.finish(), selection: selection, source: source, capturedAt: fixedDate,
            maxBytes: .max
        )
        let bounded = try CollectionExportDocument.make(
            capture: gatherer.finish(), selection: selection, source: source, capturedAt: fixedDate,
            maxBytes: CollectionExportLimits.standard.maxBytes
        )
        #expect(bounded == unbounded)
        for format in CollectionExportFormat.allCases {
            #expect(try CollectionExportEncoding.encode(bounded, as: format, maxBytes: .max)
                == CollectionExportEncoding.encode(unbounded, as: format, maxBytes: .max))
        }
    }

    /// A Tree whose three rows carry `tree_depth` and `descendant_count` made by `integer`.
    private func treeStore(_ integer: (UInt64) -> Value) throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surfaceID, nodeType: .surface)
        try store.createModel(id: treeModel, modelType: .tree, itemCount: 3)
        try store.createNode(id: treeID, nodeType: .tree, parentID: surfaceID, properties: [
            (.modelRef, .unsignedInt(treeModel.value)), headings(["Name"]), sensitivities([.public]),
        ])
        let shape: [(String, UInt64, UInt64)] = [("root", 0, 2), ("child", 1, 1), ("grandchild", 2, 0)]
        try store.modelResetRange(id: treeModel, startIndex: 0, items: shape.enumerated().map { index, row in
            ModelItem(itemID: ItemId(UInt64(index) + 1), value: .list([.string(row.0)]), properties: [
                .treeDepth: integer(row.1), .descendantCount: integer(row.2),
            ])
        }, totalCount: nil)
        return store
    }

    /// Codex review (PR #149, fourth thread): depths published as non-negative signed integers
    /// export exactly like unsigned ones, as the model and the outline renderer read them.
    @Test("A tree's depths export the same whether published signed or unsigned")
    func signedTreeDepthsAreKept() throws {
        let unsigned = try treeStore { .unsignedInt($0) }
        let signed = try treeStore { .signedInt(Int64($0)) }
        for format in CollectionExportFormat.allCases {
            let (unsignedDocument, unsignedData) = try export(unsigned, treeID, format: format)
            let (signedDocument, signedData) = try export(signed, treeID, format: format)
            #expect(unsignedDocument.rows.map(\.depth) == [0, 1, 2])
            #expect(signedDocument.rows.map(\.depth) == [0, 1, 2], "\(format)")
            #expect(signedData == unsignedData, "\(format)")
        }
        let (_, csv) = try export(signed, treeID, format: .csv)
        #expect(text(csv).contains("\"2\",\"3\",\"2\",\"grandchild\"\r\n"))
        let (_, json) = try export(signed, treeID, format: .json)
        #expect(try CollectionExportEncoding.decodeJSON(json).rows.map(\.depth) == [0, 1, 2])
    }

    /// A negative or absent depth reads as the model reads it (`ModelItem.treeDepth`: 0, never an
    /// invented value); the store refuses a negative depth in a committed transaction.
    @Test("An invalid or absent tree depth exports as the model reads it")
    func invalidTreeDepthFollowsTheModel() throws {
        var store = try treeStore { .unsignedInt($0) }
        let negative = ModelItem(itemID: ItemId(9), value: .list([.string("odd")]), properties: [
            .treeDepth: .signedInt(-1), .descendantCount: .unsignedInt(0),
        ])
        let absent = ModelItem(itemID: ItemId(10), value: .list([.string("bare")]))
        try store.modelResetRange(id: treeModel, startIndex: 1, items: [negative, absent], totalCount: nil)
        let (document, _) = try export(store, treeID)
        #expect(document.rows.map(\.depth) == [0, negative.treeDepth, absent.treeDepth])
        #expect(negative.treeDepth == 0 && absent.treeDepth == 0)
    }

    /// Codex review (PR #149): a collection rebound to another model with the same columns is
    /// refused when gathering starts, on any later read, and when the document is built.
    @Test("A collection rebound to another model is refused at each layer")
    func reboundCollectionIsRefused() throws {
        var store = try fixtureStore()
        let chosen = try ExportableCollection.describe(declaredID, in: store)
        let selection = CollectionExportSelection(collection: chosen, scope: .loadedRows, format: .json)
        #expect(selection.modelID == declaredModel)
        var gatherer = try CollectionExportGatherer(
            store: store, revision: 1, nodeID: declaredID, scope: .loadedRows, limits: .standard,
            expectedColumns: selection.columnsSeen, expectedModelID: selection.modelID
        )
        // The server binds the table to the bare table's model; the columns stay the same.
        _ = try store.setProperty(nodeID: declaredID, property: .modelRef, value: .unsignedInt(bareModel.value))
        #expect(throws: CollectionExportError.collectionRebound(declaredID)) {
            _ = try CollectionExportGatherer(
                store: store, revision: 2, nodeID: declaredID, scope: .loadedRows, limits: .standard,
                expectedColumns: selection.columnsSeen, expectedModelID: selection.modelID
            )
        }
        #expect(throws: CollectionExportError.collectionRebound(declaredID)) {
            try gatherer.absorb(store: store, revision: 2, window: nil)
        }
        let unchecked = try CollectionExportGatherer(
            store: store, revision: 2, nodeID: declaredID, scope: .loadedRows, limits: .standard,
            expectedColumns: selection.columnsSeen
        )
        #expect(throws: CollectionExportError.collectionRebound(declaredID)) {
            _ = try CollectionExportDocument.make(
                capture: unchecked.finish(), selection: selection, source: source, capturedAt: fixedDate,
                maxBytes: .max
            )
        }
        #expect(CollectionExportError.collectionRebound(declaredID).description
            == "the collection changed after you chose it; nothing was written")
    }

    @Test("An all-rows gatherer asks only for missing windows inside the bound and records why rows are missing")
    func gathererWindows() throws {
        var store = try fixtureStore(declaredItemCount: 20)
        try store.modelResetRange(id: declaredModel, startIndex: 7, items: [
            row(70, [.unsignedInt(1), .string("x"), .string("y"), .float64(1)]),
            row(80, [.unsignedInt(2), .string("x"), .string("y"), .float64(1)]),
        ], totalCount: nil)
        let limits = CollectionExportLimits(maxRows: 12, maxBytes: 1 << 20, pageSize: 3,
                                            pageTimeout: .seconds(1), totalTimeout: .seconds(1))
        var gatherer = try CollectionExportGatherer(store: store, revision: 1, nodeID: declaredID, scope: .allRows,
                                                    limits: limits, expectedColumns: nil)
        #expect(gatherer.rowBound == 12 && gatherer.gatheredCount == 5)
        let firstWindow = gatherer.nextMissingWindow()
        let first = try #require(firstWindow)
        #expect(first == 3..<6)
        // The window arrives.
        try store.modelResetRange(id: declaredModel, startIndex: 3, items: (3..<6).map {
            row(UInt64($0) * 10, [.unsignedInt(0), .string("x"), .string("y"), .float64(1)])
        }, totalCount: nil)
        try gatherer.absorb(store: store, revision: 2, window: first)
        #expect(gatherer.holds(first))
        #expect(gatherer.nextMissingWindow() == 6..<7)
        let thirdWindow = gatherer.nextMissingWindow()
        let third = try #require(thirdWindow)
        #expect(third == 9..<12)
        gatherer.giveUp(on: third, reason: .notDelivered)
        gatherer.giveUpRemaining(reason: .notDelivered)
        #expect(gatherer.nextMissingWindow() == nil)
        let capture = gatherer.finish()
        #expect(capture.firstRevision == 1 && capture.lastRevision == 2)
        #expect(capture.missing == [
            CollectionExportMissingRange(start: 6, count: 1, reason: .notDelivered),
            CollectionExportMissingRange(start: 9, count: 3, reason: .notDelivered),
            CollectionExportMissingRange(start: 12, count: 8, reason: .rowLimit),
        ])
        // A row seen again at another index (the collection moved it between windows) is kept once,
        // at its new index, and the index it left is missing as `structure_changed`.
        var moved = store
        try moved.modelResetRange(id: declaredModel, startIndex: 6, items: [
            row(70, [.unsignedInt(1), .string("x"), .string("y"), .float64(1)]),
            row(81, [.unsignedInt(2), .string("x"), .string("y"), .float64(1)]),
        ], totalCount: nil)
        try gatherer.absorb(store: moved, revision: 3, window: 6..<7)
        let movedCapture = gatherer.finish()
        #expect(movedCapture.structuralChanges == 1 && !movedCapture.isComplete)
        #expect(movedCapture.rows.filter { $0.itemID == ItemId(70) }.map(\.index) == [6])
        #expect(movedCapture.missing.first == CollectionExportMissingRange(start: 7, count: 1, reason: .structureChanged))
    }

    /// A small table (`Name`, public) whose model holds `count` rows and caches `rows` (index, item).
    private func shiftStore(count: UInt64, rows: [(UInt64, UInt64)]) throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surfaceID, nodeType: .surface)
        try store.createModel(id: declaredModel, modelType: .table, itemCount: count)
        try store.createNode(id: declaredID, nodeType: .table, parentID: surfaceID, properties: [
            (.modelRef, .unsignedInt(declaredModel.value)), headings(["Name"]), sensitivities([.public]),
        ])
        for (index, item) in rows {
            try store.modelResetRange(id: declaredModel, startIndex: index, items: [row(item, [.string("n\(item)")])],
                                      totalCount: nil)
        }
        return store
    }

    private static let shiftLimits = CollectionExportLimits(maxRows: 100, maxBytes: 1 << 20, pageSize: 3,
                                                            pageTimeout: .seconds(1), totalTimeout: .seconds(1))

    /// Verification probe P1: item 1 is deleted between window 1 (cached 0..<3) and window 2 (3..<6).
    @Test("A row deleted between windows is never exported and the shifted row is missing until it is fetched again")
    func deletionBetweenWindows() throws {
        let before = try shiftStore(count: 6, rows: [(0, 1), (1, 2), (2, 3)])
        var gatherer = try CollectionExportGatherer(store: before, revision: 1, nodeID: declaredID, scope: .allRows,
                                                    limits: Self.shiftLimits, expectedColumns: nil)
        let windowFound = gatherer.nextMissingWindow()
        let window = try #require(windowFound)
        #expect(window == 3..<6)
        // The server deleted item 1; window 3..<6 answers items 5 and 6 at 3 and 4.
        let after = try shiftStore(count: 5, rows: [(0, 2), (1, 3), (2, 4), (3, 5), (4, 6)])
        let shifted = try shiftStore(count: 5, rows: [(0, 2), (1, 3), (3, 5), (4, 6)])
        try gatherer.absorb(store: shifted, revision: 2, window: window)
        let partial = gatherer.finish()
        #expect(!partial.isComplete && partial.structuralChanges == 1 && partial.itemCount == 5)
        #expect(partial.rows.map(\.itemID.value) == [2, 3, 5, 6] && partial.rows.map(\.index) == [0, 1, 3, 4])
        #expect(partial.missing == [CollectionExportMissingRange(start: 2, count: 1, reason: .structureChanged)])
        // A second round asks for the index left empty and completes the set the server now holds.
        gatherer.reconcile()
        gatherer.startNextRound()
        let retryFound = gatherer.nextMissingWindow()
        let retry = try #require(retryFound)
        #expect(retry == 2..<3)
        try gatherer.absorb(store: after, revision: 3, window: retry)
        let complete = gatherer.finish()
        #expect(complete.isComplete && complete.rows.map(\.itemID.value) == [2, 3, 4, 5, 6])
        #expect(complete.rows.map(\.index) == [0, 1, 2, 3, 4] && !complete.rows.contains { $0.itemID == ItemId(1) })
    }

    /// Verification probe P1b: the count shrinks after rows past the new count were gathered.
    @Test("Rows past a shrunken count are never exported")
    func countShrinks() throws {
        let before = try shiftStore(count: 6, rows: (0..<6).map { (UInt64($0), UInt64($0) + 1) })
        var gatherer = try CollectionExportGatherer(store: before, revision: 1, nodeID: declaredID, scope: .allRows,
                                                    limits: Self.shiftLimits, expectedColumns: nil)
        let after = try shiftStore(count: 2, rows: [(0, 1), (1, 2)])
        try gatherer.absorb(store: after, revision: 2, window: 0..<2)
        let capture = gatherer.finish()
        #expect(capture.rows.map(\.itemID.value) == [1, 2] && capture.itemCount == 2)
        #expect(capture.rows.count <= Int(capture.itemCount) && capture.structuralChanges == 1 && capture.isComplete)
        // A count that shrinks while a gathered row stays at its index past the new end: dropped.
        let kept = try shiftStore(count: 3, rows: [(0, 1), (1, 2), (2, 3)])
        var other = try CollectionExportGatherer(store: before, revision: 1, nodeID: declaredID, scope: .allRows,
                                                 limits: Self.shiftLimits, expectedColumns: nil)
        try other.absorb(store: kept, revision: 2, window: 0..<0)
        #expect(other.finish().rows.map(\.index) == [0, 1, 2])
        // An insert at the top pushes a gathered row past the row bound: it is dropped, not exported.
        let bounded = CollectionExportLimits(maxRows: 3, maxBytes: 1 << 20, pageSize: 3,
                                             pageTimeout: .seconds(1), totalTimeout: .seconds(1))
        let three = try shiftStore(count: 3, rows: [(0, 1), (1, 2), (2, 3)])
        var top = try CollectionExportGatherer(store: three, revision: 1, nodeID: declaredID, scope: .allRows,
                                               limits: bounded, expectedColumns: nil)
        let inserted = try shiftStore(count: 4, rows: [(0, 10), (1, 1), (2, 2), (3, 3)])
        try top.absorb(store: inserted, revision: 2, window: 0..<0)
        let pushed = top.finish()
        #expect(pushed.rows.map(\.itemID.value) == [1, 2] && pushed.rows.map(\.index) == [1, 2])
        #expect(pushed.missing == [
            CollectionExportMissingRange(start: 0, count: 1, reason: .structureChanged),
            CollectionExportMissingRange(start: 3, count: 1, reason: .rowLimit),
        ])
    }

    /// Verification probe P2: a replacement replica read at a lower revision is refused.
    @Test("A replica read at a lower revision is refused as a session change")
    func lowerRevisionIsRefused() throws {
        let first = try shiftStore(count: 6, rows: [(0, 1), (1, 2), (2, 3)])
        var gatherer = try CollectionExportGatherer(store: first, revision: 50, nodeID: declaredID, scope: .allRows,
                                                    limits: Self.shiftLimits, expectedColumns: nil, sessionID: "old")
        let windowFound = gatherer.nextMissingWindow()
        let window = try #require(windowFound)
        let replacement = try shiftStore(count: 6, rows: [(3, 901), (4, 902), (5, 903)])
        #expect(throws: CollectionExportError.sessionChanged) {
            try gatherer.absorb(store: replacement, revision: 3, window: window)
        }
        #expect(gatherer.finish().rows.map(\.itemID.value) == [1, 2, 3] && gatherer.finish().sessionID == "old")
    }

    @Test("No client environment variable or argument reaches an export")
    func noClientEnvironment() throws {
        let store = try fixtureStore()
        let environment = ProcessInfo.processInfo.environment
        let planted = [environment["HOME"], environment["PATH"], environment["USER"]]
            .compactMap { $0 }.filter { $0.count >= 4 }
            + CommandLine.arguments.filter { $0.count >= 8 }
        #expect(!planted.isEmpty)
        for format in CollectionExportFormat.allCases {
            let (_, data) = try export(store, declaredID, format: format, includeSensitive: [2])
            let body = text(data)
            for value in planted {
                #expect(!body.contains(value), "\(value)")
            }
        }
    }
}

@Suite("Export file name and destination (PX-094)")
struct CollectionExportFileTests {
    @Test("A hostile label never becomes a path, a hidden file or a control character in the suggested name")
    func hostileLabels() {
        let labels: [String?] = [
            "../../etc/passwd", "/tmp/x", "~/.ssh/authorized_keys", ".hidden", "a\u{0}b", "\u{202E}gpj.exe",
            "C:\\Windows\\system32", "CON", "name:stream", String(repeating: "éx", count: 500), "", nil,
            "   ", "..", "=cmd|calc", "Processes",
        ]
        for label in labels {
            for format in CollectionExportFormat.allCases {
                let name = CollectionExportFilename.suggested(label: label, nodeID: 7, format: format)
                #expect(name.hasSuffix("-export.\(format.fileExtension)"), "\(name)")
                #expect(!name.contains("/") && !name.contains("\\") && !name.contains(":") && !name.contains(".."), "\(name)")
                #expect(!name.hasPrefix(".") && !name.hasPrefix("-"), "\(name)")
                #expect(name.unicodeScalars.allSatisfy { $0.isASCII && $0.value >= 0x20 }, "\(name.debugDescription)")
                #expect(name.count <= CollectionExportFilename.maxStemLength + "-export.json".count, "\(name)")
            }
        }
        #expect(CollectionExportFilename.suggested(label: "../../etc/passwd", nodeID: 7, format: .csv) == "etc-passwd-export.csv")
        #expect(CollectionExportFilename.suggested(label: "Processes", nodeID: 7, format: .json) == "Processes-export.json")
        #expect(CollectionExportFilename.suggested(label: "..", nodeID: 7, format: .csv) == "collection-7-export.csv")
        #expect(CollectionExportFilename.suggested(label: nil, nodeID: 7, format: .csv) == "collection-7-export.csv")
    }

    private func temporaryDirectory() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("px094-export-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: false)
        return url
    }

    private func contents(_ directory: URL) throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: directory.path).sorted()
    }

    @Test("The writer writes only the chosen file, privately, and leaves nothing on failure")
    func writesOnlyTheChosenFile() throws {
        let directory = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: directory) }
        let destination = directory.appendingPathComponent("out.csv")
        try CollectionExportFileWriter.write(Data("one".utf8), to: destination)
        #expect(try Data(contentsOf: destination) == Data("one".utf8))
        let mode = try FileManager.default.attributesOfItem(atPath: destination.path)[.posixPermissions] as? Int
        #expect(mode == 0o600)
        #expect(try contents(directory) == ["out.csv"])
        // Replacing keeps the destination a single regular file.
        try CollectionExportFileWriter.write(Data("two".utf8), to: destination)
        #expect(try Data(contentsOf: destination) == Data("two".utf8))
        #expect(try contents(directory) == ["out.csv"])

        // A folder at the destination, a missing folder and a non-file URL are refused, and
        // nothing is written anywhere.
        let folder = directory.appendingPathComponent("folder.csv")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        #expect(throws: CollectionExportError.invalidDestination("it is a folder")) {
            try CollectionExportFileWriter.write(Data("x".utf8), to: folder)
        }
        #expect(throws: CollectionExportError.invalidDestination("its folder does not exist")) {
            try CollectionExportFileWriter.write(Data("x".utf8), to: directory.appendingPathComponent("missing/out.csv"))
        }
        #expect(throws: CollectionExportError.invalidDestination("not a file location")) {
            try CollectionExportFileWriter.write(Data("x".utf8), to: URL(string: "https://example.com/out.csv")!)
        }
        #expect(try contents(directory) == ["folder.csv", "out.csv"])
        #expect(try contents(folder).isEmpty)
    }

    @Test("A link already at the destination is replaced, never followed")
    func replacesALink() throws {
        let directory = try temporaryDirectory()
        let outside = try temporaryDirectory()
        defer {
            try? FileManager.default.removeItem(at: directory)
            try? FileManager.default.removeItem(at: outside)
        }
        let victim = outside.appendingPathComponent("authorized_keys")
        try Data("original".utf8).write(to: victim)
        let destination = directory.appendingPathComponent("out.json")
        try FileManager.default.createSymbolicLink(at: destination, withDestinationURL: victim)
        try CollectionExportFileWriter.write(Data("export".utf8), to: destination)
        #expect(try Data(contentsOf: victim) == Data("original".utf8), "the link's target is untouched")
        let type = try FileManager.default.attributesOfItem(atPath: destination.path)[.type] as? FileAttributeType
        #expect(type == .typeRegular)
        #expect(try Data(contentsOf: destination) == Data("export".utf8))
        #expect(try contents(directory) == ["out.json"])
    }
}
