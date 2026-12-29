//
// ContainerAccessibilityGroupTests.swift
// RendererAppKitTests
//
// PX-073-G04: a Row or Column carrying a non-empty `label` is a native accessibility group
// (`AXGroup`) named by that label, with its `accessible_description` as help and its children as
// the group's children; an unlabelled or empty-labelled one stays ignored, as before (D1 §7.4,
// §22.4, §22.8). Every path is covered: build, in-place SET_PROPERTY/CLEAR_PROPERTY and
// BATCH_PROPERTY_SET, a label added later, remount after MOVE_NODE, collapse and show, and the
// key-view order, which grouping must never change. No other node type gains a group.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@MainActor
struct ContainerAccessibilityGroupTests {
    private static let containerID = NodeId(2)
    private static let headingID = NodeId(3)
    private static let buttonID = NodeId(4)

    /// A Surface holding one container (2) of `type` with a heading Text (3) and a Button (4).
    private func panel(_ type: TypeRef, _ properties: [(PropertyRef, Value)]) -> [SemanticModel.Operation] {
        [
            .createNode(id: 1, nodeType: .surface),
            .createNode(id: 2, nodeType: type, parentID: 1, properties: properties),
            .createNode(id: 3, nodeType: .text, parentID: 2, properties: [(.text, .string("CPU"))]),
            .createNode(id: 4, nodeType: .button, parentID: 2, properties: [(.label, .string("Expand"))]),
        ]
    }

    /// The role an unlabelled stack view reports, which a removed group must report again.
    private var ignoredStackRole: NSAccessibility.Role? { NSStackView().accessibilityRole() }

    private func expectGroup(
        _ view: NSView, label: String, help: String?, in renderer: LayoutRenderer,
        sourceLocation: SourceLocation = #_sourceLocation
    ) {
        #expect(view.isAccessibilityElement(), sourceLocation: sourceLocation)
        #expect(view.accessibilityRole() == .group, sourceLocation: sourceLocation)
        #expect(view.accessibilityLabel() == label, sourceLocation: sourceLocation)
        #expect(view.accessibilityHelp() == help, sourceLocation: sourceLocation)
        // Its children are the group's: listed by it (a control through its cell, AppKit's
        // accessibility representative of the control), and naming it as their parent.
        let children = (view.accessibilityChildren() ?? []).compactMap(Self.owningView)
        for id in [Self.headingID, Self.buttonID] {
            let child = renderer.registry.view(for: id)
            #expect(children.contains { $0 === child }, "#\(id.value) is a child of the group", sourceLocation: sourceLocation)
            #expect((child?.accessibilityParent() as? NSView) === view, "#\(id.value)'s parent is the group", sourceLocation: sourceLocation)
        }
    }

    /// The view an accessibility child stands for: itself, or the control whose cell it is.
    private static func owningView(_ element: Any) -> NSView? {
        (element as? NSView) ?? (element as? NSCell)?.controlView
    }

    private func expectIgnored(
        _ view: NSView, in renderer: LayoutRenderer, sourceLocation: SourceLocation = #_sourceLocation
    ) {
        #expect(!view.isAccessibilityElement(), sourceLocation: sourceLocation)
        #expect(view.accessibilityRole() == ignoredStackRole, sourceLocation: sourceLocation)
        #expect(view.accessibilityRole() != .group, sourceLocation: sourceLocation)
        for id in [Self.headingID, Self.buttonID] {
            let parent = renderer.registry.view(for: id)?.accessibilityParent() as? NSView
            #expect(parent !== view, "#\(id.value) skips the ignored container", sourceLocation: sourceLocation)
        }
    }

    @Test(arguments: [TypeRef.row, .column])
    func aLabelledContainerIsAGroupWithItsLabelHelpAndChildren(type: TypeRef) throws {
        let renderer = LayoutRenderer()
        try renderer.mount(store: try makeStore(panel(type, [
            (.label, .string("CPU panel")), (.accessibleDescription, .string("Processor use, all cores")),
        ])))
        // A Row in a Column is a wrapping row (PX-070-G04), a Column a stack.
        let view = try #require(renderer.registry.view(for: Self.containerID))
        #expect(view is NSStackView || view is WrappingRowView)
        expectGroup(view, label: "CPU panel", help: "Processor use, all cores", in: renderer)

        // Without a description the group has no help.
        let bare = LayoutRenderer()
        try bare.mount(store: try makeStore(panel(type, [(.label, .string("CPU panel"))])))
        expectGroup(try #require(bare.registry.view(for: Self.containerID)), label: "CPU panel", help: nil, in: bare)
    }

    @Test(arguments: [TypeRef.row, .column])
    func anUnlabelledOrEmptyLabelledContainerIsNotAnElement(type: TypeRef) throws {
        for properties: [(PropertyRef, Value)] in [
            [],
            [(.label, .string(""))],
            [(.label, .string("")), (.accessibleDescription, .string("Processor use"))],
            [(.accessibleDescription, .string("Processor use"))],
        ] {
            let renderer = LayoutRenderer()
            try renderer.mount(store: try makeStore(panel(type, properties)))
            expectIgnored(try #require(renderer.registry.view(for: Self.containerID)), in: renderer)
        }
    }

    /// SET_PROPERTY and CLEAR_PROPERTY of `label` take the in-place path (no remount): emptied or
    /// cleared removes the group, a label added later creates it, a new label renames it.
    @Test(arguments: [TypeRef.row, .column])
    func setEmptiedClearedAndAddedLabelsUpdateTheGroupInPlace(type: TypeRef) throws {
        let base = panel(type, [(.accessibleDescription, .string("Processor use"))])
        var store = try makeStore(base)
        let renderer = LayoutRenderer()
        try renderer.mount(store: store)
        let view = try #require(renderer.registry.view(for: Self.containerID))
        expectIgnored(view, in: renderer)

        let steps: [(SemanticModel.Operation, String?)] = [
            (.setProperty(id: Self.containerID, property: .label, value: .string("CPU panel")), "CPU panel"),
            (.setProperty(id: Self.containerID, property: .label, value: .string("")), nil),
            (.setProperty(id: Self.containerID, property: .label, value: .string("Processor panel")), "Processor panel"),
            (.setProperty(id: Self.containerID, property: .label, value: .string("CPU panel")), "CPU panel"),
            (.clearProperty(id: Self.containerID, property: .label), nil),
            (.batchPropertySet(id: Self.containerID, properties: [
                (.label, .string("Batched panel")), (.accessibleDescription, .string("Batched use")),
            ]), "Batched panel"),
            (.batchPropertySet(id: Self.containerID, properties: [(.label, .string(""))]), nil),
        ]
        for (operation, label) in steps {
            var next = store
            try operation.apply(to: &next)
            let classes = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: [operation]),
                newStore: next
            )
            let structural = classes.contains { $0.isStructureAffecting }
            #expect(!structural, "\(operation) is in place")
            store = next
            #expect(renderer.registry.view(for: Self.containerID) === view, "\(operation) keeps the view")
            let help = store.getNode(Self.containerID)?.getProperty(.accessibleDescription)?.asString
            if let label {
                expectGroup(view, label: label, help: help, in: renderer)
            } else {
                expectIgnored(view, in: renderer)
            }
            // A remount of the same state builds what the in-place path left.
            let remounted = LayoutRenderer()
            try remounted.mount(store: store)
            let rebuilt = try #require(remounted.registry.view(for: Self.containerID))
            #expect(rebuilt.isAccessibilityElement() == view.isAccessibilityElement(), "\(operation): remount agrees")
            #expect(rebuilt.accessibilityRole() == view.accessibilityRole(), "\(operation): remount agrees")
        }
    }

    /// MOVE_NODE remounts: a labelled panel moved into another labelled container is still a
    /// group, now a child of that one; moved again under an unlabelled one, the unlabelled one is
    /// skipped. Collapsed (in place) it keeps its grouping but leaves the accessibility tree with
    /// its view; shown again it is back, still a group.
    @Test
    func aMovedCollapsedAndShownGroupKeepsItsGrouping() throws {
        let base: [SemanticModel.Operation] = panel(.column, [(.label, .string("CPU panel"))]) + [
            .createNode(id: 5, nodeType: .row, parentID: 1, properties: [(.label, .string("Second group"))]),
            .createNode(id: 6, nodeType: .column, parentID: 1),
        ]
        var store = try makeStore(base)
        let renderer = LayoutRenderer()
        try renderer.mount(store: store)
        for (operation, parent, collapsed) in [
            (SemanticModel.Operation.moveNode(id: Self.containerID, newParentID: 5, newChildIndex: 0), NodeId(5), false),
            (.moveNode(id: Self.containerID, newParentID: 6, newChildIndex: 0), NodeId(6), false),
            (.setProperty(id: Self.containerID, property: .visibility, value: .enumToken(.visibilityCollapsed)), NodeId(6), true),
            (.clearProperty(id: Self.containerID, property: .visibility), NodeId(6), false),
        ] {
            var next = store
            try operation.apply(to: &next)
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: [operation]),
                newStore: next
            )
            store = next
            let view = try #require(renderer.registry.view(for: Self.containerID))
            let parentView = try #require(renderer.registry.view(for: parent))
            #expect(view.superview === parentView, "\(operation)")
            // A labelled destination exposes the panel as its child; an unlabelled one is skipped,
            // so the panel is exposed by the window's content (the Surface is ignored too).
            let labelledParent = parent == NodeId(5)
            let content = try #require(view.window?.contentView)
            #expect(parentView.isAccessibilityElement() == labelledParent, "\(operation)")
            let siblings = ((labelledParent ? parentView : content).accessibilityChildren() ?? [])
                .compactMap(Self.owningView)
            if collapsed {
                #expect(view.isHidden, "\(operation)")
                #expect(view.isAccessibilityElement() && view.accessibilityRole() == .group, "\(operation) keeps the grouping")
                #expect(!siblings.contains { $0 === view }, "\(operation): a collapsed group is not exposed")
            } else {
                expectGroup(view, label: "CPU panel", help: nil, in: renderer)
                #expect(siblings.contains { $0 === view }, "\(operation): exposed under #\(parent.value)'s nearest element")
                let axParent = view.accessibilityParent() as? NSView
                #expect(labelledParent ? axParent === parentView : axParent !== parentView, "\(operation)")
            }
        }
    }

    /// Grouping is accessibility only: the key-view loop (Tab order) of a window whose containers
    /// are labelled is the loop of the same window unlabelled.
    @Test
    func groupingLeavesTheKeyViewOrderUnchanged() throws {
        func loop(labelled: Bool) throws -> [UInt64] {
            let label: [(PropertyRef, Value)] = labelled ? [(.label, .string("Group"))] : []
            let store = try makeStore([
                .createNode(id: 1, nodeType: .surface),
                .createNode(id: 2, nodeType: .column, parentID: 1, properties: label),
                .createNode(id: 3, nodeType: .textInput, parentID: 2),
                .createNode(id: 4, nodeType: .row, parentID: 2, properties: label),
                .createNode(id: 5, nodeType: .textInput, parentID: 4),
                .createNode(id: 6, nodeType: .button, parentID: 4, properties: [(.label, .string("Go"))]),
                .createNode(id: 7, nodeType: .textInput, parentID: 4),
                .createNode(id: 8, nodeType: .textInput, parentID: 1),
            ])
            let renderer = LayoutRenderer()
            try renderer.mount(store: store)
            let window = try #require(renderer.registry.handle(for: 1)?.window)
            defer { window.close() }
            window.contentView?.layoutSubtreeIfNeeded()
            window.recalculateKeyViewLoop()
            #expect(renderer.registry.view(for: 2)?.isAccessibilityElement() == labelled)
            #expect(renderer.registry.view(for: 4)?.isAccessibilityElement() == labelled)
            let first = try #require(renderer.registry.view(for: 3))
            var order: [UInt64] = []
            var current: NSView = first
            var seen = Set<ObjectIdentifier>()
            repeat {
                if let id = renderer.registry.allHandles.first(where: { $0.view === current })?.nodeID.value {
                    order.append(id)
                }
                guard let next = current.nextValidKeyView ?? current.nextKeyView,
                      seen.insert(ObjectIdentifier(next)).inserted else { break }
                current = next
            } while current !== first
            return order
        }
        let plain = try loop(labelled: false)
        let grouped = try loop(labelled: true)
        #expect(plain.starts(with: [3]))
        #expect(Set(plain).isSuperset(of: [3, 5, 7, 8]), "every text input is in the loop: \(plain)")
        #expect(grouped == plain, "grouped \(grouped) vs unlabelled \(plain)")
    }

    /// Only Row and Column gain a group: a labelled Grid and an extension's fallback stack view
    /// (an `NSStackView` too) keep their accessibility as before.
    @Test
    func noOtherNodeTypeGainsAGroup() throws {
        let factory = ControlFactory()
        let grid = try factory.makeHandle(for: Node(id: 1, nodeType: .grid))
        let wasElement = grid.view.isAccessibilityElement()
        let role = grid.view.accessibilityRole()
        factory.apply(property: .label, value: .string("Figures"), to: grid)
        #expect(grid.view.isAccessibilityElement() == wasElement)
        #expect(grid.view.accessibilityRole() == role)

        let extensionType = TypeRef(namespaceID: 4, localID: 1)
        let fallback = try factory.makeHandle(
            for: Node(id: 2, nodeType: extensionType), store: nil, mountDecision: .fallback(roots: [])
        )
        #expect(fallback.view is NSStackView)
        factory.apply(property: .label, value: .string("Diff"), to: fallback)
        #expect(!fallback.view.isAccessibilityElement())
        #expect(fallback.view.accessibilityRole() == ignoredStackRole)
    }

    private func makeStore(_ operations: [SemanticModel.Operation]) throws -> SemanticStore {
        var store = SemanticStore()
        for operation in operations {
            try operation.apply(to: &store)
        }
        return store
    }
}
