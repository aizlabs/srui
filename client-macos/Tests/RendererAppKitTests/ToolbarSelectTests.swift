//
// ToolbarSelectTests.swift
// RendererAppKitTests
//
// PX-073-G15, second round (§7.2, §22.4, §22.5, §23): a Select as a toolbar item, in a real
// `NSToolbar` on a mounted Surface window, driven by commits in the order a server sends them
// (the node first, with no choices and not shown; then `visibility`, `enabled`, `items`, `value`).
//
//  - A Select that is shown and has choices is among the toolbar's visible items wherever the
//    toolbar has room, although its Importance is `de_emphasized` (that only decides who
//    overflows first). Its control is in the window with a real size, at least as wide as its
//    widest choice, and shows the selected choice's title.
//  - With nothing selected it shows the node's `label`, never a blank capsule; its menu still
//    holds only the choices. In content, where the label stands beside it, it stays blank.
//  - While its `visibility` is `collapsed` or `hidden` it is not in the toolbar at all: that
//    is the server's to set, and it comes back at its place.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct ToolbarSelectTests {
    typealias Harness = SheetEscapeAndToolbarPriorityTests.Harness
    static let surface = SheetEscapeAndToolbarPriorityTests.surface
    static let toolbar = NodeId(10)
    static let pause = NodeId(11)
    static let select = NodeId(15)
    static let contentSelect = NodeId(21)
    static let choices = ChoiceDialogTabsRenderingTests.choices([(10, "Default"), (11, "Busy processes")])

    /// A toolbar of eight items with the Select fourth, as a server first creates it: no
    /// choices, not shown.
    static func tree() -> [SemanticModel.Operation] {
        func role(_ token: EnumToken) -> (PropertyRef, Value) { (.role, .enumToken(token)) }
        return [
            .createNode(id: surface, nodeType: .surface, properties: [(.label, .string("Fixture"))]),
            .createNode(id: toolbar, nodeType: .toolbar, parentID: surface),
            .createNode(id: pause, nodeType: .button, parentID: toolbar, properties: [
                (.label, .string("Pause")), (.icon, .enumToken(.iconPause)), role(.importanceEmphasized),
            ]),
            .createNode(id: 12, nodeType: .button, parentID: toolbar, properties: [(.label, .string("Tag")), role(.importanceDeEmphasized)]),
            .createNode(id: 13, nodeType: .button, parentID: toolbar, properties: [(.label, .string("Terminate\u{2026}")), role(.importanceDeEmphasized)]),
            .createNode(id: select, nodeType: .select, parentID: toolbar, properties: [
                (.label, .string("Saved view")), role(.importanceDeEmphasized),
                (.visibility, .enumToken(.visibilityCollapsed)),
            ]),
            .createNode(id: 16, nodeType: .toggle, parentID: toolbar, properties: [(.label, .string("Graphs")), (.value, .bool(true))]),
            .createNode(id: 17, nodeType: .spacer, parentID: toolbar),
            .createNode(id: 18, nodeType: .textInput, parentID: toolbar, properties: [(.label, .string("Filter")), role(.inputRoleSearch)]),
            .createNode(id: 20, nodeType: .text, parentID: surface, properties: [(.text, .string("Content"))]),
            .createNode(id: contentSelect, nodeType: .select, parentID: surface, properties: [
                (.label, .string("Saved view")), (.items, choices),
            ]),
        ]
    }

    /// What a server sends once saved views exist, in its order.
    static func shown(value: ItemId?) -> [SemanticModel.Operation] {
        [
            .setProperty(id: select, property: .visibility, value: .enumToken(.visibilityVisible)),
            .setProperty(id: select, property: .enabled, value: .bool(true)),
            .setProperty(id: select, property: .items, value: choices),
            value.map { .setProperty(id: select, property: .value, value: .itemID($0)) }
                ?? .clearProperty(id: select, property: .value),
        ]
    }

    /// Lays the window out at `width`, title bar and toolbar included.
    static func layout(_ harness: Harness, width: CGFloat) {
        harness.window.setContentSize(NSSize(width: width, height: 400))
        harness.window.contentView?.superview?.layoutSubtreeIfNeeded()
    }

    static func titleWidth(_ title: String, in button: NSPopUpButton) -> CGFloat {
        (title as NSString).size(withAttributes: [.font: button.font ?? NSFont.systemFont(ofSize: 13)]).width
    }

    @Test(arguments: [CGFloat(1280), 1728])
    func aShownSelectWithChoicesIsDrawnWithItsSelectedTitleWhereTheToolbarHasRoom(width: CGFloat) throws {
        let harness = try Harness(Self.tree())
        defer { harness.window.close() }
        let toolbar = try #require(harness.window.toolbar)
        let item = try #require(harness.handle(Self.select).toolbarItem)
        let button = try #require(harness.handle(Self.select).view as? SemanticSelectButton)
        Self.layout(harness, width: width)
        // Collapsed by the server: not in the toolbar at all, and no overflow either.
        #expect(!toolbar.items.contains(item) && button.window == nil, "a collapsed item is taken out")
        #expect(toolbar.visibleItems?.count == toolbar.items.count, "nothing overflows at \(width)")

        try harness.commit(Self.shown(value: ItemId(10)))
        Self.layout(harness, width: width)
        #expect(toolbar.items.firstIndex(of: item) == 3, "back at its place among the items")
        #expect(item.visibilityPriority == .low, "de-emphasized: first to overflow, when something must")
        #expect(toolbar.visibleItems?.contains(item) == true, "shown, not in the overflow menu, at \(width)")
        #expect(item.view === button && button.window === harness.window && !button.isHidden && button.alphaValue == 1)
        #expect(button.displayedTitle == "Default" && !button.showsPlaceholder)
        #expect(button.itemTitles == ["Default", "Busy processes"])
        // A real size: its widest choice fits, and the arrows beside it.
        #expect(button.frame.height > 10)
        #expect(button.frame.width > Self.titleWidth("Busy processes", in: button) + 10, "\(button.frame)")
        #expect(button.frame.width >= button.intrinsicContentSize.width - 0.5)
        // In place: another choice, the same native item and control.
        try harness.commit([.setProperty(id: Self.select, property: .value, value: .itemID(ItemId(11)))])
        #expect(harness.handle(Self.select).toolbarItem === item && button.displayedTitle == "Busy processes")
    }

    @Test
    func withNothingSelectedAToolbarSelectShowsItsLabel() throws {
        let harness = try Harness(Self.tree())
        defer { harness.window.close() }
        let button = try #require(harness.handle(Self.select).view as? SemanticSelectButton)
        try harness.commit(Self.shown(value: nil))
        Self.layout(harness, width: 1280)
        #expect(button.selectedID == nil && button.indexOfSelectedItem == -1)
        // What AppKit draws: the pop-up cell's own item, not what this class says it shows.
        func drawnTitle() throws -> String? {
            let cell = try #require(button.cell as? NSPopUpButtonCell)
            return cell.usesItemFromMenu ? cell.titleOfSelectedItem : cell.menuItem?.title
        }
        #expect(button.showsPlaceholder && button.displayedTitle == "Saved view", "never a blank capsule")
        #expect(try drawnTitle() == "Saved view")
        #expect(button.itemTitles == ["Default", "Busy processes"], "the menu holds only the choices")
        #expect(button.window === harness.window)
        #expect(button.frame.width > Self.titleWidth("Busy processes", in: button) + 10)
        // A label longer than every choice is not cut either.
        let long = "Saved view of the process table"
        try harness.commit([.setProperty(id: Self.select, property: .label, value: .string(long))])
        Self.layout(harness, width: 1280)
        #expect(button.displayedTitle == long)
        #expect(try drawnTitle() == long)
        #expect(button.intrinsicContentSize.width > Self.titleWidth(long, in: button) + 10)
        #expect(button.frame.width >= button.intrinsicContentSize.width - 0.5, "\(button.frame)")

        // The user's choice from the pop-up is reported once and then shown.
        button.userChose(index: 1)
        #expect(harness.interactions == [.selectionChanged(nodeID: Self.select, itemID: ItemId(11))])
        #expect(!button.showsPlaceholder && button.displayedTitle == "Busy processes")
        #expect(try drawnTitle() == "Busy processes")
        // The server's own selection, then none again.
        try harness.commit([.setProperty(id: Self.select, property: .value, value: .itemID(ItemId(10)))])
        #expect(button.displayedTitle == "Default")
        #expect(try drawnTitle() == "Default")
        try harness.commit([.clearProperty(id: Self.select, property: .value)])
        #expect(button.showsPlaceholder && button.displayedTitle == long)
        #expect(try drawnTitle() == long)

        // In content the label stands beside the control: nothing selected stays blank.
        let content = try #require(harness.handle(Self.contentSelect).view as? SemanticSelectButton)
        #expect(content.placeholderTitle == nil && !content.showsPlaceholder && content.displayedTitle.isEmpty)
    }

    @Test
    func aDeEmphasizedSelectOverflowsBeforeAnEmphasizedItemOnlyWhenTheToolbarIsTooNarrow() throws {
        let harness = try Harness(Self.tree())
        defer { harness.window.close() }
        let toolbar = try #require(harness.window.toolbar)
        let item = try #require(harness.handle(Self.select).toolbarItem)
        let kept = try #require(harness.handle(Self.pause).toolbarItem)
        try harness.commit(Self.shown(value: ItemId(10)))
        Self.layout(harness, width: 1280)
        #expect(toolbar.visibleItems?.contains(item) == true && toolbar.visibleItems?.contains(kept) == true)
        // Narrower and narrower: the de-emphasized Select goes to the overflow menu while the
        // emphasized item is still drawn, and never the other way round.
        var selectOverflowedFirst = false
        for width in stride(from: CGFloat(1200), through: 300, by: -30) {
            Self.layout(harness, width: width)
            let visible = toolbar.visibleItems ?? []
            if visible.contains(item) {
                #expect(visible.contains(kept), "at \(width) pt the emphasized item overflowed before the Select")
            } else if visible.contains(kept) {
                selectOverflowedFirst = true
                break
            }
        }
        #expect(selectOverflowedFirst, "some width shows the emphasized item and not the Select")
        // Its overflow entry is titled by its label and lists its choices.
        let entry = try #require(item.menuFormRepresentation)
        #expect(entry.title == "Saved view" && entry.submenu != nil)
        // Room again: it is drawn again.
        Self.layout(harness, width: 1280)
        #expect(toolbar.visibleItems?.contains(item) == true)
    }
}
