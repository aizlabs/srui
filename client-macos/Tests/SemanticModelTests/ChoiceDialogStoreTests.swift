//
// ChoiceDialogStoreTests.swift
// SemanticModelTests
//
// Replica rules for the standard ChoiceGroup, Select, Tabs and Dialog node types (PX-016-G03;
// §4 inv. 13, §7.2, §7.4, §7.6, §7.7, §12.1). They mirror the Rust store
// (`server-rust/semantic-tree/tests/choice_dialog_test.rs`) so both implementations reach the
// same verdict on suite 1 vectors 116–137.
//

import Foundation
import XCTest
@testable import SemanticModel

final class ChoiceDialogStoreTests: XCTestCase {
    private let surface = NodeId(1)

    private func surfaceStore() throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surface, nodeType: .surface)
        return store
    }

    private func choices(_ entries: [(UInt64, String)]) -> Value {
        .list(entries.map { Choice(itemID: ItemId($0.0), title: $0.1).value })
    }

    private func item(_ id: UInt64) -> Value { .itemID(ItemId(id)) }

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

    /// A Dialog `id` under `parent` with Cancel (`escape`) and OK (`return`) Buttons `id * 10 + 1`
    /// and `id * 10 + 2`.
    private func addDialog(_ store: inout SemanticStore, id: UInt64, parent: NodeId, presented: Bool) throws {
        var properties: [(PropertyRef, Value)] = [(.label, .string("Dialog \(id)"))]
        if !presented { properties.append((.visibility, .enumToken(.visibilityCollapsed))) }
        try store.createNode(id: NodeId(id), nodeType: .dialog, parentID: parent, properties: properties)
        for (offset, key) in [(UInt64(1), "escape"), (2, "return")] {
            try store.createNode(
                id: NodeId(id * 10 + offset), nodeType: .button, parentID: NodeId(id),
                properties: [(.shortcut, .string(key))]
            )
        }
    }

    func testChoiceControlsTakeChoicesAndASelectionOnEverySettingPath() throws {
        for nodeType: TypeRef in [.choiceGroup, .select] {
            var store = try surfaceStore()
            try store.createNode(id: 2, nodeType: nodeType, parentID: surface, properties: [
                (.value, item(2)), (.items, choices([(1, "Live"), (2, "History")])),
            ])
            try store.setProperty(nodeID: 2, property: .value, value: item(1))
            try store.batchPropertySet(nodeID: 2, properties: [
                (.items, choices([(7, "Disks")])), (.value, item(7)),
            ])
            let held = try XCTUnwrap(store.getNode(2))
            XCTAssertEqual(
                try parseChoices(XCTUnwrap(held.getProperty(.items))).get(),
                [Choice(itemID: 7, title: "Disks")]
            )
            XCTAssertEqual(held.getProperty(.value), item(7))
            try store.clearProperty(nodeID: 2, property: .value)
            try store.clearProperty(nodeID: 2, property: .items)
        }
    }

    func testMalformedChoicesFailWithTheRustReasonOnEverySettingPath() throws {
        let malformed: [(Value, String)] = [
            (.list([.string("Live")]), "choice 0 must be a list of an ItemId and a title string"),
            (.list([.list([.unsignedInt(1), .string("Live")])]),
             "choice 0 must be a list of an ItemId and a title string"),
            (.list([.list([item(1), .string("Live"), .string("extra")])]),
             "choice 0 must be a list of an ItemId and a title string"),
            (choices([(1, "Live"), (2, "")]), "choice 1 has an empty title"),
            (choices([(1, "Live"), (2, "History"), (1, "Again")]), "choice 2 repeats ItemId 1 of choice 0"),
        ]
        XCTAssertEqual(parseChoices(.string("Live")), .failure(.notAList))
        XCTAssertEqual(ChoiceItemsError.notAList.description, "items must be a list of choices")
        for nodeType: TypeRef in [.choiceGroup, .select] {
            var store = try surfaceStore()
            try store.createNode(id: 2, nodeType: nodeType, parentID: surface)
            for (bad, reason) in malformed {
                XCTAssertThrowsError(try store.setProperty(nodeID: 2, property: .items, value: bad)) { error in
                    XCTAssertEqual(error as? StoreError, .invalidChoiceItems(nodeID: 2, reason: reason))
                }
                XCTAssertEqual(code { try store.batchPropertySet(nodeID: 2, properties: [(.items, bad)]) },
                               "invalid_choice_items")
                XCTAssertEqual(code {
                    try store.createNode(id: 3, nodeType: nodeType, parentID: surface, properties: [(.items, bad)])
                }, "invalid_choice_items")
            }
            XCTAssertNil(store.getNode(2)?.getProperty(.items))
            XCTAssertFalse(store.containsNode(3))
        }
        // A List keeps free-form inline items: the rule belongs to the two choice controls.
        var store = try surfaceStore()
        XCTAssertNoThrow(try store.createNode(
            id: 2, nodeType: .list, parentID: surface, properties: [(.items, .list([.string("Row")]))]
        ))
    }

    func testASelectionMustBeTheItemIDOfAChoiceTheNodeHolds() throws {
        var store = try surfaceStore()
        let live = choices([(1, "Live"), (2, "History")])
        try store.createNode(id: 2, nodeType: .select, parentID: surface, properties: [
            (.items, live), (.value, item(1)),
        ])
        for bad: Value in [item(9), .unsignedInt(1), .string("Live")] {
            XCTAssertEqual(code { try store.setProperty(nodeID: 2, property: .value, value: bad) },
                           "invalid_choice_selection", "\(bad)")
            XCTAssertEqual(code { try store.batchPropertySet(nodeID: 2, properties: [(.value, bad)]) },
                           "invalid_choice_selection")
            XCTAssertEqual(code {
                try store.createNode(id: 3, nodeType: .choiceGroup, parentID: surface, properties: [
                    (.items, live), (.value, bad),
                ])
            }, "invalid_choice_selection")
        }
        XCTAssertThrowsError(try store.setProperty(nodeID: 2, property: .value, value: item(9))) { error in
            XCTAssertEqual(error as? StoreError, .invalidChoiceSelection(
                nodeID: 2, reason: "the selection names ItemId 9, which is not among the node's items"
            ))
        }
        XCTAssertThrowsError(try store.setProperty(nodeID: 2, property: .value, value: .unsignedInt(1))) { error in
            XCTAssertEqual(error as? StoreError, .invalidChoiceSelection(
                nodeID: 2, reason: "the selection must be an ItemId"
            ))
        }
        // Dropping the selected choice, by replacing or clearing `items` alone, is refused.
        XCTAssertEqual(code { try store.setProperty(nodeID: 2, property: .items, value: choices([(2, "History")])) },
                       "invalid_choice_selection")
        XCTAssertEqual(code { try store.clearProperty(nodeID: 2, property: .items) }, "invalid_choice_selection")
        XCTAssertEqual(code {
            try store.createNode(id: 3, nodeType: .select, parentID: surface, properties: [(.value, item(1))])
        }, "invalid_choice_selection")
        XCTAssertEqual(store.getNode(2)?.getProperty(.value), item(1))
    }

    func testATabsSelectionIsTheItemIDOfAPage() throws {
        var store = try surfaceStore()
        try store.createNode(id: 2, nodeType: .tabs, parentID: surface)
        try store.createNode(id: 10, nodeType: .column, parentID: 2)
        try store.setProperty(nodeID: 2, property: .value, value: .itemID(tabsPageItemID(10)))
        XCTAssertEqual(tabsPageNodeID(tabsPageItemID(10)), 10)
        for bad: Value in [.nodeID(10), .unsignedInt(10), .string("Disks")] {
            XCTAssertEqual(code { try store.setProperty(nodeID: 2, property: .value, value: bad) },
                           "invalid_choice_selection", "\(bad)")
            XCTAssertEqual(code { try store.batchPropertySet(nodeID: 2, properties: [(.value, bad)]) },
                           "invalid_choice_selection")
            XCTAssertEqual(code {
                try store.createNode(id: 3, nodeType: .tabs, parentID: surface, properties: [(.value, bad)])
            }, "invalid_choice_selection")
        }
        // A replica does not check that the page exists (a remove may land first).
        XCTAssertNoThrow(try store.setProperty(nodeID: 2, property: .value, value: item(999)))
    }

    func testAWindowPresentsAtMostOneDialogOnEveryPresentingPath() throws {
        var store = try surfaceStore()
        try addDialog(&store, id: 3, parent: surface, presented: true)
        try addDialog(&store, id: 4, parent: surface, presented: false)
        let visible = Value.enumToken(.visibilityVisible)
        XCTAssertThrowsError(try store.setProperty(nodeID: 4, property: .visibility, value: visible)) { error in
            XCTAssertEqual(error as? StoreError, .dialogAlreadyPresented(nodeID: 4, existing: 3))
        }
        XCTAssertEqual(code { try store.clearProperty(nodeID: 4, property: .visibility) }, "dialog_already_presented")
        XCTAssertEqual(code { try store.batchPropertySet(nodeID: 4, properties: [(.visibility, visible)]) },
                       "dialog_already_presented")
        XCTAssertEqual(code { try store.createNode(id: 5, nodeType: .dialog, parentID: surface) },
                       "dialog_already_presented")
        for dismissed: EnumToken in [.visibilityHidden, .visibilityCollapsed] {
            try store.setProperty(nodeID: 3, property: .visibility, value: .enumToken(dismissed))
            try store.setProperty(nodeID: 4, property: .visibility, value: visible)
            try store.setProperty(nodeID: 4, property: .visibility, value: visible)
            try store.setProperty(nodeID: 4, property: .visibility, value: .enumToken(.visibilityCollapsed))
            try store.clearProperty(nodeID: 3, property: .visibility)
        }
        // Another window presents its own dialog; moving it into this window is refused.
        try store.createNode(id: 100, nodeType: .surface)
        try addDialog(&store, id: 6, parent: 100, presented: true)
        XCTAssertEqual(code { try store.moveNode(nodeID: 6, newParentID: surface, newChildIndex: nil) },
                       "dialog_already_presented")
        XCTAssertEqual(store.getNode(6)?.parentID, 100)
        XCTAssertNoThrow(try store.moveNode(nodeID: 4, newParentID: 100, newChildIndex: nil))
    }

    func testDialogKeysBelongToAButtonInADialogAndAreUniqueInIt() throws {
        var store = try surfaceStore()
        try addDialog(&store, id: 3, parent: surface, presented: false)
        try addDialog(&store, id: 4, parent: surface, presented: false)
        try store.createNode(id: 2, nodeType: .button, parentID: surface)
        for key in ["escape", "return"] {
            let value = Value.string(key)
            XCTAssertThrowsError(try store.setProperty(nodeID: 2, property: .shortcut, value: value)) { error in
                XCTAssertEqual(error as? StoreError, .dialogShortcutOutsideDialog(nodeID: 2, shortcut: key))
            }
            XCTAssertEqual(code { try store.batchPropertySet(nodeID: 2, properties: [(.shortcut, value)]) },
                           "dialog_shortcut_outside_dialog")
            XCTAssertEqual(code {
                try store.createNode(id: 5, nodeType: .button, parentID: surface, properties: [(.shortcut, value)])
            }, "dialog_shortcut_outside_dialog")
            XCTAssertEqual(code {
                try store.createNode(id: 5, nodeType: .button, properties: [(.shortcut, value)])
            }, "dialog_shortcut_outside_dialog")
            for nodeType: TypeRef in [.toggle, .textInput] {
                XCTAssertEqual(code {
                    try store.createNode(id: 5, nodeType: nodeType, parentID: 3, properties: [(.shortcut, value)])
                }, "shortcut_not_admitted")
            }
            XCTAssertEqual(code {
                try store.createNode(id: 5, nodeType: .button, parentID: 3, properties: [(.shortcut, value)])
            }, "duplicate_shortcut")
        }
        XCTAssertFalse(store.containsNode(5))

        // MOVE_NODE: out of every Dialog, and into a Dialog that already has the key.
        XCTAssertEqual(code { try store.moveNode(nodeID: 31, newParentID: surface, newChildIndex: nil) },
                       "dialog_shortcut_outside_dialog")
        XCTAssertEqual(code { try store.moveNode(nodeID: 31, newParentID: nil, newChildIndex: nil) },
                       "dialog_shortcut_outside_dialog")
        XCTAssertEqual(code { try store.moveNode(nodeID: 31, newParentID: 4, newChildIndex: nil) },
                       "duplicate_shortcut")
        XCTAssertEqual(store.getNode(31)?.parentID, 3)
        // Its Dialog moves with its keys, and a key moves into a Dialog that lacks it.
        try store.createNode(id: 100, nodeType: .surface)
        try store.moveNode(nodeID: 3, newParentID: 100, newChildIndex: nil)
        try store.clearProperty(nodeID: 41, property: .shortcut)
        try store.moveNode(nodeID: 31, newParentID: 4, newChildIndex: nil)
        // An ordinary shortcut inside a Dialog is still unique per window.
        try store.setProperty(nodeID: 2, property: .shortcut, value: .string("primary+o"))
        XCTAssertEqual(code { try store.setProperty(nodeID: 42, property: .shortcut, value: .string("primary+o")) },
                       "duplicate_shortcut")
    }

    func testANestedDialogScopesItsOwnDialogKeysInEitherOrder() throws {
        let collapsed: [(PropertyRef, Value)] = [(.visibility, .enumToken(.visibilityCollapsed))]
        var store = try surfaceStore()
        try addDialog(&store, id: 3, parent: surface, presented: false)
        try addDialog(&store, id: 4, parent: 3, presented: false)
        store = try surfaceStore()
        try store.createNode(id: 3, nodeType: .dialog, parentID: surface, properties: collapsed)
        try store.createNode(id: 4, nodeType: .dialog, parentID: 3, properties: collapsed)
        try store.createNode(id: 41, nodeType: .button, parentID: 4, properties: [(.shortcut, .string("escape"))])
        XCTAssertNoThrow(try store.createNode(
            id: 31, nodeType: .button, parentID: 3, properties: [(.shortcut, .string("escape"))]
        ))
    }

    func testOnlyHiddenAndCollapsedAreNotPresented() {
        XCTAssertTrue(dialogIsPresented(visibility: nil))
        XCTAssertTrue(dialogIsPresented(visibility: .enumToken(.visibilityVisible)))
        XCTAssertFalse(dialogIsPresented(visibility: .enumToken(.visibilityHidden)))
        XCTAssertFalse(dialogIsPresented(visibility: .enumToken(.visibilityCollapsed)))
        XCTAssertTrue(isDialogKeyValue(.string("escape")))
        XCTAssertTrue(isDialogKeyValue(.string("return")))
        for other in ["primary+return", "primary+escape", "f1", "shift+escape", ""] {
            XCTAssertFalse(isDialogKeyValue(.string(other)), other)
        }
        XCTAssertFalse(isDialogKeyValue(.bool(true)))
    }
}
