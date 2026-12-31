//
// RowEmptyAndFixedChildTests.swift
// RendererAppKitTests
//
// PX-073-G15, second round (§10, §22.4): two rules of a wrapping Row
// (`WrappingRowRendering.swift`) that a line of groups needs.
//
//  - A shown child that shows nothing and has no width of its own (a Text with no characters, a
//    Row whose shown children are all such) takes no width and no gap: the Row's line breaks,
//    its single-line width and the place of every other child are those of the Row without it.
//  - A child whose size hints fix its width takes no spare width, and a Row takes none because
//    it holds one: a group of a label, a value and a 48 pt bar is as wide as those three.
//
// Geometry is compared on alignment rects and by relation only (CI runs another macOS).
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(1)))
@MainActor
struct RowEmptyAndFixedChildTests {
    typealias Harness = RowBaselineAndLineHeightTests.Harness
    static let surface = RowBaselineAndLineHeightTests.surface
    static let column = RowBaselineAndLineHeightTests.column
    static let row = RowBaselineAndLineHeightTests.row
    static let words: [(NodeId, String)] = [
        (NodeId(30), "Graphs"), (NodeId(31), "CPU 25.8% of four"), (NodeId(32), "Memory 2.9 GiB of 7.4 GiB"),
        (NodeId(33), "Load 0.40 0.40 0.23"),
    ]
    static let emptyText = NodeId(40), emptyGroup = NodeId(41), emptyRow = NodeId(44), lastEmptyText = NodeId(45)

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    /// A Row of four Texts; with `empties`, also an empty Text after the first, a Row of two
    /// empty Texts after the second, and a Row without children and an empty Text at the end.
    static func line(empties: Bool) -> [SemanticModel.Operation] {
        var operations: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface),
            node(column, .column, surface, [LayoutFitTests.fill]),
            node(row, .row, column, [(.spacingRole, .enumToken(.spacingRoleRelaxed))]),
        ]
        for (index, word) in words.enumerated() {
            operations.append(node(word.0, .text, row, [(.text, .string(word.1))]))
            guard empties else { continue }
            if index == 0 { operations.append(node(emptyText, .text, row, [(.text, .string(""))])) }
            if index == 1 {
                operations.append(node(emptyGroup, .row, row, [(.spacingRole, .enumToken(.spacingRoleTight))]))
                operations.append(node(NodeId(42), .text, emptyGroup, [(.text, .string("")), (.role, .enumToken(.textRoleCaption))]))
                operations.append(node(NodeId(43), .text, emptyGroup, [(.text, .string(""))]))
            }
        }
        if empties {
            operations.append(node(emptyRow, .row, row))
            operations.append(node(lastEmptyText, .text, row, [(.text, .string(""))]))
        }
        return operations
    }

    /// The Row's lines as the indices of `words`, and each word's alignment rect.
    static func shape(_ harness: Harness) throws -> (lines: [[Int]], frames: [NSRect], single: CGFloat) {
        let rowView = try #require(try harness.view(row) as? WrappingRowView)
        let views = try words.map { try harness.view($0.0) }
        let lines = rowView.lines.map { line in line.compactMap { view in views.firstIndex { $0 === view } } }.filter { !$0.isEmpty }
        return (lines, try words.map { try harness.rect($0.0) }, rowView.singleLineNaturalWidth)
    }

    static func expectSame(_ a: Harness, _ b: Harness, _ when: String, sourceLocation: SourceLocation = #_sourceLocation) throws {
        let (plain, withEmpties) = (try shape(a), try shape(b))
        #expect(plain.lines == withEmpties.lines, "\(when): line breaks", sourceLocation: sourceLocation)
        #expect(abs(plain.single - withEmpties.single) < 0.5,
                "\(when): single-line width \(withEmpties.single), without the empty children \(plain.single)", sourceLocation: sourceLocation)
        for (index, pair) in zip(plain.frames, withEmpties.frames).enumerated() {
            #expect(abs(pair.0.minX - pair.1.minX) < 0.5 && abs(pair.0.width - pair.1.width) < 0.5 && abs(pair.0.minY - pair.1.minY) < 0.5,
                    "\(when): \(words[index].1) at \(pair.1), without the empty children \(pair.0)", sourceLocation: sourceLocation)
        }
    }

    /// An empty Text and an empty nested Row, between and after other children, change neither
    /// the line breaks nor the single-line width nor where any other child is, on one line and
    /// on several; a Text that gains characters takes its width and its gap, and gives both back.
    @Test
    func anEmptyTextOrAnEmptyRowTakesNoWidthAndNoGap() throws {
        let plain = try Harness(Self.line(empties: false))
        defer { plain.window.close() }
        let empties = try Harness(Self.line(empties: true))
        defer { empties.window.close() }
        var lineCounts: Set<Int> = []
        for width in [CGFloat(900), 520, 380, 300, 200, 760] {
            plain.layout(width: width)
            empties.layout(width: width)
            try Self.expectSame(plain, empties, "\(Int(width)) pt wide")
            lineCounts.insert(try Self.shape(plain).lines.count)
        }
        #expect(lineCounts.contains(1) && lineCounts.count >= 3, "one line and several were compared: \(lineCounts)")

        // In place: an empty Text that gains characters is a child like any other, with its gap.
        let single = try Self.shape(empties).single
        try empties.commit([.setProperty(id: Self.emptyText, property: .text, value: .string("Swap none"))])
        let filled = try Self.shape(empties).single
        let word = try empties.rect(Self.emptyText).width
        #expect(word > 20 && abs(filled - single - word - SemanticSpacing.relaxed) < 1,
                "a Text with characters takes its \(word) pt and one gap: \(filled), was \(single)")
        #expect(try empties.rect(Self.words[1].0).minX - empties.rect(Self.emptyText).maxX >= SemanticSpacing.relaxed - 0.5)
        // A Text in the nested Row makes that Row a child with a gap; emptied again, both go.
        try empties.commit([
            .setProperty(id: Self.emptyText, property: .text, value: .string("")),
            .setProperty(id: NodeId(43), property: .text, value: .string("1.8 MiB/s")),
        ])
        #expect(try Self.shape(empties).single > single + SemanticSpacing.relaxed + 20)
        try empties.commit([.setProperty(id: NodeId(43), property: .text, value: .string(""))])
        try Self.expectSame(plain, empties, "emptied again")
    }

    /// What is not empty keeps its gap: a Spacer, a Text held to a least width, a padded Row.
    @Test
    func aSpacerAHeldTextAndAPaddedRowAreNotEmpty() throws {
        let (spacer, held, padded) = (NodeId(50), NodeId(51), NodeId(52))
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(Self.row, .row, Self.column),
            Self.node(Self.words[0].0, .text, Self.row, [(.text, .string("Graphs"))]),
            Self.node(spacer, .spacer, Self.row, [(.grow, .float64(1))]),
            Self.node(held, .text, Self.row, [(.text, .string("")), (.minimumSize, .size(Size(width: 64, height: 0)))]),
            Self.node(padded, .row, Self.row, [(.paddingRole, .enumToken(.paddingRoleNormal))]),
            Self.node(Self.words[1].0, .text, Self.row, [(.text, .string("CPU"))]),
        ])
        defer { harness.window.close() }
        harness.layout(width: 760)
        for id in [spacer, held, padded] {
            #expect(!WrappingRowView.isEmpty(try harness.view(id)), "#\(id.value) is not empty")
        }
        #expect(try harness.rect(held).width >= 63.5, "a Text held to a least width keeps it")
        #expect(try harness.rect(spacer).width > 300, "the Spacer takes the spare width")
        #expect(try harness.rect(Self.words[1].0).minX - harness.rect(padded).maxX >= SemanticSpacing.normal - 0.5, "a padded Row keeps its gap")
    }

    /// The groups of one line (each a one-line Row of a label and its value) read as one line of
    /// text: the first Texts of the groups share a first baseline, whatever else a group holds
    /// (a button, a bar) and however high that makes it, with the Row's alignment absent,
    /// `center` or `top`; a Text beside the groups is on the same baseline. `bottom` places
    /// frames, as before.
    @Test(arguments: [nil, EnumToken.verticalAlignmentCenter, .verticalAlignmentTop])
    func theGroupsOfALineShareOneBaseline(alignment: EnumToken?) throws {
        let (graphs, button, word, cpu, cpuLabel, cpuValue, bar, load, loadLabel, loadValue, tail) =
            (NodeId(70), NodeId(71), NodeId(72), NodeId(73), NodeId(74), NodeId(75), NodeId(76), NodeId(77), NodeId(78), NodeId(79), NodeId(80))
        let tight: (PropertyRef, Value) = (.spacingRole, .enumToken(.spacingRoleTight))
        let caption: (PropertyRef, Value) = (.role, .enumToken(.textRoleCaption))
        let aligned: [(PropertyRef, Value)] = alignment.map { [(.verticalAlignment, .enumToken($0))] } ?? []
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(Self.row, .row, Self.column, [(.spacingRole, .enumToken(.spacingRoleRelaxed))] + aligned),
            Self.node(graphs, .row, Self.row, [tight]),
            LayoutFitTests.button(button, graphs, "Hide graphs"),
            Self.node(word, .text, graphs, [(.text, .string("Graphs"))]),
            Self.node(cpu, .row, Self.row, [tight]),
            Self.node(cpuLabel, .text, cpu, [(.text, .string("CPU")), caption]),
            Self.node(cpuValue, .text, cpu, [(.text, .string("25.8%"))]),
            Self.node(bar, .progress, cpu, [
                (.label, .string("CPU busy share")), (.value, .float64(0.26)),
                (.minimumSize, .size(Size(width: 48, height: 0))), (.maximumSize, .size(Size(width: 48, height: 65_535))),
            ]),
            Self.node(load, .row, Self.row, [tight]),
            Self.node(loadLabel, .text, load, [(.text, .string("Load")), caption]),
            Self.node(loadValue, .text, load, [(.text, .string("0.40 0.40 0.23"))]),
            Self.node(tail, .text, Self.row, [(.text, .string("36 processes")), caption]),
        ])
        defer { harness.window.close() }
        harness.layout(width: 900)
        func baseline(_ id: NodeId) throws -> CGFloat {
            try harness.rect(id).maxY - harness.view(id).firstBaselineOffsetFromTop
        }
        let heights = try [graphs, cpu, load].map { try harness.rect($0).height }
        try #require(Set(heights).count > 1, "the fixture's groups are of different heights: \(heights)")
        let texts = [word, cpuLabel, cpuValue, loadLabel, loadValue, tail]
        let baselines = try texts.map(baseline)
        #expect((baselines.max() ?? 0) - (baselines.min() ?? 0) < 0.5, "one baseline: \(baselines), groups \(heights) pt high")
        // The first group is placed by its frame, as before, and no group leaves the line.
        let line = try harness.rect(Self.row)
        for group in [graphs, cpu, load] {
            let frame = try harness.rect(group)
            #expect(frame.minY >= line.minY - 0.5 && frame.maxY <= line.maxY + 0.5, "#\(group.value) at \(frame) in \(line)")
        }
        if alignment == .verticalAlignmentTop {
            #expect(abs(try harness.rect(graphs).maxY - line.maxY) < 0.5, "the first group is at the line's top")
        } else {
            #expect(abs(try harness.rect(graphs).midY - line.midY) < 0.75, "the first group is centred on the line")
        }

        // `bottom` places frames; back in place, the baseline is shared again.
        try harness.commit([.setProperty(id: Self.row, property: .verticalAlignment, value: .enumToken(.verticalAlignmentBottom))])
        #expect(abs(try harness.rect(cpu).minY - harness.rect(load).minY) < 0.5, "bottoms are level")
        try harness.commit(alignment.map { [.setProperty(id: Self.row, property: .verticalAlignment, value: .enumToken($0))] }
            ?? [.clearProperty(id: Self.row, property: .verticalAlignment)])
        let again = try texts.map(baseline)
        #expect((again.max() ?? 0) - (again.min() ?? 0) < 0.5, "one baseline again: \(again)")
        // A group whose first Text is collapsed hangs on its next Text.
        try harness.commit([.setProperty(id: loadLabel, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(abs(try baseline(loadValue) - baseline(word)) < 0.5, "the value carries the group's baseline once its label is collapsed")
    }

    /// A group of a label, a value and a bar whose size hints fix its width is as wide as those
    /// three and the gaps between them, in a line with room to spare: the gap inside a group
    /// stays smaller than the gap between groups. A bar without a fixed width still takes the
    /// spare width, and so does its group.
    @Test(arguments: [true, false])
    func aGroupOfFixedWidthChildrenTakesNoSpareWidth(fixed: Bool) throws {
        let (graphs, group, label, value, bar, next, nextLabel, nextValue) =
            (NodeId(30), NodeId(60), NodeId(61), NodeId(62), NodeId(63), NodeId(64), NodeId(65), NodeId(66))
        var barProperties: [(PropertyRef, Value)] = [(.label, .string("CPU busy share")), (.value, .float64(0.26))]
        if fixed {
            barProperties += [
                (.minimumSize, .size(Size(width: 48, height: 0))), (.maximumSize, .size(Size(width: 48, height: 65_535))),
            ]
        }
        let tight: (PropertyRef, Value) = (.spacingRole, .enumToken(.spacingRoleTight))
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(Self.row, .row, Self.column, [(.spacingRole, .enumToken(.spacingRoleRelaxed))]),
            Self.node(graphs, .text, Self.row, [(.text, .string("Graphs"))]),
            Self.node(group, .row, Self.row, [tight]),
            Self.node(label, .text, group, [(.text, .string("CPU")), (.role, .enumToken(.textRoleCaption))]),
            Self.node(value, .text, group, [(.text, .string("25.8%"))]),
            Self.node(bar, .progress, group, barProperties),
            Self.node(next, .row, Self.row, [tight]),
            Self.node(nextLabel, .text, next, [(.text, .string("Load")), (.role, .enumToken(.textRoleCaption))]),
            Self.node(nextValue, .text, next, [(.text, .string("0.40 0.40 0.23"))]),
        ])
        defer { harness.window.close() }
        for width in [CGFloat(1200), 760] {
            harness.layout(width: width)
            let inner = try harness.rect(value).minX - harness.rect(label).maxX
            let between = try harness.rect(next).minX - harness.rect(group).maxX
            let groupWidth = try harness.rect(group).width
            let content = try harness.rect(bar).maxX - harness.rect(label).minX
            #expect(abs(between - SemanticSpacing.relaxed) < 1, "\(Int(width)) pt: \(between) pt between the groups")
            // What the group's three children are wide by themselves: the label and the value
            // as their text, the bar as its hint says.
            let labelWidth = try harness.rect(label).width, valueWidth = try harness.rect(value).width
            let labelText = try harness.singleLine(label).width, valueText = try harness.singleLine(value).width
            let natural = labelText + valueText + 48 + 2 * SemanticSpacing.tight
            if fixed {
                #expect(abs(try harness.rect(bar).width - 48) < 0.5, "the bar keeps its fixed width")
                #expect(abs(groupWidth - content) < 1, "\(Int(width)) pt: the group is \(groupWidth) pt wide for \(content) pt of content")
                #expect(abs(groupWidth - natural) < 1.5, "\(Int(width)) pt: the group is \(groupWidth) pt wide; its children are \(natural) pt")
                #expect(abs(labelWidth - labelText) < 1 && abs(valueWidth - valueText) < 1,
                        "\(Int(width)) pt: no Text of the group is stretched: label \(labelWidth) pt, value \(valueWidth) pt")
                #expect(inner < between - 4 && inner <= SemanticSpacing.tight + 1,
                        "\(Int(width)) pt: \(inner) pt from the label to its value, \(between) pt between the groups")
            } else {
                #expect(groupWidth > width / 2, "\(Int(width)) pt: a bar without a fixed width takes the spare width: \(groupWidth)")
                let barWidth = try harness.rect(bar).width
                #expect(barWidth > 200, "the bar takes it: \(barWidth)")
            }
        }
    }
}
