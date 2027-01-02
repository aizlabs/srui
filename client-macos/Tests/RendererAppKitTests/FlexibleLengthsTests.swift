//
// FlexibleLengthsTests.swift
// RendererAppKitTests
//
// PX-070-G04: a wrapping Row resolves each line's widths by CSS Flexbox §9.7 "Resolving Flexible
// Lengths" (`WrappingRowView.resolveFlexibleWidths`): spare width by grow factor, a shortfall by
// shrink factor times base, bounds clamped and frozen, the rest redistributed until nothing is left.
// Hand cases, a fixed-seed property test over random lines, and real rows against the one-line
// `NSStackView` row they replace.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct FlexibleLengthsTests {
    typealias Item = WrappingRowView.FlexItem

    static func resolve(_ items: [Item], _ available: CGFloat) -> [CGFloat] {
        WrappingRowView.resolveFlexibleWidths(items, available: available)
    }

    static func close(_ a: [CGFloat], _ b: [CGFloat]) -> Bool {
        a.count == b.count && zip(a, b).allSatisfy { abs($0 - $1) < 0.01 }
    }

    /// The review's case: a 20 pt capped Spacer and an uncapped one between two buttons. The
    /// uncapped Spacer takes everything the capped one cannot, so the trailing button stays at the
    /// line's end.
    @Test
    func aCappedSpacerLeavesTheRestToTheUncappedOne() {
        let widths = Self.resolve([
            Item(base: 60), Item(base: 0, maximum: 20, grow: 1), Item(base: 0, grow: 1), Item(base: 60),
        ], 500)
        #expect(Self.close(widths, [60, 20, 360, 60]), "\(widths)")
    }

    /// PX-073-G19: a Text is placed at a whole point, but never outside its size hints, which Auto
    /// Layout holds it to whatever it is placed at.
    @Test
    func aTextIsPlacedAtAWholePointWithinItsBounds() {
        func placed(_ width: CGFloat, _ minimum: CGFloat, _ maximum: CGFloat = .greatestFiniteMagnitude, room: CGFloat = 1000) -> CGFloat {
            WrappingRowView.wholePoints([width], of: [Item(base: width, minimum: minimum, maximum: maximum)], texts: [true], available: room)[0]
        }
        #expect(placed(39.5, 0) == 39 && placed(39, 39) == 39 && placed(40 - 1e-9, 0) == 40)
        #expect(placed(39.5, 39.5) == 40, "the point above, where the one below is less than its minimum")
        #expect(placed(39.5, 39.5, 39.5) == 39.5, "no whole point is within its bounds")
        #expect(placed(39.7, 39.5, 39.8) == 39.7 && placed(39.995, 39.995, 39.995) == 39.995)
        #expect(placed(160.25, 160.25, room: 160.25) == 160.25, "the line has no room for the point above")
        // What another Text gave up is room; a child that is no Text keeps its fraction.
        let line = [Item(base: 50.9), Item(base: 160.25, minimum: 160.25), Item(base: 20.5)]
        #expect(WrappingRowView.wholePoints([50.9, 160.25, 20.5], of: line, texts: [true, true, false], available: 231.65) == [50, 161, 20.5])
        // No line is made wider, whatever the widths and bounds.
        for step in 0..<400 {
            let (a, b) = (30 + CGFloat(step) * 0.37, 60 + CGFloat(step) * 0.113)
            let items = [Item(base: a, minimum: step % 3 == 0 ? a : 0), Item(base: b, minimum: step % 2 == 0 ? b : 0)]
            let whole = WrappingRowView.wholePoints([a, b], of: items, texts: [true, true], available: a + b)
            #expect(whole.reduce(0, +) <= a + b + 1e-5 && zip(whole, items).allSatisfy { $0 >= $1.minimum }, "\([a, b]) -> \(whole)")
        }

        let row = WrappingRowView()
        row.spacing = 0
        let labels = ["96.6", "of 4"].map { text in
            let label = SizeReportingLabel(labelWithString: text)
            label.maximumNumberOfLines = 0
            label.lineBreakMode = .byWordWrapping
            row.addArrangedSubview(label)
            return label
        }
        let hints = [labels[0].widthAnchor.constraint(greaterThanOrEqualToConstant: 39.5), labels[0].widthAnchor.constraint(lessThanOrEqualToConstant: 39.5)]
        hints.forEach { $0.identifier = ControlFactory.sizeHintIdentifier }
        let host = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 100))
        host.addSubview(row)
        NSLayoutConstraint.activate(hints + [
            row.leadingAnchor.constraint(equalTo: host.leadingAnchor), row.topAnchor.constraint(equalTo: host.topAnchor),
            row.widthAnchor.constraint(equalToConstant: 300),
        ])
        host.layoutSubtreeIfNeeded()
        #expect(labels[0].preferredMaxLayoutWidth == 39.5, "told the width it has")
        let (first, second) = (labels[0].alignmentRect(forFrame: labels[0].frame), labels[1].alignmentRect(forFrame: labels[1].frame))
        #expect(second.minX >= first.maxX - 0.01, "no overlap: \(first), \(second)")
    }

    @Test
    func capsHitInSequenceAreEachFrozenAndTheRestRedistributed() {
        let widths = Self.resolve([
            Item(base: 0, maximum: 50, grow: 1), Item(base: 0, maximum: 100, grow: 1), Item(base: 0, grow: 1),
        ], 400)
        #expect(Self.close(widths, [50, 100, 250]), "\(widths)")
        // Every child capped: the line keeps its leftover.
        let capped = Self.resolve([Item(base: 0, maximum: 50, grow: 1), Item(base: 10, maximum: 30, grow: 1)], 400)
        #expect(Self.close(capped, [50, 30]), "\(capped)")
    }

    @Test
    func aShortfallShrinksByBaseAndRespectsMinimums() {
        // 600 into 400: each would give up 100; the first stops at its 250 minimum, so the second
        // gives up the rest.
        let widths = Self.resolve([Item(base: 300, minimum: 250, shrink: 1), Item(base: 300, shrink: 1)], 400)
        #expect(Self.close(widths, [250, 150]), "\(widths)")
        // Shrink in proportion to base width times factor.
        let scaled = Self.resolve([Item(base: 100, shrink: 1), Item(base: 300, shrink: 1)], 300)
        #expect(Self.close(scaled, [75, 225]), "\(scaled)")
        // Only the shrinkable child (a wrapping Text) gives way; a rigid control keeps its width.
        let text = Self.resolve([Item(base: 120), Item(base: 500, shrink: 1)], 400)
        #expect(Self.close(text, [120, 280]), "\(text)")
        // No child declares a shrink factor: all shrink by base (a lone wide control is squeezed).
        let rigid = Self.resolve([Item(base: 600)], 400)
        #expect(Self.close(rigid, [400]), "\(rigid)")
    }

    @Test
    func growWeightsShareInProportion() {
        let widths = Self.resolve([Item(base: 0, grow: 1), Item(base: 0, grow: 2)], 300)
        #expect(Self.close(widths, [100, 200]), "\(widths)")
        let based = Self.resolve([Item(base: 40, grow: 1), Item(base: 10, grow: 2), Item(base: 50)], 250)
        #expect(Self.close(based, [90, 110, 50]), "\(based)")
    }

    /// 200 random lines (fixed seed): every width within its bounds; a child that does not flex in
    /// the line's direction keeps its base; the widths fill the line whenever a flexing child is
    /// left strictly inside its bounds; and a flexing child is at a bound otherwise.
    @Test
    func randomLinesKeepEveryInvariant() {
        var state: UInt64 = 0x5EED_0701_0204
        func next(_ bound: Int) -> Int {
            state = state &* 6364136223846793005 &+ 1442695040888963407
            return Int((state >> 33) % UInt64(bound))
        }
        for line in 0..<200 {
            let count = 1 + next(6)
            var items: [Item] = []
            for _ in 0..<count {
                let minimum = CGFloat(next(3) == 0 ? next(120) : 0)
                let maximum = next(3) == 0 ? minimum + CGFloat(next(200)) : CGFloat.greatestFiniteMagnitude
                let base = min(max(CGFloat(next(250)), minimum), maximum)
                items.append(Item(base: base, minimum: minimum, maximum: maximum,
                                  grow: CGFloat([0, 0, 1, 1, 2, 3][next(6)]), shrink: CGFloat([0, 1, 1, 2][next(4)])))
            }
            let available = CGFloat(next(1000))
            let widths = Self.resolve(items, available)
            let when = "line \(line): \(items.map { "(\($0.base) [\($0.minimum), \($0.maximum == .greatestFiniteMagnitude ? -1 : $0.maximum)] g\($0.grow) s\($0.shrink))" }) in \(available) -> \(widths)"
            let growing = available - items.map(\.base).reduce(0, +) >= 0
            let anyShrink = items.contains { $0.shrink > 0 }
            var insideFlexing = false
            for (item, width) in zip(items, widths) {
                #expect(width >= item.minimum - 0.01 && width <= item.maximum + 0.01, "\(when): bounds")
                let flexes = growing ? item.grow > 0 : (anyShrink ? item.shrink > 0 : true) && item.base > 0
                if !flexes {
                    #expect(abs(width - item.base) < 0.01, "\(when): a child that does not flex keeps its base")
                } else if width > item.minimum + 0.01 && width < item.maximum - 0.01 {
                    insideFlexing = true
                }
            }
            if insideFlexing {
                #expect(abs(widths.reduce(0, +) - available) < 0.05, "\(when): the widths fill the line")
            }
            if growing {
                #expect(widths.reduce(0, +) <= available + 0.05, "\(when): no overflow when growing")
            }
        }
    }

    // MARK: - Flexibility classification

    /// The two mutually recursive predicates as they were before the single walk (oracle). A
    /// wrapping Row grows by its node's `grow`: it hugs its content little by itself (PX-073-G20).
    enum Oracle {
        @MainActor static func grows(_ view: NSView) -> Bool {
            view is WrappingRowView
                ? (WrappingRowView.growWeights.object(forKey: view)?.doubleValue ?? 0) > 0
                : view.contentHuggingPriority(for: .horizontal) < .defaultLow
        }

        @MainActor static func isFlexible(_ view: NSView, depth: Int = 0) -> Bool {
            guard depth < 64 else { return false }
            if grows(view) || takes(view, depth: depth) { return true }
            if let stack = view as? NSStackView {
                return stack.arrangedSubviews.contains { !$0.isHidden && isFlexible($0, depth: depth + 1) }
            }
            if let row = view as? WrappingRowView {
                return row.arrangedSubviews.contains { !$0.isHidden && isFlexible($0, depth: depth + 1) }
            }
            if view is NSGridView { return false }
            if (view as? NSBox)?.boxType == .separator { return true }
            return view.intrinsicContentSize.width == NSView.noIntrinsicMetric
        }

        @MainActor static func takes(_ view: NSView, depth: Int = 0) -> Bool {
            guard depth < 64, !view.isHidden else { return false }
            if grows(view) { return true }
            if view is MetricsGraphView || view is NSScrollView || view is SemanticSplitView || view is TerminalView { return true }
            if let stack = view as? NSStackView {
                if stack.orientation == .horizontal {
                    return stack.arrangedSubviews.contains { !$0.isHidden && isFlexible($0, depth: depth + 1) }
                }
                return stack.arrangedSubviews.contains { takes($0, depth: depth + 1) }
            }
            if let row = view as? WrappingRowView {
                return row.arrangedSubviews.contains { !$0.isHidden && isFlexible($0, depth: depth + 1) }
            }
            return false
        }
    }

    /// 500 random view trees (fixed seed): the single walk classifies every node exactly as the
    /// two recursive predicates did.
    @Test
    func theSingleWalkMatchesTheRecursivePredicatesOnRandomTrees() {
        var state: UInt64 = 0xF1E7_0704
        func next(_ bound: Int) -> Int {
            state = state &* 6364136223846793005 &+ 1442695040888963407
            return Int((state >> 33) % UInt64(bound))
        }
        func leaf() -> NSView {
            let view: NSView = switch next(7) {
            case 0: NSButton(title: "b", target: nil, action: nil)
            case 1: NSTextField(string: "")
            case 2: NSTextField(labelWithString: "text")
            case 3: NSScrollView()
            case 4: { let box = NSBox(); box.boxType = .separator; return box }()
            case 5: NSGridView(views: [[NSView]]())
            default: NSView()
            }
            return view
        }
        var all: [NSView] = []
        func tree(_ depth: Int) -> NSView {
            let view: NSView
            if depth < 4, next(3) != 0 {
                let kids = (0..<next(4)).map { _ in tree(depth + 1) }
                switch next(3) {
                case 0:
                    let stack = NSStackView(views: kids)
                    stack.orientation = .vertical
                    view = stack
                case 1:
                    view = NSStackView(views: kids)
                default:
                    let row = WrappingRowView()
                    kids.forEach(row.addArrangedSubview)
                    view = row
                }
            } else {
                view = leaf()
            }
            if next(5) == 0 { view.isHidden = true }
            if next(4) == 0 {
                view.setContentHuggingPriority(.init(249), for: .horizontal)
                WrappingRowView.growWeights.setObject(1, forKey: view)
            }
            all.append(view)
            return view
        }
        for index in 0..<500 {
            all = []
            _ = tree(0)
            for view in all {
                #expect(WrappingRowView.isFlexible(view) == Oracle.isFlexible(view), "tree \(index): \(type(of: view)) flexible")
                #expect(WrappingRowView.takesAvailableWidth(view) == Oracle.takes(view), "tree \(index): \(type(of: view)) takes")
            }
        }
    }

    /// 30 nested Rows ending in a rigid button classify in well under a second (the two
    /// predicates visited each rigid subtree twice per level: 2^30 visits).
    @Test
    func deeplyNestedRigidRowsClassifyInLinearTime() {
        var view: NSView = NSButton(title: "end", target: nil, action: nil)
        for _ in 0..<30 {
            let row = WrappingRowView()
            row.addArrangedSubview(view)
            view = row
        }
        let start = Date()
        let flexible = WrappingRowView.isFlexible(view), takes = WrappingRowView.takesAvailableWidth(view)
        let elapsed = Date().timeIntervalSince(start)
        #expect(!flexible && !takes)
        #expect(elapsed < 0.5, "30 nested rows took \(elapsed) s")
    }

    // MARK: - Real rows

    /// The review's case in a real window: Back, a Spacer capped at 20 pt, a Spacer, Next.
    @Test
    func aCappedSpacerAndAnUncappedOneKeepTheTrailingButtonAtTheEdge() throws {
        let surface = SplitRenderingTests.surfaceID
        let (renderer, _, _) = try LayoutFitTests.mounted([
            .createNode(id: surface, nodeType: .surface),
            LayoutFitTests.node(NodeId(2), .column, surface, [LayoutFitTests.fill]),
            LayoutFitTests.node(NodeId(3), .row, NodeId(2)),
            LayoutFitTests.button(NodeId(30), NodeId(3), "Back"),
            LayoutFitTests.node(NodeId(31), .spacer, NodeId(3), [(.maximumSize, .size(Size(width: 20, height: 10_000)))]),
            LayoutFitTests.node(NodeId(32), .spacer, NodeId(3)),
            LayoutFitTests.button(NodeId(33), NodeId(3), "Next"),
        ])
        defer { renderer.registry.handle(for: surface)?.window?.close() }
        func rect(_ id: UInt64) throws -> NSRect { LayoutFitTests.rect(try #require(renderer.registry.view(for: NodeId(id)))) }
        let row = try rect(3), capped = try rect(31), open = try rect(32), next = try rect(33)
        #expect(abs(capped.width - 20) < 0.5, "the capped Spacer stops at 20 pt: \(capped)")
        #expect(abs(next.maxX - row.maxX) < 0.5, "Next stays at the trailing edge: \(next) in \(row)")
        #expect(open.width > 400, "the uncapped Spacer takes the rest: \(open)")
    }

    /// `grow` weights reach a real row: Spacers with `grow` 1 and 2 share the spare width 1:2.
    @Test
    func growWeightsShareARealRowsSpareWidth() throws {
        let surface = SplitRenderingTests.surfaceID
        let (renderer, _, _) = try LayoutFitTests.mounted([
            .createNode(id: surface, nodeType: .surface),
            LayoutFitTests.node(NodeId(2), .column, surface, [LayoutFitTests.fill]),
            LayoutFitTests.node(NodeId(3), .row, NodeId(2)),
            LayoutFitTests.button(NodeId(30), NodeId(3), "Back"),
            LayoutFitTests.node(NodeId(31), .spacer, NodeId(3), [(.grow, .float64(1))]),
            LayoutFitTests.node(NodeId(32), .spacer, NodeId(3), [(.grow, .float64(2))]),
            LayoutFitTests.button(NodeId(33), NodeId(3), "Next"),
        ])
        defer { renderer.registry.handle(for: surface)?.window?.close() }
        func rect(_ id: UInt64) throws -> NSRect { LayoutFitTests.rect(try #require(renderer.registry.view(for: NodeId(id)))) }
        let one = try rect(31), two = try rect(32)
        // Within 1.5 pt: at a backing scale of 1 (CI) AppKit rounds each frame to whole points.
        #expect(one.width > 100 && abs(two.width - 2 * one.width) <= 1.5, "1:2: \(one.width), \(two.width)")
        #expect(abs(try rect(33).maxX - (try rect(3)).maxX) < 0.5, "Next at the trailing edge")
    }

    /// A control whose frame reaches past its alignment rect (a push button on macOS 15: 7 pt each
    /// side, 4 pt above and below) is placed by its alignment rect, as a stack places it: its
    /// alignment width is its intrinsic width, and the next child starts `spacing` after it.
    @Test
    func aChildWithAlignmentInsetsIsPlacedByItsAlignmentRect() throws {
        final class InsetControl: NSView {
            override var intrinsicContentSize: NSSize { NSSize(width: 50, height: 20) }
            override var alignmentRectInsets: NSEdgeInsets { NSEdgeInsets(top: 4, left: 7, bottom: 4, right: 7) }
        }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let row = WrappingRowView()
        window.contentView?.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: window.contentView!.leadingAnchor, constant: 20),
            row.widthAnchor.constraint(equalToConstant: 300),
            row.topAnchor.constraint(equalTo: window.contentView!.topAnchor, constant: 20),
        ])
        let first = InsetControl(), second = InsetControl()
        row.addArrangedSubview(first)
        row.addArrangedSubview(second)
        window.contentView?.layoutSubtreeIfNeeded()
        window.contentView?.layoutSubtreeIfNeeded()
        let a = first.alignmentRect(forFrame: first.frame), b = second.alignmentRect(forFrame: second.frame)
        #expect(abs(a.width - 50) < 0.5 && abs(b.width - 50) < 0.5, "alignment widths are the intrinsic width: \(a), \(b)")
        #expect(abs(b.minX - (a.maxX + row.spacing)) < 0.5, "the second starts spacing after the first: \(a), \(b)")
        #expect(abs(first.frame.width - 64) < 0.5, "the frame keeps its insets: \(first.frame)")
    }

    /// 40 random one-line rows of buttons (random titles), with at most one child that takes the
    /// spare width (a Spacer or a TextInput, as the one-line stack can only resolve one), match the
    /// one-line `NSStackView` row frame for frame wherever that reference is unambiguous.
    @Test
    func randomOneLineRowsMatchTheStackRow() throws {
        var state: UInt64 = 0x0070_6404
        func next(_ bound: Int) -> Int {
            state = state &* 6364136223846793005 &+ 1442695040888963407
            return Int((state >> 33) % UInt64(bound))
        }
        let words = ["Hide", "Move", "PID", "CPU column", "Refresh now", "Pause", "Apply interval", "Go"]
        var compared = 0
        for case_ in 0..<40 {
            let surface = SplitRenderingTests.surfaceID
            var ops: [SemanticModel.Operation] = [
                .createNode(id: surface, nodeType: .surface),
                LayoutFitTests.node(NodeId(2), .column, surface),
                LayoutFitTests.node(NodeId(3), .row, NodeId(2)),
            ]
            let count = 1 + next(5)
            let flexAt = next(3) == 0 ? -1 : next(count + 1)
            for index in 0...count {
                let id = NodeId(30 + UInt64(index))
                if index == flexAt {
                    ops.append(LayoutFitTests.node(id, next(2) == 0 ? .spacer : .textInput, NodeId(3)))
                } else {
                    ops.append(LayoutFitTests.button(id, NodeId(3), words[next(words.count)]))
                }
            }
            func render(wrapping: Bool) throws -> (LayoutRenderer, [NodeId: NSRect], Bool) {
                var store = SemanticStore()
                for op in ops { try op.apply(to: &store) }
                let renderer = LayoutRenderer()
                renderer.controlFactory.wrapsRows = wrapping
                try renderer.mount(store: store)
                let window = try #require(renderer.registry.handle(for: surface)?.window)
                window.setContentSize(NSSize(width: 760, height: 560))
                window.contentView?.layoutSubtreeIfNeeded()
                window.contentView?.layoutSubtreeIfNeeded()
                let row = try #require(renderer.registry.view(for: NodeId(3)))
                let origin = row.convert(row.bounds, to: nil)
                var frames: [NodeId: NSRect] = [:]
                var ambiguous = row.hasAmbiguousLayout
                for handle in renderer.registry.allHandles where handle.view.superview === row {
                    let r = handle.view.convert(handle.view.bounds, to: nil)
                    frames[handle.nodeID] = NSRect(x: r.minX - origin.minX, y: r.midY - origin.minY, width: r.width, height: r.height)
                    ambiguous = ambiguous || handle.view.hasAmbiguousLayout
                }
                return (renderer, frames, ambiguous)
            }
            let (wrapping, got, _) = try render(wrapping: true)
            let (stacked, expected, ambiguous) = try render(wrapping: false)
            defer {
                wrapping.registry.handle(for: surface)?.window?.close()
                stacked.registry.handle(for: surface)?.window?.close()
            }
            let lines = (wrapping.registry.view(for: NodeId(3)) as? WrappingRowView)?.lines.count ?? 0
            guard !ambiguous, lines == 1 else { continue }
            compared += 1
            for (id, frame) in expected {
                let r = try #require(got[id])
                // A child without a height of its own is stretched by the reference stack (see
                // `aRowThatFitsOnOneLineMatchesTheOneLineStack`): compare its x and width only.
                let ownHeight = stacked.registry.view(for: id).map { $0.intrinsicContentSize.height != NSView.noIntrinsicMetric } ?? true
                #expect(abs(r.minX - frame.minX) < 1 && abs(r.width - frame.width) < 1 && (!ownHeight || abs(r.minY - frame.minY) < 1),
                        "case \(case_): #\(id.value) wrapping \(r), one-line stack \(frame)")
            }
        }
        #expect(compared >= 30, "most random rows had an unambiguous reference: \(compared)")
    }
}
