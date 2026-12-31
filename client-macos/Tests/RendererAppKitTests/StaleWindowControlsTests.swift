//
// StaleWindowControlsTests.swift
// RendererAppKitTests
//
// A session window that carries a client-owned status (PX-022-G01) shows no action control as
// enabled (PX-022-G03; §18, §22.8): while the session sends no new semantic event and keeps no
// click for later, every Button and Toggle reports not enabled, natively and to the accessibility
// API, and a click or shortcut sends nothing. When the window is live again each control shows the
// `enabled` state the server last published, never "all enabled", including a value committed
// while the window was stale. Text inputs stay editable, because an edit made while detached is
// kept and replayed when the same session resumes (§18.3; ProcessExplorerShellTests covers the
// replay end to end). The semantic replica is never changed.
//
// Dispatch never calls `performClick(_:)`; a click is the control's own target/action, sent only
// when it is enabled (NativeActivationTestSupport.swift), and a shortcut goes through the real
// `ShortcutRouter`, whose product code checks the native control.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@MainActor
@Suite("Stale session windows show no action control enabled (PX-022-G03; §18, §22.8)")
struct StaleWindowControlsTests {
    private static let stale = "disconnected — showing data from revision 4 (stale)"
    private static let surfaceID = NodeId(1)
    private static let button = NodeId(2)
    private static let disabledButton = NodeId(3)
    private static let toggle = NodeId(4)
    private static let field = NodeId(5)
    private static let area = NodeId(6)
    private static let label = NodeId(7)
    private static let actions = [button, disabledButton, toggle]

    private static let base: [SemanticModel.Operation] = [
        .createNode(id: 1, nodeType: .surface, properties: [(.label, .string("Actions"))]),
        .createNode(id: 2, nodeType: .button, parentID: 1, properties: [
            (.label, .string("Prepare")), (.shortcut, .string("primary+p")),
        ]),
        // Published disabled: no return to live may show it enabled.
        .createNode(id: 3, nodeType: .button, parentID: 1, properties: [
            (.label, .string("Apply")), (.enabled, .bool(false)), (.shortcut, .string("primary+a")),
        ]),
        .createNode(id: 4, nodeType: .toggle, parentID: 1, properties: [
            (.label, .string("Follow")), (.shortcut, .string("primary+shift+f")),
        ]),
        .createNode(id: 5, nodeType: .textInput, parentID: 1, properties: [
            (.label, .string("Filter")), (.value, .string("ssh")),
        ]),
        .createNode(id: 6, nodeType: .textArea, parentID: 1, properties: [
            (.label, .string("Note")), (.value, .string("draft")),
        ]),
        .createNode(id: 7, nodeType: .text, parentID: 1, properties: [(.text, .string("CPU 12.0%"))]),
    ]

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store = SemanticStore()
        var interactions: [SemanticInteraction] = []

        init() throws {
            for operation in StaleWindowControlsTests.base {
                try operation.apply(to: &store)
            }
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            try renderer.mount(store: store)
            renderer.shortcutRouter.isWindowKey = { _ in true }
        }

        var window: NSWindow { renderer.registry.handle(for: StaleWindowControlsTests.surfaceID)!.window! }
        func control(_ id: NodeId) -> NSControl? { renderer.registry.view(for: id) as? NSControl }
        func textView(_ id: NodeId) -> NSTextView? {
            (renderer.registry.view(for: id) as? NSScrollView)?.documentView as? NSTextView
        }

        /// Whether the node's native control shows enabled, and whether accessibility agrees.
        func shownEnabled(_ id: NodeId, sourceLocation: SourceLocation = #_sourceLocation) -> Bool {
            guard let control = control(id) else {
                Issue.record("node \(id) has no native control", sourceLocation: sourceLocation)
                return false
            }
            #expect(control.isAccessibilityEnabled() == control.isEnabled,
                    "node \(id): accessibility agrees with the control", sourceLocation: sourceLocation)
            return control.isEnabled
        }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            for operation in operations {
                try operation.apply(to: &next)
            }
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations),
                newStore: next
            )
            store = next
        }

        /// A user's click: the control's target/action, sent only when it is enabled.
        func click(_ id: NodeId) {
            guard let control = control(id), control.isEnabled, let action = control.action else { return }
            control.sendAction(action, to: control.target)
        }

        /// A real key-equivalent event through the renderer's `ShortcutRouter`.
        @discardableResult
        func shortcut(_ characters: String, _ modifiers: NSEvent.ModifierFlags) throws -> Bool {
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: 0
            ))
            return renderer.shortcutRouter.handleKeyEquivalent(event, in: window)
        }

        func tearDown() {
            window.close()
        }
    }

    @Test("a stale window shows every action control not enabled, sends nothing, and restores each published state")
    func staleWindowShowsNoActionControlEnabled() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        let published: [NodeId: Bool] = [Self.button: true, Self.disabledButton: false, Self.toggle: true]
        for id in Self.actions {
            #expect(harness.shownEnabled(id) == published[id], "live node \(id)")
        }

        harness.renderer.setSessionWindowStatus(Self.stale)
        for id in Self.actions {
            #expect(harness.shownEnabled(id) == false, "stale node \(id) shows not enabled")
        }
        // Controls whose input is not dropped keep the server's state: text stays editable (§18.3)
        // and stale data stays readable.
        #expect(harness.shownEnabled(Self.field) == true)
        #expect(harness.textView(Self.area)?.isEditable == true)
        #expect(harness.control(Self.label)?.isEnabled == true)
        // The user's clicks and shortcuts while stale send nothing.
        harness.click(Self.button)
        harness.click(Self.toggle)
        #expect(try harness.shortcut("p", [.command]) == false)
        #expect(try harness.shortcut("f", [.command, .shift]) == false)
        #expect((harness.control(Self.toggle) as? NSButton)?.state == .off, "the toggle did not flip")
        #expect(harness.interactions.isEmpty)
        // The replica is the server's: nothing in it says disabled.
        #expect(harness.store.getNode(Self.button)?.getProperty(.enabled) == nil)

        harness.renderer.setSessionWindowStatus(nil)
        for id in Self.actions {
            #expect(harness.shownEnabled(id) == published[id], "live again: node \(id) shows its published state")
        }
        #expect(try harness.shortcut("a", [.command]) == false, "the server's disabled button stays refused")
        #expect(harness.interactions.isEmpty)
        harness.click(Self.button)
        #expect(try harness.shortcut("f", [.command, .shift]))
        #expect(harness.interactions == [
            .activate(nodeID: Self.button),
            .valueChanged(nodeID: Self.toggle, value: .bool(true)),
        ])
    }

    @Test("an enabled state the server commits while stale is shown once live, never before")
    func publishedChangesWhileStaleApplyOnceLive() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        harness.renderer.setSessionWindowStatus(Self.stale)
        try harness.commit([
            .setProperty(id: Self.button, property: .enabled, value: .bool(false)),
            .setProperty(id: Self.disabledButton, property: .enabled, value: .bool(true)),
            .setProperty(id: Self.toggle, property: .enabled, value: .bool(false)),
            .setProperty(id: Self.field, property: .enabled, value: .bool(false)),
        ])
        for id in Self.actions {
            #expect(harness.shownEnabled(id) == false, "still stale: node \(id) shows not enabled")
        }
        #expect(harness.shownEnabled(Self.field) == false, "a text input shows its published state at once")
        harness.click(Self.disabledButton)
        #expect(harness.interactions.isEmpty)

        harness.renderer.setSessionWindowStatus("")
        #expect(harness.shownEnabled(Self.button) == false, "disabled while stale")
        #expect(harness.shownEnabled(Self.disabledButton) == true, "enabled while stale")
        #expect(harness.shownEnabled(Self.toggle) == false, "disabled while stale")

        // Live commits still apply as published.
        try harness.commit([
            .setProperty(id: Self.button, property: .enabled, value: .bool(true)),
            .clearProperty(id: Self.toggle, property: .enabled),
        ])
        #expect(harness.shownEnabled(Self.button) == true)
        #expect(harness.shownEnabled(Self.toggle) == true, "cleared: enabled by default")
    }

    @Test("a remount while stale builds every action control not enabled, and live restores each")
    func remountWhileStaleKeepsActionControlsNotEnabled() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        harness.renderer.setSessionWindowStatus(Self.stale)
        // A structural commit builds its new control, and a remount (a resynchronization
        // snapshot, §18) rebuilds every view, while stale.
        let before = harness.control(Self.button)
        try harness.commit([
            .createNode(id: 8, nodeType: .button, parentID: 1, properties: [(.label, .string("Refresh"))]),
        ])
        #expect(harness.control(Self.button) === before, "a commit elsewhere keeps the view (PX-073-G11)")
        #expect(harness.shownEnabled(NodeId(8)) == false, "built while stale")
        try harness.renderer.mount(store: harness.store)
        harness.renderer.shortcutRouter.isWindowKey = { _ in true }
        #expect(harness.control(Self.button) !== before, "the views were rebuilt")
        for id in Self.actions + [NodeId(8)] {
            #expect(harness.shownEnabled(id) == false, "remounted while stale: node \(id)")
        }
        #expect(harness.shownEnabled(Self.field) == true)
        harness.click(NodeId(8))
        #expect(harness.interactions.isEmpty)

        harness.renderer.setSessionWindowStatus(nil)
        #expect(harness.shownEnabled(NodeId(8)) == true)
        #expect(harness.shownEnabled(Self.button) == true)
        #expect(harness.shownEnabled(Self.disabledButton) == false)
        #expect(harness.shownEnabled(Self.toggle) == true)
    }

    @Test("a text input being edited when the window goes stale stays enabled and keeps editing (§18.3)")
    func textInputsStayEditableWhileStale() throws {
        let harness = try Harness()
        defer { harness.tearDown() }
        let field = try #require(harness.control(Self.field) as? NSTextField)
        let adapter = try #require(harness.renderer.registry.handle(for: Self.field)?.textAdapter)
        #expect(harness.window.makeFirstResponder(field))
        let editor = try #require(field.currentEditor() as? NSTextView)
        editor.string = "ssh"
        adapter.notifyTextDidChangeForTests()

        harness.renderer.setSessionWindowStatus(Self.stale)
        #expect(field.isEnabled && field.isAccessibilityEnabled())
        #expect(field.currentEditor() === editor, "the user's edit is not interrupted")
        editor.string = "sshd"
        adapter.notifyTextDidChangeForTests()
        #expect(harness.textView(Self.area)?.isEditable == true)
        // The commit reaches the session, which keeps it and replays it on resume (§18.3).
        adapter.notifyEndEditingForTests()
        let edits = harness.interactions.compactMap { interaction -> String? in
            if case .textEdit(let id, let text, _, _) = interaction, id == Self.field { return text }
            return nil
        }
        #expect(edits == ["sshd"])
    }

    /// PX-073-G12: a control the stale session holds back says so in its help and its tooltip, after
    /// what the server says of it, the server's own reason for not enabling it included.
    @Test("a stale window says why each control is not enabled, in the toolbar, a menu and the content")
    func staleControlsSayWhyTheyAreNotEnabled() throws {
        let reason = ControlFactory.staleReason
        #expect(reason.hasPrefix("Unavailable ") && !reason.lowercased().contains("process"))
        func described(_ text: String) -> (PropertyRef, Value) { (.accessibleDescription, .string(text)) }
        let operations: [SemanticModel.Operation] = [
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 10, nodeType: .toolbar, parentID: 1),
            .createNode(id: 11, nodeType: .button, parentID: 10, properties: [(.label, .string("Pause")), described("Stops the updates.")]),
            .createNode(id: 12, nodeType: .textInput, parentID: 10, properties: [(.label, .string("Filter")), (.role, .enumToken(.inputRoleSearch))]),
            .createNode(id: 13, nodeType: .button, parentID: 10, properties: [
                (.label, .string("Terminate")), described("Unavailable: nothing is selected."), (.enabled, .bool(false)),
            ]),
            .createNode(id: 20, nodeType: .menu, parentID: 1, properties: [(.label, .string("View"))]),
            .createNode(id: 21, nodeType: .button, parentID: 20, properties: [(.label, .string("Refresh")), described("Reads a sample now")]),
            .createNode(id: 22, nodeType: .button, parentID: 20, properties: [
                (.label, .string("Tag")), described("Unavailable: nothing is selected."), (.enabled, .bool(false)),
            ]),
            .createNode(id: 30, nodeType: .button, parentID: 1, properties: [(.label, .string("Terminate")), described("Asks the process to end.")]),
            .createNode(id: 31, nodeType: .toggle, parentID: 1, properties: [(.label, .string("Plain")), (.shortcut, .string("primary+k"))]),
            .createNode(id: 32, nodeType: .button, parentID: 1, properties: [(.label, .string("Bare"))]),
        ]
        var store = SemanticStore()
        for operation in operations { try operation.apply(to: &store) }
        let renderer = LayoutRenderer(menuBar: ServerMenuBar())
        try renderer.mount(store: store)
        defer { for handle in renderer.registry.surfaceHandles { handle.window?.close() } }
        func handle(_ id: NodeId) -> RenderHandle { renderer.registry.handle(for: id)! }
        /// Help and tooltip, of the native item where the node has one.
        func words(_ id: NodeId) -> [String?] {
            if let item = handle(id).menuItem { return [item.accessibilityHelp(), item.toolTip] }
            return [handle(id).view.accessibilityHelp(), handle(id).toolbarItem?.toolTip ?? handle(id).view.toolTip]
        }
        let live = Dictionary(uniqueKeysWithValues: [11, 12, 13, 21, 22, 30, 31, 32].map { (NodeId($0), words(NodeId($0))) })
        func expectStale(_ what: String) {
            #expect(words(11) == ["Stops the updates. " + reason, "Pause\nStops the updates.\n" + reason], "\(what): \(words(11))")
            #expect(words(12).allSatisfy { $0?.hasSuffix(reason) == true }, "\(what): \(words(12))")
            #expect(words(21) == Array(repeating: "Reads a sample now. " + reason, count: 2), "\(what): \(words(21))")
            #expect(words(30) == ["Asks the process to end. " + reason, reason], "\(what): \(words(30))")
            #expect(words(31).allSatisfy { $0?.hasSuffix(reason) == true && $0?.contains("K") == true }, "\(what): \(words(31))")
            #expect(words(32) == [reason, reason], "\(what): \(words(32))")
            #expect(words(13) == ["Unavailable: nothing is selected. " + reason, "Terminate\nUnavailable: nothing is selected.\n" + reason], "\(what): \(words(13))")
            #expect(words(22) == Array(repeating: "Unavailable: nothing is selected. " + reason, count: 2), "\(what): \(words(22))")
            let overflow = handle(11).toolbarItem?.menuFormRepresentation
            #expect(overflow?.isEnabled == false && overflow?.toolTip == words(11)[1], "\(what): the overflow entry")
        }
        renderer.setSessionWindowStatus("disconnected (stale)")
        expectStale("cut")
        try renderer.mount(store: store)
        expectStale("mounted while stale")
        // Words the server changes meanwhile are kept, with the reason after them.
        var next = store
        let change: [SemanticModel.Operation] = [.setProperty(id: 32, property: .accessibleDescription, value: .string("New words."))]
        try next.apply(change)
        _ = try renderer.apply(transaction: Transaction(baseRevision: store.revision, operations: change), newStore: next)
        #expect(words(32)[0] == "New words. " + reason)
        renderer.setSessionWindowStatus(nil)
        for (id, words_) in live where id != 32 { #expect(words(id) == words_, "live again: #\(id.value) \(words(id))") }
        #expect(words(32) == ["New words.", nil])
    }
}
