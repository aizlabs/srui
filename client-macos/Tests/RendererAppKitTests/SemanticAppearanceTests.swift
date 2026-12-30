//
// SemanticAppearanceTests.swift
// RendererAppKitTests
//
// PX-073-G15 (§7.1, §10, §22.4, §22.8, §23): the renderer's own text colours, the status
// role, a Text's alignment in its box and the spacing scale. Generic rules, triggered by a node
// type, a standard property or a registry enum value only.
//
//  - R1: a Text whose role is TextRole `status` is 11 pt regular in the secondary text colour;
//    `caption` uses the same colour.
//  - R2: the secondary, warning and error text colours reach WCAG 4.5:1 on the window
//    background and on the card background, in the light and in the dark appearance. The
//    measured ratios are printed.
//  - R11: a Text with `horizontal_alignment` `trailing` or `center` aligns its text in its own
//    frame; leading and absent keep the natural edge.
//  - R12: `spacing_role` and `padding_role` none, tight, normal, relaxed are 0, 4, 8, 16 points
//    in every container, and a cleared role is the container's mount default.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(1)))
@MainActor
struct SemanticAppearanceTests {
    static let surface = SplitRenderingTests.surfaceID

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    /// A mounted tree and the commits that change it in place.
    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store = SemanticStore()

        init(_ operations: [SemanticModel.Operation]) throws {
            for op in operations { try op.apply(to: &store) }
            try renderer.mount(store: store)
        }

        var window: NSWindow { renderer.registry.handle(for: SemanticAppearanceTests.surface)!.window! }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            let classes = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations), newStore: next
            )
            #expect(classes.allSatisfy { !$0.isStructureAffecting }, "applied in place")
            store = next
        }

        func view(_ id: NodeId) throws -> NSView { try #require(renderer.registry.view(for: id)) }
    }

    // MARK: - R1

    @Test
    func aStatusTextIsSmallAndSecondaryAndACaptionSharesItsColour() throws {
        let (status, caption, body) = (NodeId(10), NodeId(11), NodeId(12))
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(status, .text, Self.surface, [(.text, .string("131 processes")), (.role, .enumToken(.textRoleStatus))]),
            Self.node(caption, .text, Self.surface, [(.text, .string("of 4 CPUs")), (.role, .enumToken(.textRoleCaption))]),
            Self.node(body, .text, Self.surface, [(.text, .string("Body"))]),
        ])
        defer { harness.window.close() }
        let statusField = try #require(try harness.view(status) as? NSTextField)
        let captionField = try #require(try harness.view(caption) as? NSTextField)
        let bodyField = try #require(try harness.view(body) as? NSTextField)
        #expect(statusField.font == NSFont.systemFont(ofSize: 11), "11 pt regular, not 13 pt medium")
        #expect(statusField.textColor === SemanticPalette.secondaryText)
        #expect(captionField.font == NSFont.systemFont(ofSize: 11))
        #expect(captionField.textColor === SemanticPalette.secondaryText)
        #expect(bodyField.font?.pointSize == 13)

        // In place (§23): the same label takes the status style and gives it back.
        try harness.commit([.setProperty(id: body, property: .role, value: .enumToken(.textRoleStatus))])
        #expect(try harness.view(body) === bodyField)
        #expect(bodyField.font == NSFont.systemFont(ofSize: 11) && bodyField.textColor === SemanticPalette.secondaryText)
        try harness.commit([.clearProperty(id: body, property: .role)])
        #expect(bodyField.font == NSFont.systemFont(ofSize: 13) && bodyField.textColor == .labelColor)
        // Warning and error keep their weight and take the measured colours.
        try harness.commit([.setProperty(id: body, property: .role, value: .enumToken(.textRoleWarning))])
        #expect(bodyField.textColor === SemanticPalette.warningText)
        try harness.commit([.setProperty(id: body, property: .role, value: .enumToken(.textRoleError))])
        #expect(bodyField.textColor === SemanticPalette.errorText)
    }

    // MARK: - R2

    /// The WCAG contrast ratios of the renderer's text colours on its two backgrounds, in both
    /// appearances. Printed, so a run's log holds the numbers for this macOS.
    @Test
    func secondaryWarningAndErrorTextReachFourPointFiveToOneInBothAppearances() throws {
        let backgrounds: [(String, NSColor)] = [
            ("window", .windowBackgroundColor), ("card", SemanticPalette.cardBackground),
        ]
        let measured: [(String, NSColor)] = [
            ("secondaryText", SemanticPalette.secondaryText),
            ("warningText", SemanticPalette.warningText),
            ("errorText", SemanticPalette.errorText),
            ("labelColor (primary)", .labelColor),
        ]
        var lines: [String] = []
        for name in [NSAppearance.Name.aqua, .darkAqua] {
            let appearance = try #require(NSAppearance(named: name))
            for (backgroundName, background) in backgrounds {
                let resolved = try #require(SemanticPalette.resolved(background, in: appearance))
                for (colourName, colour) in measured {
                    let ratio = try #require(SemanticPalette.contrastRatio(colour, on: background, in: appearance))
                    lines.append(String(
                        format: "R2 contrast %@ %@ on %@ (%@): %.2f:1",
                        name == .aqua ? "light" : "dark", colourName, backgroundName, Self.hex(resolved), ratio
                    ))
                    #expect(ratio >= 4.5, "\(colourName) on \(backgroundName) in \(name.rawValue): \(ratio)")
                }
                // For comparison only: the system's secondary label colour, which this replaces.
                let system = try #require(SemanticPalette.contrastRatio(.secondaryLabelColor, on: background, in: appearance))
                lines.append(String(
                    format: "R2 contrast %@ system secondaryLabelColor on %@: %.2f:1 (not used)",
                    name == .aqua ? "light" : "dark", backgroundName, system
                ))
            }
        }
        print(lines.joined(separator: "\n"))

        // The ratio is WCAG's: black on white is 21:1, and a colour on itself 1:1.
        let aqua = try #require(NSAppearance(named: .aqua))
        let blackOnWhite = try #require(SemanticPalette.contrastRatio(.black, on: .white, in: aqua))
        #expect(abs(blackOnWhite - 21) < 0.01)
        #expect(abs(try #require(SemanticPalette.contrastRatio(.white, on: .white, in: aqua)) - 1) < 0.001)
        // The values chosen, each a light and a dark one resolved by the appearance asked for.
        let dark = try #require(NSAppearance(named: .darkAqua))
        #expect(Self.hex(try #require(SemanticPalette.resolved(SemanticPalette.secondaryText, in: aqua))) == "#5C5C61")
        #expect(Self.hex(try #require(SemanticPalette.resolved(SemanticPalette.secondaryText, in: dark))) == "#A9A9AE")
        #expect(Self.hex(try #require(SemanticPalette.resolved(SemanticPalette.cardBackground, in: aqua))) == "#F6F6F7")
        #expect(Self.hex(try #require(SemanticPalette.resolved(SemanticPalette.cardBackground, in: dark))) == "#2A2A2C")
    }

    static func hex(_ color: NSColor) -> String {
        String(
            format: "#%02X%02X%02X", Int((color.redComponent * 255).rounded()),
            Int((color.greenComponent * 255).rounded()), Int((color.blueComponent * 255).rounded())
        )
    }

    // MARK: - R11

    @Test
    func aTextAlignsItsTextInItsOwnFrame() throws {
        let (trailing, centred, leading, plain) = (NodeId(10), NodeId(11), NodeId(12), NodeId(13))
        let wide: (PropertyRef, Value) = (.minimumSize, .size(Size(width: 200, height: 0)))
        func label(_ id: NodeId, _ alignment: EnumToken?) -> SemanticModel.Operation {
            let aligned: [(PropertyRef, Value)] = alignment.map { [(.horizontalAlignment, .enumToken($0))] } ?? []
            return Self.node(id, .text, NodeId(5), [(.text, .string("Owner")), wide] + aligned)
        }
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(NodeId(5), .column, Self.surface, [(.horizontalAlignment, .enumToken(.horizontalAlignmentLeading))]),
            label(trailing, .horizontalAlignmentTrailing),
            label(centred, .horizontalAlignmentCenter),
            label(leading, .horizontalAlignmentLeading),
            label(plain, nil),
        ])
        defer { harness.window.close() }
        harness.window.contentView?.layoutSubtreeIfNeeded()
        func field(_ id: NodeId) throws -> NSTextField { try #require(try harness.view(id) as? NSTextField) }
        #expect(try field(trailing).alignment == .right)
        #expect(try field(centred).alignment == .center)
        #expect(try field(leading).alignment == .natural, "leading is unchanged")
        #expect(try field(plain).alignment == .natural, "absent is unchanged")
        // The minimum makes the frame wider than the text, so the alignment is what places it.
        let box = try field(trailing)
        #expect(box.alignmentRect(forFrame: box.frame).width >= 200 - 0.5)
        #expect((box.cell?.cellSize.width ?? 0) < 200)

        // In place: the same label follows a changed and a cleared alignment.
        try harness.commit([.setProperty(id: plain, property: .horizontalAlignment, value: .enumToken(.horizontalAlignmentTrailing))])
        #expect(try field(plain).alignment == .right)
        try harness.commit([.clearProperty(id: trailing, property: .horizontalAlignment)])
        #expect(try field(trailing).alignment == .natural)
        #expect(try harness.view(trailing) === box)
    }

    // MARK: - R12

    static let scale: [(spacing: EnumToken, padding: EnumToken, points: CGFloat)] = [
        (.spacingRoleNone, .paddingRoleNone, 0), (.spacingRoleTight, .paddingRoleTight, 4),
        (.spacingRoleNormal, .paddingRoleNormal, 8), (.spacingRoleRelaxed, .paddingRoleRelaxed, 16),
    ]

    /// What a container's native view holds as its gap and its inset.
    static func metrics(of view: NSView) throws -> (spacing: CGFloat, padding: NSEdgeInsets?) {
        if let row = view as? WrappingRowView { return (row.spacing, row.edgeInsets) }
        if let stack = view as? NSStackView { return (stack.spacing, stack.edgeInsets) }
        if let grid = view as? NSGridView {
            #expect(grid.rowSpacing == grid.columnSpacing)
            return (grid.rowSpacing, nil)
        }
        let document = try #require((view as? NSScrollView)?.documentView as? NSStackView)
        return (document.spacing, document.edgeInsets)
    }

    @Test
    func theFourRolesAreZeroFourEightSixteenInEveryContainer() throws {
        #expect(SemanticSpacing.none == 0 && SemanticSpacing.tight == 4)
        #expect(SemanticSpacing.normal == 8 && SemanticSpacing.relaxed == 16)
        // Surface, a wrapping Row, a Column, a one-line Row (in a Row), a Grid, a Scroll, a card
        // and a Dialog. Each is listed with the gap and inset it has without either property.
        let (wrappingRow, column, innerRow, grid, scroll, card, dialog) =
            (NodeId(10), NodeId(11), NodeId(12), NodeId(13), NodeId(14), NodeId(15), NodeId(16))
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(column, .column, Self.surface),
            Self.node(wrappingRow, .row, column),
            Self.node(innerRow, .row, wrappingRow),
            Self.node(grid, .grid, column),
            Self.node(scroll, .scroll, column),
            Self.node(NodeId(140), .column, scroll),
            Self.node(card, .column, column, [(.label, .string("CPU")), (.role, .enumToken(.importanceEmphasized))]),
            Self.node(dialog, .dialog, Self.surface, [(.visibility, .enumToken(.visibilityCollapsed))]),
        ])
        defer { harness.window.close() }
        #expect(try harness.view(wrappingRow) is WrappingRowView)
        #expect(try harness.view(innerRow) is NSStackView)
        let containers: [(NodeId, defaultSpacing: CGFloat, defaultPadding: CGFloat)] = [
            (Self.surface, 14, 20), (wrappingRow, 8, 0), (column, 8, 0), (innerRow, 8, 0), (grid, 8, 0),
            (scroll, 8, 0), (card, 8, 8), (dialog, 14, 20),
        ]
        func expect(_ id: NodeId, spacing: CGFloat, padding: CGFloat, _ what: String) throws {
            let metrics = try Self.metrics(of: try harness.view(id))
            #expect(metrics.spacing == spacing, "\(what): spacing of node \(id)")
            if let insets = metrics.padding {
                #expect(
                    [insets.top, insets.left, insets.bottom, insets.right] == [padding, padding, padding, padding],
                    "\(what): padding of node \(id)"
                )
            }
        }
        for (id, spacing, padding) in containers {
            try expect(id, spacing: spacing, padding: padding, "mounted without the roles")
        }
        for step in Self.scale {
            try harness.commit(containers.flatMap { container in [
                SemanticModel.Operation.setProperty(id: container.0, property: .spacingRole, value: .enumToken(step.spacing)),
                .setProperty(id: container.0, property: .paddingRole, value: .enumToken(step.padding)),
            ] })
            for (id, _, _) in containers {
                try expect(id, spacing: step.points, padding: step.points, "role \(step.points)")
            }
        }
        // A container in a Scroll takes the visible width less the Scroll's inset.
        let fills = try #require(harness.renderer.registry.handle(for: scroll)).scrollFillConstraints
        #expect(fills.count == 1 && fills.allSatisfy { $0.constant == -32 })
        // Cleared in place: what a mount without the property gives, container by container.
        try harness.commit(containers.flatMap { container in [
            SemanticModel.Operation.clearProperty(id: container.0, property: .spacingRole),
            .clearProperty(id: container.0, property: .paddingRole),
        ] })
        for (id, spacing, padding) in containers {
            try expect(id, spacing: spacing, padding: padding, "cleared")
        }
    }
}
