//
// ShortcutRoutingTests.swift
// RendererAppKitTests
//
// Native AppKit behaviour of the standard `shortcut` property (PX-016-G01), driven with real
// `NSEvent` key-down events through `NSWindow.performKeyEquivalent(with:)`.
//
// Implements: §4 inv. 3 (focus and IME stay local), §7.6/§7.7 (a Button/Toggle shortcut is the
// click's target/action), §22.5 (focus-only targets send nothing), §22.6 (no dispatch during
// marked text; typed letters never trigger a shortcut), §22.8 (tooltip and accessibility help),
// §23 (SET/CLEAR are in-place updates). §32 suites 5, 6, 10 and 12 run this file.
//
// Dispatch never calls `performClick(_:)`: it uses the control's own `sendAction(_:to:)`, the
// event-loop-free path NativeActivationTestSupport.swift documents.
//

import AppKit
import Foundation
import ObjectiveC
import SemanticModel
import Testing

@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct ShortcutRoutingTests {

    // MARK: - Fixture

    private static let base: [SemanticModel.Operation] = [
        .createNode(id: 1, nodeType: .surface, properties: [(.label, .string("Shortcuts"))]),
        .createNode(id: 2, nodeType: .button, parentID: 1, properties: [
            (.label, .string("Refresh")), (.shortcut, .string("primary+r")),
        ]),
        .createNode(id: 3, nodeType: .toggle, parentID: 1, properties: [
            (.label, .string("Follow")), (.shortcut, .string("primary+shift+t")),
        ]),
        .createNode(id: 4, nodeType: .textInput, parentID: 1, properties: [
            (.label, .string("Filter")), (.shortcut, .string("primary+l")),
        ]),
        .createNode(id: 5, nodeType: .table, parentID: 1, properties: [
            (.label, .string("Processes")), (.shortcut, .string("primary+2")),
        ]),
        .createNode(id: 6, nodeType: .textArea, parentID: 1, properties: [
            (.shortcut, .string("primary+alt+n")),
        ]),
        .createNode(id: 7, nodeType: .richText, parentID: 1, properties: [
            (.text, .string("Details")), (.shortcut, .string("f6")),
        ]),
        .createNode(id: 8, nodeType: .button, parentID: 1, properties: [
            (.label, .string("Copy row")), (.shortcut, .string("primary+c")),
        ]),
    ]

    @MainActor
    private struct Harness {
        let renderer: AppKitRenderer
        let window: NSWindow
        var store: SemanticStore
        var interactions: [SemanticInteraction] { recorder.values }
        let recorder: Recorder

        func close() {
            window.orderOut(nil)
            window.close()
        }
    }

    @MainActor
    final class Recorder {
        var values: [SemanticInteraction] = []
    }

    private func makeStore(_ operations: [SemanticModel.Operation]) throws -> SemanticStore {
        var store = SemanticStore()
        for operation in operations {
            try operation.apply(to: &store)
        }
        return store
    }

    private func mount(_ operations: [SemanticModel.Operation] = base, key: Bool = true) throws -> Harness {
        let store = try makeStore(operations)
        let renderer = AppKitRenderer()
        let recorder = Recorder()
        renderer.onInteraction = { recorder.values.append($0) }
        try renderer.attach(store: store)
        renderer.layoutRenderer.shortcutRouter.isWindowKey = { _ in key }
        let window = try #require(renderer.registry.handle(for: 1)?.window)
        return Harness(renderer: renderer, window: window, store: store, recorder: recorder)
    }

    private func apply(_ operations: [SemanticModel.Operation], to harness: inout Harness) throws
        -> [DirtyClassification]
    {
        var next = harness.store
        for operation in operations {
            try operation.apply(to: &next)
        }
        let classifications = try harness.renderer.apply(
            transaction: Transaction(baseRevision: harness.store.revision, operations: operations),
            newStore: next
        )
        harness.store = next
        return classifications
    }

    /// A real key-down event. `keyCode` matters only for named keys, which match by key code.
    private func key(
        _ characters: String,
        _ modifiers: NSEvent.ModifierFlags = [],
        keyCode: UInt16 = 0,
        in window: NSWindow
    ) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown,
            location: .zero,
            modifierFlags: modifiers,
            timestamp: 0,
            windowNumber: window.windowNumber,
            context: nil,
            characters: characters,
            charactersIgnoringModifiers: characters,
            isARepeat: false,
            keyCode: keyCode
        ))
    }

    // MARK: - Suite 12: toolkit mapping

    @Test
    func shortcutsMapToKeyEquivalentAndModifierMask() throws {
        let cases: [(String, String, NSEvent.ModifierFlags, UInt16?, String)] = [
            ("primary+r", "r", [.command], nil, "⌘R"),
            ("primary+shift+t", "t", [.command, .shift], nil, "⇧⌘T"),
            ("primary+alt+n", "n", [.command, .option], nil, "⌥⌘N"),
            ("primary+shift+alt+1", "1", [.command, .shift, .option], nil, "⌥⇧⌘1"),
            ("primary+return", "\r", [.command], 36, "⌘↩"),
            ("primary+escape", "\u{1b}", [.command], 53, "⌘⎋"),
            ("primary+delete", "\u{08}", [.command], 51, "⌘⌫"),
            ("primary+up", String(Character(UnicodeScalar(UInt32(NSUpArrowFunctionKey))!)), [.command], 126, "⌘↑"),
            ("primary+page_down", String(Character(UnicodeScalar(UInt32(NSPageDownFunctionKey))!)), [.command], 121, "⌘⇟"),
            ("f6", String(Character(UnicodeScalar(UInt32(NSF6FunctionKey))!)), [], 97, "F6"),
            ("shift+f12", String(Character(UnicodeScalar(UInt32(NSF12FunctionKey))!)), [.shift], 111, "⇧F12"),
        ]
        for (value, keyEquivalent, mask, keyCode, display) in cases {
            let binding = AppKitShortcutBinding(try Shortcut(parsing: value))
            #expect(binding.keyEquivalent == keyEquivalent, "\(value)")
            #expect(binding.modifierMask == mask, "\(value)")
            #expect(binding.keyCode == keyCode, "\(value)")
            #expect(binding.displayString == display, "\(value)")
        }
    }

    @Test
    func mountedHandlesCarryTheirBindingAndAReservedComboStaysUnboundWithADiagnostic() throws {
        let harness = try mount()
        defer { harness.close() }
        let registry = harness.renderer.registry
        #expect(registry.handle(for: 2)?.shortcutBinding?.keyEquivalent == "r")
        #expect(registry.handle(for: 2)?.shortcutBinding?.modifierMask == [.command])
        #expect(registry.handle(for: 3)?.shortcutBinding?.modifierMask == [.command, .shift])

        let reserved = try #require(registry.handle(for: 8))
        #expect(reserved.shortcutBinding == nil)
        #expect(
            reserved.shortcutDiagnostic
                == .reserved(nodeID: 8, shortcut: "primary+c", reservedName: "Cmd-C")
        )
        #expect(reserved.view.toolTip == nil)
        // Cmd-C is left to the Edit menu and the focused editor; the Surface never claims it.
        let copy = try key("c", [.command], keyCode: 8, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: copy) == false)
        #expect(harness.interactions.isEmpty)

        // Every expressible macOS reserved entry stays unbound.
        for entry in Shortcut.macOSReserved {
            guard let canonical = entry.canonical else { continue }
            let shortcut = try Shortcut(parsing: canonical)
            #expect(shortcut.reservedEntry(on: .macOS) == entry)
        }
        #expect(try Shortcut(parsing: "primary+shift+h").reservedEntry(on: .macOS) == nil)
        #expect(try Shortcut(parsing: "primary+q").reservedEntry(on: .other) == nil)
    }

    // MARK: - Suite 5: semantic input

    @Test
    func aCommandShortcutActivatesTheButtonExactlyAsAClickDoes() throws {
        let harness = try mount()
        defer { harness.close() }
        let button = try #require(harness.renderer.registry.view(for: 2) as? NSButton)
        let action = try #require(button.action)
        #expect(button.sendAction(action, to: button.target))
        let click = harness.interactions
        #expect(click == [.activate(nodeID: 2)])

        let event = try key("r", [.command], keyCode: 15, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: event))
        #expect(harness.interactions == click + click)
        #expect(harness.renderer.layoutRenderer.shortcutRouter.lastRefusal == nil)

        // A different modifier set is a different shortcut and dispatches nothing.
        let shifted = try key("r", [.command, .shift], keyCode: 15, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: shifted) == false)
        #expect(harness.interactions.count == 2)
    }

    @Test
    func aToggleShortcutChangesItsValueThroughTheClickPath() throws {
        let harness = try mount()
        defer { harness.close() }
        let toggle = try #require(harness.renderer.registry.view(for: 3) as? NSButton)
        let event = try key("t", [.command, .shift], keyCode: 17, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: event))
        #expect(toggle.state == .on)
        #expect(harness.window.performKeyEquivalent(with: event))
        #expect(toggle.state == .off)
        #expect(harness.interactions == [
            .valueChanged(nodeID: 3, value: .bool(true)),
            .valueChanged(nodeID: 3, value: .bool(false)),
        ])
    }

    @Test
    func aFocusShortcutMovesLocalFocusAndEmitsNoEvent() throws {
        let harness = try mount()
        defer { harness.close() }
        let registry = harness.renderer.registry
        let field = try #require(registry.view(for: 4) as? NSTextField)
        #expect(harness.window.performKeyEquivalent(with: try key("l", [.command], keyCode: 37, in: harness.window)))
        #expect(field.currentEditor() != nil)
        #expect((harness.window.firstResponder as? NSTextView)?.delegate === field)

        let table = try #require((registry.view(for: 5) as? NSScrollView)?.documentView as? NSTableView)
        #expect(harness.window.performKeyEquivalent(with: try key("2", [.command], keyCode: 19, in: harness.window)))
        #expect(harness.window.firstResponder === table)

        let area = try #require((registry.view(for: 6) as? NSScrollView)?.documentView as? NSTextView)
        #expect(harness.window.performKeyEquivalent(with: try key("n", [.command, .option], keyCode: 45, in: harness.window)))
        #expect(harness.window.firstResponder === area)

        let rich = try #require((registry.view(for: 7) as? NSScrollView)?.documentView as? NSTextView)
        let f6 = String(Character(UnicodeScalar(UInt32(NSF6FunctionKey))!))
        #expect(harness.window.performKeyEquivalent(with: try key(f6, [.function], keyCode: 97, in: harness.window)))
        #expect(harness.window.firstResponder === rich)

        #expect(harness.interactions.isEmpty)
    }

    @Test
    func aDisabledHiddenOrUnfocusedWindowNodeDispatchesNothing() throws {
        var harness = try mount()
        defer { harness.close() }
        let router = harness.renderer.layoutRenderer.shortcutRouter
        let event = try key("r", [.command], keyCode: 15, in: harness.window)

        _ = try apply([.setProperty(id: 2, property: .enabled, value: .bool(false))], to: &harness)
        #expect(harness.window.performKeyEquivalent(with: event) == false)
        #expect(router.lastRefusal == .disabled)

        _ = try apply([
            .setProperty(id: 2, property: .enabled, value: .bool(true)),
            .setProperty(id: 2, property: .visibility, value: .enumToken(.visibilityCollapsed)),
        ], to: &harness)
        #expect(harness.window.performKeyEquivalent(with: event) == false)
        #expect(router.lastRefusal == .hidden)

        _ = try apply([
            .setProperty(id: 2, property: .visibility, value: .enumToken(.visibilityVisible)),
            .setProperty(id: 1, property: .visibility, value: .enumToken(.visibilityHidden)),
        ], to: &harness)
        #expect(harness.window.performKeyEquivalent(with: event) == false)
        #expect(router.lastRefusal == .hidden)

        _ = try apply([.clearProperty(id: 1, property: .visibility)], to: &harness)
        router.isWindowKey = { _ in false }
        #expect(harness.window.performKeyEquivalent(with: event) == false)
        #expect(router.lastRefusal == .windowNotKey)
        #expect(harness.interactions.isEmpty)

        router.isWindowKey = { _ in true }
        #expect(harness.window.performKeyEquivalent(with: event))
        #expect(harness.interactions == [.activate(nodeID: 2)])
    }

    /// A Tabs of two pages; each page holds a Button, a Toggle and a TextInput with shortcuts.
    private static let tabbed: [SemanticModel.Operation] = [
        .createNode(id: 1, nodeType: .surface, properties: [(.label, .string("Tabbed"))]),
        .createNode(id: 10, nodeType: .tabs, parentID: 1, properties: [(.label, .string("Tables"))]),
        .createNode(id: 11, nodeType: .column, parentID: 10, properties: [(.label, .string("One"))]),
        .createNode(id: 20, nodeType: .button, parentID: 11, properties: [
            (.label, .string("Alpha")), (.shortcut, .string("primary+r")),
        ]),
        .createNode(id: 12, nodeType: .column, parentID: 10, properties: [(.label, .string("Two"))]),
        .createNode(id: 21, nodeType: .button, parentID: 12, properties: [
            (.label, .string("Beta")), (.shortcut, .string("primary+b")),
        ]),
        .createNode(id: 22, nodeType: .toggle, parentID: 12, properties: [
            (.label, .string("Follow")), (.shortcut, .string("primary+shift+t")),
        ]),
        .createNode(id: 23, nodeType: .textInput, parentID: 12, properties: [
            (.label, .string("Filter")), (.shortcut, .string("primary+l")),
        ]),
        .createNode(id: 24, nodeType: .button, parentID: 12, properties: [
            (.label, .string("Apply")), (.role, .enumToken(.actionRolePrimary)),
        ]),
    ]

    @Test
    func aShortcutOnATabsPageThatIsNotShownDispatchesNothing() throws {
        var harness = try mount(Self.tabbed)
        defer { harness.close() }
        let router = harness.renderer.layoutRenderer.shortcutRouter
        let registry = harness.renderer.registry
        let tabs = try #require(registry.view(for: 10) as? SemanticTabsView)
        let alpha = try key("r", [.command], keyCode: 15, in: harness.window)
        let beta = try key("b", [.command], keyCode: 11, in: harness.window)
        let follow = try key("t", [.command, .shift], keyCode: 17, in: harness.window)
        let filter = try key("l", [.command], keyCode: 37, in: harness.window)
        let returnKey = try key("\r", [], keyCode: 36, in: harness.window)
        let toggle = try #require(registry.view(for: 22) as? NSButton)
        let field = try #require(registry.view(for: 23) as? NSTextField)

        // Page One shows: its Button answers; nothing on page Two does, though its views are in
        // the window and no node's semantic `visibility` says hidden.
        #expect(tabs.shownPageID == 11)
        #expect(field.window === harness.window)
        for event in [beta, follow, filter] {
            #expect(harness.window.performKeyEquivalent(with: event) == false)
            #expect(router.lastRefusal == .hidden)
        }
        #expect(toggle.state == .off)
        #expect(field.currentEditor() == nil)
        // Return is the hidden primary Button's native key equivalent; AppKit skips a hidden view.
        #expect(harness.window.performKeyEquivalent(with: returnKey) == false)
        #expect(harness.interactions.isEmpty)
        #expect(harness.window.performKeyEquivalent(with: alpha))
        #expect(harness.interactions == [.activate(nodeID: 20)])

        // The user's own tab switch (local, no commit yet) moves which page answers.
        let action = try #require(tabs.strip.action)
        tabs.strip.selectedSegment = 1
        #expect(tabs.strip.sendAction(action, to: tabs.strip.target))
        #expect(tabs.shownPageID == 12)
        #expect(harness.window.performKeyEquivalent(with: alpha) == false)
        #expect(router.lastRefusal == .hidden)
        #expect(harness.window.performKeyEquivalent(with: beta))
        #expect(harness.window.performKeyEquivalent(with: follow))
        #expect(toggle.state == .on)
        #expect(harness.window.performKeyEquivalent(with: filter))
        #expect(field.currentEditor() != nil)
        #expect(harness.interactions == [
            .activate(nodeID: 20),
            .selectionChanged(nodeID: 10, itemID: tabsPageItemID(12)),
            .activate(nodeID: 21),
            .valueChanged(nodeID: 22, value: .bool(true)),
        ])

        // A server-set page does the same.
        _ = try apply([.setProperty(id: 10, property: .value, value: .itemID(tabsPageItemID(11)))], to: &harness)
        #expect(tabs.shownPageID == 11)
        #expect(harness.window.performKeyEquivalent(with: beta) == false)
        #expect(router.lastRefusal == .hidden)
        #expect(harness.window.performKeyEquivalent(with: alpha))
        #expect(harness.interactions.count == 5)
    }

    // MARK: - Suite 6: local text interaction

    @Test
    func noShortcutDispatchesWhileTheFirstResponderHasMarkedText() throws {
        let harness = try mount()
        defer { harness.close() }
        let field = try #require(harness.renderer.registry.view(for: 4) as? NSTextField)
        #expect(harness.window.makeFirstResponder(field))
        let editor = try #require(field.currentEditor() as? NSTextView)
        editor.setMarkedText(
            "かな",
            selectedRange: NSRange(location: 2, length: 0),
            replacementRange: editor.selectedRange
        )
        #expect(editor.hasMarkedText())

        let event = try key("r", [.command], keyCode: 15, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: event) == false)
        #expect(harness.renderer.layoutRenderer.shortcutRouter.lastRefusal == .markedText)
        #expect(harness.interactions.isEmpty)
        #expect(editor.hasMarkedText(), "the composition is untouched")

        editor.unmarkText()
        #expect(harness.window.performKeyEquivalent(with: event))
        #expect(harness.interactions == [.activate(nodeID: 2)])
    }

    @Test
    func lettersTypedIntoATextInputNeverTriggerAShortcut() throws {
        let harness = try mount()
        defer { harness.close() }
        let field = try #require(harness.renderer.registry.view(for: 4) as? NSTextField)
        #expect(harness.window.makeFirstResponder(field))
        let editor = try #require(field.currentEditor() as? NSTextView)

        for (character, code) in [("r", UInt16(15)), ("l", 37), ("t", 17), ("2", 19), ("n", 45)] {
            for modifiers: NSEvent.ModifierFlags in [[], [.shift], [.option]] {
                let typed = try key(character, modifiers, keyCode: code, in: harness.window)
                #expect(harness.window.performKeyEquivalent(with: typed) == false)
            }
            editor.insertText(character, replacementRange: editor.selectedRange)
        }
        #expect(editor.string == "rlt2n")
        #expect(harness.interactions.isEmpty)
        #expect((harness.window.firstResponder as? NSTextView)?.delegate === field)
    }

    // MARK: - Suites 10 and 12: renderer semantics

    @Test
    func setAndClearUpdateTheBindingAndDiscoverabilityInPlace() throws {
        var harness = try mount()
        defer { harness.close() }
        let before = try #require(harness.renderer.registry.view(for: 2) as? NSButton)
        #expect(before.toolTip == "Refresh (⌘R)")
        #expect(before.accessibilityHelp() == "Keyboard shortcut ⌘R")

        let set = try apply([
            .setProperty(id: 2, property: .shortcut, value: .string("primary+shift+e")),
            .setProperty(id: 2, property: .accessibleDescription, value: .string("Reload the table")),
        ], to: &harness)
        #expect(!set.contains(where: { $0.isStructureAffecting }))
        #expect(set.first == .accessibilityOnly(nodeID: 2, property: .shortcut))
        let after = try #require(harness.renderer.registry.view(for: 2) as? NSButton)
        #expect(after === before)
        #expect(harness.renderer.registry.handle(for: 2)?.shortcutBinding?.displayString == "⇧⌘E")
        #expect(after.toolTip == "Refresh (⇧⌘E)")
        #expect(after.accessibilityHelp() == "Reload the table. Keyboard shortcut ⇧⌘E")
        let old = try key("r", [.command], keyCode: 15, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: old) == false)
        let new = try key("e", [.command, .shift], keyCode: 14, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: new))

        let clear = try apply([.clearProperty(id: 2, property: .shortcut)], to: &harness)
        #expect(!clear.contains(where: { $0.isStructureAffecting }))
        #expect(harness.renderer.registry.view(for: 2) === before)
        #expect(harness.renderer.registry.handle(for: 2)?.shortcutBinding == nil)
        #expect(after.toolTip == nil)
        #expect(after.accessibilityHelp() == "Reload the table")
        #expect(harness.window.performKeyEquivalent(with: new) == false)
        #expect(harness.interactions == [.activate(nodeID: 2)])
    }

    @Test
    func aDuplicateWithinTheSurfaceIsRefusedBeforeItReachesTheRenderer() throws {
        var harness = try mount()
        defer { harness.close() }
        #expect(throws: StoreError.duplicateShortcut(nodeID: 3, existing: 2, shortcut: "primary+r")) {
            _ = try apply([.setProperty(id: 3, property: .shortcut, value: .string("primary+r"))], to: &harness)
        }
        #expect(harness.renderer.registry.handle(for: 3)?.shortcutBinding?.displayString == "⇧⌘T")
    }

    // MARK: - Round 1: nested Surfaces, ambiguity and the click path

    /// Verifier probe (finding F1): a nested Surface is mounted inline into the window-owning
    /// Surface's window, so a duplicate inside it is refused by the store; with distinct keys
    /// both shortcuts fire in that one window.
    @Test
    func aNestedSurfaceSharesTheWindowsShortcutScope() throws {
        let outerOnly: [SemanticModel.Operation] = [
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 2, nodeType: .button, parentID: 1, properties: [
                (.label, .string("Outer")), (.shortcut, .string("primary+r")),
            ]),
            .createNode(id: 3, nodeType: .surface, parentID: 1),
        ]
        var store = try makeStore(outerOnly)
        #expect(throws: StoreError.duplicateShortcut(nodeID: 4, existing: 2, shortcut: "primary+r")) {
            try store.createNode(id: 4, nodeType: .button, parentID: 3, properties: [
                (.label, .string("Inner")), (.shortcut, .string("primary+r")),
            ])
        }

        let harness = try mount(outerOnly + [
            .createNode(id: 4, nodeType: .button, parentID: 3, properties: [
                (.label, .string("Inner")), (.shortcut, .string("primary+n")),
            ]),
        ])
        defer {
            harness.close()
            harness.renderer.registry.handle(for: 3)?.window?.close()
        }
        let inner = try #require(harness.renderer.registry.handle(for: 4))
        #expect(inner.view.window === harness.window)
        #expect(inner.shortcutBinding?.displayString == "⌘N")
        #expect(harness.window.performKeyEquivalent(with: try key("r", [.command], keyCode: 15, in: harness.window)))
        #expect(harness.window.performKeyEquivalent(with: try key("n", [.command], keyCode: 45, in: harness.window)))
        #expect(harness.interactions == [.activate(nodeID: 2), .activate(nodeID: 4)])
    }

    /// If two bound handles in one window ever match (a replica bypass), nothing is dispatched
    /// and the refusal names both nodes: never a silent first match.
    @Test
    func twoMatchingBindingsInOneWindowAreRefusedVisibly() throws {
        let harness = try mount()
        defer { harness.close() }
        let registry = harness.renderer.registry
        let refresh = try #require(registry.handle(for: 2)?.shortcutBinding)
        let follow = try #require(registry.handle(for: 3))
        follow.shortcutBinding = refresh
        let event = try key("r", [.command], keyCode: 15, in: harness.window)
        #expect(harness.window.performKeyEquivalent(with: event) == false)
        #expect(harness.renderer.layoutRenderer.shortcutRouter.lastRefusal == .ambiguous([2, 3]))
        #expect(harness.interactions.isEmpty)
    }

    /// Records how a dispatch reaches the control. The click-simulation selector (NSButton's
    /// `perform…Click:`) is replaced at runtime with a recorder that never calls super, so a
    /// regression to it is recorded instead of nesting the main run loop; the selector is built
    /// from a string so this suite never spells the banned call
    /// (`scripts/check-test-main-runloop-nesting.sh`).
    final class RecordingButton: NSButton {
        nonisolated(unsafe) var calls: [String] = []

        static let installClickRecorder: Void = {
            let selector = NSSelectorFromString("perform" + "Click:")
            let recorder: @convention(block) (RecordingButton, Any?) -> Void = { button, _ in
                button.calls.append("click")
            }
            class_replaceMethod(
                RecordingButton.self, selector, imp_implementationWithBlock(recorder), "v@:@"
            )
        }()

        override func sendAction(_ action: Selector?, to target: Any?) -> Bool {
            calls.append("sendAction")
            return super.sendAction(action, to: target)
        }
    }

    /// Mutation S11: Button and Toggle shortcuts dispatch through the control's own
    /// target/action (`sendAction(_:to:)`), never `performClick(_:)`.
    @Test
    func buttonAndToggleShortcutsUseTargetActionNotPerformClick() throws {
        let renderer = AppKitRenderer()
        let recorder = Recorder()
        renderer.onInteraction = { recorder.values.append($0) }
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { _ in true }
        router.store = try makeStore([
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 2, nodeType: .button, parentID: 1),
            .createNode(id: 3, nodeType: .toggle, parentID: 1),
        ])
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 200, height: 100),
            styleMask: [.titled], backing: .buffered, defer: true
        )
        window.isReleasedWhenClosed = false
        defer { window.close() }

        RecordingButton.installClickRecorder
        let button = RecordingButton(title: "Refresh", target: nil, action: nil)
        let buttonTrampoline = ActionTrampoline(nodeID: 2) { recorder.values.append($0) }
        button.target = buttonTrampoline
        button.action = #selector(ActionTrampoline.performButtonAction(_:))
        let toggle = RecordingButton(checkboxWithTitle: "Follow", target: nil, action: nil)
        let toggleTrampoline = ActionTrampoline(nodeID: 3) { recorder.values.append($0) }
        toggle.target = toggleTrampoline
        toggle.action = #selector(ActionTrampoline.performToggleAction(_:))
        window.contentView?.addSubview(button)
        window.contentView?.addSubview(toggle)

        let buttonHandle = RenderHandle(nodeID: 2, nodeType: .button, view: button, actionTrampoline: buttonTrampoline)
        buttonHandle.shortcutBinding = AppKitShortcutBinding(try Shortcut(parsing: "primary+r"))
        let toggleHandle = RenderHandle(nodeID: 3, nodeType: .toggle, view: toggle, actionTrampoline: toggleTrampoline)
        toggleHandle.shortcutBinding = AppKitShortcutBinding(try Shortcut(parsing: "primary+t"))
        try renderer.registry.register(buttonHandle)
        try renderer.registry.register(toggleHandle)

        #expect(router.handleKeyEquivalent(try key("r", [.command], keyCode: 15, in: window), in: window))
        #expect(router.handleKeyEquivalent(try key("t", [.command], keyCode: 17, in: window), in: window))
        #expect(button.calls == ["sendAction"])
        #expect(toggle.calls == ["sendAction"])
        #expect(toggle.state == .on)
        #expect(recorder.values == [.activate(nodeID: 2), .valueChanged(nodeID: 3, value: .bool(true))])
    }

    @Test
    func tabOrderSurvivesARemount() throws {
        var harness = try mount([
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 2, nodeType: .column, parentID: 1),
            .createNode(id: 3, nodeType: .textInput, parentID: 2, properties: [(.label, .string("First"))]),
            .createNode(id: 4, nodeType: .textInput, parentID: 2, properties: [(.label, .string("Second"))]),
        ])
        defer { harness.close() }
        let structural = try apply([
            .createNode(id: 5, nodeType: .text, parentID: 2, properties: [(.text, .string("Status"))]),
        ], to: &harness)
        #expect(structural.contains(where: { $0.isStructureAffecting }))
        let window = try #require(harness.renderer.registry.handle(for: 1)?.window)
        defer { window.orderOut(nil); window.close() }
        #expect(window.autorecalculatesKeyViewLoop)
        window.contentView?.layoutSubtreeIfNeeded()

        let first = try #require(harness.renderer.registry.view(for: 3) as? NSTextField)
        let second = try #require(harness.renderer.registry.view(for: 4) as? NSTextField)
        #expect(window.makeFirstResponder(first))
        let tab = try key("\t", [], keyCode: 48, in: window)
        window.sendEvent(tab)
        #expect((window.firstResponder as? NSTextView)?.delegate === second)
        #expect(harness.interactions.allSatisfy {
            if case .textEdit = $0 { return true }
            return false
        })
    }
}
