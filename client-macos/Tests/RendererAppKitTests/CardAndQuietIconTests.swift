//
// CardAndQuietIconTests.swift
// RendererAppKitTests
//
// PX-073-G15 (§7.1, §10, §22.4, §22.8, §23): two generic appearance rules.
//
//  - R4, a card: a Row or Column that has a `label` and whose `role` is Importance
//    `emphasized` draws a background, a 1 pt hairline border and an 8 pt corner radius behind
//    its children, and its `padding_role` (`normal` without one) is the inset of its content.
//    Setting or clearing the role or the label adds or removes the drawing in place. The group
//    stays the same labelled accessibility group. The colours are the dark ones in a window
//    whose appearance is dark.
//  - R5, a quiet icon control: a Button or Toggle with an `icon` whose `role` is ActionRole
//    `quiet` draws no bezel, its symbol in the secondary text colour, keeps the size its bezel
//    gave it, its action and its accessible name.
//

import AppKit
import SemanticModel
import Testing
@_spi(Benchmark) @testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct CardAndQuietIconTests {
    typealias Harness = SemanticAppearanceTests.Harness
    static let surface = SplitRenderingTests.surfaceID
    static let column = NodeId(5)
    static let emphasized: (PropertyRef, Value) = (.role, .enumToken(.importanceEmphasized))

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    static func tree(_ children: [SemanticModel.Operation]) -> [SemanticModel.Operation] {
        [
            .createNode(id: surface, nodeType: .surface),
            node(column, .column, surface, [LayoutFitTests.fill, (.grow, .float64(1))]),
        ] + children
    }

    static func background(of view: NSView) -> CardBackgroundView? {
        view.subviews.compactMap { $0 as? CardBackgroundView }.first
    }

    static func insets(of view: NSView) -> [CGFloat] {
        let insets = (view as? NSStackView)?.edgeInsets ?? (view as? WrappingRowView)?.edgeInsets
            ?? NSEdgeInsets(top: -1, left: -1, bottom: -1, right: -1)
        return [insets.top, insets.left, insets.bottom, insets.right]
    }

    // MARK: - R4

    @Test
    func aLabelledEmphasizedGroupIsACardAndNoOtherGroupIs() throws {
        let (card, rowCard, labelled, unlabelled, padded) = (NodeId(10), NodeId(20), NodeId(30), NodeId(40), NodeId(50))
        let harness = try Harness(Self.tree([
            Self.node(card, .column, Self.column, [(.label, .string("CPU")), Self.emphasized]),
            Self.node(NodeId(11), .text, card, [(.text, .string("26.1%"))]),
            Self.node(rowCard, .row, Self.column, [(.label, .string("Memory")), Self.emphasized]),
            Self.node(NodeId(21), .text, rowCard, [(.text, .string("2.9 GiB"))]),
            Self.node(labelled, .column, Self.column, [(.label, .string("Only labelled"))]),
            Self.node(NodeId(31), .text, labelled, [(.text, .string("plain"))]),
            Self.node(unlabelled, .column, Self.column, [Self.emphasized]),
            Self.node(NodeId(41), .text, unlabelled, [(.text, .string("no label"))]),
            Self.node(padded, .column, Self.column, [
                (.label, .string("Disk")), Self.emphasized, (.paddingRole, .enumToken(.paddingRoleRelaxed)),
            ]),
            Self.node(NodeId(51), .text, padded, [(.text, .string("0.3 MiB/s"))]),
        ]))
        defer { harness.window.close() }
        harness.window.setContentSize(NSSize(width: 600, height: 500))
        harness.window.contentView?.layoutSubtreeIfNeeded()

        for id in [card, rowCard, padded] {
            let view = try harness.view(id)
            let background = try #require(Self.background(of: view), "node \(id) is a card")
            #expect(view.subviews.first === background, "behind the group's children")
            #expect(background.frame == view.bounds, "the card is the whole group: \(background.frame)")
            #expect(background.fillColor === SemanticPalette.cardBackground)
            #expect(background.borderColor == NSColor.separatorColor)
            #expect(CardBackgroundView.borderWidth == 1 && CardBackgroundView.cornerRadius == 8)
            // The drawing is not an element and takes no click.
            #expect(!background.isAccessibilityElement())
            #expect(background.hitTest(NSPoint(x: background.frame.midX, y: background.frame.midY)) == nil)
        }
        #expect(try harness.view(rowCard) is WrappingRowView)
        // `padding_role` is the content's inset; without one, the scale's normal value.
        #expect(Self.insets(of: try harness.view(card)) == [8, 8, 8, 8])
        #expect(Self.insets(of: try harness.view(rowCard)) == [8, 8, 8, 8])
        #expect(Self.insets(of: try harness.view(padded)) == [16, 16, 16, 16])
        // The content is inside the inset.
        let cardView = try harness.view(card)
        let figure = try harness.view(NodeId(11))
        let figureRect = cardView.convert(figure.alignmentRect(forFrame: figure.frame), from: figure.superview)
        #expect(figureRect.minX >= 8 - 0.5 && cardView.bounds.maxY - figureRect.maxY >= 8 - 0.5, "inset content: \(figureRect)")

        // A label alone, and an emphasis without a label, draw nothing, as before.
        for id in [labelled, unlabelled] {
            #expect(Self.background(of: try harness.view(id)) == nil, "node \(id) is not a card")
            #expect(Self.insets(of: try harness.view(id)) == [0, 0, 0, 0])
        }
    }

    @Test
    func theRoleAddsAndRemovesTheCardInPlaceAndTheGroupStaysTheSameAccessibilityGroup() throws {
        let (group, child) = (NodeId(10), NodeId(11))
        let harness = try Harness(Self.tree([
            Self.node(group, .column, Self.column, [(.label, .string("CPU")), (.accessibleDescription, .string("Host CPU"))]),
            Self.node(child, .text, group, [(.text, .string("26.1%"))]),
        ]))
        defer { harness.window.close() }
        let view = try harness.view(group)
        let childView = try harness.view(child)
        func accessibility() -> [String?] {
            [view.accessibilityRole()?.rawValue, view.accessibilityLabel(), view.accessibilityHelp(),
             String(view.isAccessibilityElement())]
        }
        let plain = accessibility()
        #expect(plain == [NSAccessibility.Role.group.rawValue, "CPU", "Host CPU", "true"])
        #expect(Self.background(of: view) == nil)

        try harness.commit([.setProperty(id: group, property: .role, value: .enumToken(.importanceEmphasized))])
        #expect(Self.background(of: view) != nil, "the role makes it a card")
        #expect(Self.insets(of: view) == [8, 8, 8, 8])
        #expect(try harness.view(group) === view && harness.view(child) === childView, "nothing rebuilt")
        #expect(accessibility() == plain, "the same labelled group")
        #expect((view as? NSStackView)?.arrangedSubviews.map(ObjectIdentifier.init) == [ObjectIdentifier(childView)])

        // Another Importance, a cleared role and a cleared label each remove the drawing.
        try harness.commit([.setProperty(id: group, property: .role, value: .enumToken(.importanceDeEmphasized))])
        #expect(Self.background(of: view) == nil && Self.insets(of: view) == [0, 0, 0, 0])
        try harness.commit([.setProperty(id: group, property: .role, value: .enumToken(.importanceEmphasized))])
        #expect(Self.background(of: view) != nil)
        try harness.commit([.clearProperty(id: group, property: .role)])
        #expect(Self.background(of: view) == nil && Self.insets(of: view) == [0, 0, 0, 0])
        try harness.commit([.setProperty(id: group, property: .role, value: .enumToken(.importanceEmphasized))])
        try harness.commit([.clearProperty(id: group, property: .label)])
        #expect(Self.background(of: view) == nil, "an unlabelled group is no card")
        #expect(try harness.view(child) === childView)
    }

    /// A window whose `appearance` is dark draws the card in its dark colour, and a light one
    /// in its light colour, whatever the application's appearance is.
    @Test(arguments: [NSAppearance.Name.aqua, .darkAqua])
    func aCardIsDrawnInTheColoursOfItsWindowsAppearance(name: NSAppearance.Name) throws {
        let card = NodeId(10)
        let harness = try Harness(Self.tree([
            Self.node(card, .column, Self.column, [
                (.label, .string("CPU")), Self.emphasized, (.minimumSize, .size(Size(width: 200, height: 120))),
            ]),
        ]))
        defer { harness.window.close() }
        let appearance = try #require(NSAppearance(named: name))
        harness.window.appearance = appearance
        harness.window.setContentSize(NSSize(width: 400, height: 300))
        harness.window.contentView?.layoutSubtreeIfNeeded()
        let background = try #require(Self.background(of: try harness.view(card)))
        let bitmap = try #require(background.bitmapImageRepForCachingDisplay(in: background.bounds))
        background.cacheDisplay(in: background.bounds, to: bitmap)
        let drawn = try #require(bitmap.colorAt(x: bitmap.pixelsWide / 2, y: bitmap.pixelsHigh / 2)?.usingColorSpace(.sRGB))
        let expected = try #require(SemanticPalette.resolved(SemanticPalette.cardBackground, in: appearance))
        for (got, want) in [
            (drawn.redComponent, expected.redComponent), (drawn.greenComponent, expected.greenComponent),
            (drawn.blueComponent, expected.blueComponent),
        ] {
            // The bitmap is in the display's colour space, so a channel is near, not equal; the
            // light and the dark values are 0.8 apart.
            #expect(abs(got - want) < 0.08, "the fill in \(name.rawValue): \(drawn) for \(expected)")
        }
        // The corner is rounded away: nothing is drawn in the corner pixel.
        #expect((bitmap.colorAt(x: 0, y: 0)?.alphaComponent ?? 1) < 0.5)
    }

    // MARK: - R5

    static func icon(_ icon: StandardIcon) -> (PropertyRef, Value) { (.icon, .enumToken(icon.enumToken)) }
    static let quiet: (PropertyRef, Value) = (.role, .enumToken(.actionRoleQuiet))

    @Test
    func aQuietIconButtonHasNoBezelAndKeepsItsSizeActionAndName() throws {
        let (info, quietText, normalIcon) = (NodeId(10), NodeId(11), NodeId(12))
        let harness = try Harness(Self.tree([
            Self.node(NodeId(6), .row, Self.column),
            Self.node(info, .button, NodeId(6), [(.label, .string("About CPU")), Self.icon(.info), Self.quiet]),
            Self.node(quietText, .button, NodeId(6), [(.label, .string("More")), Self.quiet]),
            Self.node(normalIcon, .button, NodeId(6), [(.label, .string("Refresh")), Self.icon(.refresh)]),
        ]))
        defer { harness.window.close() }
        var interactions: [SemanticInteraction] = []
        harness.renderer.controlFactory.onInteraction = { interactions.append($0) }
        harness.window.contentView?.layoutSubtreeIfNeeded()
        let button = try #require(try harness.view(info) as? HoverFeedbackButton)
        #expect(!button.isBordered, "no bezel")
        #expect(button.contentTintColor === SemanticPalette.secondaryText, "the symbol is secondary")
        #expect(button.image != nil && button.imagePosition == .imageOnly)
        #expect(button.tintsBorderlessIcon, "it draws its own pressed feedback, and hover as before")
        // The same hit area: at least the size the inline bezel gave the same image.
        let bezelled = NSButton(image: try #require(button.image), target: nil, action: nil)
        bezelled.bezelStyle = .inline
        bezelled.imagePosition = .imageOnly
        let reference = bezelled.intrinsicContentSize
        let size = button.alignmentRect(forFrame: button.frame).size
        #expect(button.intrinsicContentSize.width >= reference.width && button.intrinsicContentSize.height >= reference.height)
        #expect(size.width >= reference.width - 0.5 && size.height >= reference.height - 0.5, "laid out \(size), bezelled \(reference)")
        // The same accessibility and the same click.
        #expect(button.title == "About CPU" && button.cell?.accessibilityLabel() == "About CPU")
        #expect(button.toolTip == "About CPU")
        #expect(button.sendAction(button.action, to: button.target))
        #expect(interactions == [.activate(nodeID: info)])

        // A quiet Button without an icon keeps its inline bezel; an icon without the role its own.
        let text = try #require(try harness.view(quietText) as? NSButton)
        #expect(text.isBordered && text.bezelStyle == .inline && text.contentTintColor == nil)
        let plain = try #require(try harness.view(normalIcon) as? NSButton)
        #expect(plain.isBordered && plain.bezelStyle == .rounded)

        // In place (§23): the icon and the role each give the bezel back and take it away.
        try harness.commit([.clearProperty(id: info, property: .icon)])
        #expect(try harness.view(info) === button)
        #expect(button.isBordered && button.bezelStyle == .inline && button.contentTintColor == nil && button.image == nil)
        try harness.commit([.setProperty(id: info, property: .icon, value: .enumToken(StandardIcon.info.enumToken))])
        #expect(!button.isBordered && button.contentTintColor === SemanticPalette.secondaryText)
        try harness.commit([.setProperty(id: info, property: .role, value: .enumToken(.actionRoleNormal))])
        #expect(button.isBordered && button.bezelStyle == .rounded && button.contentTintColor == nil)
        try harness.commit([.setProperty(id: info, property: .role, value: .enumToken(.actionRoleDestructive))])
        #expect(button.isBordered && button.contentTintColor == .systemRed)
        try harness.commit([.setProperty(id: info, property: .role, value: .enumToken(.actionRoleQuiet))])
        #expect(!button.isBordered && button.contentTintColor === SemanticPalette.secondaryText)
        try harness.commit([.setProperty(id: normalIcon, property: .role, value: .enumToken(.actionRoleQuiet))])
        #expect(!plain.isBordered)
    }

    @Test
    func aQuietIconToggleHasNoBezelAndShowsItsStateByItsTint() throws {
        let toggle = NodeId(10)
        let harness = try Harness(Self.tree([
            Self.node(NodeId(6), .row, Self.column),
            Self.node(toggle, .toggle, NodeId(6), [(.label, .string("Filter")), Self.icon(.filter), Self.quiet]),
        ]))
        defer { harness.window.close() }
        var interactions: [SemanticInteraction] = []
        harness.renderer.controlFactory.onInteraction = { interactions.append($0) }
        let button = try #require(try harness.view(toggle) as? NSButton)
        #expect(!button.isBordered && button.image != nil)
        #expect(button.contentTintColor === SemanticPalette.secondaryText, "off: secondary")
        try harness.commit([.setProperty(id: toggle, property: .value, value: .bool(true))])
        #expect(button.state == .on && button.contentTintColor == .controlAccentColor, "on: the accent colour")
        try harness.commit([.setProperty(id: toggle, property: .value, value: .bool(false))])
        #expect(button.contentTintColor === SemanticPalette.secondaryText)
        // A click toggles through the cell and sends VALUE_CHANGED, as a bezelled Toggle does.
        button.state = .on
        #expect(button.sendAction(button.action, to: button.target))
        #expect(interactions == [.valueChanged(nodeID: toggle, value: .bool(true))])
        #expect(button.contentTintColor == .controlAccentColor)
        #expect(button.title == "Filter" && button.cell?.accessibilityLabel() == "Filter")
        // Without the role it is the bezelled push toggle it was.
        try harness.commit([.clearProperty(id: toggle, property: .role)])
        #expect(button.isBordered && button.bezelStyle == .rounded)
    }

    /// Leaving the quiet role for one that is not an action's gives the bezel back untinted,
    /// on or off, as a mount with that role has it.
    @Test(arguments: [true, false])
    func aQuietIconToggleThatTakesAnImportanceIsNotTinted(on: Bool) throws {
        let toggle = NodeId(10)
        let harness = try Harness(Self.tree([
            Self.node(NodeId(6), .row, Self.column),
            Self.node(toggle, .toggle, NodeId(6), [(.label, .string("Filter")), Self.icon(.filter), Self.quiet, (.value, .bool(on))]),
        ]))
        defer { harness.window.close() }
        let button = try #require(try harness.view(toggle) as? NSButton)
        try #require(!button.isBordered && button.contentTintColor != nil)
        try harness.commit([.setProperty(id: toggle, property: .role, value: .enumToken(.importanceEmphasized))])
        let renderer = LayoutRenderer()
        try renderer.mount(store: harness.store)
        let fresh = try #require(renderer.registry.view(for: toggle) as? NSButton)
        defer { fresh.window?.close() }
        #expect(button.isBordered == fresh.isBordered && button.contentTintColor == fresh.contentTintColor)
        #expect(button.contentTintColor == nil)
        try harness.commit([.setProperty(id: toggle, property: .value, value: .bool(!on))])
        #expect(button.contentTintColor == nil)
    }
}
