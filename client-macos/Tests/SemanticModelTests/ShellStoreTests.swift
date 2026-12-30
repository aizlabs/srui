//
// ShellStoreTests.swift
// SemanticModelTests
//
// Replica and decode rules for the standard Menu and Toolbar containers and the `icon` property
// (PX-016-G02; §4 inv. 13, §7.1, §7.2, §7.3, §7.6, §12.1). They mirror the Rust store
// (`server-rust/semantic-tree/tests/shell_test.rs`) so both implementations reach the same
// verdict on suite 1 vectors 138–167 and on the malformed vectors
// `malformed_icon_unknown_value.bin` and `malformed_menu_without_placement.bin` (suite 9).
//

import Foundation
import XCTest
@testable import Protocol
@testable import SemanticModel

final class ShellStoreTests: XCTestCase {
    private let surface = NodeId(1)
    private let column = NodeId(2)
    private let table = NodeId(5)
    private let toolbar = NodeId(10)
    private let menu = NodeId(20)

    /// A window: a root Surface holding a Column and, in it, a Table.
    private func window() throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surface, nodeType: .surface)
        try store.createNode(id: column, nodeType: .column, parentID: surface)
        try store.createNode(id: table, nodeType: .table, parentID: column)
        return store
    }

    /// A window with a Toolbar and a menu-bar Menu.
    private func shell() throws -> SemanticStore {
        var store = try window()
        try store.createNode(id: toolbar, nodeType: .toolbar, parentID: surface)
        try store.createNode(id: menu, nodeType: .menu, parentID: surface)
        return store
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

    private var everyType: [(type: TypeRef, name: String)] {
        standardNodeTypesTable.map { (TypeRef.standard($0.id), $0.name) }
    }

    private func role(_ token: EnumToken) -> [(PropertyRef, Value)] { [(.role, .enumToken(token))] }

    // MARK: - Menu placement

    func testAMenuIsPlacedByItsParentAndRefusedWhereNoPlacementApplies() throws {
        for (parentType, name) in everyType {
            var store = try shell()
            let parent: NodeId
            switch name {
            case "Surface": parent = surface
            case "Menu": parent = menu
            case "Toolbar": parent = toolbar
            case "Table": parent = table
            default:
                try store.createNode(id: 30, nodeType: parentType, parentID: column)
                parent = 30
            }
            switch name {
            case "Surface", "Menu", "List", "Table", "Tree":
                XCTAssertNoThrow(try store.createNode(id: 40, nodeType: .menu, parentID: parent), name)
            default:
                XCTAssertEqual(
                    code { try store.createNode(id: 40, nodeType: .menu, parentID: parent) },
                    "menu_placement_not_admitted", name
                )
                XCTAssertFalse(store.containsNode(40), name)
            }
        }
        XCTAssertEqual(menuPlacement(parentType: .surface, parentIsRoot: true), .menuBar)
        XCTAssertNil(menuPlacement(parentType: .surface, parentIsRoot: false))
        XCTAssertEqual(menuPlacement(parentType: .menu, parentIsRoot: false), .submenu)
        XCTAssertEqual(menuPlacement(parentType: .tree, parentIsRoot: false), .context)

        // No parent at all, and a Surface that itself has a parent, own no menu bar.
        var store = try window()
        XCTAssertThrowsError(try store.createNode(id: 40, nodeType: .menu)) {
            XCTAssertEqual($0 as? StoreError, .menuPlacementNotAdmitted(nodeID: 40, parent: nil))
        }
        try store.createNode(id: 3, nodeType: .surface, parentID: column)
        XCTAssertThrowsError(try store.createNode(id: 41, nodeType: .menu, parentID: 3)) {
            XCTAssertEqual($0 as? StoreError, .menuPlacementNotAdmitted(nodeID: 41, parent: 3))
        }
        // A second root Surface is another window with a menu bar of its own.
        try store.createNode(id: 100, nodeType: .surface)
        try store.createNode(id: 101, nodeType: .menu, parentID: 100)
        try store.createNode(id: 102, nodeType: .menu, parentID: 100)
    }

    func testAMenuHoldsOnlyButtonsTogglesSeparatorsAndMenus() throws {
        for (nodeType, name) in everyType {
            var store = try shell()
            switch name {
            case "Button", "Toggle", "Separator", "Menu":
                XCTAssertNoThrow(try store.createNode(id: 40, nodeType: nodeType, parentID: menu), name)
            case "Toolbar":
                // Refused by its own placement, checked before the Menu's item rule.
                XCTAssertEqual(code { try store.createNode(id: 40, nodeType: nodeType, parentID: menu) },
                               "toolbar_placement_not_admitted")
            default:
                XCTAssertThrowsError(try store.createNode(id: 40, nodeType: nodeType, parentID: menu), name) {
                    XCTAssertEqual(
                        $0 as? StoreError,
                        .menuItemNotAdmitted(nodeID: 40, nodeType: nodeType, menu: menu), name
                    )
                }
            }
            XCTAssertEqual(
                admitsMenuItem(nodeType), ["Button", "Toggle", "Separator", "Menu"].contains(name), name
            )
        }
    }

    func testACollectionHasAtMostOneContextMenu() throws {
        for host: TypeRef in [.list, .table, .tree] {
            var store = try window()
            try store.createNode(id: 6, nodeType: host, parentID: column)
            try store.createNode(id: 60, nodeType: .menu, parentID: 6)
            XCTAssertThrowsError(try store.createNode(id: 61, nodeType: .menu, parentID: 6)) {
                XCTAssertEqual($0 as? StoreError, .contextMenuAlreadyAttached(nodeID: 61, existing: 60, host: 6))
            }
            try store.createNode(id: 62, nodeType: .text, parentID: 6)
            try store.deleteNode(60)
            try store.createNode(id: 63, nodeType: .menu, parentID: 6)
            XCTAssertTrue(isContextMenuHost(host))
        }
        // Menu-bar menus and submenus are not limited to one.
        var store = try shell()
        try store.createNode(id: 21, nodeType: .menu, parentID: surface)
        try store.createNode(id: 22, nodeType: .menu, parentID: menu)
        try store.createNode(id: 23, nodeType: .menu, parentID: menu)
    }

    // MARK: - Toolbar

    func testAToolbarStandsOnlyUnderARootSurfaceAndOnlyOnce() throws {
        for (parentType, name) in everyType {
            var store = try window()
            let parent: NodeId
            switch name {
            case "Surface": parent = surface
            case "Table": parent = table
            case "Menu", "Toolbar":
                try store.createNode(id: 30, nodeType: parentType, parentID: surface)
                parent = 30
            default:
                try store.createNode(id: 30, nodeType: parentType, parentID: column)
                parent = 30
            }
            if name == "Surface" {
                XCTAssertNoThrow(try store.createNode(id: 40, nodeType: .toolbar, parentID: parent))
            } else {
                XCTAssertThrowsError(try store.createNode(id: 40, nodeType: .toolbar, parentID: parent), name) {
                    XCTAssertEqual($0 as? StoreError, .toolbarPlacementNotAdmitted(nodeID: 40, parent: parent), name)
                }
            }
        }
        var store = try shell()
        XCTAssertThrowsError(try store.createNode(id: 11, nodeType: .toolbar, parentID: surface)) {
            XCTAssertEqual($0 as? StoreError, .toolbarAlreadyPresent(nodeID: 11, existing: toolbar))
        }
        XCTAssertEqual(code { try store.createNode(id: 12, nodeType: .toolbar) }, "toolbar_placement_not_admitted")
        try store.createNode(id: 3, nodeType: .surface, parentID: column)
        XCTAssertEqual(code { try store.createNode(id: 13, nodeType: .toolbar, parentID: 3) },
                       "toolbar_placement_not_admitted")
        try store.createNode(id: 100, nodeType: .surface)
        try store.createNode(id: 110, nodeType: .toolbar, parentID: 100)
        try store.deleteNode(toolbar)
        try store.createNode(id: 14, nodeType: .toolbar, parentID: surface)
    }

    func testAToolbarHoldsOnlyItsItemTypes() throws {
        for (nodeType, name) in everyType {
            var store = try shell()
            switch name {
            case "Button", "Toggle", "ChoiceGroup", "Select", "Spacer":
                XCTAssertNoThrow(try store.createNode(id: 40, nodeType: nodeType, parentID: toolbar), name)
            case "Menu":
                XCTAssertEqual(code { try store.createNode(id: 40, nodeType: nodeType, parentID: toolbar) },
                               "menu_placement_not_admitted")
            case "Toolbar":
                XCTAssertEqual(code { try store.createNode(id: 40, nodeType: nodeType, parentID: toolbar) },
                               "toolbar_placement_not_admitted")
            default:
                XCTAssertThrowsError(try store.createNode(id: 40, nodeType: nodeType, parentID: toolbar), name) {
                    XCTAssertEqual(
                        $0 as? StoreError,
                        .toolbarItemNotAdmitted(nodeID: 40, nodeType: nodeType, toolbar: toolbar), name
                    )
                }
            }
        }
    }

    func testAToolbarTextInputHasAndKeepsTheSearchRole() throws {
        var store = try shell()
        let refused: [[(PropertyRef, Value)]] = [
            [],
            role(.inputRolePlain),
            role(.inputRoleSecure),
            role(.inputRoleCommand),
            // The last assignment of a CREATE_NODE's property list is the one the node holds.
            role(.inputRoleSearch) + role(.inputRolePlain),
            // Another enum's token with the same value id is not the search role.
            role(EnumToken(enumID: 1, valueID: 2)),
        ]
        for (offset, properties) in refused.enumerated() {
            XCTAssertEqual(
                code {
                    try store.createNode(
                        id: NodeId(UInt64(40 + offset)), nodeType: .textInput, parentID: toolbar,
                        properties: properties
                    )
                },
                "toolbar_item_not_admitted", "case \(offset)"
            )
        }
        try store.createNode(id: 16, nodeType: .textInput, parentID: toolbar, properties: role(.inputRoleSearch))
        let plain = Value.enumToken(.inputRolePlain)
        let search = Value.enumToken(.inputRoleSearch)
        XCTAssertEqual(code { try store.setProperty(nodeID: 16, property: .role, value: plain) },
                       "toolbar_item_not_admitted")
        XCTAssertEqual(code { try store.clearProperty(nodeID: 16, property: .role) }, "toolbar_item_not_admitted")
        XCTAssertEqual(
            code { try store.batchPropertySet(nodeID: 16, properties: [(.label, .string("Find")), (.role, plain)]) },
            "toolbar_item_not_admitted"
        )
        XCTAssertEqual(store.getNode(16)?.getProperty(.role), search)
        XCTAssertNil(store.getNode(16)?.getProperty(.label))
        try store.setProperty(nodeID: 16, property: .role, value: search)
        try store.batchPropertySet(nodeID: 16, properties: [(.role, plain), (.role, search)])

        // The role of any other toolbar item, and of a TextInput in content, is free.
        try store.createNode(id: 11, nodeType: .button, parentID: toolbar)
        try store.setProperty(nodeID: 11, property: .role, value: .enumToken(.actionRoleDestructive))
        try store.clearProperty(nodeID: 11, property: .role)
        try store.createNode(id: 3, nodeType: .textInput, parentID: column)
        try store.setProperty(nodeID: 3, property: .role, value: plain)
        try store.clearProperty(nodeID: 3, property: .role)
    }

    // MARK: - MOVE_NODE

    func testMoveNodeKeepsEveryPlacementRule() throws {
        var store = try shell()
        try store.createNode(id: 11, nodeType: .button, parentID: toolbar)
        try store.createNode(id: 21, nodeType: .button, parentID: menu)
        try store.createNode(id: 24, nodeType: .menu, parentID: menu)
        try store.createNode(id: 3, nodeType: .text, parentID: column)
        try store.createNode(id: 4, nodeType: .textInput, parentID: column)
        try store.createNode(id: 50, nodeType: .menu, parentID: table)
        try store.createNode(id: 6, nodeType: .list, parentID: column)
        try store.createNode(id: 60, nodeType: .menu, parentID: 6)

        let refused: [(NodeId, NodeId?, String)] = [
            (menu, column, "menu_placement_not_admitted"),
            (menu, nil, "menu_placement_not_admitted"),
            (menu, toolbar, "menu_placement_not_admitted"),
            (24, column, "menu_placement_not_admitted"),
            (toolbar, column, "toolbar_placement_not_admitted"),
            (toolbar, nil, "toolbar_placement_not_admitted"),
            (toolbar, menu, "toolbar_placement_not_admitted"),
            (60, table, "context_menu_already_attached"),
            (24, table, "context_menu_already_attached"),
            (3, menu, "menu_item_not_admitted"),
            (3, toolbar, "toolbar_item_not_admitted"),
            (4, toolbar, "toolbar_item_not_admitted"),
            (table, 24, "menu_item_not_admitted"),
        ]
        for (node, parent, expected) in refused {
            XCTAssertEqual(
                code { try store.moveNode(nodeID: node, newParentID: parent, newChildIndex: nil) },
                expected, "\(node) under \(String(describing: parent))"
            )
        }
        XCTAssertEqual(store.children(of: surface), [column, toolbar, menu])
        XCTAssertEqual(store.children(of: table), [50])

        // Admitted: reordering within the same parent, between placements, items in and out.
        try store.moveNode(nodeID: toolbar, newParentID: surface, newChildIndex: 0)
        try store.moveNode(nodeID: 50, newParentID: table, newChildIndex: 0)
        try store.moveNode(nodeID: menu, newParentID: surface, newChildIndex: 0)
        XCTAssertEqual(store.children(of: surface), [menu, toolbar, column])
        try store.moveNode(nodeID: 21, newParentID: toolbar, newChildIndex: nil)
        try store.moveNode(nodeID: 11, newParentID: 24, newChildIndex: nil)
        try store.moveNode(nodeID: 11, newParentID: column, newChildIndex: nil)
        try store.moveNode(nodeID: 60, newParentID: menu, newChildIndex: nil)
        try store.moveNode(nodeID: 24, newParentID: 6, newChildIndex: nil)
        try store.setProperty(nodeID: 4, property: .role, value: .enumToken(.inputRoleSearch))
        try store.moveNode(nodeID: 4, newParentID: toolbar, newChildIndex: 0)
        XCTAssertEqual(store.children(of: toolbar), [4, 21])
        XCTAssertEqual(code { try store.clearProperty(nodeID: 4, property: .role) }, "toolbar_item_not_admitted")
    }

    func testASurfaceThatGainsAParentCarriesNoMenuBarMenuAndNoToolbar() throws {
        var store = try window()
        try store.createNode(id: 100, nodeType: .surface)
        try store.createNode(id: 101, nodeType: .column, parentID: 100)
        try store.moveNode(nodeID: 100, newParentID: column, newChildIndex: nil)
        try store.moveNode(nodeID: 100, newParentID: nil, newChildIndex: nil)

        try store.createNode(id: 120, nodeType: .menu, parentID: 100)
        XCTAssertThrowsError(try store.moveNode(nodeID: 100, newParentID: column, newChildIndex: nil)) {
            XCTAssertEqual($0 as? StoreError, .menuPlacementNotAdmitted(nodeID: 120, parent: 100))
        }
        try store.deleteNode(120)
        try store.createNode(id: 110, nodeType: .toolbar, parentID: 100)
        XCTAssertThrowsError(try store.moveNode(nodeID: 100, newParentID: column, newChildIndex: nil)) {
            XCTAssertEqual($0 as? StoreError, .toolbarPlacementNotAdmitted(nodeID: 110, parent: 100))
        }
        XCTAssertEqual(store.rootIDs, [surface, 100])
        // A context Menu deeper in the Surface moves with it: its placement is its own parent's.
        try store.deleteNode(110)
        try store.createNode(id: 105, nodeType: .table, parentID: 101)
        try store.createNode(id: 150, nodeType: .menu, parentID: 105)
        try store.moveNode(nodeID: 100, newParentID: column, newChildIndex: nil)
    }

    // MARK: - icon

    func testIconIsAValueOfIconOnAButtonOrToggle() throws {
        XCTAssertEqual(StandardIcon.allCases.count, 13)
        XCTAssertEqual(iconEnumID, 15)
        for icon in StandardIcon.allCases {
            let token = Value.enumToken(icon.enumToken)
            XCTAssertEqual(try parseIcon(token).get(), icon)
            var store = try shell()
            let places: [(NodeId, TypeRef, NodeId)] = [
                (3, .button, column), (4, .toggle, column), (11, .button, toolbar), (12, .toggle, toolbar),
                (21, .button, menu),
            ]
            for (node, nodeType, parent) in places {
                try store.createNode(id: node, nodeType: nodeType, parentID: parent, properties: [(.icon, token)])
                try store.setProperty(nodeID: node, property: .icon, value: token)
                try store.batchPropertySet(nodeID: node, properties: [(.icon, token)])
                try store.clearProperty(nodeID: node, property: .icon)
            }
        }
        let info = Value.enumToken(.iconInfo)
        for (nodeType, name) in everyType {
            let admitted = name == "Button" || name == "Toggle"
            XCTAssertEqual(admitsIcon(nodeType), admitted, name)
            if name == "Menu" || name == "Toolbar" { continue }
            var store = try window()
            if admitted {
                XCTAssertNoThrow(
                    try store.createNode(id: 3, nodeType: nodeType, parentID: column, properties: [(.icon, info)])
                )
            } else {
                XCTAssertThrowsError(
                    try store.createNode(id: 3, nodeType: nodeType, parentID: column, properties: [(.icon, info)]), name
                ) {
                    XCTAssertEqual($0 as? StoreError, .iconNotAdmitted(nodeID: 3, nodeType: nodeType), name)
                }
                try store.createNode(id: 3, nodeType: nodeType, parentID: column)
                XCTAssertEqual(code { try store.setProperty(nodeID: 3, property: .icon, value: info) },
                               "icon_not_admitted", name)
                XCTAssertEqual(code { try store.batchPropertySet(nodeID: 3, properties: [(.icon, info)]) },
                               "icon_not_admitted", name)
            }
        }
        var store = try shell()
        for node in [menu, toolbar] {
            XCTAssertEqual(code { try store.setProperty(nodeID: node, property: .icon, value: info) },
                           "icon_not_admitted")
        }
    }

    func testAValueOutsideIconIsRefusedBeforeTheNodeTypeIsLookedAt() throws {
        var store = try window()
        try store.createNode(id: 3, nodeType: .button, parentID: column)
        try store.createNode(id: 4, nodeType: .text, parentID: column)
        let bad: [Value] = [
            .enumToken(EnumToken(enumID: 15, valueID: 0)),
            .enumToken(EnumToken(enumID: 15, valueID: 14)),
            .enumToken(.splitAxisStacked),
            .string("pause"),
            .bool(true),
        ]
        for value in bad {
            for node: NodeId in [3, 4] {
                XCTAssertEqual(code { try store.setProperty(nodeID: node, property: .icon, value: value) },
                               "invalid_icon", "\(value)")
                XCTAssertEqual(code { try store.batchPropertySet(nodeID: node, properties: [(.icon, value)]) },
                               "invalid_icon", "\(value)")
            }
            XCTAssertEqual(
                code { try store.createNode(id: 9, nodeType: .toggle, parentID: column, properties: [(.icon, value)]) },
                "invalid_icon", "\(value)"
            )
        }
        XCTAssertThrowsError(
            try store.setProperty(nodeID: 3, property: .icon, value: .enumToken(EnumToken(enumID: 15, valueID: 14)))
        ) {
            XCTAssertEqual(
                ($0 as? StoreError)?.description,
                "invalid icon on node NodeId(3): icon must be a value of Icon (enum 15), got enum 15 value 14"
            )
        }
        // The Rust `IconError` texts, byte for byte.
        XCTAssertEqual(IconError.notAnEnumValue.description,
                       "icon must be a value of Icon (enum 15), got a non-enum value")
        XCTAssertEqual(IconError.unknownValue(enumID: 13, valueID: 1).description,
                       "icon must be a value of Icon (enum 15), got enum 13 value 1")
    }

    // MARK: - Transactions and decode paths (suites 1 and 9)

    func testARefusedShellOperationDiscardsItsTransaction() throws {
        var store = try shell()
        let before = store.revision
        let result = store.applyTransactionRecord(Transaction(baseRevision: before, operations: [
            .createNode(id: 11, nodeType: .button, parentID: toolbar),
            .createNode(id: 21, nodeType: .toggle, parentID: menu),
            .createNode(id: 12, nodeType: .text, parentID: toolbar),
        ]))
        guard case .failure(let error) = result, case .opFailed(let index, _) = error else {
            return XCTFail("accepted: \(result)")
        }
        XCTAssertEqual(index, 2)
        XCTAssertEqual(error.conformanceCode, "toolbar_item_not_admitted")
        XCTAssertEqual(store.revision, before)
        XCTAssertFalse(store.containsNode(11))
        XCTAssertFalse(store.containsNode(21))
        XCTAssertEqual(store.children(of: toolbar), [])
    }

    func testEveryDecodePathRefusesAValueOutsideIcon() throws {
        for value in [Value.enumToken(EnumToken(enumID: 15, valueID: 14)), .enumToken(EnumToken(enumID: 6, valueID: 1)), .string("pause")] {
            let property = Property(property: .icon, value: value).toWire()
            XCTAssertThrowsError(try Property(wire: property)) {
                XCTAssertEqual(($0 as? ValueConversionError).map { "\($0)".hasPrefix("invalid icon: ") }, true)
            }
            let set = StoreOperation.setProperty(id: 3, property: .icon, value: value).toWire()
            XCTAssertThrowsError(try StoreOperation(wire: set))
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertOperation(wire: set)) {
                XCTAssertEqual(($0 as? ProtocolDecodeError)?.conformanceCode, "invalid_icon")
            }
            let batch = StoreOperation.batchPropertySet(
                id: 3, properties: [Property(property: .icon, value: value)]
            ).toWire()
            XCTAssertThrowsError(try StoreOperation(wire: batch))
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertOperation(wire: batch))
            let create = StoreOperation.createNode(
                id: 3, nodeType: .button, parentID: surface,
                properties: [Property(property: .icon, value: value)]
            ).toWire()
            XCTAssertThrowsError(try StoreOperation(wire: create))
            XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertOperation(wire: create))
        }
        for icon in StandardIcon.allCases {
            let op = StoreOperation.setProperty(id: 3, property: .icon, value: .enumToken(icon.enumToken))
            XCTAssertEqual(try StoreOperation(wire: op.toWire()), op)
            XCTAssertEqual(try ProtocolDecoder().validateAndConvertOperation(wire: op.toWire()), op)
        }
    }

    private func malformedVector(_ name: String) throws -> (wire: Srui_Protocol_Transaction, spec: [String: Any]) {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("protocol/conformance-vectors")
        let expected = try JSONSerialization.jsonObject(
            with: Data(contentsOf: root.appendingPathComponent("expected.json"))
        ) as? [String: Any]
        let malformed = try XCTUnwrap(expected?["malformed_vectors"] as? [String: Any])
        let spec = try XCTUnwrap(malformed[name] as? [String: Any], name)
        let bytes = try Data(contentsOf: root.appendingPathComponent("\(name).bin"))
        XCTAssertEqual(bytes.count, spec["byte_length"] as? Int, name)
        let message = try SRUIFraming.decodeFramed(Srui_Protocol_SruiMessage.self, from: bytes)
        guard case .transaction(let wire)? = message.msg else {
            throw XCTSkip("unreachable: \(name) must hold a transaction")
        }
        return (wire, spec)
    }

    /// The unknown icon value is refused by both Swift decode paths with the Rust reason; the
    /// misplaced Menu decodes on both paths and is refused at apply with nothing committed.
    func testTheMalformedShellVectorsAreRefused() throws {
        let unknown = try malformedVector("malformed_icon_unknown_value")
        let rustError = try XCTUnwrap(unknown.spec["expected_error"] as? String)
        XCTAssertThrowsError(try ProtocolDecoder().validateAndConvertTransaction(wire: unknown.wire)) { error in
            let decodeError = error as? ProtocolDecodeError
            XCTAssertEqual(decodeError?.conformanceCode, "invalid_icon")
            // Rust prefixes its transaction wrapper; the reason after it is identical.
            XCTAssertEqual("wire transaction error: \(decodeError?.description ?? "")", rustError)
        }
        XCTAssertThrowsError(try Transaction(wire: unknown.wire)) { error in
            XCTAssertEqual(
                "wire transaction error: \(error)", rustError,
                "the wire-conversion path reports the same reason"
            )
        }

        let misplaced = try malformedVector("malformed_menu_without_placement")
        XCTAssertEqual(misplaced.spec["expected_error_code"] as? String, "menu_placement_not_admitted")
        let failedIndex = try XCTUnwrap(misplaced.spec["failed_op_index"] as? Int)
        let rustApplyError = try XCTUnwrap(misplaced.spec["expected_error"] as? String)
        for decoded in [
            try ProtocolDecoder().validateAndConvertTransaction(wire: misplaced.wire),
            try Transaction(wire: misplaced.wire),
        ] {
            XCTAssertEqual(decoded.operations.count, 3)
            var store = SemanticStore()
            let result = store.applyTransactionRecord(decoded)
            guard case .failure(let error) = result, case .opFailed(let index, let cause) = error else {
                return XCTFail("misplaced Menu accepted: \(result)")
            }
            XCTAssertEqual(index, failedIndex)
            XCTAssertEqual(error.conformanceCode, "menu_placement_not_admitted")
            // The store's reason is the Rust one, after Rust's operation-index prefix.
            XCTAssertEqual("operation at index \(index) failed: \(cause)", rustApplyError)
            XCTAssertTrue(store.isEmpty)
            XCTAssertEqual(store.revision, .initial)
        }
    }
}
