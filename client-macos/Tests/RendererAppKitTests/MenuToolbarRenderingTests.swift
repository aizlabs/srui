//
// MenuToolbarRenderingTests.swift
// RendererAppKitTests
//
// Native AppKit evidence for the standard Menu and Toolbar node types and the `icon` property
// (PX-016-G02; §4 inv. 13, §7.1, §7.2, §7.6, §7.7, §22.4, §22.5, §22.8, §23). Every test mounts
// the real menus, toolbar and controls on a Surface window through LayoutRenderer, drives them
// with committed transactions, with the controls' and menu items' own target/action (what a click
// sends, and only while enabled) and with real key-down events, and checks the native objects
// and what the renderer would send.
//
// A test host's windows are never key and it has no main menu, so each harness gives its
// renderer a `ServerMenuBar` of its own with a main menu shaped like the client's and a settable
// key window. A key press is delivered as AppKit delivers one: to the key window's view hierarchy
// first, then, if nothing there consumed it, to the main menu.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct MenuToolbarRenderingTests {
    static let surfaceID = NodeId(1)
    static let contentText = NodeId(2)
    static let contentButton = NodeId(3)
    static let contentToggle = NodeId(4)
    static let tableID = NodeId(5)
    static let dialogID = NodeId(6)
    static let contextMenu = NodeId(50)
    static let contextTag = NodeId(51)
    static let contextTerminate = NodeId(53)
    static let toolbarID = NodeId(10)
    static let pause = NodeId(11)
    static let graphs = NodeId(12)
    static let mode = NodeId(13)
    static let space = NodeId(14)
    static let savedView = NodeId(15)
    static let filter = NodeId(16)
    static let refresh = NodeId(17)
    static let viewMenu = NodeId(20)
    static let refreshNow = NodeId(21)
    static let asTree = NodeId(22)
    static let intervalMenu = NodeId(24)
    static let oneSecond = NodeId(241)
    static let twoSeconds = NodeId(242)
    static let otherInterval = NodeId(243)
    static let processMenu = NodeId(30)
    static let tagSelected = NodeId(31)
    static let terminate = NodeId(32)
    static let stale = "disconnected — showing data from revision 4 (stale)"

    static func choices(_ entries: [(UInt64, String)]) -> Value {
        .list(entries.map { Choice(itemID: ItemId($0.0), title: $0.1).value })
    }

    static func item(_ id: UInt64) -> Value { .itemID(ItemId(id)) }
    static func icon(_ icon: StandardIcon) -> Value { .enumToken(icon.enumToken) }

    static let modes: [(UInt64, String)] = [(1, "Live"), (2, "History")]
    static let views: [(UInt64, String)] = [(10, "Default"), (11, "Busy"), (12, "Mine")]

    static let content: [SemanticModel.Operation] = [
        .createNode(id: 1, nodeType: .surface, properties: [(.label, .string("Fixture"))]),
        .createNode(id: 2, nodeType: .text, parentID: 1, properties: [(.text, .string("content"))]),
        .createNode(id: 3, nodeType: .button, parentID: 1, properties: [(.label, .string("Content command"))]),
        .createNode(id: 4, nodeType: .toggle, parentID: 1, properties: [(.label, .string("Content toggle"))]),
        // Model-backed, so its rows have item identities and can be selected.
        .createModel(id: 7, modelType: .table, itemCount: 0),
        .modelInsert(id: 7, index: 0, items: (0..<8).map {
            ModelItem(itemID: ItemId(UInt64($0) + 100), value: .list([.string("process \($0)")]))
        }),
        .createNode(id: 5, nodeType: .table, parentID: 1, properties: [
            (.label, .string("Processes")),
            (.modelRef, .unsignedInt(7)),
            (.selectionMode, .enumToken(.selectionModeSingle)),
        ]),
        .createNode(id: 6, nodeType: .dialog, parentID: 1, properties: [
            (.label, .string("Sheet")), (.visibility, .enumToken(.visibilityCollapsed)),
        ]),
        .createNode(id: 60, nodeType: .text, parentID: 6, properties: [(.text, .string("in a sheet"))]),
    ]

    static let context: [SemanticModel.Operation] = [
        .createNode(id: 50, nodeType: .menu, parentID: 5, properties: [(.label, .string("Process"))]),
        .createNode(id: 51, nodeType: .button, parentID: 50, properties: [
            (.label, .string("Tag")), (.shortcut, .string("primary+shift+t")),
        ]),
        .createNode(id: 52, nodeType: .separator, parentID: 50),
        .createNode(id: 53, nodeType: .button, parentID: 50, properties: [
            (.label, .string("Terminate…")), (.enabled, .bool(false)),
        ]),
    ]

    static let toolbar: [SemanticModel.Operation] = [
        .createNode(id: 10, nodeType: .toolbar, parentID: 1),
        .createNode(id: 11, nodeType: .button, parentID: 10, properties: [
            (.label, .string("Pause")), (.icon, icon(.pause)),
            (.accessibleDescription, .string("Stops the display updating")),
            (.shortcut, .string("primary+alt+p")),
        ]),
        .createNode(id: 12, nodeType: .toggle, parentID: 10, properties: [
            (.label, .string("Graphs")), (.icon, icon(.topPane)), (.value, .bool(true)),
        ]),
        .createNode(id: 13, nodeType: .choiceGroup, parentID: 10, properties: [
            (.label, .string("Mode")), (.items, choices(modes)), (.value, item(1)),
        ]),
        .createNode(id: 14, nodeType: .spacer, parentID: 10),
        .createNode(id: 15, nodeType: .select, parentID: 10, properties: [
            (.label, .string("Saved view")), (.items, choices(views)), (.value, item(10)),
        ]),
        .createNode(id: 16, nodeType: .textInput, parentID: 10, properties: [
            (.label, .string("Filter")), (.role, .enumToken(.inputRoleSearch)),
            (.placeholder, .string("Filter")), (.shortcut, .string("primary+alt+f")),
        ]),
        .createNode(id: 17, nodeType: .button, parentID: 10, properties: [
            (.label, .string("Refresh")), (.enabled, .bool(false)),
        ]),
    ]

    static let menus: [SemanticModel.Operation] = [
        .createNode(id: 20, nodeType: .menu, parentID: 1, properties: [(.label, .string("View"))]),
        .createNode(id: 21, nodeType: .button, parentID: 20, properties: [
            (.label, .string("Refresh Now")), (.shortcut, .string("primary+r")),
            (.accessibleDescription, .string("Samples every process now")),
        ]),
        .createNode(id: 22, nodeType: .toggle, parentID: 20, properties: [
            (.label, .string("As Process Tree")), (.value, .bool(true)), (.shortcut, .string("primary+t")),
        ]),
        .createNode(id: 23, nodeType: .separator, parentID: 20),
        .createNode(id: 24, nodeType: .menu, parentID: 20, properties: [(.label, .string("Update Interval"))]),
        .createNode(id: 241, nodeType: .toggle, parentID: 24, properties: [
            (.label, .string("1 s")), (.value, .bool(true)),
        ]),
        .createNode(id: 242, nodeType: .toggle, parentID: 24, properties: [(.label, .string("2 s"))]),
        .createNode(id: 243, nodeType: .button, parentID: 24, properties: [
            (.label, .string("Other…")), (.shortcut, .string("primary+alt+o")),
        ]),
        .createNode(id: 30, nodeType: .menu, parentID: 1, properties: [(.label, .string("Process"))]),
        .createNode(id: 31, nodeType: .button, parentID: 30, properties: [(.label, .string("Tag Selected"))]),
        .createNode(id: 32, nodeType: .button, parentID: 30, properties: [
            (.label, .string("Terminate…")), (.enabled, .bool(false)),
        ]),
    ]

    static let base = content + context + toolbar + menus

    /// Every node of `base`, for identity comparisons across a commit.
    static let everyNode: [NodeId] = [
        1, 2, 3, 4, 5, 6, 60, 50, 51, 52, 53, 10, 11, 12, 13, 14, 15, 16, 17,
        20, 21, 22, 23, 24, 241, 242, 243, 30, 31, 32,
    ]

    /// A main menu shaped like the client's: application, File, Edit, and a Window menu after it.
    static func makeMainMenu() -> NSMenu {
        let main = NSMenu()
        for title in ["SRUI", "File", "Edit", "Window"] {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.submenu = NSMenu(title: title)
            if title == "Edit" {
                item.identifier = SRUIMenuBar.editMenuIdentifier
            }
            main.addItem(item)
        }
        return main
    }

    @MainActor
    final class Harness {
        let menuBar: ServerMenuBar
        let mainMenu: NSMenu
        let renderer: LayoutRenderer
        var store: SemanticStore
        var interactions: [SemanticInteraction] = []

        /// `sharing` puts a second window's renderer on the same menu bar.
        init(
            _ operations: [SemanticModel.Operation] = MenuToolbarRenderingTests.base,
            sharing other: Harness? = nil
        ) throws {
            if let other {
                menuBar = other.menuBar
                mainMenu = other.mainMenu
            } else {
                let main = MenuToolbarRenderingTests.makeMainMenu()
                let bar = ServerMenuBar()
                bar.mainMenu = { main }
                bar.keyWindow = { nil }
                menuBar = bar
                mainMenu = main
            }
            renderer = LayoutRenderer(menuBar: menuBar)
            var store = SemanticStore()
            for operation in operations {
                try operation.apply(to: &store)
            }
            self.store = store
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            renderer.controlFactory.textEditingSession.debounceNanoseconds = 0
            // Test hosts never activate, so no window is key (as ShortcutRoutingTests does).
            renderer.shortcutRouter.isWindowKey = { _ in true }
            try renderer.mount(store: store)
            renderer.showWindows()
            window.setContentSize(NSSize(width: 900, height: 520))
            layout()
        }

        var window: NSWindow { renderer.registry.handle(for: surfaceID)!.window! }
        func handle(_ id: NodeId) -> RenderHandle { renderer.registry.handle(for: id)! }
        func view(_ id: NodeId) -> NSView { handle(id).view }
        func menuItem(_ id: NodeId) -> NSMenuItem { handle(id).menuItem! }
        func button(_ id: NodeId) -> NSButton { view(id) as! NSButton }
        var table: NSTableView { (view(tableID) as! NSScrollView).documentView as! NSTableView }
        var toolbarController: ToolbarController { handle(toolbarID).modelAdapter as! ToolbarController }
        var nativeToolbar: NSToolbar { toolbarController.toolbar }
        var mainTitles: [String] { mainMenu.items.map(\.title) }

        func layout() {
            window.contentView?.layoutSubtreeIfNeeded()
        }

        /// Makes `window` the key window, as far as the menu bar can tell.
        func makeKey(_ window: NSWindow?) {
            menuBar.keyWindow = { window }
            menuBar.reconcile()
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

        /// What a click on a push button sends: its action, only while it is enabled.
        func click(_ button: NSButton) {
            guard button.isEnabled, let action = button.action else { return }
            button.sendAction(action, to: button.target)
        }

        /// What a click on a checkbox or push-on/push-off button sends: the state flips first.
        func clickToggle(_ button: NSButton) {
            guard button.isEnabled, let action = button.action else { return }
            button.state = button.state == .on ? .off : .on
            button.sendAction(action, to: button.target)
        }

        /// What choosing a menu item sends: its action to its target, only while it is enabled
        /// and visible (a hidden item cannot be chosen).
        func choose(_ item: NSMenuItem) {
            guard item.isEnabled, !item.isHidden, let action = item.action else { return }
            NSApp.sendAction(action, to: item.target, from: item)
        }

        /// A key-down as the keyboard produces it: with Shift held, the character that ignores
        /// the other modifiers is the upper-case one.
        func key(_ key: String, _ modifiers: NSEvent.ModifierFlags, keyCode: UInt16) throws -> NSEvent {
            let characters = modifiers.contains(.shift) ? key.uppercased() : key
            return try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
            ))
        }

        /// A key press as the application delivers it: the key window's view hierarchy first
        /// (where the Surface's content view asks the `ShortcutRouter`), then the main menu.
        /// Returns which of the two consumed it.
        func press(_ event: NSEvent) -> (window: Bool, menu: Bool) {
            if window.performKeyEquivalent(with: event) {
                return (true, false)
            }
            return (false, mainMenu.performKeyEquivalent(with: event))
        }

        func identities(_ ids: [NodeId]) -> [ObjectIdentifier] {
            ids.map { ObjectIdentifier(view($0)) }
        }

        /// The native menu items of every Menu and menu item node.
        func itemIdentities() -> [ObjectIdentifier] {
            MenuToolbarRenderingTests.everyNode.compactMap { handle($0).menuItem }.map(ObjectIdentifier.init)
        }

        func close() throws {
            try renderer.mount(store: SemanticStore())
        }

        func settle(until done: () -> Bool) async {
            let deadline = Date().addingTimeInterval(3)
            while !done(), Date() < deadline {
                try? await Task.sleep(for: .milliseconds(20))
            }
        }
    }

    // Key codes of the US layout, as real events carry them.
    static let keyR: UInt16 = 15
    static let keyT: UInt16 = 17
    static let keyO: UInt16 = 31
    static let keyP: UInt16 = 35
    static let keyF: UInt16 = 3
    static let keyC: UInt16 = 8

    // MARK: - Placement: nothing of the shell is laid out as content

    @Test
    func menusAndTheToolbarAreNeverLaidOutInTheWindowsContent() throws {
        let h = try Harness()
        let stack = try #require(h.view(Self.surfaceID) as? NSStackView)
        // The Surface's content is its content children, in order; the Dialog lives in its sheet.
        #expect(stack.arrangedSubviews == [2, 3, 4, 5].map { h.view(NodeId($0)) })
        let content = try #require(h.window.contentView)
        for id in [10, 11, 12, 13, 14, 15, 16, 17, 20, 21, 22, 23, 24, 241, 242, 243, 30, 31, 32, 50, 51, 52, 53] as [UInt64] {
            #expect(!h.view(NodeId(id)).isDescendant(of: content), "node \(id) is in the content view")
        }
        // A Menu, a menu item and the Toolbar have no view in any window.
        for id in [10, 20, 21, 22, 23, 24, 241, 242, 243, 30, 31, 32, 50, 51, 52, 53] as [UInt64] {
            #expect(h.view(NodeId(id)).window == nil)
        }
        #expect(h.handle(Self.viewMenu).shellPlacement == .menu(.menuBar))
        #expect(h.handle(Self.intervalMenu).shellPlacement == .menu(.submenu))
        #expect(h.handle(Self.contextMenu).shellPlacement == .menu(.context))
        #expect(h.handle(Self.refreshNow).shellPlacement == .menuItem(inMenuBar: true))
        #expect(h.handle(Self.otherInterval).shellPlacement == .menuItem(inMenuBar: true))
        #expect(h.handle(Self.contextTag).shellPlacement == .menuItem(inMenuBar: false))
        #expect(h.handle(Self.toolbarID).shellPlacement == .toolbar)
        #expect(h.handle(Self.pause).shellPlacement == .toolbarItem)
        #expect(h.handle(Self.contentButton).shellPlacement == nil)
    }

    // MARK: - Menu bar

    @Test
    func aWindowsMenusAreInTheMenuBarOnlyWhileItIsKeyAndLeaveWhenItCloses() async throws {
        let a = try Harness()
        let b = try Harness(Self.content + [
            .createNode(id: 20, nodeType: .menu, parentID: 1, properties: [(.label, .string("Other"))]),
            .createNode(id: 21, nodeType: .button, parentID: 20, properties: [(.label, .string("Do"))]),
        ], sharing: a)
        let client = ["SRUI", "File", "Edit", "Window"]
        // Mounted and on screen, but no window is key: the menu bar is the client's own.
        #expect(a.mainTitles == client)
        #expect(a.menuBar.owner == nil)

        // Key: its menus follow the client's Edit menu, in child order, before what came after.
        a.makeKey(a.window)
        #expect(a.mainTitles == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        #expect(a.menuBar.owner === a.window)
        #expect(a.mainMenu.item(at: 3) === a.menuItem(Self.viewMenu))
        #expect(a.mainMenu.item(at: 4) === a.menuItem(Self.processMenu))

        // Another session's window becomes key: its menus replace them.
        a.makeKey(b.window)
        #expect(a.mainTitles == ["SRUI", "File", "Edit", "Other", "Window"])
        #expect(a.menuBar.owner === b.window)

        // A window of no session is key (the connection manager's): no server menu.
        let foreign = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
        foreign.isReleasedWhenClosed = false
        a.makeKey(foreign)
        #expect(a.mainTitles == client)

        // A sheet on the window is key: the window still owns the menu bar.
        try a.commit([.setProperty(id: Self.dialogID, property: .visibility, value: .enumToken(.visibilityVisible))])
        let sheet = (a.handle(Self.dialogID).modelAdapter as! DialogSheetController).sheet
        await a.settle { sheet.sheetParent === a.window }
        #expect(sheet.sheetParent === a.window)
        a.makeKey(sheet)
        #expect(a.mainTitles == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        try a.commit([.setProperty(id: Self.dialogID, property: .visibility, value: .enumToken(.visibilityCollapsed))])

        // Resigned: gone again.
        a.makeKey(nil)
        #expect(a.mainTitles == client)
        #expect(a.menuBar.installedItems.isEmpty)

        // Closed while key: its menus leave with it, though the key window was not told.
        a.makeKey(a.window)
        #expect(a.mainTitles.contains("View"))
        let closing = a.window
        try a.close()
        #expect(a.mainTitles == client)
        #expect(a.menuBar.menus(for: closing).isEmpty)
        #expect(a.menuBar.owner == nil)
        try b.close()
    }

    @Test
    func theKeyWindowNotificationsDriveTheMenuBar() throws {
        let h = try Harness()
        // No seam: the menu bar follows the notifications AppKit posts when the key window
        // changes. The window that became key is the notification's object; the application
        // itself reports no key window yet while it is being activated (and never in a test host).
        h.menuBar.keyWindow = nil
        h.menuBar.reconcile()
        #expect(!h.mainTitles.contains("View"))
        #expect(NSApp.keyWindow == nil)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: h.window)
        #expect(h.mainTitles == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        // Another window resigning changes nothing; this one resigning takes the menus out.
        let other = NSWindow(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
        other.isReleasedWhenClosed = false
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: other)
        #expect(h.mainTitles.contains("View"))
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: h.window)
        #expect(h.mainTitles == ["SRUI", "File", "Edit", "Window"])
        // A window of no session becoming key leaves the menu bar the client's own.
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: h.window)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: other)
        #expect(h.mainTitles == ["SRUI", "File", "Edit", "Window"])
    }

    @Test
    func aRemountPutsTheRebuiltWindowsMenusInTheMenuBar() throws {
        let h = try Harness()
        h.makeKey(h.window)
        let before = h.menuItem(Self.viewMenu)
        let old = h.window
        // Whatever window the Surface has is key: none while a remount tears the old one down.
        h.menuBar.keyWindow = { [weak h] in h?.renderer.registry.handle(for: Self.surfaceID)?.window }
        // A structural commit is applied in place (PX-073-G11): the same window, the same menus
        // in the menu bar, and the created item in its menu.
        let classifications = try h.commit([
            .createNode(id: 33, nodeType: .button, parentID: 30, properties: [(.label, .string("Clear All Tags"))]),
        ])
        #expect(classifications.contains { $0.isStructureAffecting })
        #expect(h.window === old)
        #expect(h.mainTitles == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        #expect(h.mainMenu.item(at: 3) === before)
        #expect(h.menuBar.menus(for: old).count == 2)
        #expect(h.handle(Self.processMenu).menu?.items.map(\.title) == ["Tag Selected", "Terminate…", "Clear All Tags"])

        // A remount (a resume's or a replacement's snapshot, §18) rebuilds the window; the new
        // one is key in its place and its menus replace the old window's.
        try h.renderer.mount(store: h.store)
        #expect(h.window !== old)
        h.menuBar.reconcile()
        #expect(h.mainTitles == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        #expect(h.mainMenu.item(at: 3) === h.menuItem(Self.viewMenu))
        #expect(h.mainMenu.item(at: 3) !== before)
        #expect(h.menuBar.menus(for: old).isEmpty)
        #expect(h.handle(Self.processMenu).menu?.items.map(\.title) == ["Tag Selected", "Terminate…", "Clear All Tags"])
    }

    @Test
    func aRemountKeepsTheFrameOfAWindowWithAToolbar() throws {
        let h = try Harness()
        // The user's frame is the whole window's, toolbar included (PX-073-G07).
        h.window.setFrame(NSRect(x: 80, y: 90, width: 940, height: 610), display: false)
        let placed = h.window.frame
        let old = h.window
        // A remount (a resume's or a replacement's snapshot, §18) rebuilds the window. Its Toolbar is
        // a child, attached after the remembered frame is restored, and AppKit grows a window by
        // its toolbar's height when it gets one: the rebuilt window still has its predecessor's
        // frame, however often it is rebuilt.
        for remount in 1...2 {
            try h.renderer.mount(store: h.store)
            #expect(h.window !== old)
            #expect(h.window.toolbar === h.nativeToolbar, "remount \(remount): the rebuilt window has its toolbar")
            #expect(h.window.frame == placed, "remount \(remount): frame \(h.window.frame), was \(placed)")
        }
    }

    @Test
    func menuItemsAreCommandsCheckItemsSeparatorsAndSubmenusWithTheirState() throws {
        let h = try Harness()
        let view = try #require(h.handle(Self.viewMenu).menu)
        #expect(view.title == "View")
        #expect(h.menuItem(Self.viewMenu).submenu === view)
        #expect(view.autoenablesItems == false)
        #expect(view.items.map(\.title) == ["Refresh Now", "As Process Tree", "", "Update Interval"])
        #expect(view.items.map(\.isSeparatorItem) == [false, false, true, false])
        #expect(view.items == [21, 22, 23, 24].map { h.menuItem(NodeId($0)) })

        // A Button is a command; a Toggle is a check item marked while its value is true.
        let command = h.menuItem(Self.refreshNow)
        #expect(command.state == .off)
        #expect(command.isEnabled)
        #expect(command.toolTip == "Samples every process now")
        #expect(h.menuItem(Self.asTree).state == .on)

        // A Menu in a Menu is a submenu.
        let interval = try #require(h.handle(Self.intervalMenu).menu)
        #expect(h.menuItem(Self.intervalMenu).submenu === interval)
        #expect(interval.items.map(\.title) == ["1 s", "2 s", "Other…"])
        #expect(interval.items.map(\.state) == [.on, .off, .off])

        // `shortcut` is the item's key equivalent, platform-formatted by AppKit.
        #expect(command.keyEquivalent == "r")
        #expect(command.keyEquivalentModifierMask == [.command])
        #expect(h.menuItem(Self.asTree).keyEquivalent == "t")
        #expect(h.menuItem(Self.otherInterval).keyEquivalent == "o")
        #expect(h.menuItem(Self.otherInterval).keyEquivalentModifierMask == [.command, .option])
        #expect(h.menuItem(Self.tagSelected).keyEquivalent == "")
        #expect(h.handle(Self.refreshNow).menuKeyEquivalent?.displayString == "⌘R")

        // §22.8: every item has a role, a title and its state.
        for id in [21, 22, 241, 242, 243, 31, 32, 51, 53] as [UInt64] {
            let item = h.menuItem(NodeId(id))
            #expect(item.accessibilityRole() == .menuItem, "node \(id)")
            #expect(item.accessibilityTitle()?.isEmpty == false, "node \(id)")
        }
        #expect(h.menuItem(Self.terminate).isEnabled == false)
        #expect(h.menuItem(Self.terminate).isAccessibilityEnabled() == false)
        #expect(h.menuItem(Self.tagSelected).isAccessibilityEnabled())
    }

    @Test
    func aTitleMarkEnabledStateVisibilityAndShortcutChangeInPlace() throws {
        let h = try Harness()
        h.makeKey(h.window)
        let window = h.window
        let items = h.itemIdentities()
        let menus = [20, 24, 30, 50].map { ObjectIdentifier(h.handle(NodeId($0)).menu!) }
        let classifications = try h.commit([
            .setProperty(id: Self.refreshNow, property: .label, value: .string("Refresh All Now")),
            .setProperty(id: Self.viewMenu, property: .label, value: .string("Display")),
            .setProperty(id: Self.asTree, property: .value, value: .bool(false)),
            .setProperty(id: Self.twoSeconds, property: .value, value: .bool(true)),
            .setProperty(id: Self.oneSecond, property: .value, value: .bool(false)),
            .setProperty(id: Self.terminate, property: .enabled, value: .bool(true)),
            .setProperty(id: Self.tagSelected, property: .enabled, value: .bool(false)),
            .setProperty(id: Self.tagSelected, property: .shortcut, value: .string("primary+shift+g")),
            .setProperty(id: Self.refreshNow, property: .shortcut, value: .string("primary+alt+r")),
            .setProperty(id: Self.intervalMenu, property: .visibility, value: .enumToken(.visibilityCollapsed)),
            .setProperty(id: Self.refreshNow, property: .accessibleDescription, value: .string("Now")),
        ])
        #expect(classifications.allSatisfy { !$0.isStructureAffecting })
        // Nothing was rebuilt: the window, every menu and every item is the object it was.
        #expect(h.window === window)
        #expect(h.itemIdentities() == items)
        #expect([20, 24, 30, 50].map { ObjectIdentifier(h.handle(NodeId($0)).menu!) } == menus)

        #expect(h.menuItem(Self.refreshNow).title == "Refresh All Now")
        #expect(h.menuItem(Self.viewMenu).title == "Display")
        #expect(h.handle(Self.viewMenu).menu?.title == "Display")
        #expect(h.mainTitles == ["SRUI", "File", "Edit", "Display", "Process", "Window"])
        #expect(h.menuItem(Self.asTree).state == .off)
        #expect(h.menuItem(Self.oneSecond).state == .off)
        #expect(h.menuItem(Self.twoSeconds).state == .on)
        #expect(h.menuItem(Self.terminate).isEnabled)
        #expect(h.menuItem(Self.tagSelected).isEnabled == false)
        #expect(h.menuItem(Self.tagSelected).keyEquivalent == "g")
        #expect(h.menuItem(Self.tagSelected).keyEquivalentModifierMask == [.command, .shift])
        #expect(h.menuItem(Self.refreshNow).keyEquivalent == "r")
        #expect(h.menuItem(Self.refreshNow).keyEquivalentModifierMask == [.command, .option])
        #expect(h.menuItem(Self.intervalMenu).isHidden)
        #expect(h.menuItem(Self.refreshNow).toolTip == "Now")

        // The old key is dead and the new one live.
        #expect(h.press(try h.key("r", [.command], keyCode: Self.keyR)) == (false, false))
        #expect(h.interactions.isEmpty)
        #expect(h.press(try h.key("r", [.command, .option], keyCode: Self.keyR)) == (false, true))
        #expect(h.interactions == [.activate(nodeID: Self.refreshNow)])

        // Clearing restores each default.
        try h.commit([
            .clearProperty(id: Self.refreshNow, property: .shortcut),
            .clearProperty(id: Self.intervalMenu, property: .visibility),
            .clearProperty(id: Self.tagSelected, property: .enabled),
            .clearProperty(id: Self.twoSeconds, property: .value),
            .clearProperty(id: Self.refreshNow, property: .label),
        ])
        #expect(h.menuItem(Self.refreshNow).keyEquivalent == "")
        #expect(h.handle(Self.refreshNow).menuKeyEquivalent == nil)
        #expect(!h.menuItem(Self.intervalMenu).isHidden)
        #expect(h.menuItem(Self.tagSelected).isEnabled)
        #expect(h.menuItem(Self.twoSeconds).state == .off)
        #expect(h.menuItem(Self.refreshNow).title == "")
        #expect(h.itemIdentities() == items)
    }

    @Test
    func aMenuCommandAndItsShortcutEachSendExactlyOneEventAsTheContentControlDoes() throws {
        let h = try Harness()
        h.makeKey(h.window)

        // The content Button's click, for comparison: one ACTIVATE naming its node.
        h.click(h.button(Self.contentButton))
        #expect(h.interactions == [.activate(nodeID: Self.contentButton)])
        // Both are sent by the same trampoline type through the same callback.
        #expect(h.menuItem(Self.refreshNow).target is ActionTrampoline)
        #expect(h.button(Self.contentButton).target is ActionTrampoline)

        // Choosing the command from its menu: one ACTIVATE.
        h.interactions = []
        h.choose(h.menuItem(Self.refreshNow))
        #expect(h.interactions == [.activate(nodeID: Self.refreshNow)])

        // Its shortcut: the Surface does not claim it (no router binding), the main menu fires it
        // once. Were the item also bound in the router, the window would consume the key.
        h.interactions = []
        #expect(h.handle(Self.refreshNow).shortcutBinding == nil)
        let commandR = try h.key("r", [.command], keyCode: Self.keyR)
        #expect(h.renderer.shortcutRouter.boundHandles(for: commandR, in: h.window).isEmpty)
        #expect(h.press(commandR) == (false, true))
        #expect(h.interactions == [.activate(nodeID: Self.refreshNow)])

        // A check item: the mark flips at once, then one VALUE_CHANGED carries the new value,
        // exactly as the content Toggle's click does.
        h.interactions = []
        h.clickToggle(h.button(Self.contentToggle))
        #expect(h.interactions == [.valueChanged(nodeID: Self.contentToggle, value: .bool(true))])
        h.interactions = []
        h.choose(h.menuItem(Self.asTree))
        #expect(h.menuItem(Self.asTree).state == .off)
        #expect(h.interactions == [.valueChanged(nodeID: Self.asTree, value: .bool(false))])
        h.interactions = []
        #expect(h.press(try h.key("t", [.command], keyCode: Self.keyT)) == (false, true))
        #expect(h.menuItem(Self.asTree).state == .on)
        #expect(h.interactions == [.valueChanged(nodeID: Self.asTree, value: .bool(true))])

        // A command in a submenu.
        h.interactions = []
        #expect(h.press(try h.key("o", [.command, .option], keyCode: Self.keyO)) == (false, true))
        #expect(h.interactions == [.activate(nodeID: Self.otherInterval)])

        // The server enforces a one-of-many rule itself: choosing "2 s" marks it and reports it,
        // and "1 s" keeps its mark until the server's commit clears it.
        h.interactions = []
        h.choose(h.menuItem(Self.twoSeconds))
        #expect(h.interactions == [.valueChanged(nodeID: Self.twoSeconds, value: .bool(true))])
        #expect(h.menuItem(Self.oneSecond).state == .on)
        try h.commit([
            .setProperty(id: Self.twoSeconds, property: .value, value: .bool(true)),
            .setProperty(id: Self.oneSecond, property: .value, value: .bool(false)),
        ])
        #expect([h.menuItem(Self.oneSecond).state, h.menuItem(Self.twoSeconds).state] == [.off, .on])
        // A committed value sends nothing.
        #expect(h.interactions == [.valueChanged(nodeID: Self.twoSeconds, value: .bool(true))])
    }

    @Test
    func aMenuShortcutDoesNothingWhileItsWindowsMenusAreNotInTheMenuBar() throws {
        let h = try Harness()
        // Not key: the main menu holds no server item, so the key reaches nothing.
        #expect(h.press(try h.key("r", [.command], keyCode: Self.keyR)) == (false, false))
        #expect(h.interactions.isEmpty)
        h.makeKey(h.window)
        #expect(h.press(try h.key("r", [.command], keyCode: Self.keyR)) == (false, true))
        #expect(h.interactions == [.activate(nodeID: Self.refreshNow)])
    }

    @Test
    func aDisabledOrHiddenItemAndAnItemOfAHiddenMenuSendNothing() throws {
        let h = try Harness()
        h.makeKey(h.window)
        let commandR = try h.key("r", [.command], keyCode: Self.keyR)
        let other = try h.key("o", [.command, .option], keyCode: Self.keyO)

        try h.commit([.setProperty(id: Self.refreshNow, property: .enabled, value: .bool(false))])
        _ = h.press(commandR)
        h.choose(h.menuItem(Self.refreshNow))
        #expect(h.interactions.isEmpty)

        // AppKit fires the key equivalent of a hidden item and of an item in a hidden menu; the
        // renderer refuses both from the committed tree.
        try h.commit([
            .clearProperty(id: Self.refreshNow, property: .enabled),
            .setProperty(id: Self.refreshNow, property: .visibility, value: .enumToken(.visibilityHidden)),
            .setProperty(id: Self.intervalMenu, property: .visibility, value: .enumToken(.visibilityCollapsed)),
        ])
        #expect(h.menuItem(Self.refreshNow).isHidden)
        #expect(h.menuItem(Self.intervalMenu).isHidden)
        _ = h.press(commandR)
        _ = h.press(other)
        #expect(h.interactions.isEmpty)

        try h.commit([
            .clearProperty(id: Self.refreshNow, property: .visibility),
            .setProperty(id: Self.intervalMenu, property: .visibility, value: .enumToken(.visibilityVisible)),
            // The whole menu hidden: its title leaves the menu bar and its commands are dead.
            .setProperty(id: Self.viewMenu, property: .visibility, value: .enumToken(.visibilityHidden)),
        ])
        #expect(h.menuItem(Self.viewMenu).isHidden)
        _ = h.press(commandR)
        _ = h.press(other)
        #expect(h.interactions.isEmpty)

        try h.commit([.clearProperty(id: Self.viewMenu, property: .visibility)])
        _ = h.press(commandR)
        _ = h.press(other)
        #expect(h.interactions == [.activate(nodeID: Self.refreshNow), .activate(nodeID: Self.otherInterval)])
    }

    @Test
    func aReservedCombinationIsNeverAMenuItemsKeyEquivalent() throws {
        let h = try Harness(Self.base + [
            .createNode(id: 34, nodeType: .button, parentID: 30, properties: [
                (.label, .string("Copy Command Line")), (.shortcut, .string("primary+c")),
            ]),
        ])
        h.makeKey(h.window)
        let handle = h.handle(34)
        #expect(h.menuItem(34).keyEquivalent == "")
        #expect(handle.menuKeyEquivalent == nil)
        #expect(handle.shortcutBinding == nil)
        guard case .reserved(_, let shortcut, _)? = handle.shortcutDiagnostic else {
            Issue.record("expected a reserved diagnostic, got \(String(describing: handle.shortcutDiagnostic))")
            return
        }
        #expect(shortcut == "primary+c")
        // Command-C reaches neither the Surface nor a server item: it stays the Edit menu's.
        #expect(h.press(try h.key("c", [.command], keyCode: Self.keyC)) == (false, false))
        #expect(h.interactions.isEmpty)
        // The command is still reachable from its menu.
        h.choose(h.menuItem(34))
        #expect(h.interactions == [.activate(nodeID: 34)])
    }

    // MARK: - Context menu

    @Test
    func aContextMenuOpensOnItsCollectionWithItsCommands() throws {
        let h = try Harness()
        let menu = try #require(h.handle(Self.contextMenu).menu)
        let controller = try #require(h.handle(Self.contextMenu).modelAdapter as? ContextMenuController)
        // The collection's native view owns the menu: right-click and Control-click ask it
        // (`menu(for:)`), and so do the keyboard's and VoiceOver's routes, which AppKit offers for
        // a view that has a menu.
        #expect(h.table.menu === menu)
        #expect(controller.isAttached)
        #expect(h.table.accessibilityActionNames().contains(.showMenu))
        #expect(menu.items.map(\.title) == ["Tag", "", "Terminate…"])
        #expect(menu.items.map(\.isSeparatorItem) == [false, true, false])
        #expect(menu.items.map(\.isEnabled) == [true, true, false])
        #expect(menu.autoenablesItems == false)
        // It is no part of the menu bar.
        h.makeKey(h.window)
        #expect(!h.mainTitles.contains("Process") || h.mainMenu.items.allSatisfy { $0.submenu !== menu })
        #expect(h.menuBar.installedItems.allSatisfy { $0.submenu !== menu })

        // A right-click on a row outside the selection: AppKit names the row, and the row is
        // selected through the collection's own path before the menu opens, reported once.
        h.table.reloadData()
        h.layout()
        let rowRect = h.table.rect(ofRow: 3)
        let point = h.table.convert(NSPoint(x: rowRect.midX, y: rowRect.midY), to: nil)
        let rightClick = try #require(NSEvent.mouseEvent(
            with: .rightMouseDown, location: point, modifierFlags: [], timestamp: 0,
            windowNumber: h.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
        ))
        #expect(h.table.menu(for: rightClick) === menu)
        #expect(h.table.clickedRow == 3)
        #expect(h.table.selectedRowIndexes.isEmpty)
        menu.delegate?.menuNeedsUpdate?(menu)
        #expect(Array(h.table.selectedRowIndexes) == [3])
        #expect(h.interactions.count == 1)
        #expect(h.interactions == [.selectionChanged(nodeID: Self.tableID, itemID: 103)])

        // Opening it again on the selected row changes nothing.
        #expect(h.table.menu(for: rightClick) === menu)
        menu.delegate?.menuNeedsUpdate?(menu)
        #expect(h.interactions.count == 1)

        // Choosing a command: one ACTIVATE. A disabled one: nothing.
        h.interactions = []
        h.choose(h.menuItem(Self.contextTag))
        h.choose(h.menuItem(Self.contextTerminate))
        #expect(h.interactions == [.activate(nodeID: Self.contextTag)])
    }

    @Test
    func aContextMenuItemsShortcutIsFiredOnceByTheRouterWhileItsWindowIsKey() throws {
        let h = try Harness()
        h.makeKey(h.window)
        // It is the item's key equivalent, shown in the open menu, and no main menu holds it, so
        // the router is its one path.
        #expect(h.menuItem(Self.contextTag).keyEquivalent == "t")
        #expect(h.menuItem(Self.contextTag).keyEquivalentModifierMask == [.command, .shift])
        #expect(h.handle(Self.contextTag).shortcutBinding != nil)
        let event = try h.key("t", [.command, .shift], keyCode: Self.keyT)
        #expect(h.press(event) == (true, false))
        #expect(h.interactions == [.activate(nodeID: Self.contextTag)])

        h.renderer.shortcutRouter.isWindowKey = { _ in false }
        #expect(h.press(event) == (false, false))
        #expect(h.interactions == [.activate(nodeID: Self.contextTag)])
    }

    @Test
    func aContextMenuIsDetachedWhileDisabledOrHiddenAndAttachesInPlace() throws {
        let h = try Harness()
        let menu = try #require(h.handle(Self.contextMenu).menu)
        try h.commit([.setProperty(id: Self.contextMenu, property: .enabled, value: .bool(false))])
        #expect(h.table.menu == nil)
        try h.commit([
            .clearProperty(id: Self.contextMenu, property: .enabled),
            .setProperty(id: Self.contextMenu, property: .visibility, value: .enumToken(.visibilityCollapsed)),
        ])
        #expect(h.table.menu == nil)
        let classifications = try h.commit([.clearProperty(id: Self.contextMenu, property: .visibility)])
        #expect(classifications.allSatisfy { !$0.isStructureAffecting })
        #expect(h.table.menu === menu)
    }

    /// A disabled Menu keeps its enabled commands from acting by keyboard too, wherever it stands:
    /// a context menu (the router's path), a submenu and a menu-bar menu (the main menu's path).
    @Test
    func aCommandOfADisabledMenuSendsNothingByItsShortcut() throws {
        let h = try Harness()
        h.makeKey(h.window)
        let tag = try h.key("t", [.command, .shift], keyCode: Self.keyT)
        let commandR = try h.key("r", [.command], keyCode: Self.keyR)
        let tree = try h.key("t", [.command], keyCode: Self.keyT)
        let other = try h.key("o", [.command, .option], keyCode: Self.keyO)

        try h.commit([
            .setProperty(id: Self.contextMenu, property: .enabled, value: .bool(false)),
            .setProperty(id: Self.intervalMenu, property: .enabled, value: .bool(false)),
        ])
        // AppKit reports an item of a disabled menu as disabled (macOS 26); the refusal is the
        // committed tree's, so it does not depend on that.
        let router = h.renderer.shortcutRouter
        #expect(router.committedRefusal(for: Self.contextTag) == .disabled)
        #expect(router.committedRefusal(for: Self.otherInterval) == .disabled)
        #expect(router.committedRefusal(for: Self.refreshNow) == nil)
        _ = h.press(tag)
        #expect(h.renderer.shortcutRouter.lastRefusal == .disabled)
        _ = h.press(other)
        #expect(h.interactions.isEmpty)

        // The menu above the submenu disabled instead; its check item does not flip either.
        try h.commit([
            .clearProperty(id: Self.contextMenu, property: .enabled),
            .clearProperty(id: Self.intervalMenu, property: .enabled),
            .setProperty(id: Self.viewMenu, property: .enabled, value: .bool(false)),
        ])
        _ = h.press(commandR)
        _ = h.press(tree)
        _ = h.press(other)
        #expect(h.interactions.isEmpty)
        #expect(h.menuItem(Self.asTree).state == .on)

        try h.commit([.clearProperty(id: Self.viewMenu, property: .enabled)])
        _ = h.press(tag)
        _ = h.press(commandR)
        _ = h.press(other)
        #expect(h.interactions == [
            .activate(nodeID: Self.contextTag), .activate(nodeID: Self.refreshNow),
            .activate(nodeID: Self.otherInterval),
        ])
    }

    /// The commands of a context menu act on their collection, so their shortcuts answer only
    /// while the Tabs page that holds the collection is the shown one.
    @Test
    func aContextMenuShortcutAnswersOnlyWhileItsCollectionsTabsPageIsShown() throws {
        let h = try Harness([
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 2, nodeType: .tabs, parentID: 1, properties: [(.value, .itemID(tabsPageItemID(3)))]),
            .createNode(id: 3, nodeType: .column, parentID: 2, properties: [(.label, .string("One"))]),
            .createNode(id: 4, nodeType: .column, parentID: 2, properties: [(.label, .string("Two"))]),
            .createNode(id: 5, nodeType: .table, parentID: 4, properties: [
                (.items, .list([.string("one"), .string("two")])),
                (.selectionMode, .enumToken(.selectionModeSingle)),
            ]),
            .createNode(id: 50, nodeType: .menu, parentID: 5, properties: [(.label, .string("Row"))]),
            .createNode(id: 51, nodeType: .button, parentID: 50, properties: [
                (.label, .string("Tag")), (.shortcut, .string("primary+shift+t")),
            ]),
            .createNode(id: 52, nodeType: .menu, parentID: 50, properties: [(.label, .string("More"))]),
            .createNode(id: 53, nodeType: .button, parentID: 52, properties: [
                (.label, .string("Other")), (.shortcut, .string("primary+alt+o")),
            ]),
        ])
        h.makeKey(h.window)
        let tag = try h.key("t", [.command, .shift], keyCode: Self.keyT)
        let other = try h.key("o", [.command, .option], keyCode: Self.keyO)
        for event in [tag, other] {
            #expect(h.press(event) == (false, false))
            #expect(h.renderer.shortcutRouter.lastRefusal == .hidden)
        }
        #expect(h.interactions.isEmpty)

        // The user's own switch to the page, before any commit.
        let tabs = try #require(h.view(2) as? SemanticTabsView)
        tabs.strip.selectedSegment = 1
        #expect(tabs.strip.sendAction(try #require(tabs.strip.action), to: tabs.strip.target))
        #expect(h.press(tag) == (true, false))
        #expect(h.press(other) == (true, false))
        #expect(h.interactions.suffix(2) == [.activate(nodeID: 51), .activate(nodeID: 53)])
    }

    @Test(arguments: [TypeRef.list, .table, .tree])
    func everyCollectionTypeHostsAContextMenu(host: TypeRef) throws {
        let h = try Harness([
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 5, nodeType: host, parentID: 1, properties: [
                (.items, .list([.string("one"), .string("two")])),
                (.selectionMode, .enumToken(.selectionModeSingle)),
            ]),
            .createNode(id: 50, nodeType: .menu, parentID: 5, properties: [(.label, .string("Row"))]),
            .createNode(id: 51, nodeType: .button, parentID: 50, properties: [(.label, .string("Tag"))]),
        ])
        let native = try #require((h.view(5) as? NSScrollView)?.documentView as? NSTableView)
        #expect(native.menu === h.handle(50).menu)
        #expect(native.menu?.items.map(\.title) == ["Tag"])
        h.choose(h.menuItem(51))
        #expect(h.interactions == [.activate(nodeID: 51)])
    }

    // MARK: - Toolbar

    @Test
    func theToolbarHostsEveryAdmittedItemKindInDocumentOrder() throws {
        let h = try Harness()
        let toolbar = try #require(h.window.toolbar)
        #expect(toolbar === h.nativeToolbar)
        #expect(h.window.toolbarStyle == .unified)
        #expect(toolbar.allowsUserCustomization == false)
        #expect(toolbar.autosavesConfiguration == false)
        #expect(toolbar.displayMode == .iconOnly)
        #expect(toolbar.isVisible)
        let id = ToolbarController.itemIdentifier(for:)
        #expect(toolbar.items.map(\.itemIdentifier) == [
            id(Self.pause), id(Self.graphs), id(Self.mode), .flexibleSpace,
            id(Self.savedView), id(Self.filter), id(Self.refresh),
        ])
        #expect(h.toolbarController.shownNodeIDs == [11, 12, 13, 14, 15, 16, 17])
        for node in [11, 12, 13, 15, 16, 17] as [UInt64] {
            #expect(toolbar.items.contains { $0 === h.handle(NodeId(node)).toolbarItem }, "node \(node)")
        }
        // A Spacer is AppKit's own flexible space.
        #expect(h.handle(Self.space).toolbarItem == nil)

        // Button with an icon: a toolbar push button drawing the system symbol, no title beside.
        let pause = h.button(Self.pause)
        #expect(h.handle(Self.pause).toolbarItem?.view === pause)
        #expect(pause.bezelStyle == .toolbar)
        #expect(pause.image != nil)
        #expect(pause.imagePosition == .imageOnly)
        #expect(h.handle(Self.pause).icon == .pause)

        // Toggle: push-on/push-off, pressed while its value is true.
        let graphs = h.button(Self.graphs)
        #expect(h.handle(Self.graphs).toolbarItem?.view === graphs)
        #expect(graphs.bezelStyle == .toolbar)
        #expect(graphs.isBordered)
        #expect(graphs.state == .on)
        #expect(graphs.imagePosition == .imageOnly)

        // ChoiceGroup: a segmented control. Select: a pop-up button.
        let group = try #require(h.view(Self.mode) as? SemanticChoiceGroupView)
        #expect(group.presentation == .segmented)
        #expect(group.segmentedControl?.segmentCount == 2)
        #expect(group.segmentedControl?.selectedSegment == 0)
        let select = try #require(h.view(Self.savedView) as? SemanticSelectButton)
        #expect(select.itemTitles == ["Default", "Busy", "Mine"])
        #expect(select.indexOfSelectedItem == 0)

        // TextInput with the search role: the field of an `NSSearchToolbarItem`.
        let search = try #require(h.handle(Self.filter).toolbarItem as? NSSearchToolbarItem)
        let field = try #require(h.view(Self.filter) as? NSSearchField)
        #expect(search.searchField === field)
        #expect(field.placeholderString == "Filter")
        #expect(h.handle(Self.filter).textAdapter != nil)

        // A Button without an icon draws its title.
        let refresh = h.button(Self.refresh)
        #expect(refresh.title == "Refresh")
        #expect(refresh.image == nil)
        #expect(refresh.imagePosition == .noImage)
        #expect(refresh.bezelStyle == .toolbar)
    }

    @Test
    func everyToolbarItemHasALabelATooltipARoleAndItsState() throws {
        let h = try Harness()
        // The node's label is the item's label (its title in the overflow menu), its tooltip and
        // its accessibility label.
        for (node, label) in [(UInt64(11), "Pause"), (12, "Graphs"), (13, "Mode"), (15, "Saved view"), (16, "Filter"), (17, "Refresh")] {
            let item = try #require(h.handle(NodeId(node)).toolbarItem)
            #expect(item.label == label)
            #expect(item.toolTip?.hasPrefix(label) == true, "node \(node): \(item.toolTip ?? "nil")")
            #expect(h.handle(NodeId(node)).accessibilityMetadata.label == label)
        }
        // The tooltip carries the shortcut and, after the name, the description.
        #expect(h.handle(Self.pause).toolbarItem?.toolTip == "Pause (⌥⌘P)\nStops the display updating")
        #expect(h.handle(Self.graphs).toolbarItem?.toolTip == "Graphs")

        // §22.8: an `NSControl`'s accessibility element is its cell.
        let pause = try #require(h.button(Self.pause).cell)
        #expect(pause.accessibilityRole() == .button)
        #expect(pause.accessibilityLabel() == "Pause")
        #expect(pause.isAccessibilityEnabled())
        let graphs = try #require(h.button(Self.graphs).cell)
        #expect(graphs.accessibilityRole() == .checkBox)
        #expect(graphs.accessibilityLabel() == "Graphs")
        #expect(graphs.accessibilityValue() as? Int == 1)
        let group = try #require((h.view(Self.mode) as? SemanticChoiceGroupView)?.segmentedControl?.cell)
        #expect(group.accessibilityRole() == .radioGroup)
        #expect(group.accessibilityLabel() == "Mode")
        let select = try #require((h.view(Self.savedView) as? NSPopUpButton)?.cell)
        #expect(select.accessibilityRole() == .popUpButton)
        #expect(h.view(Self.savedView).accessibilityLabel() == "Saved view")
        let field = try #require(h.view(Self.filter) as? NSSearchField)
        #expect(field.accessibilityLabel() == "Filter")
        #expect(field.cell?.accessibilityRole() == .textField)
        let refresh = try #require(h.button(Self.refresh).cell)
        #expect(refresh.accessibilityRole() == .button)
        #expect(refresh.isAccessibilityEnabled() == false)
    }

    @Test
    func toolbarItemsUpdateInPlace() throws {
        let h = try Harness()
        let window = h.window
        let toolbar = h.nativeToolbar
        let views = h.identities(Self.everyNode)
        let items = [11, 12, 13, 15, 16, 17].map { ObjectIdentifier(h.handle(NodeId($0)).toolbarItem!) }
        let pauseImage = try #require(h.button(Self.pause).image)

        let classifications = try h.commit([
            // Pause becomes Resume: label and icon together.
            .batchPropertySet(id: Self.pause, properties: [
                (.label, .string("Resume")), (.icon, Self.icon(.resume)),
            ]),
            .setProperty(id: Self.graphs, property: .value, value: .bool(false)),
            .setProperty(id: Self.mode, property: .value, value: Self.item(2)),
            .batchPropertySet(id: Self.savedView, properties: [
                (.items, Self.choices([(10, "Default"), (13, "Wide")])), (.value, Self.item(13)),
            ]),
            .setProperty(id: Self.refresh, property: .enabled, value: .bool(true)),
            .setProperty(id: Self.refresh, property: .label, value: .string("Refresh Now")),
            .setProperty(id: Self.filter, property: .placeholder, value: .string("Filter processes")),
            .setProperty(id: Self.pause, property: .enabled, value: .bool(false)),
        ])
        #expect(classifications.allSatisfy { !$0.isStructureAffecting })
        #expect(h.window === window)
        #expect(h.window.toolbar === toolbar)
        #expect(h.identities(Self.everyNode) == views)
        #expect([11, 12, 13, 15, 16, 17].map { ObjectIdentifier(h.handle(NodeId($0)).toolbarItem!) } == items)

        let pause = h.button(Self.pause)
        #expect(h.handle(Self.pause).icon == .resume)
        #expect(pause.image != nil)
        #expect(pause.image !== pauseImage)
        #expect(pause.image?.tiffRepresentation != pauseImage.tiffRepresentation)
        #expect(pause.title == "Resume")
        #expect(h.handle(Self.pause).toolbarItem?.label == "Resume")
        #expect(h.handle(Self.pause).toolbarItem?.toolTip == "Resume (⌥⌘P)\nStops the display updating")
        #expect(pause.cell?.accessibilityLabel() == "Resume")
        #expect(pause.isEnabled == false)
        #expect(h.handle(Self.pause).toolbarItem?.isEnabled == false)
        #expect(h.button(Self.graphs).state == .off)
        #expect(h.button(Self.graphs).cell?.accessibilityValue() as? Int == 0)
        #expect((h.view(Self.mode) as? SemanticChoiceGroupView)?.segmentedControl?.selectedSegment == 1)
        #expect((h.view(Self.savedView) as? NSPopUpButton)?.itemTitles == ["Default", "Wide"])
        #expect((h.view(Self.savedView) as? NSPopUpButton)?.titleOfSelectedItem == "Wide")
        #expect(h.button(Self.refresh).isEnabled)
        #expect(h.button(Self.refresh).title == "Refresh Now")
        #expect(h.handle(Self.refresh).toolbarItem?.isEnabled == true)
        #expect((h.view(Self.filter) as? NSSearchField)?.placeholderString == "Filter processes")

        // Clearing the icon draws the title; setting one again draws the symbol.
        try h.commit([.clearProperty(id: Self.pause, property: .icon)])
        #expect(pause.image == nil)
        #expect(pause.imagePosition == .noImage)
        #expect(pause.title == "Resume")
        #expect(pause.bezelStyle == .toolbar)

        // A committed value sent nothing.
        #expect(h.interactions.isEmpty)
    }

    @Test
    func aToolbarItemThatIsNotShownLeavesTheToolbarAndComesBackInPlace() throws {
        let h = try Harness()
        let id = ToolbarController.itemIdentifier(for:)
        let toolbar = h.nativeToolbar
        let graphsItem = try #require(h.handle(Self.graphs).toolbarItem)
        let classifications = try h.commit([
            .setProperty(id: Self.graphs, property: .visibility, value: .enumToken(.visibilityCollapsed)),
            .setProperty(id: Self.space, property: .visibility, value: .enumToken(.visibilityHidden)),
        ])
        #expect(classifications.allSatisfy { !$0.isStructureAffecting })
        #expect(toolbar.items.map(\.itemIdentifier) == [
            id(Self.pause), id(Self.mode), id(Self.savedView), id(Self.filter), id(Self.refresh),
        ])
        try h.commit([
            .clearProperty(id: Self.graphs, property: .visibility),
            .setProperty(id: Self.space, property: .visibility, value: .enumToken(.visibilityVisible)),
        ])
        #expect(toolbar.items.map(\.itemIdentifier) == [
            id(Self.pause), id(Self.graphs), id(Self.mode), .flexibleSpace,
            id(Self.savedView), id(Self.filter), id(Self.refresh),
        ])
        #expect(toolbar.items[1] === graphsItem)
        #expect(h.window.toolbar === toolbar)

        // The Toolbar's own visibility shows or hides the whole strip.
        try h.commit([.setProperty(id: Self.toolbarID, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(toolbar.isVisible == false)
        try h.commit([.clearProperty(id: Self.toolbarID, property: .visibility)])
        #expect(toolbar.isVisible)
    }

    @Test
    func eachToolbarItemSendsExactlyOneEventPerUserChange() throws {
        let h = try Harness()

        h.click(h.button(Self.pause))
        #expect(h.interactions == [.activate(nodeID: Self.pause)])

        h.interactions = []
        h.clickToggle(h.button(Self.graphs))
        #expect(h.interactions == [.valueChanged(nodeID: Self.graphs, value: .bool(false))])

        h.interactions = []
        let segments = try #require((h.view(Self.mode) as? SemanticChoiceGroupView)?.segmentedControl)
        segments.selectedSegment = 1
        segments.sendAction(segments.action, to: segments.target)
        #expect(h.interactions == [.selectionChanged(nodeID: Self.mode, itemID: 2)])
        // The selected segment again: nothing.
        segments.sendAction(segments.action, to: segments.target)
        #expect(h.interactions.count == 1)

        h.interactions = []
        let popUp = try #require(h.view(Self.savedView) as? NSPopUpButton)
        popUp.selectItem(at: 2)
        popUp.sendAction(popUp.action, to: popUp.target)
        #expect(h.interactions == [.selectionChanged(nodeID: Self.savedView, itemID: 12)])

        // The search field is the node's editor: typing sends the existing TEXT_EDIT.
        h.interactions = []
        let field = try #require(h.view(Self.filter) as? NSSearchField)
        field.stringValue = "rdash"
        h.handle(Self.filter).textAdapter?.notifyTextDidChangeForTests()
        #expect(h.interactions.count == 1)
        guard case .textEdit(let nodeID, let text, _, _)? = h.interactions.first else {
            Issue.record("expected TEXT_EDIT, got \(h.interactions)")
            return
        }
        #expect(nodeID == Self.filter)
        #expect(text == "rdash")

        // A disabled item sends nothing.
        h.interactions = []
        h.click(h.button(Self.refresh))
        #expect(h.interactions.isEmpty)
    }

    @Test
    func toolbarShortcutsActivateAButtonAndFocusTheSearchField() throws {
        let h = try Harness()
        h.makeKey(h.window)
        // A toolbar Button's shortcut: the router fires the button's own action, once.
        #expect(h.press(try h.key("p", [.command, .option], keyCode: Self.keyP)) == (true, false))
        #expect(h.interactions == [.activate(nodeID: Self.pause)])

        // The search field's shortcut moves focus to it and sends nothing.
        h.interactions = []
        let field = try #require(h.view(Self.filter) as? NSSearchField)
        #expect(field.currentEditor() == nil)
        #expect(h.press(try h.key("f", [.command, .option], keyCode: Self.keyF)) == (true, false))
        #expect(field.currentEditor() != nil)
        #expect(h.window.firstResponder === field.currentEditor())
        #expect(h.interactions.isEmpty)
    }

    @Test
    func theOverflowMenuEntriesAreTitledByTheLabelAndActAsTheItemsDo() throws {
        let h = try Harness()
        // A Button: a command titled by the label.
        let pause = try #require(h.handle(Self.pause).toolbarItem?.menuFormRepresentation)
        #expect(pause.title == "Pause")
        let pauseTarget = try #require(pause.target as? NSMenuItemValidation)
        #expect(pauseTarget.validateMenuItem(pause))
        NSApp.sendAction(try #require(pause.action), to: pause.target, from: pause)
        #expect(h.interactions == [.activate(nodeID: Self.pause)])

        // A disabled Button's entry is not enabled.
        let refresh = try #require(h.handle(Self.refresh).toolbarItem?.menuFormRepresentation)
        #expect(refresh.title == "Refresh")
        #expect((refresh.target as? NSMenuItemValidation)?.validateMenuItem(refresh) == false)
        NSApp.sendAction(try #require(refresh.action), to: refresh.target, from: refresh)
        #expect(h.interactions.count == 1)

        // A Toggle: a check item showing the value; choosing it flips the control and reports once.
        h.interactions = []
        let graphs = try #require(h.handle(Self.graphs).toolbarItem?.menuFormRepresentation)
        #expect(graphs.title == "Graphs")
        #expect(graphs.state == .on)
        NSApp.sendAction(try #require(graphs.action), to: graphs.target, from: graphs)
        #expect(h.button(Self.graphs).state == .off)
        #expect(h.interactions == [.valueChanged(nodeID: Self.graphs, value: .bool(false))])
        // The mark follows the control whenever AppKit asks for the entry, as it does to build
        // the overflow menu: after the user's own click on the control, and after a commit.
        #expect(h.handle(Self.graphs).toolbarItem?.menuFormRepresentation?.state == .off)
        h.clickToggle(h.button(Self.graphs))
        #expect(h.handle(Self.graphs).toolbarItem?.menuFormRepresentation?.state == .on)
        try h.commit([.setProperty(id: Self.graphs, property: .value, value: .bool(false))])
        #expect(graphs.state == .off)
        h.interactions = []

        // A ChoiceGroup and a Select: a submenu of the choices, the selected one marked.
        h.interactions = []
        let mode = try #require(h.handle(Self.mode).toolbarItem?.menuFormRepresentation)
        #expect(mode.title == "Mode")
        let modeMenu = try #require(mode.submenu)
        modeMenu.delegate?.menuNeedsUpdate?(modeMenu)
        #expect(modeMenu.items.map(\.title) == ["Live", "History"])
        #expect(modeMenu.items.map(\.state) == [.on, .off])
        NSApp.sendAction(try #require(modeMenu.items[1].action), to: modeMenu.items[1].target, from: modeMenu.items[1])
        #expect(h.interactions == [.selectionChanged(nodeID: Self.mode, itemID: 2)])
        #expect((h.view(Self.mode) as? SemanticChoiceGroupView)?.segmentedControl?.selectedSegment == 1)

        h.interactions = []
        let saved = try #require(h.handle(Self.savedView).toolbarItem?.menuFormRepresentation?.submenu)
        saved.delegate?.menuNeedsUpdate?(saved)
        #expect(saved.items.map(\.title) == ["Default", "Busy", "Mine"])
        NSApp.sendAction(try #require(saved.items[1].action), to: saved.items[1].target, from: saved.items[1])
        #expect(h.interactions == [.selectionChanged(nodeID: Self.savedView, itemID: 11)])
        #expect((h.view(Self.savedView) as? NSPopUpButton)?.titleOfSelectedItem == "Busy")

        // The label changes the entry's title in place.
        try h.commit([.setProperty(id: Self.pause, property: .label, value: .string("Resume"))])
        #expect(h.handle(Self.pause).toolbarItem?.menuFormRepresentation === pause)
        #expect(pause.title == "Resume")
    }

    @Test
    func aToolbarChoiceGroupStaysSegmentedWhateverItsChoices() throws {
        let h = try Harness()
        let many = (1...7).map { (UInt64($0), "Every \($0 * 250) milliseconds") }
        // In content these choices are a column of radio buttons; a toolbar has no room for one.
        #expect(ChoiceGroupPresentation(for: many.map { Choice(itemID: ItemId($0.0), title: $0.1) }) == .radioButtons)
        try h.commit([.batchPropertySet(id: Self.mode, properties: [
            (.items, Self.choices(many)), (.value, Self.item(3)),
        ])])
        let group = try #require(h.view(Self.mode) as? SemanticChoiceGroupView)
        #expect(group.presentation == .segmented)
        #expect(group.segmentedControl?.segmentCount == 7)
        #expect(group.radioButtons.isEmpty)
    }

    // MARK: - Stale sessions

    @Test
    func everyToolbarItemAndServerMenuItemIsDisabledWhileTheSessionIsStale() throws {
        let h = try Harness()
        h.makeKey(h.window)
        let menuItems: [NodeId] = [21, 22, 241, 242, 243, 31, 32, 51, 53]
        let controls: [NodeId] = [11, 12, 15, 16, 17]
        let group = try #require(h.view(Self.mode) as? SemanticChoiceGroupView)
        let published = menuItems.map { h.menuItem($0).isEnabled }
        #expect(published == [true, true, true, true, true, true, false, true, false])

        h.renderer.setSessionWindowStatus(Self.stale)
        for id in menuItems {
            #expect(h.menuItem(id).isEnabled == false, "menu item \(id)")
            #expect(h.menuItem(id).isAccessibilityEnabled() == false, "menu item \(id)")
        }
        for id in controls {
            #expect((h.view(id) as? NSControl)?.isEnabled == false, "toolbar item \(id)")
            #expect(h.handle(id).toolbarItem?.isEnabled == false, "toolbar item \(id)")
        }
        #expect(group.isEnabled == false)
        #expect(group.segmentedControl?.isEnabled == false)
        // The search field too: a toolbar that looked live would take text nobody receives.
        #expect((h.view(Self.filter) as? NSSearchField)?.isEnabled == false)

        // Nothing is sent: not by a click, a menu choice, an overflow entry or a shortcut.
        h.click(h.button(Self.pause))
        h.clickToggle(h.button(Self.graphs))
        h.choose(h.menuItem(Self.refreshNow))
        h.choose(h.menuItem(Self.asTree))
        h.choose(h.menuItem(Self.contextTag))
        let overflow = try #require(h.handle(Self.pause).toolbarItem?.menuFormRepresentation)
        #expect((overflow.target as? NSMenuItemValidation)?.validateMenuItem(overflow) == false)
        NSApp.sendAction(try #require(overflow.action), to: overflow.target, from: overflow)
        _ = h.press(try h.key("r", [.command], keyCode: Self.keyR))
        _ = h.press(try h.key("t", [.command], keyCode: Self.keyT))
        _ = h.press(try h.key("t", [.command, .shift], keyCode: Self.keyT))
        _ = h.press(try h.key("p", [.command, .option], keyCode: Self.keyP))
        #expect(h.interactions.isEmpty)
        #expect(h.menuItem(Self.asTree).state == .on)

        // A value the server commits while stale is kept for when the session is live again.
        try h.commit([
            .setProperty(id: Self.terminate, property: .enabled, value: .bool(true)),
            .setProperty(id: Self.refresh, property: .enabled, value: .bool(true)),
        ])
        #expect(h.menuItem(Self.terminate).isEnabled == false)
        #expect(h.button(Self.refresh).isEnabled == false)

        // Live again: each shows what the server published, never "all enabled".
        h.renderer.setSessionWindowStatus(nil)
        #expect(menuItems.map { h.menuItem($0).isEnabled } == [true, true, true, true, true, true, true, true, false])
        for id in controls {
            #expect((h.view(id) as? NSControl)?.isEnabled == true, "toolbar item \(id)")
            #expect(h.handle(id).toolbarItem?.isEnabled == true, "toolbar item \(id)")
        }
        #expect(group.isEnabled)
        h.choose(h.menuItem(Self.refreshNow))
        #expect(h.interactions == [.activate(nodeID: Self.refreshNow)])
    }

    @Test
    func aToolbarOrMenuMountedInAStaleWindowIsDisabledFromTheStart() throws {
        let h = try Harness(Self.content)
        h.renderer.setSessionWindowStatus(Self.stale)
        // A structural commit while stale mounts the shell into a stale window.
        var next = h.store
        let added = Self.context + Self.toolbar + Self.menus
        for operation in added {
            try operation.apply(to: &next)
        }
        _ = try h.renderer.apply(
            transaction: Transaction(baseRevision: h.store.revision, operations: added), newStore: next
        )
        h.store = next
        for id in [21, 22, 241, 243, 31, 51] as [UInt64] {
            #expect(h.menuItem(NodeId(id)).isEnabled == false, "menu item \(id)")
        }
        for id in [11, 12, 15, 16] as [UInt64] {
            #expect((h.view(NodeId(id)) as? NSControl)?.isEnabled == false, "toolbar item \(id)")
        }
        h.renderer.setSessionWindowStatus(nil)
        #expect(h.menuItem(Self.refreshNow).isEnabled)
        #expect(h.button(Self.pause).isEnabled)
        #expect((h.view(Self.filter) as? NSSearchField)?.isEnabled == true)
    }

    // MARK: - Icons

    @Test
    func everyIconValueMapsToASystemSymbol() throws {
        // Every value of the registry's closed enum, read from the generated table.
        #expect(StandardIcon.allCases.count == 13)
        var names: [String] = []
        for icon in StandardIcon.allCases {
            let name = AppKitIcon.symbolName(for: icon)
            names.append(name)
            #expect(NSImage(systemSymbolName: name, accessibilityDescription: nil) != nil, "\(icon): \(name)")
            #expect(AppKitIcon.image(for: icon) != nil, "\(icon)")
        }
        #expect(names == [
            "pause.fill", "play.fill", "arrow.clockwise", "tag", "xmark.octagon",
            "rectangle.topthird.inset.filled", "sidebar.trailing", "info.circle",
            "line.3.horizontal.decrease", "chevron.backward", "chevron.forward", "chevron.down",
            "chevron.forward",
        ])
    }

    @Test(arguments: StandardIcon.allCases)
    func anIconIsDrawnInPlaceOfTheTitleInContentToo(icon: StandardIcon) throws {
        let h = try Harness([
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 3, nodeType: .button, parentID: 1, properties: [
                (.label, .string("About the CPU figures")), (.icon, Self.icon(icon)),
            ]),
        ])
        let button = h.button(3)
        #expect(h.handle(3).icon == icon)
        #expect(button.image != nil)
        #expect(button.imagePosition == .imageOnly)
        // The label is still the accessible name, and the tooltip, since no title is drawn.
        #expect(button.title == "About the CPU figures")
        #expect(button.cell?.accessibilityLabel() == "About the CPU figures")
        #expect(button.cell?.accessibilityRole() == .button)
        #expect(button.toolTip == "About the CPU figures")
        // In content it is an ordinary control, in the Surface's layout.
        #expect((h.view(1) as? NSStackView)?.arrangedSubviews == [button])
        #expect(h.handle(3).toolbarItem == nil)
        h.click(button)
        #expect(h.interactions == [.activate(nodeID: 3)])
    }

    @Test
    func settingChangingAndClearingAnIconRestylesTheSameControl() throws {
        let h = try Harness([
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 3, nodeType: .button, parentID: 1, properties: [(.label, .string("Graphs"))]),
            .createNode(id: 4, nodeType: .toggle, parentID: 1, properties: [(.label, .string("Filter bar"))]),
        ])
        let button = h.button(3)
        let toggle = h.button(4)
        let checkbox = NSButton(checkboxWithTitle: "reference", target: nil, action: nil)
        #expect(button.image == nil)
        #expect(button.toolTip == nil)
        #expect(toggle.isBordered == checkbox.isBordered)
        #expect(toggle.imagePosition == checkbox.imagePosition)

        var classifications = try h.commit([
            .setProperty(id: 3, property: .icon, value: Self.icon(.disclosureOpen)),
            .setProperty(id: 4, property: .icon, value: Self.icon(.filter)),
        ])
        #expect(classifications == [
            .appearanceRole(nodeID: 3, property: .icon), .appearanceRole(nodeID: 4, property: .icon),
        ])
        #expect(h.button(3) === button)
        #expect(h.button(4) === toggle)
        let open = try #require(button.image)
        #expect(button.imagePosition == .imageOnly)
        #expect(button.toolTip == "Graphs")

        // A Toggle with an icon is a push-on/push-off button, not a checkbox beside an icon.
        #expect(toggle.isBordered)
        #expect(toggle.imagePosition == .imageOnly)
        #expect(toggle.image != nil)
        #expect(toggle.cell?.accessibilityRole() == .checkBox)
        #expect(toggle.cell?.accessibilityLabel() == "Filter bar")
        #expect(toggle.state == .off)
        h.clickToggle(toggle)
        #expect(toggle.state == .on)
        #expect(toggle.cell?.accessibilityValue() as? Int == 1)
        #expect(h.interactions == [.valueChanged(nodeID: 4, value: .bool(true))])

        classifications = try h.commit([
            .setProperty(id: 3, property: .icon, value: Self.icon(.disclosureClosed)),
        ])
        #expect(classifications.allSatisfy { !$0.isStructureAffecting })
        #expect(button.image?.tiffRepresentation != open.tiffRepresentation)

        // Cleared: the title is drawn again, the tooltip goes, and the Toggle is a checkbox
        // again, with the state it had.
        try h.commit([
            .clearProperty(id: 3, property: .icon),
            .clearProperty(id: 4, property: .icon),
        ])
        #expect(h.button(3) === button)
        #expect(button.image == nil)
        #expect(button.imagePosition == .noImage)
        #expect(button.title == "Graphs")
        #expect(button.toolTip == nil)
        #expect(button.cell?.accessibilityLabel() == nil || button.cell?.accessibilityLabel() == "Graphs")
        #expect(h.button(4) === toggle)
        #expect(toggle.isBordered == checkbox.isBordered)
        #expect(toggle.imagePosition == checkbox.imagePosition)
        #expect(toggle.title == "Filter bar")
        #expect(toggle.state == .on)
        #expect(toggle.cell?.accessibilityRole() == .checkBox)
    }

    @Test
    func anUnknownIconValueIsRefusedAndNeverDrawnAsAGuess() throws {
        var store = SemanticStore()
        try SemanticModel.Operation.createNode(id: 1, nodeType: .surface).apply(to: &store)
        try SemanticModel.Operation.createNode(
            id: 3, nodeType: .button, parentID: 1, properties: [(.label, .string("Pause"))]
        ).apply(to: &store)
        let unknown = Value.enumToken(EnumToken(enumID: StandardIcon.standardEnumID, valueID: 14))
        // The store refuses it (§4 inv. 13), so it never reaches the renderer.
        #expect(throws: StoreError.self) {
            try SemanticModel.Operation.setProperty(id: 3, property: .icon, value: unknown).apply(to: &store)
        }
        #expect(store.getNode(3)?.getProperty(.icon) == nil)

        // A renderer handed one anyway draws the title, not a guessed symbol.
        let factory = ControlFactory()
        let handle = try factory.makeHandle(for: try #require(store.getNode(3)), store: store)
        factory.apply(property: .icon, value: unknown, to: handle)
        let button = try #require(handle.view as? NSButton)
        #expect(handle.icon == nil)
        #expect(button.image == nil)
        #expect(button.title == "Pause")
        factory.apply(property: .icon, value: .enumToken(.splitAxisStacked), to: handle)
        #expect(button.image == nil)
        factory.apply(property: .icon, value: .string("pause"), to: handle)
        #expect(button.image == nil)
    }

    @Test
    func aMenuItemDrawsNoIcon() throws {
        let h = try Harness(Self.base + [
            .setProperty(id: Self.refreshNow, property: .icon, value: Self.icon(.refresh)),
        ])
        #expect(h.menuItem(Self.refreshNow).image == nil)
        #expect(h.menuItem(Self.refreshNow).title == "Refresh Now")
    }
}
