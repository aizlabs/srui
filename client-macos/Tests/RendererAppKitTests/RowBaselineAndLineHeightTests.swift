//
// RowBaselineAndLineHeightTests.swift
// RendererAppKitTests
//
// PX-073-G15 R7 (§10, §22.4, §23): two rules of a wrapping Row (`WrappingRowRendering.swift`).
//
//  - Text children on one line share a first baseline when the Row's vertical alignment is
//    absent, `center` or `top`, whatever their font sizes, size hints and text alignment; other
//    children stay centred on the line (or at its top). A one-line Row (in a Grid or a Row)
//    does the same (`LayoutRenderer.reconcileRowBaseline`). `bottom` and `fill` place frames.
//  - A Row of [Text, Spacer(grow), Text] is exactly one text line high whenever its children's
//    single-line widths fit: at every window width, after a resize from a width where a Text
//    wrapped, and after a text change.
//
// Geometry is compared on alignment rects and by relation only (CI runs another macOS).
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct RowBaselineAndLineHeightTests {
    static let surface = SplitRenderingTests.surfaceID
    static let column = NodeId(5)
    static let row = NodeId(6)
    static let left = NodeId(7)
    static let spacer = NodeId(8)
    static let right = NodeId(9)

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    /// A window of a growing filler over a status bar: [Text, Spacer(grow), Text].
    static func statusBar(
        left leftText: String, right rightText: String, role: EnumToken? = .textRoleStatus,
        rowProperties: [(PropertyRef, Value)] = []
    ) -> [SemanticModel.Operation] {
        let roleProperty: [(PropertyRef, Value)] = role.map { [(.role, .enumToken($0))] } ?? []
        return [
            .createNode(id: surface, nodeType: .surface, properties: [
                (.paddingRole, .enumToken(.paddingRoleNone)), (.spacingRole, .enumToken(.spacingRoleNone)),
            ]),
            node(column, .column, surface, [LayoutFitTests.fill, (.grow, .float64(1))]),
            node(NodeId(20), .spacer, column, [(.grow, .float64(1))]),
            node(row, .row, column, rowProperties),
            node(left, .text, row, [(.text, .string(leftText))] + roleProperty),
            node(spacer, .spacer, row, [(.grow, .float64(1))]),
            node(right, .text, row, [(.text, .string(rightText))] + roleProperty),
        ]
    }

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store = SemanticStore()
        let window: NSWindow

        init(_ operations: [SemanticModel.Operation]) throws {
            for op in operations { try op.apply(to: &store) }
            try renderer.mount(store: store)
            window = try #require(renderer.registry.handle(for: RowBaselineAndLineHeightTests.surface)?.window)
        }

        func layout(width: CGFloat, height: CGFloat = 400) {
            window.setContentSize(NSSize(width: width, height: height))
            window.contentView?.layoutSubtreeIfNeeded()
        }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations), newStore: next
            )
            store = next
            window.contentView?.layoutSubtreeIfNeeded()
        }

        func view(_ id: NodeId) throws -> NSView { try #require(renderer.registry.view(for: id)) }

        /// A view's alignment rect in window coordinates.
        func rect(_ id: NodeId) throws -> NSRect {
            let view = try view(id)
            return try #require(view.superview).convert(view.alignmentRect(forFrame: view.frame), to: nil)
        }

        /// The single-line height and width of the Text `id`, measured by a label nobody lays out.
        func singleLine(_ id: NodeId) throws -> NSSize {
            let field = try #require(try view(id) as? NSTextField)
            let probe = NSTextField(labelWithString: field.stringValue)
            probe.font = field.font
            return probe.intrinsicContentSize
        }
    }

    static let longLeft = "131 processes \u{00B7} 1 selected \u{00B7} filtered by owner"
    static let longRight = "Sampled 2026-12-30 00:27:00 UTC \u{00B7} every 1 s \u{00B7} procfs"

    /// One line high at every width its single-line widths fit in, mounted fresh at that width.
    @Test(arguments: [CGFloat(760), 900, 1200, 1728])
    func aStatusBarIsOneLineHighAtEveryWidthItFits(width: CGFloat) throws {
        let harness = try Harness(Self.statusBar(left: Self.longLeft, right: Self.longRight))
        defer { harness.window.close() }
        harness.layout(width: width)
        try Self.expectOneLine(harness, "mounted at \(width)")
    }

    /// A width where a Text wraps makes the row two lines high; the wide window that follows
    /// gives each Text its single-line width again and the row its one line, in the same pass.
    @Test(arguments: [CGFloat(760), 1728])
    func aStatusBarIsOneLineHighAgainAfterAResizeFromNarrowToWide(width: CGFloat) throws {
        let harness = try Harness(Self.statusBar(left: Self.longLeft, right: Self.longRight))
        defer { harness.window.close() }
        let needed = try harness.singleLine(Self.left).width + harness.singleLine(Self.right).width
        harness.layout(width: (needed * 0.7).rounded())
        let narrow = try harness.rect(Self.row).height
        let oneLine = try harness.singleLine(Self.left).height
        #expect(narrow > oneLine + 1, "the narrow row wraps: \(narrow)")
        harness.layout(width: width)
        try Self.expectOneLine(harness, "after narrow to \(width)")
        // And back and forth: nothing is left over from either state.
        harness.layout(width: (needed * 0.7).rounded())
        harness.layout(width: width)
        try Self.expectOneLine(harness, "after a second narrow to \(width)")
    }

    /// A longer text that still fits keeps the row one line high; so does one that became short.
    @Test(arguments: [CGFloat(760), 1728])
    func aStatusBarIsOneLineHighAfterATextChange(width: CGFloat) throws {
        let harness = try Harness(Self.statusBar(left: "12 processes", right: "Sampled"))
        defer { harness.window.close() }
        harness.layout(width: width)
        try Self.expectOneLine(harness, "short texts")
        try harness.commit([.setProperty(id: Self.left, property: .text, value: .string(Self.longLeft))])
        try Self.expectOneLine(harness, "a longer left text")
        try harness.commit([.setProperty(id: Self.right, property: .text, value: .string(Self.longRight))])
        try Self.expectOneLine(harness, "a longer right text")
        // Narrow, where the long texts wrap, then a text change at the wide width again.
        harness.layout(width: 300)
        harness.layout(width: width)
        try harness.commit([.setProperty(id: Self.left, property: .text, value: .string("131 processes"))])
        try Self.expectOneLine(harness, "a shorter left text after a narrow window")
    }

    /// The defect behind the two-line status bar: a Text placed half a point wider than last
    /// time kept its old wrap width, wrapped there and reported two lines. A Text is told the
    /// exact width it is placed at, and the row is one line high as soon as the Text fits.
    @Test
    func aTextIsToldTheExactWidthItIsPlacedAtHoweverLittleThatChanged() throws {
        let label = SizeReportingLabel(labelWithString: Self.longRight)
        label.maximumNumberOfLines = 0
        label.lineBreakMode = .byWordWrapping
        let probe = NSTextField(labelWithString: Self.longRight)
        // A Text is placed at whole points (PX-073-G19).
        let single = NSSize(width: ceil(probe.intrinsicContentSize.width), height: probe.intrinsicContentSize.height)
        let row = WrappingRowView()
        row.addArrangedSubview(label)
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 800, height: 200))
        host.addSubview(row)
        let rowWidth = ceil(single.width) + 40
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: host.leadingAnchor),
            row.topAnchor.constraint(equalTo: host.topAnchor),
            row.widthAnchor.constraint(equalToConstant: rowWidth),
        ])
        /// Lays the row out with `room` points for its one Text.
        func layout(room: CGFloat) {
            row.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 0, right: rowWidth - room)
            host.layoutSubtreeIfNeeded()
        }
        // Two points short: the Text wraps at the room it has.
        layout(room: single.width - 2)
        #expect(label.preferredMaxLayoutWidth == single.width - 2)
        #expect(row.frame.height > single.height + 1, "a Text that does not fit wraps: \(row.frame)")
        // Half a point short, then exactly enough: each time the width it is placed at.
        layout(room: single.width - 0.5)
        layout(room: single.width)
        let placed = label.alignmentRect(forFrame: label.frame).width
        #expect(abs(placed - single.width) < 0.01, "the Text has its single-line width: \(placed)")
        #expect(label.preferredMaxLayoutWidth == single.width, "and wraps at that width, not the last one")
        #expect(abs(row.frame.height - single.height) < 0.5, "one line: \(row.frame.height) for \(single.height)")
        // A line that fits within the line break's half-point tolerance does not shrink its Text.
        layout(room: single.width - 2)
        layout(room: single.width - 0.25)
        #expect(label.preferredMaxLayoutWidth == single.width)
        #expect(abs(row.frame.height - single.height) < 0.5)
    }

    /// The status bar's case: a Text whose natural width grows by a fraction of a point (a new
    /// second in a clock, a digit of another width) in a row with room to spare. Its natural width
    /// is set exactly here, by the width hint a `preferred_size` gives a Text; it is placed at the
    /// whole point above it (PX-073-G19).
    @Test
    func aTextThatGrowsByAFractionOfAPointWrapsAtItsNewWidthNotItsOldOne() throws {
        let label = SizeReportingLabel(labelWithString: Self.longRight)
        label.maximumNumberOfLines = 0
        label.lineBreakMode = .byWordWrapping
        let measured = NSTextField(labelWithString: Self.longRight).intrinsicContentSize
        let single = NSSize(width: ceil(measured.width), height: measured.height)
        let other = SizeReportingLabel(labelWithString: "131 processes")
        other.maximumNumberOfLines = 0
        other.lineBreakMode = .byWordWrapping
        let row = WrappingRowView()
        row.addArrangedSubview(other)
        row.addArrangedSubview(label)
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 1200, height: 200))
        host.addSubview(row)
        // As `ControlFactory` tags a `preferred_size`: the Text's natural width in its row.
        let hint = label.widthAnchor.constraint(equalToConstant: single.width - 1)
        hint.priority = .defaultHigh
        hint.identifier = ControlFactory.sizeHintIdentifier
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: host.leadingAnchor),
            row.topAnchor.constraint(equalTo: host.topAnchor),
            row.widthAnchor.constraint(equalToConstant: 1000),
            hint,
        ])
        host.layoutSubtreeIfNeeded()
        #expect(label.preferredMaxLayoutWidth == single.width - 1, "placed a point short of its line")
        // A fraction more, with the row as wide as ever: everything fits on one line.
        hint.constant = single.width - 0.6
        WrappingRowView.contentDidChange(in: label)
        host.layoutSubtreeIfNeeded()
        #expect(abs(label.alignmentRect(forFrame: label.frame).width - single.width) < 0.01)
        #expect(label.preferredMaxLayoutWidth == single.width, "told its new width, a point from the old one")
        #expect(abs(row.frame.height - single.height) < 0.5, "one line: \(row.frame.height) for \(single.height)")
        #expect(row.lines.count == 1)
    }

    // MARK: - R7a: a shared first baseline

    /// The first baseline of the Text `id`, as a y in its row's coordinates.
    static func baseline(_ harness: Harness, _ id: NodeId) throws -> CGFloat {
        let view = try harness.view(id)
        return view.alignmentRect(forFrame: view.frame).maxY - view.firstBaselineOffsetFromTop
    }

    @Test(arguments: [nil, EnumToken.verticalAlignmentCenter])
    func textsOfOneLineShareAFirstBaselineAndOtherChildrenStayCentred(alignment: EnumToken?) throws {
        let (caption, body, title, button) = (NodeId(30), NodeId(31), NodeId(32), NodeId(33))
        let aligned: [(PropertyRef, Value)] = alignment.map { [(.verticalAlignment, .enumToken($0))] } ?? []
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(Self.row, .row, Self.column, aligned),
            Self.node(caption, .text, Self.row, [(.text, .string("CPU")), (.role, .enumToken(.textRoleCaption))]),
            Self.node(body, .text, Self.row, [(.text, .string("26.1%"))]),
            Self.node(title, .text, Self.row, [(.text, .string("Load")), (.role, .enumToken(.textRoleTitle))]),
            LayoutFitTests.button(button, Self.row, "Details"),
        ])
        defer { harness.window.close() }
        harness.layout(width: 760)
        let fonts = try [caption, body, title].map { try #require(try harness.view($0) as? NSTextField).font?.pointSize }
        #expect(fonts == [11, 13, 24], "three sizes on one line")
        let reference = try Self.baseline(harness, title)
        #expect(abs(try Self.baseline(harness, caption) - reference) < 0.5, "the caption sits on the title's baseline")
        #expect(abs(try Self.baseline(harness, body) - reference) < 0.5, "and so does the body text")
        // Centred by their frames they would not: an 11 pt and a 24 pt line have other centres.
        #expect(abs(try harness.rect(caption).midY - harness.rect(title).midY) > 1)
        // The Texts are one block centred on the line, and the Button is centred by its frame.
        let line = try harness.rect(Self.row)
        #expect(abs(try harness.rect(title).midY - line.midY) < 1, "the tallest Text spans the block: \(line)")
        #expect(abs(try harness.rect(button).midY - line.midY) < 1, "a non-text child stays centred")

        // In place (§23): a new role keeps the line on one baseline.
        try harness.commit([.setProperty(id: body, property: .role, value: .enumToken(.textRoleHeading))])
        #expect(abs(try Self.baseline(harness, body) - Self.baseline(harness, title)) < 0.5)
        #expect(abs(try Self.baseline(harness, caption) - Self.baseline(harness, title)) < 0.5)
    }

    /// A top-aligned Row shares the first baseline too (second round): its Texts are one block
    /// at the top of the line, and a child that is not a Text sits at the top by its frame.
    /// `bottom` still places frames.
    @Test
    func aTopAlignedRowsTextsShareAFirstBaselineAtTheTopOfTheLine() throws {
        let (caption, title, button) = (NodeId(30), NodeId(32), NodeId(33))
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(Self.row, .row, Self.column, [(.verticalAlignment, .enumToken(.verticalAlignmentTop))]),
            Self.node(caption, .text, Self.row, [(.text, .string("CPU")), (.role, .enumToken(.textRoleCaption))]),
            Self.node(title, .text, Self.row, [(.text, .string("Load")), (.role, .enumToken(.textRoleTitle))]),
            LayoutFitTests.button(button, Self.row, "Details"),
        ])
        defer { harness.window.close() }
        harness.layout(width: 760)
        #expect(abs(try Self.baseline(harness, caption) - Self.baseline(harness, title)) < 0.5, "one baseline")
        let line = try harness.rect(Self.row)
        #expect(abs(try harness.rect(title).maxY - line.maxY) < 0.5, "the tallest Text is at the line's top")
        #expect(try harness.rect(caption).maxY < harness.rect(title).maxY - 1, "the caption is lowered to the baseline")
        #expect(abs(try harness.rect(button).maxY - line.maxY) < 1, "a non-text child sits at the top by its frame")

        // `bottom` places frames, as before; back to `top` and to the default in place.
        try harness.commit([.setProperty(id: Self.row, property: .verticalAlignment, value: .enumToken(.verticalAlignmentBottom))])
        #expect(abs(try harness.rect(caption).minY - harness.rect(title).minY) < 0.5, "bottoms are level")
        #expect(abs(try Self.baseline(harness, caption) - Self.baseline(harness, title)) > 1)
        try harness.commit([.setProperty(id: Self.row, property: .verticalAlignment, value: .enumToken(.verticalAlignmentTop))])
        #expect(abs(try Self.baseline(harness, caption) - Self.baseline(harness, title)) < 0.5)
        try harness.commit([.clearProperty(id: Self.row, property: .verticalAlignment)])
        #expect(abs(try Self.baseline(harness, caption) - Self.baseline(harness, title)) < 0.5)
    }

    /// The shape of a labelled field: a caption with a fixed width and trailing text beside a
    /// body value, which may wrap. The label reads on the value's first line.
    @Test(arguments: [nil, EnumToken.verticalAlignmentCenter, .verticalAlignmentTop])
    func aFixedWidthTrailingLabelSitsOnItsValuesFirstBaseline(alignment: EnumToken?) throws {
        let (label, value) = (NodeId(30), NodeId(31))
        let aligned: [(PropertyRef, Value)] = alignment.map { [(.verticalAlignment, .enumToken($0))] } ?? []
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(Self.row, .row, Self.column, aligned),
            Self.node(label, .text, Self.row, [
                (.text, .string("Owner")), (.role, .enumToken(.textRoleCaption)),
                (.horizontalAlignment, .enumToken(.horizontalAlignmentTrailing)),
                (.minimumSize, .size(Size(width: 64, height: 0))),
                (.maximumSize, .size(Size(width: 64, height: 65_535))),
            ]),
            Self.node(value, .text, Self.row, [(.text, .string("postgres"))]),
        ])
        defer { harness.window.close() }
        harness.layout(width: 760)
        let labelField = try #require(try harness.view(label) as? NSTextField)
        let valueField = try #require(try harness.view(value) as? NSTextField)
        #expect(labelField.font?.pointSize == 11 && valueField.font?.pointSize == 13)
        #expect(abs(try harness.rect(label).width - 64) < 0.5 && labelField.alignment == .right)
        #expect(abs(try Self.baseline(harness, label) - Self.baseline(harness, value)) < 0.5, "one line of text")

        // A value that wraps onto several lines: the label stays on its first line.
        try harness.commit([.setProperty(id: value, property: .text, value: .string(
            String(repeating: "/usr/lib/postgresql/16/bin/postgres -D /var/lib/postgresql/16/main ", count: 6)
        ))])
        harness.layout(width: 420)
        let oneLine = try harness.singleLine(value).height
        let wrapped = try harness.rect(value)
        #expect(wrapped.height > oneLine * 2 - 1, "the value wraps: \(wrapped)")
        #expect(abs(try Self.baseline(harness, label) - Self.baseline(harness, value)) < 0.5, "the value's first line")
        if alignment == .verticalAlignmentTop {
            #expect(abs(try harness.rect(value).maxY - harness.rect(Self.row).maxY) < 0.5, "the value starts at the line's top")
        }
    }

    /// A one-line Row (the stack a Grid, a Row or a Split pane holds) shares the first baseline
    /// as a wrapping Row's line does.
    @Test(arguments: [TypeRef.grid, .row])
    func theTextsOfAOneLineRowShareAFirstBaseline(container: TypeRef) throws {
        let (outer, caption, body, button, extra) = (NodeId(40), NodeId(30), NodeId(31), NodeId(33), NodeId(34))
        let harness = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            Self.node(outer, container, Self.column),
            Self.node(Self.row, .row, outer),
            Self.node(caption, .text, Self.row, [(.text, .string("Parent")), (.role, .enumToken(.textRoleCaption))]),
            Self.node(body, .text, Self.row, [(.text, .string("systemd (1)"))]),
            LayoutFitTests.button(button, Self.row, "Show"),
        ])
        defer { harness.window.close() }
        harness.layout(width: 760)
        #expect(try harness.view(Self.row) is NSStackView, "a Row in a \(container) is a one-line stack")
        func expectShared(_ what: String) throws {
            #expect(abs(try Self.baseline(harness, caption) - Self.baseline(harness, body)) < 0.5, "\(what)")
            // (The Row itself: the helper cannot evaluate a grid view's own containment guides.)
            let stack = try harness.view(Self.row)
            #expect(LayoutFitTests.brokenRequiredConstraints(under: stack).isEmpty, "\(what)")
        }
        try expectShared("mounted")
        #expect(abs(try harness.rect(caption).midY - harness.rect(body).midY) > 0.4, "not merely centred frames")
        #expect(abs(try harness.rect(button).midY - harness.rect(Self.row).midY) < 1, "a non-text child stays centred")
        // In place: top, a third Text, a collapsed first Text, and back.
        try harness.commit([.setProperty(id: Self.row, property: .verticalAlignment, value: .enumToken(.verticalAlignmentTop))])
        try expectShared("top")
        try harness.commit([.createNode(id: extra, nodeType: .text, parentID: Self.row, properties: [
            (.text, .string("running")), (.role, .enumToken(.textRoleHeading)),
        ])])
        try expectShared("a third Text")
        #expect(abs(try Self.baseline(harness, extra) - Self.baseline(harness, body)) < 0.5)
        try harness.commit([.setProperty(id: caption, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(abs(try Self.baseline(harness, extra) - Self.baseline(harness, body)) < 0.5, "without the first Text")
        try harness.commit([.clearProperty(id: caption, property: .visibility), .clearProperty(id: Self.row, property: .verticalAlignment)])
        try expectShared("shown again, centred")
        // `bottom` places frames.
        try harness.commit([.setProperty(id: Self.row, property: .verticalAlignment, value: .enumToken(.verticalAlignmentBottom))])
        #expect(abs(try harness.rect(caption).minY - harness.rect(body).minY) < 0.5, "bottoms are level")
    }

    static func expectOneLine(_ harness: Harness, _ what: String) throws {
        let row = try harness.rect(Self.row)
        let leftLine = try harness.singleLine(Self.left)
        let rightLine = try harness.singleLine(Self.right)
        let fits = leftLine.width + rightLine.width + 16 <= row.width
        #expect(fits, "\(what): the texts fit on one line of \(row.width)")
        let line = max(leftLine.height, rightLine.height)
        #expect(abs(row.height - line) < 0.5, "\(what): the row is one line (\(line)) high, not \(row.height)")
        let (left, right) = (try harness.rect(Self.left), try harness.rect(Self.right))
        #expect(abs(left.height - leftLine.height) < 0.5, "\(what): the left text is one line: \(left)")
        #expect(abs(right.height - rightLine.height) < 0.5, "\(what): the right text is one line: \(right)")
        #expect(abs(right.maxX - row.maxX) < 0.5, "\(what): the right text ends at the row's edge: \(right) in \(row)")
    }

    // MARK: - A caption stays with what it captions

    /// A Row too narrow for its label and value pairs breaks before a caption, never after it.
    @Test
    func aLineNeverEndsWithACaptionWhoseValueStartsTheNext() throws {
        let surface = Self.surface, column = Self.column, row = Self.row
        var operations: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface, properties: [(.paddingRole, .enumToken(.paddingRoleNone))]),
            Self.node(column, .column, surface, [LayoutFitTests.fill]),
            Self.node(row, .row, column),
        ]
        // Four pairs: a short caption and a value, each value far wider than its caption.
        let pairs = (0..<4).map { (caption: NodeId(100 + UInt64($0) * 2), value: NodeId(101 + UInt64($0) * 2)) }
        for (index, pair) in pairs.enumerated() {
            operations.append(Self.node(pair.caption, .text, row, [
                (.text, .string("Label\(index)")), (.role, .enumToken(.textRoleCaption)),
            ]))
            operations.append(Self.node(pair.value, .text, row, [
                (.text, .string("a value that is rather long \(index)")), (.shrink, .float64(0)),
            ]))
        }
        let harness = try Harness(operations)
        defer { harness.window.close() }
        let rowView = try #require(harness.renderer.registry.view(for: row) as? WrappingRowView)
        func view(_ id: NodeId) throws -> NSView { try #require(harness.renderer.registry.view(for: id)) }
        var sawTheBreakThatWouldSplit = false
        // Every width from one pair to all four: wherever the lines break, each caption is on
        // its value's line.
        for width in stride(from: CGFloat(260), through: 1100, by: 7) {
            harness.layout(width: width)
            #expect(rowView.lines.count >= 1)
            for pair in pairs {
                let caption = try view(pair.caption), value = try view(pair.value)
                let captionLine = rowView.lines.firstIndex { $0.contains { $0 === caption } }
                let valueLine = rowView.lines.firstIndex { $0.contains { $0 === value } }
                #expect(captionLine == valueLine, "at \(width) pt the caption of pair \(pair.caption) is on line \(String(describing: captionLine)), its value on \(String(describing: valueLine))")
                if captionLine != valueLine { return }
            }
            // The widths where a caption alone would still have fitted on the line above.
            for line in rowView.lines.dropLast() {
                let last = try #require(line.last)
                let room = rowView.bounds.width - last.frame.maxX - rowView.spacing
                if room >= (try view(pairs[0].caption)).frame.width { sawTheBreakThatWouldSplit = true }
            }
        }
        #expect(sawTheBreakThatWouldSplit, "some width left room for a caption alone at a line's end")
        // A Text that is not a caption is not carried: clearing the role lets the line end with it.
        try harness.commit(pairs.map { .clearProperty(id: $0.caption, property: .role) })
        var split = false
        for width in stride(from: CGFloat(260), through: 1100, by: 7) {
            harness.layout(width: width)
            for pair in pairs {
                let caption = try view(pair.caption), value = try view(pair.value)
                if rowView.lines.firstIndex(where: { $0.contains { $0 === caption } })
                    != rowView.lines.firstIndex(where: { $0.contains { $0 === value } }) { split = true }
            }
        }
        #expect(split, "without the role a label can end a line")
    }

    /// A caption is carried to its value's line only when both fit there: a value that takes the
    /// line alone is not squeezed, and the row is not made wider, for the caption's sake.
    @Test
    func aCaptionIsNotCarriedToALineThatCannotHoldItAndItsValue() throws {
        let (lead, caption, value) = (NodeId(30), NodeId(31), NodeId(32))
        func width(_ least: Double, _ most: Double? = nil) -> [(PropertyRef, Value)] {
            [(.minimumSize, .size(Size(width: least, height: 0)))]
                + (most.map { [(.maximumSize, .size(Size(width: $0, height: 10_000)))] } ?? [])
        }
        func lines(value valueWidth: Double) throws -> [[NodeId]] {
            let harness = try Harness([
                .createNode(id: Self.surface, nodeType: .surface, properties: [(.paddingRole, .enumToken(.paddingRoleNone))]),
                Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
                Self.node(Self.row, .row, Self.column),
                Self.node(lead, .button, Self.row, [(.label, .string("Go"))] + width(80, 80)),
                Self.node(caption, .text, Self.row, [(.text, .string("Size")), (.role, .enumToken(.textRoleCaption))] + width(80)),
                Self.node(value, .button, Self.row, [(.label, .string("Value"))] + width(valueWidth, valueWidth)),
            ])
            defer { harness.window.close() }
            harness.layout(width: 240)
            let row = try #require(try harness.view(Self.row) as? WrappingRowView)
            #expect(abs(row.bounds.width - 240) < 0.5, "the row keeps its width: \(row.bounds.width)")
            #expect(LayoutFitTests.brokenRequiredConstraints(under: row).isEmpty)
            #expect(try harness.rect(value).maxX <= harness.rect(Self.row).maxX + 0.5, "the value is inside the row")
            return row.lines.map { $0.compactMap { view in [lead, caption, value].first { harness.renderer.registry.view(for: $0) === view } } }
        }
        #expect(try lines(value: 200) == [[lead, caption], [value]], "80 and 200 do not fit in 240")
        #expect(try lines(value: 120) == [[lead], [caption, value]], "80 and 120 do")
    }

    /// A value that wraps but declares `shrink` 0 is not given less than its width: its caption
    /// is not carried to a line where both would not fit.
    @Test
    func aCaptionIsNotCarriedToAValueThatDoesNotShrink() throws {
        let (lead, caption, value) = (NodeId(30), NodeId(31), NodeId(32))
        func wide(_ width: Double) -> (PropertyRef, Value) { (.minimumSize, .size(Size(width: width, height: 0))) }
        func lines(shrink: Double?, width: CGFloat = 300) throws -> [Int] {
            let harness = try Harness([
                .createNode(id: Self.surface, nodeType: .surface, properties: [(.paddingRole, .enumToken(.paddingRoleNone))]),
                Self.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
                Self.node(Self.row, .row, Self.column),
                Self.node(lead, .button, Self.row, [(.label, .string("Go")), wide(110), (.maximumSize, .size(Size(width: 110, height: 10_000)))]),
                Self.node(caption, .text, Self.row, [(.text, .string("Size")), (.role, .enumToken(.textRoleCaption)), wide(80)]),
                Self.node(value, .text, Self.row, [(.text, .string("a value")), (.preferredSize, .size(Size(width: 260, height: 0)))]
                    + (shrink.map { [(.shrink, .float64($0))] } ?? [])),
            ])
            defer { harness.window.close() }
            harness.layout(width: width)
            let row = try #require(try harness.view(Self.row) as? WrappingRowView)
            #expect(try harness.rect(value).maxX <= harness.rect(Self.row).maxX + 0.5, "the value is inside the row")
            return row.lines.map(\.count)
        }
        #expect(try lines(shrink: 0) == [2, 1], "80 and 260 do not fit in 300")
        #expect(try lines(shrink: nil) == [1, 2], "a value that wraps narrower goes with its caption")
        // Nor is it kept on a line that has only a useful width left for it.
        #expect(try lines(shrink: 0, width: 400) == [1, 2], "it goes to the next line, where its caption fits too")
        #expect(try lines(shrink: nil, width: 400) == [3], "a value that wraps narrower stays")
    }
}
