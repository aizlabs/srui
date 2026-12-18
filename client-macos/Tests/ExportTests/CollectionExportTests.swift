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

private let source = CollectionExportSource(endpoint: "alice@build-host:22", sessionID: "s-123")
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
        expectedColumns: selection.columnsSeen
    )
    let document = try CollectionExportDocument.make(
        capture: gatherer.finish(), selection: selection, source: source, capturedAt: fixedDate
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
        #expect(CollectionExportSource(endpoint: nil, sessionID: "=cmd|x").sessionID == nil)
        #expect(CollectionExportSource(endpoint: nil, sessionID: "a\nb").sessionID == nil)
        #expect(CollectionExportSource(endpoint: nil, sessionID: String(repeating: "a", count: 129)).sessionID == nil)
        #expect(CollectionExportSource(endpoint: nil, sessionID: String(repeating: "a", count: 128)).sessionID?.count == 128)
        #expect(CollectionExportSource(endpoint: String(repeating: "h", count: 600), sessionID: nil).endpoint?.count == 512)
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
                                                  capturedAt: fixedDate)
        }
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
        // A row seen again at another index (the collection moved it between windows) is kept once.
        var moved = store
        try moved.modelResetRange(id: declaredModel, startIndex: 6, items: [
            row(70, [.unsignedInt(1), .string("x"), .string("y"), .float64(1)]),
            row(81, [.unsignedInt(2), .string("x"), .string("y"), .float64(1)]),
        ], totalCount: nil)
        try gatherer.absorb(store: moved, revision: 3, window: 6..<7)
        #expect(gatherer.finish().duplicateRowsDropped == 1 && !gatherer.finish().isComplete)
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
