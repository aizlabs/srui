//
// ChoiceDialogTabsRenderingTests.swift
// RendererAppKitTests
//
// Native AppKit evidence for the standard ChoiceGroup, Select, Tabs and Dialog node types
// (PX-016-G03; §7.2, §7.4, §7.6, §7.7, §22.4, §22.5, §22.8, §23). Every test mounts the real
// controls inside a Surface window through LayoutRenderer, drives them with committed
// transactions and with the controls' own target/action (what a click sends, and only while the
// control is enabled), and checks the native views and what the renderer would send.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct ChoiceDialogTabsRenderingTests {
    static let surfaceID = NodeId(1)
    static let siblingID = NodeId(2)
    static let groupID = NodeId(3)
    static let selectID = NodeId(4)
    static let tabsID = NodeId(5)
    static let filterID = NodeId(6)
    static let dialogID = NodeId(7)
    static let processesPage = NodeId(50)
    static let disksPage = NodeId(51)
    static let networkPage = NodeId(52)
    static let tableID = NodeId(500)
    static let viewNameID = NodeId(71)
    static let cancelID = NodeId(72)
    static let saveID = NodeId(73)
    static let stale = "disconnected — showing data from revision 4 (stale)"

    static func choices(_ entries: [(UInt64, String)]) -> Value {
        .list(entries.map { Choice(itemID: ItemId($0.0), title: $0.1).value })
    }

    static func item(_ id: UInt64) -> Value { .itemID(ItemId(id)) }

    static let modes: [(UInt64, String)] = [(1, "Live"), (2, "History")]
    static let views: [(UInt64, String)] = [(10, "Default"), (11, "Busy"), (12, "Mine")]
    static let intervals: [(UInt64, String)] = (1...7).map { (UInt64($0), "Every \($0 * 250) milliseconds") }

    static let base: [SemanticModel.Operation] = [
        .createNode(id: 1, nodeType: .surface, properties: [(.label, .string("Fixture"))]),
        .createNode(id: 2, nodeType: .text, parentID: 1, properties: [(.text, .string("sibling"))]),
        .createNode(id: 3, nodeType: .choiceGroup, parentID: 1, properties: [
            (.label, .string("Mode")), (.accessibleDescription, .string("Live or recorded data")),
            (.items, choices(modes)), (.value, item(1)),
        ]),
        .createNode(id: 4, nodeType: .select, parentID: 1, properties: [
            (.label, .string("Saved view")), (.items, choices(views)), (.value, item(10)),
        ]),
        .createNode(id: 5, nodeType: .tabs, parentID: 1, properties: [(.label, .string("Tables"))]),
        .createNode(id: 50, nodeType: .column, parentID: 5, properties: [(.label, .string("Processes"))]),
        .createNode(id: 500, nodeType: .table, parentID: 50, properties: [
            (.items, .list((0..<200).map { .string("process \($0)") })),
            (.selectionMode, .enumToken(.selectionModeSingle)),
            (.minimumSize, .size(Size(width: 200, height: 160))),
            (.maximumSize, .size(Size(width: 2000, height: 160))),
        ]),
        .createNode(id: 51, nodeType: .column, parentID: 5, properties: [(.label, .string("Disks"))]),
        .createNode(id: 510, nodeType: .text, parentID: 51, properties: [(.text, .string("two disks"))]),
        .createNode(id: 6, nodeType: .textInput, parentID: 1, properties: [(.label, .string("Filter"))]),
        .createNode(id: 7, nodeType: .dialog, parentID: 1, properties: [
            (.label, .string("Save view")), (.visibility, .enumToken(.visibilityCollapsed)),
        ]),
        .createNode(id: 70, nodeType: .text, parentID: 7, properties: [(.text, .string("Name the view"))]),
        .createNode(id: 71, nodeType: .textInput, parentID: 7, properties: [(.label, .string("View name"))]),
        .createNode(id: 72, nodeType: .button, parentID: 7, properties: [
            (.label, .string("Cancel")), (.shortcut, .string("escape")),
        ]),
        .createNode(id: 73, nodeType: .button, parentID: 7, properties: [
            (.label, .string("Save")), (.shortcut, .string("return")),
        ]),
    ]

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store: SemanticStore
        var interactions: [SemanticInteraction] = []

        init(_ operations: [SemanticModel.Operation] = ChoiceDialogTabsRenderingTests.base) throws {
            var store = SemanticStore()
            for operation in operations {
                try operation.apply(to: &store)
            }
            self.store = store
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            // Test hosts never activate, so no window is key (as ShortcutRoutingTests does).
            renderer.shortcutRouter.isWindowKey = { _ in true }
            try renderer.mount(store: store)
            renderer.showWindows()
            window.setContentSize(NSSize(width: 640, height: 560))
            layout()
        }

        var window: NSWindow { renderer.registry.handle(for: surfaceID)!.window! }
        func handle(_ id: NodeId) -> RenderHandle { renderer.registry.handle(for: id)! }
        func view(_ id: NodeId) -> NSView { handle(id).view }
        var group: SemanticChoiceGroupView { view(groupID) as! SemanticChoiceGroupView }
        var select: SemanticSelectButton { view(selectID) as! SemanticSelectButton }
        var tabs: SemanticTabsView { view(tabsID) as! SemanticTabsView }
        var dialog: DialogSheetController { handle(dialogID).modelAdapter as! DialogSheetController }
        var table: NSTableView { renderer.controlFactory.tableView(in: handle(tableID))! }

        func layout() {
            window.contentView?.layoutSubtreeIfNeeded()
        }

        @discardableResult
        func commit(_ operations: [SemanticModel.Operation]) throws -> [DirtyClassification] {
            var next = store
            for operation in operations {
                try operation.apply(to: &next)
            }
            let classifications = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations),
                newStore: next
            )
            store = next
            layout()
            return classifications
        }

        /// What a click on `segment` sends: the segmented control selects it and fires its action,
        /// both only while it is enabled.
        func click(segment: Int, of control: NSSegmentedControl) {
            guard control.isEnabled, let action = control.action else { return }
            control.selectedSegment = segment
            control.sendAction(action, to: control.target)
        }

        /// What a click on a radio button sends.
        func click(_ button: NSButton) {
            guard button.isEnabled, let action = button.action else { return }
            button.state = .on
            button.sendAction(action, to: button.target)
        }

        /// What choosing a menu item of a pop-up button sends.
        func choose(item index: Int, of popUp: NSPopUpButton) {
            guard popUp.isEnabled, let action = popUp.action else { return }
            popUp.selectItem(at: index)
            popUp.sendAction(action, to: popUp.target)
        }

        func keyDown(_ characters: String, keyCode: UInt16, in window: NSWindow) throws -> NSEvent {
            try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
            ))
        }

        /// Escape, as the sheet's view hierarchy receives it: its content view asks the renderer's
        /// `ShortcutRouter`, which dispatches the Button's own target/action.
        func pressEscape(in window: NSWindow) throws -> Bool {
            window.contentView!.performKeyEquivalent(with: try keyDown("\u{1b}", keyCode: 53, in: window))
        }

        /// Return, as the sheet's view hierarchy receives it.
        func pressReturn(in window: NSWindow) throws -> Bool {
            window.contentView!.performKeyEquivalent(with: try keyDown("\r", keyCode: 36, in: window))
        }

        /// Lets AppKit finish a sheet's attach or detach. The wait is an `await`, never
        /// `RunLoop.run(until:)`: on the main actor that would nest the executor's run loop
        /// (see SurfacePresentationTests).
        func settle(until done: () -> Bool) async {
            let deadline = Date().addingTimeInterval(3)
            while !done(), Date() < deadline {
                try? await Task.sleep(for: .milliseconds(20))
            }
        }

        func identities(_ ids: [NodeId]) -> [ObjectIdentifier] {
            ids.map { ObjectIdentifier(view($0)) }
        }
    }

    static let everyNode: [NodeId] = [1, 2, 3, 4, 5, 6, 7, 50, 51, 500, 510, 70, 71, 72, 73]

    // MARK: - ChoiceGroup

    @Test
    func aShortChoiceGroupIsASegmentedControlWithItsRoleLabelAndValue() throws {
        let h = try Harness()
        #expect(h.group.presentation == .segmented)
        let control = try #require(h.group.segmentedControl)
        #expect(control.trackingMode == .selectOne)
        #expect(control.segmentCount == 2)
        #expect((0..<2).map { control.label(forSegment: $0) } == ["Live", "History"])
        #expect(control.selectedSegment == 0)
        #expect(h.group.radioButtons.isEmpty)
        // §22.8: role, label, help and value on the native group.
        #expect(control.cell?.accessibilityRole() == .radioGroup)
        #expect(control.accessibilityLabel() == "Mode")
        #expect(control.cell?.accessibilityLabel() == "Mode")
        #expect(control.accessibilityHelp() == "Live or recorded data")
        #expect(control.accessibilityValue() as? String == "Live")
        #expect(control.isEnabled)
    }

    @Test
    func choiceGroupItemsLabelSelectionAndEnabledChangeInPlace() throws {
        let h = try Harness()
        let before = h.identities(Self.everyNode)
        let control = try #require(h.group.segmentedControl)
        let window = h.window

        let classifications = try h.commit([
            .batch(id: 3, properties: [
                (.items, Self.choices([(5, "CPU"), (6, "Memory"), (7, "Disk")])), (.value, Self.item(7)),
            ]),
            .setProperty(id: 3, property: .label, value: .string("Sort by")),
            .setProperty(id: 3, property: .enabled, value: .bool(false)),
        ])
        #expect(!classifications.contains { $0.isStructureAffecting })
        #expect(h.identities(Self.everyNode) == before, "no view was rebuilt")
        #expect(h.window === window)
        #expect(h.group.segmentedControl === control)
        #expect((0..<control.segmentCount).map { control.label(forSegment: $0) } == ["CPU", "Memory", "Disk"])
        #expect(control.selectedSegment == 2)
        #expect(control.accessibilityLabel() == "Sort by")
        #expect(control.accessibilityValue() as? String == "Disk")
        #expect(!control.isEnabled)

        try h.commit([
            .setProperty(id: 3, property: .value, value: Self.item(5)),
            .clearProperty(id: 3, property: .enabled),
        ])
        #expect(control.selectedSegment == 0)
        #expect(control.isEnabled)
        try h.commit([.clearProperty(id: 3, property: .value)])
        #expect(control.selectedSegment == -1)
        #expect(control.accessibilityValue() == nil)
        #expect(h.interactions.isEmpty, "a server-set value reports nothing")
    }

    @Test
    func aUserChoiceSendsExactlyOneSelectionChangedAndAServerValueNone() throws {
        let h = try Harness()
        let control = try #require(h.group.segmentedControl)
        h.click(segment: 1, of: control)
        #expect(h.interactions == [.selectionChanged(nodeID: 3, itemID: 2)])
        #expect(h.group.selectedID == 2)
        #expect(control.accessibilityValue() as? String == "History")
        // Choosing the selected choice again is no change.
        h.click(segment: 1, of: control)
        #expect(h.interactions.count == 1)
        // The server's commit of the same or another value reports nothing.
        try h.commit([.setProperty(id: 3, property: .value, value: Self.item(2))])
        try h.commit([.setProperty(id: 3, property: .value, value: Self.item(1))])
        #expect(control.selectedSegment == 0)
        #expect(h.interactions.count == 1)
        // The ItemId sent is the choice's identity, not its position.
        try h.commit([.batch(id: 3, properties: [
            (.items, Self.choices([(40, "History"), (30, "Live")])), (.value, Self.item(30)),
        ])])
        h.click(segment: 0, of: control)
        #expect(h.interactions.last == .selectionChanged(nodeID: 3, itemID: 40))
        #expect(h.interactions.count == 2)
    }

    @Test
    func aDisabledOrStaleChoiceGroupSendsNothingAndComesBackAsPublished() throws {
        let h = try Harness()
        let control = try #require(h.group.segmentedControl)
        try h.commit([.setProperty(id: 3, property: .enabled, value: .bool(false))])
        h.click(segment: 1, of: control)
        #expect(h.interactions.isEmpty)
        #expect(control.selectedSegment == 0)
        try h.commit([.setProperty(id: 3, property: .enabled, value: .bool(true))])

        h.renderer.setSessionWindowStatus(Self.stale)
        #expect(!control.isEnabled)
        #expect(!h.select.isEnabled)
        #expect(!h.tabs.strip.isEnabled)
        h.click(segment: 1, of: control)
        h.choose(item: 1, of: h.select)
        h.click(segment: 1, of: h.tabs.strip)
        #expect(h.interactions.isEmpty, "a stale window sends nothing")
        #expect(control.selectedSegment == 0)
        #expect(h.select.indexOfSelectedItem == 0)
        #expect(h.tabs.shownPageID == Self.processesPage)
        // A value committed while stale is shown; `enabled` published while stale holds after.
        try h.commit([
            .setProperty(id: 3, property: .value, value: Self.item(2)),
            .setProperty(id: 4, property: .enabled, value: .bool(false)),
        ])
        #expect(control.selectedSegment == 1)
        h.renderer.setSessionWindowStatus(nil)
        #expect(control.isEnabled)
        #expect(h.tabs.strip.isEnabled)
        #expect(!h.select.isEnabled, "the server published it disabled while the window was stale")
        h.click(segment: 0, of: control)
        #expect(h.interactions == [.selectionChanged(nodeID: 3, itemID: 1)])
    }

    @Test
    func aLongChoiceGroupIsRadioButtonsAndThePresentationSwitchesInPlace() throws {
        let h = try Harness()
        let host = h.group
        let before = h.identities(Self.everyNode)
        try h.commit([.batch(id: 3, properties: [
            (.items, Self.choices(Self.intervals)), (.value, Self.item(3)),
        ])])
        #expect(h.identities(Self.everyNode) == before, "the ChoiceGroup's view and its siblings stay")
        #expect(h.group === host)
        #expect(host.presentation == .radioButtons)
        #expect(host.segmentedControl == nil)
        #expect(host.radioButtons.map(\.title) == Self.intervals.map(\.1))
        #expect(host.radioButtons.map(\.state) == [.off, .off, .on, .off, .off, .off, .off])
        let radioGroup = host.groupControl
        #expect(radioGroup.accessibilityRole() == .radioGroup)
        #expect(radioGroup.accessibilityLabel() == "Mode")
        #expect(radioGroup.accessibilityHelp() == "Live or recorded data")
        #expect(radioGroup.accessibilityValue() as? String == "Every 750 milliseconds")
        #expect(host.radioButtons.allSatisfy { $0.cell?.accessibilityRole() == .radioButton })
        // Spare height in the window never stretches the column or opens gaps in it.
        // Measured on alignment rects, which Auto Layout places: on macOS 15 a radio button's
        // frame is taller than its alignment rect, on macOS 26 the two are equal.
        let rects = host.radioButtons.map { $0.alignmentRect(forFrame: $0.frame) }
        #expect(zip(rects, host.radioButtons).allSatisfy { $0.height == $1.intrinsicContentSize.height })
        #expect(host.frame.height == host.groupControl.fittingSize.height)
        let gaps = zip(rects, rects.dropFirst()).map { $0.minY - $1.maxY }
        #expect(Set(gaps) == [6])

        h.click(host.radioButtons[5])
        #expect(h.interactions == [.selectionChanged(nodeID: 3, itemID: 6)])
        #expect(host.radioButtons.map(\.state) == [.off, .off, .off, .off, .off, .on, .off])
        h.click(host.radioButtons[5])
        #expect(h.interactions.count == 1)

        try h.commit([.setProperty(id: 3, property: .enabled, value: .bool(false))])
        #expect(host.radioButtons.allSatisfy { !$0.isEnabled })
        h.click(host.radioButtons[0])
        #expect(h.interactions.count == 1)

        // Back to a short list: a segmented control again, in the same host view.
        try h.commit([
            .clearProperty(id: 3, property: .enabled),
            .batch(id: 3, properties: [(.items, Self.choices(Self.modes)), (.value, Self.item(2))]),
        ])
        #expect(h.group === host)
        #expect(host.presentation == .segmented)
        #expect(host.radioButtons.isEmpty)
        #expect(host.segmentedControl?.selectedSegment == 1)
        #expect(host.segmentedControl?.accessibilityLabel() == "Mode")
    }

    /// The rule, at and past each bound: at most 5 choices, each title at most 20 characters.
    @Test
    func thePresentationRuleHoldsAtAndPastItsBounds() {
        func choices(_ count: Int, titleLength: Int) -> [Choice] {
            (0..<count).map { Choice(itemID: ItemId(UInt64($0)), title: String(repeating: "x", count: titleLength)) }
        }
        #expect(ChoiceGroupPresentation.maxSegments == 5)
        #expect(ChoiceGroupPresentation.maxSegmentTitleLength == 20)
        #expect(ChoiceGroupPresentation(for: []) == .segmented)
        #expect(ChoiceGroupPresentation(for: choices(5, titleLength: 20)) == .segmented)
        #expect(ChoiceGroupPresentation(for: choices(6, titleLength: 1)) == .radioButtons)
        #expect(ChoiceGroupPresentation(for: choices(2, titleLength: 21)) == .radioButtons)
        // One long title among short ones is enough.
        let mixed = choices(2, titleLength: 4) + choices(1, titleLength: 21)
        #expect(ChoiceGroupPresentation(for: mixed) == .radioButtons)
    }

    // MARK: - Select

    @Test
    func aSelectIsAPopUpButtonWithItsRoleLabelAndValue() throws {
        let h = try Harness()
        let popUp = h.select
        #expect(!popUp.pullsDown)
        #expect(popUp.itemTitles == ["Default", "Busy", "Mine"])
        #expect(popUp.indexOfSelectedItem == 0)
        #expect(popUp.titleOfSelectedItem == "Default")
        #expect(popUp.cell?.accessibilityRole() == .popUpButton)
        #expect(popUp.accessibilityLabel() == "Saved view")
        #expect(popUp.cell?.accessibilityValue() as? String == "Default")
    }

    @Test
    func selectItemsLabelSelectionAndEnabledChangeInPlaceAndOnlyAUserChoiceIsSent() throws {
        let h = try Harness()
        let popUp = h.select
        let before = h.identities(Self.everyNode)
        let classifications = try h.commit([
            // Two choices may share a title; their ItemIds tell them apart.
            .batch(id: 4, properties: [
                (.items, Self.choices([(20, "Disks"), (21, "Network"), (22, "Disks")])), (.value, Self.item(22)),
            ]),
            .setProperty(id: 4, property: .label, value: .string("Table")),
            .setProperty(id: 4, property: .accessibleDescription, value: .string("Which table to show")),
        ])
        #expect(!classifications.contains { $0.isStructureAffecting })
        #expect(h.identities(Self.everyNode) == before, "no view was rebuilt")
        #expect(h.select === popUp)
        #expect(popUp.itemTitles == ["Disks", "Network", "Disks"])
        #expect(popUp.indexOfSelectedItem == 2)
        #expect(popUp.accessibilityLabel() == "Table")
        #expect(popUp.accessibilityHelp() == "Which table to show")
        #expect(h.interactions.isEmpty, "a server-set value reports nothing")

        h.choose(item: 1, of: popUp)
        #expect(h.interactions == [.selectionChanged(nodeID: 4, itemID: 21)])
        h.choose(item: 1, of: popUp)
        #expect(h.interactions.count == 1, "choosing the selected item again is no change")
        h.choose(item: 0, of: popUp)
        #expect(h.interactions.last == .selectionChanged(nodeID: 4, itemID: 20))

        try h.commit([.clearProperty(id: 4, property: .value)])
        #expect(popUp.indexOfSelectedItem == -1, "no value, nothing selected")
        try h.commit([.setProperty(id: 4, property: .enabled, value: .bool(false))])
        #expect(!popUp.isEnabled)
        h.choose(item: 1, of: popUp)
        #expect(h.interactions.count == 2, "a disabled Select sends nothing")
        #expect(popUp.indexOfSelectedItem == -1)
    }

    // MARK: - Tabs

    @Test
    func tabsShowATabStripWithOnePagePerChildTitledByItsLabel() throws {
        let h = try Harness()
        let tabs = h.tabs
        #expect(tabs.pageIDs == [Self.processesPage, Self.disksPage])
        #expect(tabs.strip.segmentCount == 2)
        #expect((0..<2).map { tabs.strip.label(forSegment: $0) } == ["Processes", "Disks"])
        // Without a `value`, the first page shows.
        #expect(tabs.shownPageID == Self.processesPage)
        #expect(tabs.strip.selectedSegment == 0)
        #expect(tabs.pageView(for: Self.processesPage)?.isHidden == false)
        #expect(tabs.pageView(for: Self.disksPage)?.isHidden == true)
        // Both pages stay in the window; only one is shown.
        #expect(h.view(Self.disksPage).window === h.window)
        #expect(tabs.strip.cell?.accessibilityRole() == .tabGroup)
        #expect(tabs.strip.accessibilityLabel() == "Tables")
        #expect(tabs.strip.cell?.accessibilityLabel() == "Tables")
        #expect(tabs.strip.accessibilityValue() as? String == "Processes")
        // A labelled page is an accessibility group named by its title (PX-073-G04).
        #expect(h.view(Self.processesPage).accessibilityLabel() == "Processes")
    }

    @Test
    func tabTitlesTheShownPageAndEnabledChangeInPlace() throws {
        let h = try Harness()
        let tabs = h.tabs
        let before = h.identities(Self.everyNode)
        let classifications = try h.commit([
            .setProperty(id: 51, property: .label, value: .string("Block devices")),
            .setProperty(id: 5, property: .value, value: .itemID(tabsPageItemID(Self.disksPage))),
            .setProperty(id: 5, property: .label, value: .string("Views")),
        ])
        #expect(!classifications.contains { $0.isStructureAffecting })
        #expect(h.identities(Self.everyNode) == before, "no view was rebuilt")
        #expect(tabs.strip.label(forSegment: 1) == "Block devices")
        #expect(tabs.shownPageID == Self.disksPage)
        #expect(tabs.strip.selectedSegment == 1)
        #expect(tabs.pageView(for: Self.processesPage)?.isHidden == true)
        #expect(tabs.pageView(for: Self.disksPage)?.isHidden == false)
        #expect(tabs.strip.accessibilityLabel() == "Views")
        #expect(tabs.strip.accessibilityValue() as? String == "Block devices")
        #expect(h.interactions.isEmpty, "a server-set page reports nothing")

        // A page without a label is titled by its position.
        try h.commit([.clearProperty(id: 51, property: .label)])
        #expect(tabs.strip.label(forSegment: 1) == "2")
        // A collapsed page has no tab, and the first remaining page shows.
        try h.commit([.setProperty(id: 51, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(tabs.strip.segmentCount == 1)
        #expect(tabs.shownPageID == Self.processesPage)
        try h.commit([.clearProperty(id: 51, property: .visibility)])
        #expect(tabs.strip.segmentCount == 2)
        #expect(tabs.shownPageID == Self.disksPage, "the selected page shows again once it has a tab")
        // A value that names no page shows the first one.
        try h.commit([.setProperty(id: 5, property: .value, value: Self.item(999))])
        #expect(tabs.shownPageID == Self.processesPage)

        try h.commit([.setProperty(id: 5, property: .enabled, value: .bool(false))])
        #expect(!tabs.strip.isEnabled)
        h.click(segment: 1, of: tabs.strip)
        #expect(h.interactions.isEmpty, "a disabled Tabs sends nothing")
        #expect(tabs.shownPageID == Self.processesPage)
    }

    @Test
    func aCollapsedPageTakesNoPartInTheContainersSize() throws {
        let h = try Harness()
        let tabs = h.tabs
        let wide = Value.size(Size(width: 1400, height: 40))
        // A page that has a tab sizes the container even while another page shows, so a tab
        // switch never resizes it.
        try h.commit([.setProperty(id: 51, property: .minimumSize, value: wide)])
        #expect(tabs.shownPageID == Self.processesPage)
        #expect(tabs.pageSizesContainer(Self.disksPage))
        #expect(tabs.frame.width >= 1400)
        // Collapsed, it has no tab and its limits no longer reach the container.
        try h.commit([.setProperty(id: 51, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        h.window.setContentSize(NSSize(width: 640, height: 560))
        h.layout()
        #expect(!tabs.pageSizesContainer(Self.disksPage))
        #expect(tabs.pageSizesContainer(Self.processesPage))
        #expect(tabs.frame.width <= 640)
        #expect(h.view(Self.disksPage).window === h.window, "the page stays mounted")
        // With its tab back it sizes the container again.
        try h.commit([.clearProperty(id: 51, property: .visibility)])
        #expect(tabs.pageSizesContainer(Self.disksPage))
        #expect(tabs.frame.width >= 1400)
    }

    @Test
    func aUserTabSwitchIsLocalAndSendsExactlyOneSelectionChanged() throws {
        let h = try Harness()
        let tabs = h.tabs
        h.click(segment: 1, of: tabs.strip)
        // Shown at once, before any commit.
        #expect(tabs.shownPageID == Self.disksPage)
        #expect(tabs.pageView(for: Self.disksPage)?.isHidden == false)
        #expect(h.interactions == [.selectionChanged(nodeID: 5, itemID: tabsPageItemID(Self.disksPage))])
        h.click(segment: 1, of: tabs.strip)
        #expect(h.interactions.count == 1, "the shown page's tab again is no change")
        try h.commit([.setProperty(id: 5, property: .value, value: .itemID(tabsPageItemID(Self.disksPage)))])
        #expect(h.interactions.count == 1)
        h.click(segment: 0, of: tabs.strip)
        #expect(h.interactions.last == .selectionChanged(nodeID: 5, itemID: tabsPageItemID(Self.processesPage)))
        #expect(h.interactions.count == 2)
    }

    @Test
    func aHiddenPageKeepsItsTableSelectionAndScrollPosition() throws {
        let h = try Harness()
        let table = h.table
        let scroll = try #require(table.enclosingScrollView)
        #expect(scroll.contentView.bounds.height > 40, "the table has a viewport to scroll")
        #expect(table.numberOfRows == 200)
        table.selectRowIndexes(IndexSet(integer: 150), byExtendingSelection: false)
        table.scrollRowToVisible(150)
        scroll.reflectScrolledClipView(scroll.contentView)
        let offset = scroll.contentView.bounds.origin.y
        #expect(offset > 0)

        // By the user, and back by the server.
        h.click(segment: 1, of: h.tabs.strip)
        h.layout()
        #expect(h.tabs.pageView(for: Self.processesPage)?.isHidden == true)
        try h.commit([.setProperty(id: 5, property: .value, value: .itemID(tabsPageItemID(Self.processesPage)))])
        #expect(h.tabs.pageView(for: Self.processesPage)?.isHidden == false)
        #expect(h.table === table, "the page's table is the same view")
        #expect(table.selectedRowIndexes == IndexSet(integer: 150))
        #expect(scroll.contentView.bounds.origin.y == offset)

        // Shown or not, the page keeps its table's selection.
        try h.commit([.setProperty(id: 5, property: .value, value: .itemID(tabsPageItemID(Self.disksPage)))])
        #expect(table.selectedRowIndexes == IndexSet(integer: 150))
    }

    // MARK: - Dialog

    @Test
    func aDialogIsASheetOnItsWindowWhilePresentedAndRebuildsNothing() async throws {
        let h = try Harness()
        let window = h.window
        let controller = h.dialog
        #expect(window.attachedSheet == nil, "a collapsed Dialog is not presented")
        #expect(!controller.isPresented)
        // Its content is in the sheet, never in the window's layout.
        #expect(h.view(Self.dialogID).window === controller.sheet)
        #expect(h.view(Self.cancelID).window === controller.sheet)
        #expect(controller.sheet.title == "Save view")

        let before = h.identities(Self.everyNode)
        let classifications = try h.commit([
            .setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityVisible)),
        ])
        #expect(!classifications.contains { $0.isStructureAffecting })
        await h.settle { window.attachedSheet != nil }
        #expect(window.attachedSheet === controller.sheet)
        #expect(controller.isPresented)
        #expect(controller.parentWindow === window)
        #expect(controller.sheet.isSheet)
        #expect(controller.sheet.frame.width >= DialogSheetController.minimumWidth)
        #expect(h.window === window)
        #expect(h.identities(Self.everyNode) == before, "presenting rebuilds nothing")

        try h.commit([.setProperty(id: 7, property: .label, value: .string("Save as new view"))])
        #expect(controller.sheet.title == "Save as new view")

        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        await h.settle { window.attachedSheet == nil }
        #expect(window.attachedSheet == nil)
        #expect(!controller.isPresented)
        #expect(h.identities(Self.everyNode) == before, "dismissing rebuilds nothing")
        // `hidden` is not presented either, and clearing `visibility` presents.
        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityHidden))])
        #expect(!controller.isPresented)
        try h.commit([.clearProperty(id: 7, property: .visibility)])
        await h.settle { window.attachedSheet != nil }
        #expect(window.attachedSheet === controller.sheet)
        #expect(h.interactions.isEmpty, "a Dialog emits no event")
    }

    @Test
    func aPresentedSheetFollowsItsCommittedContent() async throws {
        let h = try Harness()
        let sheet = h.dialog.sheet
        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityVisible))])
        await h.settle { h.window.attachedSheet != nil }
        let content = try #require(sheet.contentView)
        func fits() -> Bool {
            content.layoutSubtreeIfNeeded()
            let size = sheet.contentRect(forFrameRect: sheet.frame).size
            let fitting = content.fittingSize
            return abs(size.width - fitting.width) < 1 && abs(size.height - fitting.height) < 1
        }
        let presented = sheet.frame.size
        #expect(fits())
        // A structural change inside the sheet together with a property of a surviving child:
        // the sheet is fitted after both (PX-073-G11), not between them.
        let long = String(repeating: "A long sentence that names the view being saved. ", count: 4)
        try h.commit([
            .createNode(id: 74, nodeType: .text, parentID: 7, properties: [(.text, .string("One more line"))]),
            .setProperty(id: 70, property: .text, value: .string(long)),
        ])
        #expect(fits())
        #expect(sheet.frame.width > presented.width && sheet.frame.height > presented.height)
        #expect(h.window.attachedSheet === sheet, "the sheet stays up")
        // A property alone, in either direction.
        try h.commit([.setProperty(id: 70, property: .text, value: .string("Name the view"))])
        #expect(fits())
        #expect(sheet.frame.width == presented.width)
        try h.commit([.setProperty(id: 74, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(fits())
        #expect(sheet.frame.size == presented)
    }

    @Test
    func aSheetIsSizedFromTheCommittedContentWhateverTheOperationOrder() async throws {
        let long = String(repeating: "A long sentence that names the view being saved. ", count: 4)
        let present = SemanticModel.Operation.setProperty(
            id: 7, property: .visibility, value: .enumToken(.visibilityVisible)
        )
        let retitle = SemanticModel.Operation.setProperty(id: 70, property: .text, value: .string(long))
        func sheetSize(after operations: [SemanticModel.Operation]) async throws -> NSSize {
            let h = try Harness()
            try h.commit(operations)
            await h.settle { h.window.attachedSheet != nil }
            let sheet = h.dialog.sheet
            let content = try #require(sheet.contentView)
            content.layoutSubtreeIfNeeded()
            // A window's size is whole points; the fitting size need not be.
            let size = sheet.contentRect(forFrameRect: sheet.frame).size
            let fitting = content.fittingSize
            #expect(abs(size.width - fitting.width) < 1 && abs(size.height - fitting.height) < 1)
            return sheet.frame.size
        }
        // Presented by the commit's first operation, with the text changed by a later one: the
        // sheet fits the committed text, as it does in the other order.
        let presentedFirst = try await sheetSize(after: [present, retitle])
        let presentedLast = try await sheetSize(after: [retitle, present])
        #expect(presentedFirst == presentedLast)
        // The same when the commit is structural as well (PX-073-G11): another Dialog it creates
        // is mounted before the text operation reaches its view.
        let another = SemanticModel.Operation.createNode(id: 8, nodeType: .dialog, parentID: 1, properties: [
            (.label, .string("Rename view")), (.visibility, .enumToken(.visibilityCollapsed)),
        ])
        #expect(try await sheetSize(after: [another, present, retitle]) == presentedLast)
        #expect(presentedFirst != (try await sheetSize(after: [present])), "the long text changes the sheet's size")
    }

    @Test
    func focusEntersTheDialogAndIsBackWhereItWasWhenItGoes() async throws {
        let h = try Harness()
        let window = h.window
        #expect(window.makeFirstResponder(h.view(Self.filterID)))
        let previous = try #require(window.firstResponder)
        #expect(previous !== window)

        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityVisible))])
        await h.settle { window.attachedSheet != nil }
        let sheet = try #require(window.attachedSheet)
        #expect(sheet.autorecalculatesKeyViewLoop)
        // Focus is in the dialog: its first control that takes key focus, the View name field.
        let field = try #require(h.view(Self.viewNameID) as? NSTextField)
        let focused = try #require(sheet.firstResponder)
        #expect(focused === field || (focused as? NSText)?.delegate === field)

        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        await h.settle { window.attachedSheet == nil }
        #expect(window.firstResponder === previous, "the window's first responder is the one it had")
    }

    @Test
    func escapeAndReturnActivateTheButtonsThatCarryThoseShortcuts() async throws {
        let h = try Harness()
        let cancel = try #require(h.view(Self.cancelID) as? NSButton)
        let save = try #require(h.view(Self.saveID) as? NSButton)
        // §22.4: the dialog keys are the native cancel and default key equivalents.
        #expect(cancel.keyEquivalent == "\u{1b}")
        #expect(save.keyEquivalent == "\r")
        #expect(cancel.keyEquivalentModifierMask.isEmpty)
        #expect(h.handle(Self.cancelID).dialogKey == .escape)
        #expect(h.handle(Self.saveID).dialogKey == .return)
        #expect(h.handle(Self.cancelID).shortcutBinding?.keyCode == 53)
        #expect(h.handle(Self.cancelID).shortcutBinding?.modifierMask.isEmpty == true)
        #expect(h.handle(Self.cancelID).shortcutDiagnostic == nil)
        #expect(cancel.toolTip == "Cancel (⎋)")

        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityVisible))])
        await h.settle { h.window.attachedSheet != nil }
        let sheet = try #require(h.window.attachedSheet)
        #expect(try h.pressEscape(in: sheet))
        #expect(h.interactions == [.activate(nodeID: Self.cancelID)])
        #expect(try h.pressReturn(in: sheet))
        #expect(h.interactions == [.activate(nodeID: Self.cancelID), .activate(nodeID: Self.saveID)])

        // A role change keeps the dialog key; clearing the shortcut removes it.
        try h.commit([
            .setProperty(id: 72, property: .role, value: .enumToken(.actionRoleQuiet)),
            .setProperty(id: 73, property: .role, value: .enumToken(.actionRolePrimary)),
        ])
        #expect(cancel.keyEquivalent == "\u{1b}")
        #expect(save.keyEquivalent == "\r")
        try h.commit([
            .clearProperty(id: 72, property: .shortcut),
            .clearProperty(id: 73, property: .shortcut),
        ])
        #expect(cancel.keyEquivalent.isEmpty)
        #expect(save.keyEquivalent == "\r", "the primary action keeps Return")
        #expect(h.handle(Self.cancelID).dialogKey == nil)
        #expect(cancel.toolTip == nil)
        #expect(try !h.pressEscape(in: sheet))
        #expect(h.interactions.count == 2)

        // Disabled, and stale: the key reaches no Button.
        try h.commit([
            .setProperty(id: 72, property: .shortcut, value: .string("escape")),
            .setProperty(id: 72, property: .enabled, value: .bool(false)),
        ])
        #expect(try !h.pressEscape(in: sheet))
        try h.commit([.clearProperty(id: 72, property: .enabled)])
        h.renderer.setSessionWindowStatus(Self.stale)
        #expect(try !h.pressEscape(in: sheet))
        #expect(try !h.pressReturn(in: sheet))
        #expect(h.interactions.count == 2)
        h.renderer.setSessionWindowStatus(nil)
        #expect(try h.pressEscape(in: sheet))
        #expect(h.interactions.last == .activate(nodeID: Self.cancelID))
        #expect(h.interactions.count == 3)
        // The native key equivalents asserted above cover the one path no view sees (Return in a
        // text field of the sheet). They are not pressed here: `-[NSButtonCell performClick:]`
        // pumps AppKit events, which a test host must never do
        // (scripts/check-test-main-runloop-nesting.sh).
    }

    @Test
    func removingAPresentedDialogClosesItsSheetAndARemountPutsItBack() async throws {
        let h = try Harness()
        try h.commit([.setProperty(id: 7, property: .visibility, value: .enumToken(.visibilityVisible))])
        await h.settle { h.window.attachedSheet != nil }
        let firstWindow = h.window
        let firstController = h.dialog
        #expect(firstWindow.attachedSheet === firstController.sheet)

        // A structural commit elsewhere leaves the sheet up on the same window (PX-073-G11).
        let structural = try h.commit([
            .createNode(id: 8, nodeType: .text, parentID: 1, properties: [(.text, .string("added"))]),
        ])
        #expect(structural.contains { $0.isStructureAffecting })
        #expect(h.window === firstWindow && h.dialog === firstController)
        #expect(firstController.isPresented && firstWindow.attachedSheet === firstController.sheet,
                "a commit elsewhere keeps the sheet")
        // A remount (a resume's snapshot, §18) ends the old sheet with its window; the sheet is up
        // again on the rebuilt window.
        try h.renderer.mount(store: h.store)
        #expect(h.window !== firstWindow)
        #expect(!firstController.isPresented, "the old sheet ended with its window")
        await h.settle { h.window.attachedSheet != nil }
        #expect(h.window.attachedSheet === h.dialog.sheet)
        #expect(h.dialog.isPresented)

        // Removal while shown closes the sheet.
        let presented = h.dialog
        try h.commit([.deleteNode(id: 7)])
        #expect(!presented.isPresented)
        #expect(!presented.sheet.isVisible)
        await h.settle { h.window.attachedSheet == nil }
        #expect(h.window.attachedSheet == nil)
        #expect(h.renderer.registry.handle(for: Self.dialogID) == nil)
    }

    @Test
    func aDialogMountedBeforeItsWindowIsShownIsPresentedWhenTheWindowIs() async throws {
        var store = SemanticStore()
        for operation in Self.base {
            try operation.apply(to: &store)
        }
        try store.clearProperty(nodeID: 7, property: .visibility)
        let renderer = LayoutRenderer()
        try renderer.mount(store: store)
        let window = try #require(renderer.registry.handle(for: Self.surfaceID)?.window)
        let controller = try #require(renderer.registry.handle(for: Self.dialogID)?.modelAdapter as? DialogSheetController)
        #expect(!window.isVisible)
        #expect(!controller.isPresented, "no sheet on a window that is not on screen")
        renderer.showWindows()
        let deadline = Date().addingTimeInterval(3)
        while window.attachedSheet == nil, Date() < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(window.attachedSheet === controller.sheet)
    }
}
