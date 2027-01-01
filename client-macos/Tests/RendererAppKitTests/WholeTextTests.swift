//
// WholeTextTests.swift
// RendererAppKitTests
//
// PX-073-G19, the owner's review (§10, §22.4, §23): a Text in a wrapping Row is never cut so that
// it reads as something else. A label in no window measures to half a point and a frame on a
// display of one pixel per point drops that half, so a Text with a natural width of 39.5 points
// got 39, wrapped there, and the line, made one Text high, showed its first words only: `3.1` for
// `3.1 MiB`, `96.6` for `96.6%`, `of 7.4 GiB · swap` for `of 7.4 GiB · swap none`, `of 4 logical`
// for `of 4 logical CPUs`.
//
//  - Every Text of a card's headline and of a small graph's figure line needs no more height at
//    the width of its frame than its frame has, and nothing cuts it sideways, at every window
//    width from 760 to 2560 points, and after a refresh of its words.
//  - A Text is placed at whole points, which is what makes the first rule hold on a display of
//    any scale: this check fails on every display when the defect is put back.
//  - A figure too wide for the line beside its title starts a line of its own, whole.
//  - A Split puts its divider at a whole point, so its panes are as wide after a change in place
//    as in a fresh mount.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct WholeTextTests {
    typealias Harness = RowBaselineAndLineHeightTests.Harness

    static let split = NodeId(40)
    static let pane = NodeId(42)
    static let headlines = [
        ("27.0%", "of 4 logical CPUs"), ("2.9 GiB", "of 7.4 GiB \u{00B7} swap none"),
        ("11.1%", "of 16 logical CPUs"), ("1023.9 MiB", "of 7.4 GiB \u{00B7} swap 1.0 GiB of 2.0 GiB"),
    ]
    static let figures = [("CPU, % of one CPU", "96.6%"), ("Resident memory", "3.1 MiB"), ("Resident memory", "1023.9 MiB")]

    static func headline(_ index: Int) -> (row: NodeId, figure: NodeId, caption: NodeId) {
        let base = 100 + UInt64(index) * 10
        return (NodeId(base + 1), NodeId(base + 2), NodeId(base + 3))
    }

    static func figure(_ index: Int) -> (row: NodeId, title: NodeId, spacer: NodeId, value: NodeId) {
        let base = 200 + UInt64(index) * 10
        return (NodeId(base), NodeId(base + 1), NodeId(base + 2), NodeId(base + 3))
    }

    /// A band of `cards` growing cards with a headline each, over a Split whose trailing pane holds
    /// figure lines: [caption, Spacer(grow), figure].
    static func tree(cards: Int) -> [SemanticModel.Operation] {
        let node = LayoutFitTests.node
        let fill = LayoutFitTests.fill
        let tight: (PropertyRef, Value) = (.spacingRole, .enumToken(.spacingRoleTight))
        let grow: (PropertyRef, Value) = (.grow, .float64(1))
        func role(_ token: EnumToken) -> (PropertyRef, Value) { (.role, .enumToken(token)) }
        func words(_ text: String) -> (PropertyRef, Value) { (.text, .string(text)) }
        let surface = SplitRenderingTests.surfaceID
        var ops: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface),
            node(NodeId(5), .column, surface, [fill, grow]),
            node(NodeId(6), .row, NodeId(5), []),
        ]
        for (index, text) in headlines.prefix(cards).enumerated() {
            let card = NodeId(100 + UInt64(index) * 10)
            let ids = headline(index)
            ops += [
                node(card, .column, NodeId(6), [
                    fill, grow, tight, role(.importanceEmphasized), (.label, .string("Card \(index)")),
                    (.paddingRole, .enumToken(.paddingRoleNormal)),
                    (.minimumSize, .size(Size(width: 168, height: 0))),
                ]),
                node(ids.row, .row, card, [tight]),
                node(ids.figure, .text, ids.row, [words(text.0), role(.textRoleHeading)]),
                node(ids.caption, .text, ids.row, [words(text.1), role(.textRoleCaption)]),
            ]
        }
        ops += [
            node(split, .split, NodeId(5), [grow, (.splitAxis, .enumToken(.splitAxisSideBySide))]),
            node(NodeId(41), .scroll, split, [grow]),
            node(pane, .scroll, split, []),
            node(NodeId(43), .column, pane, [fill, tight, role(.importanceDeEmphasized)]),
        ]
        for (index, text) in figures.enumerated() {
            let ids = figure(index)
            ops += [
                node(ids.row, .row, NodeId(43), [tight]),
                node(ids.title, .text, ids.row, [words(text.0), role(.textRoleCaption)]),
                node(ids.spacer, .spacer, ids.row, [grow]),
                node(ids.value, .text, ids.row, [words(text.1), role(.textRoleBody)]),
            ]
        }
        return ops
    }

    /// The Texts that do not show all their words: laid out at the width of its frame a Text needs
    /// more height than the frame has, or an ancestor cuts it sideways.
    static func cutTexts(_ h: Harness) -> [String] {
        h.renderer.registry.allHandles.compactMap { handle in
            guard let field = handle.view as? NSTextField, !field.stringValue.isEmpty, let cell = field.cell else { return nil }
            let needed = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: field.bounds.width, height: 10_000)).height
            let sideways = field.visibleRect.height > 0 && field.visibleRect.width < field.bounds.width - 0.5
            guard needed > field.bounds.height + 0.5 || sideways else { return nil }
            return "#\(handle.nodeID.value) '\(field.stringValue)' in \(field.frame.size), needs \(needed) pt of height"
        }
    }

    /// The Texts of wrapping Rows whose wrap width is not a whole number of points.
    static func fractionalTexts(_ h: Harness) -> [String] {
        h.renderer.registry.allHandles.compactMap { handle in
            guard let field = handle.view as? NSTextField, field.superview is WrappingRowView else { return nil }
            let width = field.preferredMaxLayoutWidth
            return width == width.rounded() ? nil : "#\(handle.nodeID.value) '\(field.stringValue)' at \(width) pt"
        }
    }

    /// Four cards, and three, whose widths are thirds of a point.
    @Test(arguments: [4, 3])
    func noTextOfACardOrAFigureLineIsCutAtAnyWindowWidth(cards: Int) throws {
        let h = try Harness(Self.tree(cards: cards))
        defer { h.window.close() }
        var cut: [String] = []
        var fractional: [String] = []
        for width in stride(from: CGFloat(760), through: 2560, by: 11) {
            h.layout(width: width, height: 700)
            cut += Self.cutTexts(h).map { "\(Int(width)) wide: \($0)" }
            fractional += Self.fractionalTexts(h).map { "\(Int(width)) wide: \($0)" }
        }
        #expect(cut.isEmpty, "\(cut.count) cut, such as \(cut.prefix(3).joined(separator: "; "))")
        #expect(fractional.isEmpty, "\(fractional.count) not at whole points, such as \(fractional.prefix(3))")
    }

    @Test
    func aRefreshedFigureIsWholeInPlace() throws {
        let h = try Harness(Self.tree(cards: 4))
        defer { h.window.close() }
        h.layout(width: 1280, height: 700)
        for (cpu, memory) in [("9.9%", "980 KiB"), ("100.0%", "1.0 MiB"), ("0.1%", "12.3 GiB"), ("98.7%", "1023.9 KiB")] {
            try h.commit([
                .setProperty(id: Self.figure(0).value, property: .text, value: .string(cpu)),
                .setProperty(id: Self.figure(1).value, property: .text, value: .string(memory)),
                .setProperty(id: Self.headline(0).figure, property: .text, value: .string(cpu)),
                .setProperty(id: Self.headline(1).figure, property: .text, value: .string(memory)),
            ])
            #expect(Self.cutTexts(h).isEmpty, "\(cpu), \(memory): \(Self.cutTexts(h))")
            #expect(Self.fractionalTexts(h).isEmpty, "\(cpu), \(memory): \(Self.fractionalTexts(h))")
        }
    }

    /// Cards that state a preferred width share their line by that, not by the words they happen to
    /// hold: no figure moves a card's edge, which a pointer may be resting on.
    @Test(arguments: [CGFloat(760), 1145, 1280, 2560])
    func aCardWithAPreferredWidthKeepsItsWidthThroughChangingFigures(width: CGFloat) throws {
        let h = try Harness(Self.tree(cards: 4))
        defer { h.window.close() }
        // The content itself, so that no display clamps the width to its own.
        let content = try #require(h.window.contentView)
        func layOut() throws {
            content.setFrameSize(NSSize(width: width, height: 700))
            content.layoutSubtreeIfNeeded()
            try #require(h.view(NodeId(6)).frame.width == width - 40, "the band is as wide as was asked for, within the window's margins")
        }
        try layOut()
        func frames() throws -> [NSRect] { try (0..<4).map { try h.view(NodeId(100 + UInt64($0) * 10)).frame } }
        func show(_ cpu: String, _ memory: String) throws {
            try h.commit([
                .setProperty(id: Self.headline(0).figure, property: .text, value: .string(cpu)),
                .setProperty(id: Self.headline(1).figure, property: .text, value: .string(memory)),
            ])
            try layOut()
        }
        try h.commit((0..<4).map {
            .setProperty(id: NodeId(100 + $0 * 10), property: .preferredSize, value: .size(Size(width: 168, height: 0)))
        })
        try layOut()
        let first = try frames()
        #expect(first.allSatisfy { $0.height > 30 }, "a preferred width says nothing of the height: \(first)")
        for (cpu, memory) in [("9.9%", "980 KiB"), ("100.0%", "1.0 MiB"), ("0.1%", "12.3 GiB"), ("88.8%", "1023.9 KiB")] {
            try show(cpu, memory)
            let now = try frames()
            #expect(zip(first, now).allSatisfy { $0.minX == $1.minX && $0.width == $1.width }, "\(cpu), \(memory): \(now), before \(first)")
        }
    }

    @Test
    func aSplitsDividerIsAtAWholePointAtEveryWidth() throws {
        let h = try Harness(Self.tree(cards: 4))
        defer { h.window.close() }
        let split = try #require(try h.view(Self.split) as? SemanticSplitView)
        for width in [CGFloat(760), 761, 762, 1001, 1280, 1283] {
            h.layout(width: width, height: 700)
            let position = try #require(split.positionOfDivider(at: 0))
            #expect(position == position.rounded(), "at \(width) pt: \(position)")
        }
    }

    /// A pane too narrow for the title and the figure on one line: the figure starts a line of its
    /// own, with its unit.
    @Test
    func aFigureWithoutRoomBesideItsTitleStartsALineOfItsOwnWhole() throws {
        let row = WrappingRowView()
        row.spacing = 4
        func label(_ text: String) -> SizeReportingLabel {
            let label = SizeReportingLabel(labelWithString: text)
            label.maximumNumberOfLines = 0
            label.lineBreakMode = .byWordWrapping
            return label
        }
        let (title, value) = (label("Resident memory"), label("1023.9 MiB"))
        row.addArrangedSubview(title)
        row.addArrangedSubview(value)
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        host.addSubview(row)
        let width = row.widthAnchor.constraint(equalToConstant: 400)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: host.leadingAnchor), row.topAnchor.constraint(equalTo: host.topAnchor), width,
        ])
        host.layoutSubtreeIfNeeded()
        #expect(row.lines.count == 1)
        let (oneLine, titleWidth, valueWidth) = (value.frame.height, title.frame.width, value.frame.width)
        for room in stride(from: titleWidth + valueWidth - 6, to: max(titleWidth, valueWidth), by: -7) {
            width.constant = room
            host.layoutSubtreeIfNeeded()
            #expect(row.lines == [[title], [value]], "at \(room) pt")
            #expect(value.frame.width == valueWidth && value.frame.height == oneLine, "the figure whole at \(room) pt: \(value.frame)")
        }
    }
}
