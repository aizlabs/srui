//
// RichTextSizingTests.swift
// RendererAppKitTests
//
// PX-073-G15, second round (§10, §22.4, §23): a standard RichText (`RichTextRendering.swift`),
// mounted through LayoutRenderer in a Column between two Texts and driven by commits.
//
//  - Its text starts where a sibling Text's does: the first glyph of both, found on rendered
//    pixels, is at the same x within a point.
//  - It is as high as its text: one line of text is under two lines high, with nothing kept
//    under it. Text taller than `maximumNaturalHeight` is that high and scrolls.
//  - The height follows a text change and a width change, both ways.
//
// Heights are compared with the text's own line height and with each other, never with a
// number of points other than the documented bound.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct RichTextSizingTests {
    typealias Harness = RowBaselineAndLineHeightTests.Harness
    static let surface = SplitRenderingTests.surfaceID
    static let column = NodeId(5)
    static let above = NodeId(6)
    static let box = NodeId(7)
    static let below = NodeId(8)

    static let oneLine = "Hello /usr/bin/postgres"
    static let manyLines = String(repeating: "Hello /usr/lib/postgresql/16/bin/postgres -D /var/lib/postgresql/16/main -c config_file=/etc/postgresql/16/main/postgresql.conf ", count: 12)

    static func tree(_ text: String, role: EnumToken = .textRoleBody) -> [SemanticModel.Operation] {
        [
            .createNode(id: surface, nodeType: .surface),
            LayoutFitTests.node(column, .column, surface, [LayoutFitTests.fill]),
            LayoutFitTests.node(above, .text, column, [(.text, .string("Hello above")), (.role, .enumToken(role))]),
            LayoutFitTests.node(box, .richText, column, [
                (.text, .string(text)), (.role, .enumToken(role)), (.readOnly, .bool(true)), (.label, .string("Command line")),
            ]),
            LayoutFitTests.node(below, .text, column, [(.text, .string("Hello below")), (.role, .enumToken(role))]),
            // What takes the window's spare height, so that no other child has to.
            LayoutFitTests.node(NodeId(9), .spacer, column, [(.grow, .float64(1))]),
        ]
    }

    /// The x, in window coordinates, of the leftmost pixel `view` draws.
    static func leftmostInk(of view: NSView) throws -> CGFloat {
        let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: bitmap)
        let scale = CGFloat(bitmap.pixelsWide) / view.bounds.width
        for x in 0..<bitmap.pixelsWide {
            for y in 0..<bitmap.pixelsHigh where (bitmap.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0.5 {
                return view.convert(NSPoint(x: view.bounds.minX + CGFloat(x) / scale, y: 0), to: nil).x
            }
        }
        Issue.record("nothing drawn in \(view)")
        return .nan
    }

    @Test(arguments: [EnumToken.textRoleBody, .textRoleCode])
    func itsTextStartsWhereASiblingTextStarts(role: EnumToken) throws {
        let harness = try Harness(Self.tree(Self.oneLine, role: role))
        defer { harness.window.close() }
        harness.layout(width: 760)
        let scroll = try #require(try harness.view(Self.box) as? RichTextScrollView)
        let label = try #require(try harness.view(Self.above) as? NSTextField)
        #expect(scroll.textView.font == label.font, "the same role, the same font")
        // The frames start together, and so does the ink of the same first letter.
        #expect(abs(try harness.rect(Self.box).minX - harness.rect(Self.above).minX) < 0.5)
        let labelInk = try Self.leftmostInk(of: label)
        let textInk = try Self.leftmostInk(of: scroll.textView)
        #expect(abs(textInk - labelInk) <= 1, "first glyph at \(textInk), the Text's at \(labelInk)")
        #expect(scroll.textView.textContainerInset.width == 0 && scroll.textView.textContainer?.lineFragmentPadding == 0)
    }

    @Test
    func oneLineOfTextIsOneLineHighAndTallTextScrollsInsideTheBound() throws {
        let harness = try Harness(Self.tree(Self.oneLine))
        defer { harness.window.close() }
        harness.layout(width: 760)
        let scroll = try #require(try harness.view(Self.box) as? RichTextScrollView)
        let line = try harness.singleLine(Self.above).height
        func height() throws -> CGFloat { try harness.rect(Self.box).height }
        func shown() -> String { (try? harness.rect(Self.box)).map { "\($0)" } ?? "?" }
        #expect(try height() >= line - 1 && height() < 2 * line, "one line: \(shown()) for a line of \(line)")
        #expect(abs(try height() - scroll.textHeight) < 0.5, "as high as its text")
        // Nothing is kept under it: the next Text follows at the Column's spacing.
        let gap = try harness.rect(Self.box).minY - harness.rect(Self.below).maxY
        let gapAbove = try harness.rect(Self.above).minY - harness.rect(Self.box).maxY
        #expect(abs(gap - gapAbove) < 0.5, "the same gap under it (\(gap)) as over it (\(gapAbove))")

        // A text change in place: many lines are the bound high, and scroll.
        let view = scroll.textView
        try harness.commit([.setProperty(id: Self.box, property: .text, value: .string(Self.manyLines))])
        #expect(try harness.view(Self.box) === scroll && scroll.textView === view, "the same views")
        #expect(abs(try height() - RichTextScrollView.maximumNaturalHeight) < 0.5, "the bound: \(shown())")
        #expect(scroll.textHeight > RichTextScrollView.maximumNaturalHeight + line)
        #expect(view.frame.height > scroll.contentSize.height + line, "the text is taller than the view: it scrolls")
        // And one line again.
        try harness.commit([.setProperty(id: Self.box, property: .text, value: .string(Self.oneLine))])
        #expect(try height() < 2 * line, "one line again: \(shown())")
        // An empty text keeps one line's height.
        try harness.commit([.setProperty(id: Self.box, property: .text, value: .string(""))])
        #expect(try height() >= line - 1 && height() < 2 * line)
    }

    @Test
    func itsHeightFollowsItsWidth() throws {
        // About a line and a half at 300 pt, one line at 1200 pt.
        let text = "Hello /usr/lib/postgresql/16/bin/postgres -D /var/lib/postgresql/16/main"
        let harness = try Harness(Self.tree(text))
        defer { harness.window.close() }
        let line = try harness.singleLine(Self.above).height
        harness.layout(width: 1200)
        let wide = try harness.rect(Self.box).height
        #expect(wide < 2 * line, "one line when wide: \(wide)")
        harness.layout(width: 300)
        let narrow = try harness.rect(Self.box).height
        #expect(narrow > wide + line - 2 && narrow <= RichTextScrollView.maximumNaturalHeight + 0.5, "it wraps when narrow: \(narrow)")
        harness.layout(width: 1200)
        #expect(abs(try harness.rect(Self.box).height - wide) < 0.5, "and is one line again")
    }

    /// In a Scroll (a detail pane's shape) nothing stretches it either: one line is one line.
    @Test
    func inAScrollItIsAsHighAsItsText() throws {
        let scroll = NodeId(4)
        var operations = Self.tree(Self.oneLine)
        operations[1] = LayoutFitTests.node(scroll, .scroll, Self.surface, [(.grow, .float64(1))])
        operations.insert(LayoutFitTests.node(Self.column, .column, scroll, [LayoutFitTests.fill]), at: 2)
        operations.removeLast()
        let harness = try Harness(operations)
        defer { harness.window.close() }
        harness.layout(width: 420)
        let line = try harness.singleLine(Self.above).height
        let box = try harness.rect(Self.box)
        #expect(box.height >= line - 1 && box.height < 2 * line, "one line: \(box) for a line of \(line)")
        try harness.commit([.setProperty(id: Self.box, property: .text, value: .string(Self.manyLines))])
        #expect(abs(try harness.rect(Self.box).height - RichTextScrollView.maximumNaturalHeight) < 0.5)
    }

    /// A size hint still bounds it and raises it.
    @Test
    func sizeHintsAndGrowStillApply() throws {
        let harness = try Harness(Self.tree(Self.manyLines))
        defer { harness.window.close() }
        harness.layout(width: 760)
        try harness.commit([.setProperty(id: Self.box, property: .maximumSize, value: .size(Size(width: 10_000, height: 30)))])
        #expect(try harness.rect(Self.box).height <= 30.5)
        try harness.commit([
            .clearProperty(id: Self.box, property: .maximumSize),
            .setProperty(id: Self.box, property: .minimumSize, value: .size(Size(width: 0, height: 120))),
        ])
        #expect(try harness.rect(Self.box).height >= 119.5)
    }
}
