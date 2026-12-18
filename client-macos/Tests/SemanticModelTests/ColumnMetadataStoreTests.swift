//
// ColumnMetadataStoreTests.swift
// SemanticModelTests
//
// Replica and decode rules for per-column units and sensitivity of a Table or Tree (PX-094-G01;
// §4 inv. 13, §8, §12.1, §26). They mirror the Rust store
// (`server-rust/semantic-tree/tests/column_metadata_test.rs`) so both implementations reach the
// same verdict on suite 1 vectors 104–112 and on the malformed vectors `malformed_column_*.bin`
// (suite 9), and they hold the Swift half of the SDK -> wire -> replica round trip
// (`column_metadata_round_trip.json`).
//

import Foundation
import XCTest
@testable import Protocol
@testable import SemanticModel

final class ColumnMetadataStoreTests: XCTestCase {
    private let surface = NodeId(1)
    private let table = NodeId(2)

    private func strings(_ items: [String]) -> Value {
        .list(items.map { .string($0) })
    }

    private func units(_ items: [String]) -> (PropertyRef, Value) {
        (.columnUnits, strings(items))
    }

    private func sensitivities(_ items: [StandardColumnSensitivity]) -> (PropertyRef, Value) {
        (.columnSensitivities, .list(items.map { .enumToken($0.enumToken) }))
    }

    private func columns(_ items: [String]) -> (PropertyRef, Value) {
        (.columns, strings(items))
    }

    private func store(_ nodeType: TypeRef, _ properties: [(PropertyRef, Value)] = []) throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surface, nodeType: .surface)
        try store.createNode(id: table, nodeType: nodeType, parentID: surface, properties: properties)
        return store
    }

    private func declaredTable() throws -> SemanticStore {
        try store(.table, [
            columns(["Command", "PID", "CPU"]),
            units(["none", "none", "percent"]),
            sensitivities([.sensitive, .public, .public]),
        ])
    }

    private func code(_ body: () throws -> Void, file: StaticString = #filePath, line: UInt = #line) -> String? {
        do {
            try body()
            XCTFail("operation must be refused", file: file, line: line)
            return nil
        } catch let error as StoreError {
            return error.conformanceCode
        } catch {
            XCTFail("unexpected \(error)", file: file, line: line)
            return nil
        }
    }

    private func failure(
        _ store: SemanticStore, _ operations: [StoreOperation]
    ) -> (index: Int, error: StoreError)? {
        let applier = TransactionApplier(store: store)
        let result = applier.apply(baseRevision: store.revision, operations: operations)
        guard case .failure(let error) = result, case .opFailed(let index, let source) = error else {
            return nil
        }
        XCTAssertEqual(applier.currentSnapshot.store, store, "nothing observable (§12.1)")
        return (index, source)
    }

    // MARK: - Parsers

    func testTheUnitSetIsClosedAndParsesExactTokensOnly() {
        XCTAssertEqual(
            ColumnUnit.allCases.map(\.token),
            ["none", "count", "bytes", "bytes_per_second", "percent", "seconds", "milliseconds",
             "hertz", "watts", "degrees_celsius"]
        )
        for bad in ["", "Percent", " percent", "percent ", "%", "bits_per_second",
                    "operations_per_second", "packets_per_second", "kib", "none\u{0}"] {
            XCTAssertNil(ColumnUnit(token: bad), bad)
        }
        XCTAssertEqual(columnSensitivityEnumID, 14)
    }

    func testParsersReportTheFirstBadEntryWithTheSharedText() {
        XCTAssertEqual(parseColumnUnits(.string("none")), .failure(.notAList))
        XCTAssertEqual(parseColumnUnits(.list([.string("none"), .unsignedInt(1)])), .failure(.notAString(index: 1)))
        XCTAssertEqual(parseColumnUnits(strings(["none", "Bytes", "x"])), .failure(.unknownToken(index: 1)))
        XCTAssertEqual(
            ColumnUnitsError.unknownToken(index: 1).description,
            "column_units entry 1 is not a unit token (none, count, bytes, bytes_per_second, percent, seconds, milliseconds, hertz, watts, degrees_celsius)"
        )
        XCTAssertEqual(parseColumnUnits(strings([])), .success([]))
        XCTAssertEqual(parseColumnSensitivities(.enumToken(.columnSensitivityPublic)), .failure(.notAList))
        XCTAssertEqual(parseColumnSensitivities(.list([.string("public")])), .failure(.notAnEnumValue(index: 0)))
        let wrongEnum = Value.list([.enumToken(.columnSensitivitySensitive), .enumToken(.visibilityHidden)])
        XCTAssertEqual(parseColumnSensitivities(wrongEnum), .failure(.unknownValue(index: 1, enumID: 6, valueID: 2)))
        XCTAssertEqual(
            ColumnSensitivitiesError.unknownValue(index: 1, enumID: 6, valueID: 2).description,
            "column_sensitivities entry 1 must be ColumnSensitivity public (14:1) or sensitive (14:2), got enum 6 value 2"
        )
        for valueID: UInt32 in [0, 3, .max] {
            XCTAssertNotNil(columnMetadataRefusal(
                .columnSensitivities, .list([.enumToken(EnumToken(enumID: 14, valueID: valueID))])
            ))
        }
    }

    // MARK: - Admission and values (suite 2)

    func testBothListsAreAdmittedOnTableAndTreeAndRefusedOnEveryOtherNodeType() throws {
        let node = NodeId(5)
        for entry in standardNodeTypesTable {
            let nodeType = TypeRef.standard(entry.id)
            for prop in [units(["none", "bytes"]), sensitivities([.public, .sensitive])] {
                var createStore = try store(.table)
                var setStore = try store(.table)
                try setStore.createNode(id: node, nodeType: nodeType, parentID: surface)
                if nodeType == .table || nodeType == .tree {
                    try createStore.createNode(id: node, nodeType: nodeType, parentID: surface, properties: [prop])
                    try setStore.setProperty(nodeID: node, property: prop.0, value: prop.1)
                    try setStore.batchPropertySet(nodeID: node, properties: [prop])
                    XCTAssertEqual(setStore.getNode(node)?.getProperty(prop.0), prop.1)
                    continue
                }
                let expected = StoreError.columnMetadataNotAdmitted(
                    nodeID: node, nodeType: nodeType, property: columnMetadataPropertyName(prop.0)
                )
                for (path, body) in [
                    ("create", { try createStore.createNode(id: node, nodeType: nodeType, parentID: self.surface, properties: [prop]) }),
                    ("set", { _ = try setStore.setProperty(nodeID: node, property: prop.0, value: prop.1) }),
                    ("batch", { try setStore.batchPropertySet(nodeID: node, properties: [prop]) }),
                ] as [(String, () throws -> Void)] {
                    XCTAssertThrowsError(try body(), "\(entry.name) \(path)") { error in
                        XCTAssertEqual(error as? StoreError, expected, "\(entry.name) \(path)")
                        XCTAssertEqual((error as? StoreError)?.conformanceCode, "column_metadata_not_admitted")
                    }
                }
                XCTAssertFalse(createStore.containsNode(node), "\(entry.name): no partial create")
                XCTAssertNil(setStore.getNode(node)?.getProperty(prop.0))
            }
        }
    }

    func testMalformedValuesAreRefusedAtApplyBeforeAdmission() throws {
        let badUnits: [Value] = [
            .string("none"), .null, .list([.unsignedInt(1)]), .list([.enumToken(.columnSensitivityPublic)]),
            strings(["percent", "Percent"]), strings(["bits_per_second"]),
        ]
        let badSensitivities: [Value] = [
            .enumToken(.columnSensitivitySensitive), .null, strings(["public"]),
            .list([.enumToken(EnumToken(enumID: 14, valueID: 3))]), .list([.enumToken(.splitAxisStacked)]),
        ]
        let cases = badUnits.map { (PropertyRef.columnUnits, $0, "invalid_column_units") }
            + badSensitivities.map { (PropertyRef.columnSensitivities, $0, "invalid_column_sensitivities") }
        for (prop, bad, expected) in cases {
            for nodeType in [TypeRef.table, .tree] {
                var s = try store(nodeType)
                XCTAssertEqual(code { try s.setProperty(nodeID: table, property: prop, value: bad) }, expected, "\(bad)")
                XCTAssertEqual(code { try s.batchPropertySet(nodeID: table, properties: [(prop, bad)]) }, expected)
                XCTAssertEqual(code { try s.createNode(id: 9, nodeType: nodeType, parentID: surface, properties: [(prop, bad)]) }, expected)
                XCTAssertNil(s.getNode(table)?.getProperty(prop))
            }
            // The value is checked before admission, as for split_axis.
            var s = try store(.button)
            XCTAssertEqual(code { try s.setProperty(nodeID: table, property: prop, value: bad) }, expected)
        }
    }

    // MARK: - Length against columns (suite 2)

    func testALengthOtherThanColumnsIsRefusedAtTheEndOfTheCommit() throws {
        for nodeType in [TypeRef.table, .tree] {
            for list in [units(["none", "none"]), sensitivities([.public, .public])] {
                let s = try store(nodeType)
                let refused = failure(s, [
                    .createNode(id: 7, nodeType: nodeType, parentID: surface,
                                properties: [columns(["A", "B", "C"]), list]),
                ])
                XCTAssertEqual(refused?.index, 0)
                XCTAssertEqual(refused?.error.conformanceCode, "column_metadata_length_mismatch")
            }
        }

        let declared = try declaredTable()
        let refused = failure(declared, [
            .setProperty(id: table, property: .label, value: .string("Processes")),
            .setProperty(id: table, property: .columns, value: strings(["Command", "PID"])),
        ])
        XCTAssertEqual(refused?.index, 1)
        XCTAssertEqual(
            refused?.error,
            .columnMetadataLengthMismatch(nodeID: table, property: "column_units", length: 3, columns: 2)
        )
        XCTAssertEqual(
            refused?.error.description,
            "column_units on node \(table) has 3 entries but columns has 2"
        )

        let sensitivitiesRefused = failure(declared, [
            .clearProperty(id: table, property: .columnUnits),
            .batch(id: table, properties: [columns(["A", "B", "C", "D"])]),
        ])
        XCTAssertEqual(sensitivitiesRefused?.index, 1)
        XCTAssertEqual(
            sensitivitiesRefused?.error,
            .columnMetadataLengthMismatch(nodeID: table, property: "column_sensitivities", length: 3, columns: 4)
        )
    }

    func testColumnsAndListsMayChangeInSeparateOperationsOfOneCommit() throws {
        let applier = TransactionApplier(store: try declaredTable())
        let result = applier.apply(baseRevision: .initial, operations: [
            .setProperty(id: table, property: .columns, value: strings(["Command", "PID", "CPU", "Memory"])),
            .setProperty(id: surface, property: .label, value: .string("Host")),
            .setProperty(id: table, property: .columnUnits, value: strings(["none", "none", "percent", "bytes"])),
            .batch(id: table, properties: [sensitivities([.sensitive, .public, .public, .public])]),
        ])
        guard case .success = result else { return XCTFail("\(result)") }
        let metadata = columnMetadata(of: try XCTUnwrap(applier.currentSnapshot.store.getNode(table)))
        XCTAssertEqual(metadata.count, 4)
        XCTAssertEqual(metadata[3], ColumnMetadata(unit: .declared(.bytes), sensitivity: .public))

        var cleared = applier.currentSnapshot.store
        try cleared.apply([
            .clearProperty(id: table, property: .columnUnits),
            .clearProperty(id: table, property: .columnSensitivities),
            .setProperty(id: table, property: .columns, value: strings(["Command"])),
        ])
        var noColumns = try declaredTable()
        try noColumns.apply([
            .clearProperty(id: table, property: .columns),
            .clearProperty(id: table, property: .columnUnits),
            .clearProperty(id: table, property: .columnSensitivities),
        ])
        // A collection deleted later in the commit is not compared (the rule holds at its end).
        try noColumns.apply([
            .setProperty(id: table, property: .columns, value: strings(["A"])),
            .deleteNode(id: table),
        ])
    }

    /// Verification finding F1: a reorder or rename keeps the length, so the lists would describe
    /// the old positions; a commit that sets or clears `columns` must restate every list it keeps.
    func testAColumnsChangeMustRestateEveryListTheNodeKeeps() throws {
        let reordered = strings(["PID", "Command", "CPU"])
        let declared = try declaredTable()
        for operations: [StoreOperation] in [
            [.setProperty(id: table, property: .label, value: .string("Processes")),
             .setProperty(id: table, property: .columns, value: reordered)],
            [.setProperty(id: table, property: .label, value: .string("Processes")),
             .batch(id: table, properties: [(.columns, reordered)])],
            [.setProperty(id: table, property: .label, value: .string("Processes")),
             .clearProperty(id: table, property: .columns)],
        ] {
            let refused = failure(declared, operations)
            XCTAssertEqual(refused?.index, 1)
            XCTAssertEqual(refused?.error, .columnMetadataNotRestated(nodeID: table, property: "column_units"))
            XCTAssertEqual(refused?.error.conformanceCode, "column_metadata_not_restated")
            XCTAssertEqual(
                refused?.error.description,
                "columns on node NodeId(2) changed but column_units was not set or cleared in the same commit"
            )
        }
        let oneList = failure(declared, [
            .setProperty(id: table, property: .columns, value: reordered),
            .setProperty(id: table, property: .columnUnits, value: strings(["none", "none", "none"])),
            .setProperty(id: surface, property: .label, value: .string("Host")),
        ])
        XCTAssertEqual(oneList?.index, 1)
        XCTAssertEqual(oneList?.error, .columnMetadataNotRestated(nodeID: table, property: "column_sensitivities"))

        for restate: [StoreOperation] in [
            [.setProperty(id: table, property: .columnUnits, value: strings(["none", "none", "none"])),
             .batch(id: table, properties: [sensitivities([.public, .sensitive, .public])])],
            [.setProperty(id: table, property: .columnUnits, value: strings(["none", "none", "none"])),
             .clearProperty(id: table, property: .columnSensitivities)],
            [.clearProperty(id: table, property: .columnUnits),
             .clearProperty(id: table, property: .columnSensitivities)],
        ] {
            var s = declared
            try s.apply([.setProperty(id: table, property: .columns, value: reordered)] + restate)
        }
        var bare = try store(.table, [columns(["A", "B"])])
        try bare.apply([.setProperty(id: table, property: .columns, value: strings(["B", "A"]))])
        var unitsOnly = try store(.tree, [columns(["A", "B"]), units(["none", "bytes"])])
        try unitsOnly.apply([.batch(id: table, properties: [columns(["B", "A"]), units(["bytes", "none"])])])
        var created = try store(.table)
        try created.apply([
            .createNode(id: 8, nodeType: .table, parentID: surface,
                        properties: [columns(["A", "B"]), units(["none", "none"])]),
            .setProperty(id: 8, property: .columns, value: strings(["B", "A"])),
        ])
        // The single-operation entry point applies the same rule.
        var single = declared
        XCTAssertEqual(
            code { try single.apply(.setProperty(id: table, property: .columns, value: reordered)) },
            "column_metadata_not_restated"
        )
    }

    func testEveryApplyEntryPointRunsTheLengthCheck() throws {
        let mismatch: [StoreOperation] = [
            .createNode(id: surface, nodeType: .surface),
            .createNode(id: table, nodeType: .table, parentID: surface,
                        properties: [columns(["A", "B"]), units(["none"])]),
        ]
        let record = Transaction(baseRevision: .initial, newRevision: Revision(1), operations: mismatch)
        for result in [
            TransactionApplier().apply(record: record).map { _ in () },
            TransactionApplier().applyCommitted(record: record).map { _ in () },
            TransactionApplier().applyDelivered(record: record).map { _ in () },
            TransactionApplier().applyResyncSnapshot(
                record: Transaction(baseRevision: .initial, newRevision: Revision(5), operations: mismatch)
            ).map { _ in () },
        ] {
            guard case .failure(let error) = result else { return XCTFail("accepted") }
            XCTAssertEqual(error.conformanceCode, "column_metadata_length_mismatch")
        }
        var direct = SemanticStore()
        XCTAssertEqual(code { try direct.apply(mismatch) }, "column_metadata_length_mismatch")
        XCTAssertTrue(direct.isEmpty)
        // The single-operation entry point judges the lone operation as its own last touch.
        var single = try declaredTable()
        XCTAssertEqual(
            code { try single.apply(.setProperty(id: table, property: .columns, value: strings(["A"]))) },
            "column_metadata_length_mismatch"
        )
    }

    func testTheListsAreBoundedLikeColumns() throws {
        var s = SemanticStore(limits: StoreLimits().withMaxListElements(4))
        try s.createNode(id: surface, nodeType: .surface)
        try s.createNode(id: table, nodeType: .table, parentID: surface, properties: [
            columns(["A", "B", "C", "D"]),
            units(Array(repeating: "none", count: 4)),
            sensitivities(Array(repeating: .public, count: 4)),
        ])
        XCTAssertEqual(
            code { try s.setProperty(nodeID: table, property: .columnUnits, value: strings(Array(repeating: "none", count: 5))) },
            "max_list_length_exceeded"
        )
        let tooMany = sensitivities(Array(repeating: .public, count: 5))
        XCTAssertEqual(code { try s.setProperty(nodeID: table, property: tooMany.0, value: tooMany.1) }, "max_list_length_exceeded")
    }

    // MARK: - Client API: undeclared, never public

    func testACollectionWithoutTheListsIsUndeclaredNeverPublic() throws {
        let bare = try store(.table, [columns(["Command", "Args"])])
        XCTAssertEqual(
            columnMetadata(of: try XCTUnwrap(bare.getNode(table))),
            Array(repeating: ColumnMetadata(unit: .undeclared, sensitivity: .undeclared), count: 2)
        )
        let unitsOnly = try store(.tree, [columns(["Name", "Size"]), units(["none", "bytes"])])
        let metadata = columnMetadata(of: try XCTUnwrap(unitsOnly.getNode(table)))
        XCTAssertEqual(metadata[1].unit, .declared(.bytes))
        XCTAssertTrue(metadata.allSatisfy { $0.sensitivity == .undeclared })
        XCTAssertTrue(columnMetadata(of: try XCTUnwrap(store(.list).getNode(table))).isEmpty)
        let declared = columnMetadata(of: try XCTUnwrap(declaredTable().getNode(table)))
        XCTAssertEqual(declared[0], ColumnMetadata(unit: .declared(.none), sensitivity: .sensitive))
    }

    /// Fallback: a client that predates the properties stores an unknown standard property id on
    /// a Table without refusing it, which is how a client without support ignores them.
    func testAnUnknownStandardPropertyIsStoredNotRefused() throws {
        var s = try store(.table, [columns(["A"])])
        let unknown = StoreOperation.setProperty(
            id: table, property: .standard(999), value: .list([.string("anything")])
        )
        XCTAssertEqual(try ProtocolDecoder().validateAndConvertOperation(wire: unknown.toWire()), unknown)
        XCTAssertEqual(try StoreOperation(wire: unknown.toWire()), unknown)
        try s.setProperty(nodeID: table, property: .standard(999), value: .list([.string("anything")]))
        XCTAssertEqual(columnMetadata(of: try XCTUnwrap(s.getNode(table))),
                       [ColumnMetadata(unit: .undeclared, sensitivity: .undeclared)])
    }

    // MARK: - Decode paths (suite 9)

    func testEveryDecodePathRefusesAMalformedList() throws {
        let cases: [(PropertyRef, Value, String)] = [
            (.columnUnits, strings(["none", "kib"]), "invalid_column_units"),
            (.columnUnits, .string("none"), "invalid_column_units"),
            (.columnSensitivities, .list([.enumToken(EnumToken(enumID: 14, valueID: 9))]), "invalid_column_sensitivities"),
            (.columnSensitivities, strings(["sensitive"]), "invalid_column_sensitivities"),
        ]
        for (prop, value, expected) in cases {
            let prefix = expected == "invalid_column_units" ? "invalid column_units: " : "invalid column_sensitivities: "
            XCTAssertThrowsError(try Property(wire: Property(property: prop, value: value).toWire())) {
                XCTAssertEqual(($0 as? ValueConversionError).map { "\($0)".hasPrefix(prefix) }, true)
            }
            let set = StoreOperation.setProperty(id: table, property: prop, value: value).toWire()
            XCTAssertThrowsError(try StoreOperation(wire: set))
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertOperation(wire: set)) {
                XCTAssertEqual(($0 as? ProtocolDecodeError)?.conformanceCode, expected)
            }
            let batch = StoreOperation.batchPropertySet(id: table, properties: [Property(property: prop, value: value)]).toWire()
            XCTAssertThrowsError(try StoreOperation(wire: batch))
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertOperation(wire: batch))
            let create = StoreOperation.createNode(
                id: table, nodeType: .table, parentID: surface, properties: [Property(property: prop, value: value)]
            ).toWire()
            XCTAssertThrowsError(try StoreOperation(wire: create))
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertOperation(wire: create))
        }
        for (prop, good) in [units(["none", "degrees_celsius"]), sensitivities([.sensitive, .public])] {
            let op = StoreOperation.setProperty(id: table, property: prop, value: good)
            XCTAssertEqual(try StoreOperation(wire: op.toWire()), op)
            XCTAssertEqual(try ProtocolDecoder().validateAndConvertOperation(wire: op.toWire()), op)
        }
    }

    private static var vectorsRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("protocol/conformance-vectors")
    }

    private func malformedVector(_ name: String) throws -> (wire: Srui_Protocol_Transaction, spec: [String: Any]) {
        let expected = try JSONSerialization.jsonObject(
            with: Data(contentsOf: Self.vectorsRoot.appendingPathComponent("expected.json"))
        ) as? [String: Any]
        let malformed = try XCTUnwrap(expected?["malformed_vectors"] as? [String: Any])
        let spec = try XCTUnwrap(malformed[name] as? [String: Any], name)
        let bytes = try Data(contentsOf: Self.vectorsRoot.appendingPathComponent("\(name).bin"))
        XCTAssertEqual(bytes.count, spec["byte_length"] as? Int, name)
        let message = try SRUIFraming.decodeFramed(Srui_Protocol_SruiMessage.self, from: bytes)
        guard case .transaction(let wire)? = message.msg else {
            throw XCTSkip("unreachable: \(name) must hold a transaction")
        }
        return (wire, spec)
    }

    /// The four malformed values are refused by both Swift decode paths with the Rust reason; the
    /// length mismatch decodes on both paths and is refused at apply with nothing committed.
    func testTheMalformedColumnVectorsAreRefused() throws {
        for (name, code) in [
            ("malformed_column_units_unknown_token", "invalid_column_units"),
            ("malformed_column_units_non_string_entry", "invalid_column_units"),
            ("malformed_column_sensitivities_unknown_value", "invalid_column_sensitivities"),
            ("malformed_column_sensitivities_not_a_list", "invalid_column_sensitivities"),
        ] {
            let vector = try malformedVector(name)
            let rustError = try XCTUnwrap(vector.spec["expected_error"] as? String)
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertTransaction(wire: vector.wire)) { error in
                let decodeError = error as? ProtocolDecodeError
                XCTAssertEqual(decodeError?.conformanceCode, code, name)
                XCTAssertEqual("wire transaction error: \(decodeError?.description ?? "")", rustError, name)
            }
            XCTAssertThrowsError(try Transaction(wire: vector.wire)) { error in
                XCTAssertEqual("wire transaction error: \(error)", rustError, name)
            }
        }

        let mismatch = try malformedVector("malformed_column_units_length_mismatch")
        XCTAssertEqual(mismatch.spec["expected_error_code"] as? String, "column_metadata_length_mismatch")
        let failedIndex = try XCTUnwrap(mismatch.spec["failed_op_index"] as? Int)
        for decoded in [
            try ProtocolDecoder().validateAndConvertTransaction(wire: mismatch.wire),
            try Transaction(wire: mismatch.wire),
        ] {
            XCTAssertEqual(decoded.operations.count, 3)
            var store = SemanticStore()
            let result = store.applyTransactionRecord(decoded)
            guard case .failure(let error) = result, case .opFailed(let index, let source) = error else {
                return XCTFail("mismatch accepted: \(result)")
            }
            XCTAssertEqual(index, failedIndex)
            XCTAssertEqual(error.conformanceCode, "column_metadata_length_mismatch")
            XCTAssertEqual(source.description, "column_units on node \(table) has 3 entries but columns has 2")
            XCTAssertTrue(store.isEmpty)
            XCTAssertEqual(store.revision, .initial)
        }
    }

    // MARK: - SDK -> wire -> replica round trip

    /// Decodes the framed transaction the Rust SDK built (pinned byte for byte by
    /// `server-rust/sdk/tests/column_metadata_test.rs`) on both decode paths, applies it to a
    /// replica, and compares every column's unit and sensitivity with the fixture.
    func testTheSdkRoundTripPreservesEveryUnitAndSensitivity() throws {
        let fixture = try XCTUnwrap(JSONSerialization.jsonObject(
            with: Data(contentsOf: Self.vectorsRoot.appendingPathComponent("column_metadata_round_trip.json"))
        ) as? [String: Any])
        let hex = try XCTUnwrap(fixture["transaction_hex"] as? String)
        var bytes = Data()
        var index = hex.startIndex
        while index < hex.endIndex {
            let next = hex.index(index, offsetBy: 2)
            bytes.append(try XCTUnwrap(UInt8(hex[index..<next], radix: 16)))
            index = next
        }
        let message = try SRUIFraming.decodeFramed(Srui_Protocol_SruiMessage.self, from: bytes)
        guard case .transaction(let wire)? = message.msg else { return XCTFail("not a transaction") }
        let collections = try XCTUnwrap(fixture["collections"] as? [[String: Any]])
        for decoded in [try ProtocolDecoder().validateAndConvertTransaction(wire: wire), try Transaction(wire: wire)] {
            var replica = SemanticStore()
            guard case .success = replica.applyTransactionRecord(decoded) else { return XCTFail("refused") }
            for collection in collections {
                let id = NodeId(UInt64(try XCTUnwrap(collection["node_id"] as? Int)))
                let expected = try XCTUnwrap(collection["column_metadata"] as? [[String: Any]]).map { entry in
                    ColumnMetadata(
                        unit: (entry["unit"] as? String).flatMap(ColumnUnit.init(token:)).map { .declared($0) } ?? .undeclared,
                        sensitivity: {
                            switch entry["sensitivity"] as? String {
                            case "public": return .public
                            case "sensitive": return .sensitive
                            default: return .undeclared
                            }
                        }()
                    )
                }
                XCTAssertEqual(columnMetadata(of: try XCTUnwrap(replica.getNode(id))), expected, "node \(id)")
            }
        }
    }
}
