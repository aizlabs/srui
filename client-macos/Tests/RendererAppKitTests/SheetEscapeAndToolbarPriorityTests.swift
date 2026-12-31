//
// SheetEscapeAndToolbarPriorityTests.swift
// RendererAppKitTests
//
// PX-073-G15 R9 and R10 (§7.7, §22.4, §22.5, §23): two local keyboard and overflow rules.
//
//  - R9: in a Dialog's sheet whose committed tree holds exactly one Button, one with the
//    `return` dialog key, Escape sends that Button's ACTIVATE, after the checks every dialog
//    key passes (the key window, marked text, the committed state). In every other sheet
//    Escape is only the `escape` Button's.
//  - R10: a toolbar item's Importance `role` is its overflow priority (`de_emphasized` goes to
//    the overflow menu first, `emphasized` last); a search field is last too. A committed
//    change of the role changes the same native item.
//
// The key is delivered as AppKit delivers one: to the sheet's content view as a key
// equivalent. The sheet is mounted but not attached, so nothing waits on AppKit.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct SheetEscapeAndToolbarPriorityTests {
    static let surface = NodeId(1)
    static let dialog = NodeId(7)
    static let cancel = NodeId(72)
    static let close = NodeId(73)

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store = SemanticStore()
        var interactions: [SemanticInteraction] = []

        init(_ operations: [SemanticModel.Operation]) throws {
            for op in operations { try op.apply(to: &store) }
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            // A test host's windows are never key.
            renderer.shortcutRouter.isWindowKey = { _ in true }
            try renderer.mount(store: store)
        }

        var window: NSWindow { renderer.registry.handle(for: SheetEscapeAndToolbarPriorityTests.surface)!.window! }
        func handle(_ id: NodeId) -> RenderHandle { renderer.registry.handle(for: id)! }
        var sheet: NSWindow { (handle(SheetEscapeAndToolbarPriorityTests.dialog).modelAdapter as! DialogSheetController).sheet }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations), newStore: next
            )
            store = next
        }

        func press(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = []) throws -> Bool {
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                windowNumber: sheet.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
            ))
            return sheet.contentView!.performKeyEquivalent(with: event)
        }

        func pressEscape() throws -> Bool { try press("\u{1b}", keyCode: 53) }
    }

    static func sheet(_ buttons: [SemanticModel.Operation]) -> [SemanticModel.Operation] {
        [
            .createNode(id: surface, nodeType: .surface, properties: [(.label, .string("Fixture"))]),
            .createNode(id: dialog, nodeType: .dialog, parentID: surface, properties: [(.label, .string("About CPU"))]),
            .createNode(id: 70, nodeType: .text, parentID: dialog, properties: [(.text, .string("What the figure means"))]),
        ] + buttons
    }

    static let closeButton = SemanticModel.Operation.createNode(
        id: close, nodeType: .button, parentID: dialog,
        properties: [(.label, .string("Close")), (.shortcut, .string("return"))]
    )
    static let cancelButton = SemanticModel.Operation.createNode(
        id: cancel, nodeType: .button, parentID: dialog,
        properties: [(.label, .string("Cancel")), (.shortcut, .string("escape"))]
    )

    // MARK: - R9

    @Test
    func escapeActivatesTheOnlyButtonOfASheet() throws {
        let harness = try Harness(Self.sheet([Self.closeButton]))
        defer { harness.window.close() }
        #expect(try harness.pressEscape(), "Escape is taken")
        #expect(harness.interactions == [.activate(nodeID: Self.close)], "the default Button's ACTIVATE, as a click sends")
        // Return is the default Button's own key, as before.
        #expect(try harness.press("\r", keyCode: 36))
        #expect(harness.interactions == [.activate(nodeID: Self.close), .activate(nodeID: Self.close)])
        // Only the bare key: Shift-Escape and another key do nothing.
        #expect(try !harness.press("\u{1b}", keyCode: 53, modifiers: [.shift]))
        #expect(try !harness.press("x", keyCode: 7))
        #expect(harness.interactions.count == 2)

        // A Button that is not enabled sends nothing, and neither does a stale session's.
        try harness.commit([.setProperty(id: Self.close, property: .enabled, value: .bool(false))])
        #expect(try !harness.pressEscape())
        try harness.commit([.clearProperty(id: Self.close, property: .enabled)])
        harness.renderer.setSessionWindowStatus("disconnected (stale)")
        #expect(try !harness.pressEscape())
        harness.renderer.setSessionWindowStatus(nil)
        #expect(harness.interactions.count == 2)
        #expect(try harness.pressEscape())
        #expect(harness.interactions.count == 3)
    }

    @Test
    func aSheetWithAnEscapeButtonAndASheetWithNeitherAreUnchanged() throws {
        // An `escape` Button takes the key itself.
        let both = try Harness(Self.sheet([Self.cancelButton, Self.closeButton]))
        defer { both.window.close() }
        #expect(try both.pressEscape())
        #expect(both.interactions == [.activate(nodeID: Self.cancel)], "the cancel Button, not the default one")
        // While it is not enabled nobody takes the key: the default Button does not stand in.
        try both.commit([.setProperty(id: Self.cancel, property: .enabled, value: .bool(false))])
        #expect(try !both.pressEscape())
        #expect(both.interactions.count == 1)
        // Not shown, it still holds the key: the visible default Button does not stand in either.
        for visibility in [EnumToken.visibilityCollapsed, .visibilityHidden] {
            try both.commit([
                .clearProperty(id: Self.cancel, property: .enabled),
                .setProperty(id: Self.cancel, property: .visibility, value: .enumToken(visibility)),
            ])
            #expect(try !both.pressEscape(), "\(visibility)")
            #expect(both.renderer.shortcutRouter.lastRefusal == .hidden, "\(visibility)")
            #expect(both.interactions.count == 1, "\(visibility): neither Button")
        }
        // Its shortcut cleared, the sheet has no `escape` Button, but still two: a sheet that
        // offers a choice is not answered for, shown or not. With one Button left it is.
        try both.commit([.clearProperty(id: Self.cancel, property: .shortcut)])
        #expect(try !both.pressEscape())
        try both.commit([.clearProperty(id: Self.cancel, property: .visibility)])
        #expect(try !both.pressEscape())
        #expect(both.interactions.count == 1)
        try both.commit([.deleteNode(id: Self.cancel)])
        #expect(try both.pressEscape())
        #expect(both.interactions.last == .activate(nodeID: Self.close))

        // Neither key: nothing happens. A primary action is not the `return` dialog key.
        let neither = try Harness(Self.sheet([
            .createNode(id: Self.close, nodeType: .button, parentID: Self.dialog, properties: [
                (.label, .string("Delete")), (.role, .enumToken(.actionRolePrimary)),
            ]),
        ]))
        defer { neither.window.close() }
        #expect((neither.handle(Self.close).view as? NSButton)?.keyEquivalent == "\r")
        #expect(try !neither.pressEscape())
        #expect(neither.interactions.isEmpty)
        // Given the dialog key in place, it becomes the default Button Escape activates.
        try neither.commit([.setProperty(id: Self.close, property: .shortcut, value: .string("return"))])
        #expect(try neither.pressEscape())
        #expect(neither.interactions == [.activate(nodeID: Self.close)])
    }

    /// Escape is refused where Return, or a click, would be: a Button that is not shown (also
    /// `hidden`, which AppKit draws transparent and not as hidden) or whose group is not, a
    /// window that is not key, and while a text editor is composing.
    @Test
    func escapePassesTheChecksOfADialogKey() throws {
        let (row, field) = (NodeId(74), NodeId(75))
        let harness = try Harness(Self.sheet([
            .createNode(id: field, nodeType: .textInput, parentID: Self.dialog, properties: [(.label, .string("Name"))]),
            .createNode(id: row, nodeType: .row, parentID: Self.dialog),
            .createNode(id: Self.close, nodeType: .button, parentID: row, properties: [
                (.label, .string("Send")), (.shortcut, .string("return")),
            ]),
        ]))
        defer { harness.window.close() }
        let router = harness.renderer.shortcutRouter
        for node in [Self.close, row] {
            for visibility in [EnumToken.visibilityHidden, .visibilityCollapsed] {
                try harness.commit([.setProperty(id: node, property: .visibility, value: .enumToken(visibility))])
                #expect(try !harness.pressEscape(), "#\(node.value) \(visibility)")
                #expect(router.lastRefusal == .hidden)
            }
            try harness.commit([.clearProperty(id: node, property: .visibility)])
        }
        router.isWindowKey = { _ in false }
        #expect(try !harness.pressEscape())
        #expect(router.lastRefusal == .windowNotKey)
        router.isWindowKey = { _ in true }

        let input = try #require(harness.handle(field).view as? NSTextField)
        #expect(harness.sheet.makeFirstResponder(input))
        let editor = try #require(input.currentEditor() as? NSTextView)
        editor.setMarkedText("かな", selectedRange: NSRange(location: 2, length: 0), replacementRange: editor.selectedRange)
        try #require(editor.hasMarkedText())
        let sent = harness.interactions.count
        #expect(try !harness.pressEscape())
        #expect(router.lastRefusal == .markedText && editor.hasMarkedText(), "the composition is the editor's to cancel")
        #expect(harness.interactions.count == sent && !harness.interactions.contains(.activate(nodeID: Self.close)))
        editor.unmarkText()
        #expect(try harness.pressEscape())
        #expect(harness.interactions.last == .activate(nodeID: Self.close))
    }

    /// AppKit presses a transparent Button by its native key equivalent: one that the committed
    /// tree does not show, by its own `visibility` or that of a node above it, has none, and has
    /// its key again when it is shown. So does the native default button, which Return presses
    /// where no view sees the key.
    @Test
    func aButtonThatIsNotShownDoesNotAnswerItsNativeKey() throws {
        let row = NodeId(74), primary = NodeId(76)
        let harness = try Harness(Self.sheet([
            .createNode(id: row, nodeType: .row, parentID: Self.dialog),
            .createNode(id: Self.cancel, nodeType: .button, parentID: row, properties: [(.label, .string("Cancel")), (.shortcut, .string("escape"))]),
            .createNode(id: Self.close, nodeType: .button, parentID: row, properties: [(.label, .string("Delete")), (.shortcut, .string("return"))]),
            .createNode(id: primary, nodeType: .toggle, parentID: Self.surface, properties: [
                (.label, .string("Live")), (.role, .enumToken(.actionRolePrimary)), (.visibility, .enumToken(.visibilityHidden)),
            ]),
        ]))
        defer { harness.window.close() }
        func native(_ id: NodeId) throws -> NSButton { try #require(harness.handle(id).view as? NSButton) }
        #expect(try native(primary).keyEquivalent == "", "hidden when mounted")
        try harness.commit([.clearProperty(id: primary, property: .visibility)])
        #expect(try native(primary).keyEquivalent == "\r")
        #expect(try harness.sheet.defaultButtonCell === native(Self.close).cell)
        for hidden in [Self.cancel, Self.close, row] {
            for visibility in [EnumToken.visibilityHidden, .visibilityCollapsed] {
                try harness.commit([.setProperty(id: hidden, property: .visibility, value: .enumToken(visibility))])
                let cancels = hidden != Self.cancel && hidden != row
                let confirms = hidden != Self.close && hidden != row
                let what = "#\(hidden.value) \(visibility)"
                #expect(try native(Self.cancel).keyEquivalent == (cancels ? "\u{1b}" : ""), "\(what)")
                #expect(try (harness.sheet.defaultButtonCell === native(Self.close).cell) == confirms, "\(what)")
                harness.interactions.removeAll()
                #expect(try harness.pressEscape() == cancels, "\(what)")
                #expect(try harness.press("\r", keyCode: 36) == confirms, "\(what)")
                #expect(harness.interactions == (cancels ? [.activate(nodeID: Self.cancel)] : []) + (confirms ? [.activate(nodeID: Self.close)] : []), "\(what)")
            }
            try harness.commit([.clearProperty(id: hidden, property: .visibility)])
            #expect(try native(Self.cancel).keyEquivalent == "\u{1b}")
            #expect(try harness.sheet.defaultButtonCell === native(Self.close).cell, "#\(hidden.value) shown again")
        }
        // A Button given its first key while it is not shown has it once it is shown.
        for (button, key) in [(Self.cancel, "escape"), (Self.close, "return")] {
            /// Whether AppKit would press it: by its native key equivalent, or, for Return, as
            /// the sheet's default button. (AppKit takes Return off a default button while its
            /// window is not key, so either one says so.)
            func answers() throws -> Bool {
                let native = try native(button)
                return native.keyEquivalent == (key == "escape" ? "\u{1b}" : "\r")
                    || key == "return" && harness.sheet.defaultButtonCell === native.cell
            }
            try harness.commit([
                .clearProperty(id: button, property: .shortcut),
                .setProperty(id: button, property: .visibility, value: .enumToken(.visibilityHidden)),
            ])
            #expect(try !answers(), "\(key): no key")
            try harness.commit([.setProperty(id: button, property: .shortcut, value: .string(key))])
            #expect(harness.handle(button).dialogKey != nil)
            #expect(try !answers(), "\(key): given while not shown")
            #expect(try native(button).keyEquivalent.isEmpty, "\(key): given while not shown")
            try harness.commit([.clearProperty(id: button, property: .visibility)])
            #expect(try answers(), "\(key): shown")
        }
    }

    // MARK: - R10

    @Test
    func aToolbarItemsImportanceIsItsOverflowPriority() throws {
        let (toolbar, keep, drop, plain, normal, select, search) =
            (NodeId(10), NodeId(11), NodeId(12), NodeId(13), NodeId(14), NodeId(15), NodeId(16))
        func role(_ token: EnumToken) -> (PropertyRef, Value) { (.role, .enumToken(token)) }
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface, properties: [(.label, .string("Fixture"))]),
            .createNode(id: toolbar, nodeType: .toolbar, parentID: Self.surface),
            .createNode(id: keep, nodeType: .button, parentID: toolbar, properties: [(.label, .string("Pause")), role(.importanceEmphasized)]),
            .createNode(id: drop, nodeType: .button, parentID: toolbar, properties: [(.label, .string("Tag")), role(.importanceDeEmphasized)]),
            .createNode(id: plain, nodeType: .button, parentID: toolbar, properties: [(.label, .string("Refresh"))]),
            .createNode(id: normal, nodeType: .toggle, parentID: toolbar, properties: [(.label, .string("Graphs")), role(.importanceNormal)]),
            .createNode(id: select, nodeType: .select, parentID: toolbar, properties: [
                (.label, .string("Saved view")), role(.importanceDeEmphasized),
                (.items, ChoiceDialogTabsRenderingTests.choices([(10, "Default"), (11, "Busy")])),
            ]),
            .createNode(id: search, nodeType: .textInput, parentID: toolbar, properties: [
                (.label, .string("Filter")), role(.inputRoleSearch),
            ]),
        ])
        defer { harness.window.close() }
        func priority(_ id: NodeId) throws -> NSToolbarItem.VisibilityPriority {
            try #require(harness.handle(id).toolbarItem).visibilityPriority
        }
        #expect(try priority(keep) == .high, "emphasized: the last to overflow")
        #expect(try priority(drop) == .low, "de-emphasized: the first to overflow")
        #expect(try priority(plain) == .standard && priority(normal) == .standard)
        #expect(try priority(select) == .low)
        // AppKit keeps a search item above `high` by itself; the renderer leaves that alone.
        #expect(try priority(search).rawValue >= NSToolbarItem.VisibilityPriority.high.rawValue, "a search field stays")
        #expect(harness.handle(search).toolbarItem is NSSearchToolbarItem)
        #expect(NSToolbarItem.VisibilityPriority.low.rawValue < NSToolbarItem.VisibilityPriority.standard.rawValue)
        #expect(NSToolbarItem.VisibilityPriority.standard.rawValue < NSToolbarItem.VisibilityPriority.high.rawValue)

        // In place (§23): the same native item takes the new priority.
        let item = try #require(harness.handle(plain).toolbarItem)
        try harness.commit([.setProperty(id: plain, property: .role, value: .enumToken(.importanceDeEmphasized))])
        #expect(harness.handle(plain).toolbarItem === item && item.visibilityPriority == .low)
        try harness.commit([.setProperty(id: plain, property: .role, value: .enumToken(.importanceEmphasized))])
        #expect(item.visibilityPriority == .high)
        try harness.commit([.clearProperty(id: plain, property: .role)])
        #expect(item.visibilityPriority == .standard)
        // An ActionRole is not an Importance.
        try harness.commit([.setProperty(id: plain, property: .role, value: .enumToken(.actionRolePrimary))])
        #expect(item.visibilityPriority == .standard)
    }
}
