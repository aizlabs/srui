//
// SplitRenderingTests.swift
// RendererAppKitTests
//
// Native AppKit evidence for the standard Split container (PX-070-G02; §7.3, §7.6, §10, §22.4,
// §22.5, §22.8, §23). Every test mounts a real NSSplitView inside a Surface window through
// LayoutRenderer, drives it with committed transactions and with real local interaction (posted
// mouse-drag events, accessibility increments), and checks the native views. Divider positions
// are local: no drag or adjustment may originate an interaction, a range request or terminal
// traffic, and commits must not move a divider the user placed.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct SplitRenderingTests {
    static let surfaceID = NodeId(1)
    static let splitID = NodeId(2)
    static let paneA = NodeId(10)
    static let paneB = NodeId(11)
    static let paneC = NodeId(12)

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store: SemanticStore
        /// Everything the renderer could send toward the server.
        var interactions: [SemanticInteraction] = []
        var rangeRequests: [CollectionRangeRequest] = []
        var terminalTraffic = 0

        init(_ operations: [SemanticModel.Operation]) throws {
            var store = SemanticStore()
            for operation in operations {
                try operation.apply(to: &store)
            }
            self.store = store
            let factory = renderer.controlFactory
            factory.onInteraction = { [weak self] in self?.interactions.append($0) }
            factory.onCollectionRangeRequest = { [weak self] in self?.rangeRequests.append($0) }
            factory.onTerminalInput = { [weak self] _, _ in self?.terminalTraffic += 1 }
            factory.onTerminalResize = { [weak self] _, _, _, _, _ in self?.terminalTraffic += 1 }
            try renderer.mount(store: store)
            place()
        }

        var window: NSWindow { renderer.registry.handle(for: surfaceID)!.window! }
        var split: SemanticSplitView { renderer.registry.view(for: splitID) as! SemanticSplitView }
        var sent: Int { interactions.count + rangeRequests.count + terminalTraffic }

        /// The test window size, at the screen origin: posted mouse events carry window
        /// coordinates, and NSSplitView's drag tracking maps them correctly only there.
        func place(size: NSSize = NSSize(width: 840, height: 640)) {
            window.setContentSize(size)
            window.setFrameOrigin(.zero)
            layout()
        }

        func layout() {
            window.contentView?.layoutSubtreeIfNeeded()
            split.layoutSubtreeIfNeeded()
        }

        func commit(_ operations: [SemanticModel.Operation]) throws -> [DirtyClassification] {
            var next = store
            for operation in operations {
                try operation.apply(to: &next)
            }
            let classifications = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations),
                newStore: next
            )
            store = next
            // A remount opens a new window at the default size and place; restore the test's.
            place()
            return classifications
        }

        func paneView(_ id: NodeId) -> SplitPaneView? { split.pane(for: id) }

        func length(_ id: NodeId) -> CGFloat {
            guard let pane = paneView(id), pane.superview != nil else { return 0 }
            return split.isVertical ? pane.frame.width : pane.frame.height
        }

        func proportion(_ id: NodeId) -> Double {
            split.currentProportions[id] ?? 0
        }

        /// A user's divider drag, as it lands: `setPosition(_:ofDividerAt:)` is where NSSplitView's
        /// own drag tracking ends, with the same Auto Layout constraints (minimum sizes) applied.
        ///
        /// Posting mouse events into NSSplitView's nested tracking loop is not used: in the
        /// swift-testing process that loop can stop the main run loop, which ends the whole run
        /// with exit status 0 and no results (observed while writing this suite).
        func drag(divider index: Int, by delta: CGFloat) throws {
            let position = try #require(split.positionOfDivider(at: index))
            split.setPosition(position + delta, ofDividerAt: index)
            layout()
        }

        func tearDown() {
            window.close()
        }
    }

    static func text(_ id: NodeId, parent: NodeId = splitID, _ properties: [(PropertyRef, Value)] = []) -> SemanticModel.Operation {
        .createNode(id: id, nodeType: .text, parentID: parent, properties: [(.text, .string("pane \(id)"))] + properties)
    }

    static func base(axis: EnumToken? = nil, splitProperties: [(PropertyRef, Value)] = [], panes: [SemanticModel.Operation]) -> [SemanticModel.Operation] {
        var properties = splitProperties + [(.label, .string("Dashboard"))]
        if let axis { properties.append((.splitAxis, .enumToken(axis))) }
        return [
            .createNode(id: surfaceID, nodeType: .surface),
            .createNode(id: splitID, nodeType: .split, parentID: surfaceID, properties: properties),
        ] + panes
    }

    // MARK: - Toolkit mapping (suites 10 and 12)

    @Test
    func sideBySideMapsToVerticalDividersAndStackedToHorizontalOnes() throws {
        for (axis, vertical) in [(nil, true), (EnumToken.splitAxisSideBySide, true), (.splitAxisStacked, false)] {
            let h = try Harness(Self.base(axis: axis, panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
            defer { h.tearDown() }
            #expect(h.split.isVertical == vertical, "\(String(describing: axis))")
            #expect(h.split.axis == (vertical ? .sideBySide : .stacked))
            #expect(h.split.paneIDs == [Self.paneA, Self.paneB])
            let a = try #require(h.paneView(Self.paneA))
            let b = try #require(h.paneView(Self.paneB))
            if vertical {
                #expect(a.frame.maxX <= b.frame.minX, "side by side: a vertical divider between")
                #expect(abs(a.frame.height - b.frame.height) < 1)
            } else {
                #expect(a.frame.maxY <= b.frame.minY, "stacked: a horizontal divider between (flipped)")
                #expect(abs(a.frame.width - b.frame.width) < 1)
            }
            #expect(h.length(Self.paneA) > 100 && h.length(Self.paneB) > 100, "both panes get real space")
            #expect(h.split.accessibilityRole() == .splitGroup)
            #expect(h.split.accessibilityLabel() == "Dashboard")
        }
    }

    @Test
    func eightPanesMountWithSevenDividers() throws {
        let panes = (0..<8).map { Self.text(NodeId(UInt64(20 + $0))) }
        let h = try Harness(Self.base(panes: panes))
        defer { h.tearDown() }
        #expect(h.split.arrangedSubviews.count == 8)
        let splitters = (h.split.accessibilityChildren() ?? []).compactMap { $0 as? SplitDividerAccessibilityElement }
        #expect(splitters.count == 7)
        for id in 20..<28 {
            #expect(h.length(NodeId(UInt64(id))) > 50, "pane \(id) gets an equal share")
        }
    }

    // MARK: - Local resizing sends nothing (§7.6, §22.5)

    @Test
    func draggingOrAdjustingADividerSendsNothing() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        let before = try #require(h.split.positionOfDivider(at: 0))
        try h.drag(divider: 0, by: 120)
        let dragged = try #require(h.split.positionOfDivider(at: 0))
        #expect(abs(dragged - (before + 120)) < 1, "the drag moved the divider: \(before) -> \(dragged)")
        h.split.setPosition(dragged - 200, ofDividerAt: 0)
        h.layout()
        let splitter = try #require((h.split.accessibilityChildren() ?? []).compactMap { $0 as? SplitDividerAccessibilityElement }.first)
        #expect(splitter.accessibilityPerformIncrement())
        #expect(h.sent == 0, "divider moves are local: \(h.interactions) \(h.rangeRequests)")
        // The renderer remembered them locally instead.
        let remembered = try #require(h.renderer.controlFactory.splitProportionMemory[Self.splitID])
        #expect(abs((remembered[Self.paneA] ?? 0) - h.proportion(Self.paneA)) < 0.001)
    }

    // MARK: - Commits keep the user's dividers

    @Test
    func aCommitUpdatingAPaneTextKeepsTheDividerWhereTheUserPutIt() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        let splitView = h.split
        try h.drag(divider: 0, by: -180)
        let placed = try #require(h.split.positionOfDivider(at: 0))
        let classifications = try h.commit([
            .setProperty(id: Self.paneA, property: .text, value: .string("updated pane text")),
        ])
        #expect(!classifications.contains { $0.isStructureAffecting })
        #expect(h.split === splitView, "a content commit mutates in place (§23)")
        let after = try #require(h.split.positionOfDivider(at: 0))
        #expect(abs(after - placed) < 1, "divider stayed at \(placed), now \(after)")
        #expect((h.renderer.registry.view(for: Self.paneA) as? NSTextField)?.stringValue == "updated pane text")
        #expect(h.sent == 0)
    }

    @Test
    func aRemountWithTheSamePanesRestoresTheProportions() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -200)
        let proportion = h.proportion(Self.paneA)
        #expect(proportion < 0.35, "the drag shrank pane A: \(proportion)")
        let old = h.split
        // A structural commit elsewhere leaves the split view alone (PX-073-G11).
        let classifications = try h.commit([
            .createNode(id: 40, nodeType: .text, parentID: Self.surfaceID, properties: [(.text, .string("status"))]),
        ])
        #expect(classifications.contains { $0.isStructureAffecting })
        #expect(h.split === old, "a commit elsewhere keeps the split view")
        #expect(abs(h.proportion(Self.paneA) - proportion) < 0.01, "\(h.proportion(Self.paneA)) vs \(proportion)")
        // A remount (a resume's snapshot, §18) rebuilds every view.
        try h.renderer.mount(store: h.store)
        h.place()
        #expect(h.split !== old, "the remount rebuilt the split view")
        #expect(abs(h.proportion(Self.paneA) - proportion) < 0.01, "\(h.proportion(Self.paneA)) vs \(proportion)")
        #expect(h.sent == 0)
    }

    @Test
    func insertingAThirdPaneKeepsTheFirstDividersProportion() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -150)
        let ratio = h.proportion(Self.paneA) / (h.proportion(Self.paneA) + h.proportion(Self.paneB))
        #expect(ratio < 0.4)
        _ = try h.commit([Self.text(Self.paneC)])
        #expect(h.split.paneIDs == [Self.paneA, Self.paneB, Self.paneC])
        let a = h.proportion(Self.paneA), b = h.proportion(Self.paneB), c = h.proportion(Self.paneC)
        #expect(abs(a / (a + b) - ratio) < 0.01, "A:B kept \(ratio), now \(a / (a + b))")
        #expect(abs(c - 1.0 / 3) < 0.02, "the new pane takes an equal share: \(c)")
    }

    @Test
    func removingAPaneKeepsTheRemainingPanesProportions() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB), Self.text(Self.paneC)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -120)
        let a = h.proportion(Self.paneA), c = h.proportion(Self.paneC)
        _ = try h.commit([.deleteNode(id: Self.paneB)])
        #expect(h.split.paneIDs == [Self.paneA, Self.paneC])
        let ratio = a / (a + c)
        #expect(abs(h.proportion(Self.paneA) - ratio) < 0.01, "A:C kept \(ratio), now \(h.proportion(Self.paneA))")
    }

    // MARK: - Pane layout hints (§10)

    @Test
    func aPanesMinimumSizeIsHonouredWhileDragging() throws {
        let h = try Harness(Self.base(panes: [
            Self.text(Self.paneA, [(.minimumSize, .size(Size(width: 260, height: 0)))]),
            Self.text(Self.paneB, [(.minimumSize, .size(Size(width: 180, height: 0)))]),
        ]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -600)
        #expect(h.length(Self.paneA) >= 259, "A kept its minimum while dragged: \(h.length(Self.paneA))")
        try h.drag(divider: 0, by: 900)
        #expect(h.length(Self.paneB) >= 179, "B kept its minimum while dragged: \(h.length(Self.paneB))")
        // Accessibility adjustments stop at the same bound.
        let splitter = try #require((h.split.accessibilityChildren() ?? []).compactMap { $0 as? SplitDividerAccessibilityElement }.first)
        splitter.setAccessibilityValue(NSNumber(value: 0))
        h.layout()
        #expect(h.length(Self.paneA) >= 259)
        #expect(h.sent == 0)
    }

    @Test
    func preferredSizeAndGrowSeedTheFirstLengthsOnly() throws {
        let h = try Harness(Self.base(axis: .splitAxisStacked, panes: [
            Self.text(Self.paneA, [(.preferredSize, .size(Size(width: 0, height: 150)))]),
            Self.text(Self.paneB, [(.grow, .float64(3))]),
            Self.text(Self.paneC),
        ]))
        defer { h.tearDown() }
        let rest = h.split.bounds.height - 2 * h.split.dividerThickness - 150
        #expect(abs(h.length(Self.paneA) - 150) < 3, "preferred height seeds pane A: \(h.length(Self.paneA))")
        #expect(abs(h.length(Self.paneB) - rest * 0.75) < 3, "grow 3 takes three quarters of the rest: \(h.length(Self.paneB))")
        #expect(abs(h.length(Self.paneC) - rest * 0.25) < 3, "absent grow counts as 1: \(h.length(Self.paneC))")
        // A hint, never a pixel mandate: the user can still move the divider past it.
        try h.drag(divider: 0, by: 100)
        #expect(abs(h.length(Self.paneA) - 250) < 3, "dragged past the preferred size: \(h.length(Self.paneA))")
    }

    @Test
    func preferredSizesThatFillTheAxisStillLeaveRoomForTheOtherPanes() throws {
        let h = try Harness(Self.base(panes: [
            Self.text(Self.paneA, [(.preferredSize, .size(Size(width: 500, height: 0)))]),
            Self.text(Self.paneB, [(.preferredSize, .size(Size(width: 500, height: 0)))]),
            Self.text(Self.paneC, [(.grow, .float64(1))]),
        ]))
        defer { h.tearDown() }
        for width in [CGFloat(840), 640] {
            h.place(size: NSSize(width: width, height: 640))
            let available = h.split.bounds.width - 2 * h.split.dividerThickness
            // Half an equal share is reserved for the pane without a preferred size.
            #expect(h.length(Self.paneC) >= available / 6 - 3, "pane C keeps its share at \(width): \(h.length(Self.paneC))")
            #expect(abs(h.length(Self.paneA) - h.length(Self.paneB)) < 3, "equal preferences scale down equally")
        }
        #expect(h.sent == 0)
    }

    @Test
    func aChangedSizingHintIsAppliedUntilTheUserMovesADivider() throws {
        let h = try Harness(Self.base(axis: .splitAxisStacked, panes: [
            Self.text(Self.paneA, [(.preferredSize, .size(Size(width: 0, height: 150)))]),
            Self.text(Self.paneB),
        ]))
        defer { h.tearDown() }
        #expect(abs(h.length(Self.paneA) - 150) < 3)
        _ = try h.commit([.setProperty(id: Self.paneA, property: .preferredSize, value: .size(Size(width: 0, height: 250)))])
        #expect(abs(h.length(Self.paneA) - 250) < 3, "a new preferred height is applied: \(h.length(Self.paneA))")
        let rest = h.split.bounds.height - h.split.dividerThickness - 250
        _ = try h.commit([.setProperty(id: Self.paneA, property: .preferredSize, value: .size(Size(width: 0, height: 0)))])
        _ = try h.commit([.setProperty(id: Self.paneB, property: .grow, value: .float64(3))])
        #expect(abs(h.length(Self.paneB) - (rest + 250) * 0.75) < 3, "a new grow weight is applied: \(h.length(Self.paneB))")
        try h.drag(divider: 0, by: -60)
        let moved = h.length(Self.paneA)
        _ = try h.commit([.setProperty(id: Self.paneB, property: .grow, value: .float64(1))])
        #expect(abs(h.length(Self.paneA) - moved) < 3, "the user's divider wins over a later hint")
        #expect(h.sent == 0)
    }

    @Test
    func aPaddingChangeRefitsTheSplitToItsStack() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        for role in [EnumToken.paddingRoleRelaxed, .paddingRoleNone, .paddingRoleTight] {
            _ = try h.commit([.setProperty(id: Self.surfaceID, property: .paddingRole, value: .enumToken(role))])
            let current = try #require(h.split.superview as? NSStackView)
            let inset = current.orientation == .vertical
                ? current.edgeInsets.left + current.edgeInsets.right
                : current.edgeInsets.top + current.edgeInsets.bottom
            let cross = current.orientation == .vertical ? h.split.frame.width : h.split.frame.height
            let stackCross = current.orientation == .vertical ? current.bounds.width : current.bounds.height
            #expect(abs(cross - (stackCross - inset)) < 1, "\(role): split \(cross) vs stack \(stackCross) - \(inset)")
        }
        #expect(h.sent == 0)
    }

    @Test
    func aPaneTheUserClosedToNothingStaysClosedAcrossResizeAndRemount() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -2000)
        #expect(h.length(Self.paneA) < 1, "the drag closed pane A: \(h.length(Self.paneA))")
        let remembered = try #require(h.renderer.controlFactory.splitProportionMemory[Self.splitID]?[Self.paneA])
        #expect(remembered < 0.001, "a zero length is remembered: \(remembered)")
        h.place(size: NSSize(width: 1240, height: 640))
        #expect(h.length(Self.paneA) < 1, "a resize keeps it closed: \(h.length(Self.paneA))")
        _ = try h.commit([
            .createNode(id: 40, nodeType: .text, parentID: Self.surfaceID, properties: [(.text, .string("status"))]),
        ])
        #expect(h.length(Self.paneA) < 1, "a remount keeps it closed: \(h.length(Self.paneA))")
        #expect(h.sent == 0)
    }

    @Test
    func aWindowResizeScalesThePanesAndKeepsTheUsersProportions() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -160)
        let proportion = h.proportion(Self.paneA)
        h.place(size: NSSize(width: 1240, height: 640))
        #expect(abs(h.proportion(Self.paneA) - proportion) < 0.01, "\(h.proportion(Self.paneA)) vs \(proportion)")
        h.place(size: NSSize(width: 640, height: 640))
        #expect(abs(h.proportion(Self.paneA) - proportion) < 0.01)
        let remembered = try #require(h.renderer.controlFactory.splitProportionMemory[Self.splitID]?[Self.paneA])
        #expect(abs(remembered - proportion) < 0.01, "a resize does not overwrite the user's proportions")
        #expect(h.sent == 0)
    }

    @Test
    func aCollapsedChildCollapsesItsPaneAndHiddenKeepsItsSpace() throws {
        let collapsed: (PropertyRef, Value) = (.visibility, .enumToken(.visibilityCollapsed))
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB, [collapsed]), Self.text(Self.paneC)]))
        defer { h.tearDown() }
        #expect(h.split.paneIDs == [Self.paneA, Self.paneB, Self.paneC])
        #expect(h.split.visiblePaneIDs == [Self.paneA, Self.paneC], "the collapsed pane leaves the layout")
        #expect(h.length(Self.paneB) == 0)
        #expect(h.length(Self.paneA) + h.length(Self.paneC) + h.split.dividerThickness >= h.split.bounds.width - 1)
        let splitters = (h.split.accessibilityChildren() ?? []).compactMap { $0 as? SplitDividerAccessibilityElement }
        #expect(splitters.count == 1)

        // Un-collapsing is a layout-affecting commit: the pane returns in child order, in place.
        let splitView = h.split
        let shown = try h.commit([.setProperty(id: Self.paneB, property: .visibility, value: .enumToken(.visibilityVisible))])
        #expect(!shown.contains { $0.isStructureAffecting })
        #expect(h.split === splitView)
        #expect(h.split.visiblePaneIDs == [Self.paneA, Self.paneB, Self.paneC])
        #expect(h.length(Self.paneB) > 50, "the restored pane gets space: \(h.length(Self.paneB))")

        // `hidden` keeps the pane's space; only its content is invisible.
        _ = try h.commit([.setProperty(id: Self.paneB, property: .visibility, value: .enumToken(.visibilityHidden))])
        #expect(h.split.visiblePaneIDs == [Self.paneA, Self.paneB, Self.paneC])
        #expect(h.length(Self.paneB) > 50)
        #expect(h.renderer.registry.view(for: Self.paneB)?.alphaValue == 0)

        // Collapsing again by commit removes it from the layout without a remount.
        _ = try h.commit([.setProperty(id: Self.paneB, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(h.split === splitView)
        #expect(h.split.visiblePaneIDs == [Self.paneA, Self.paneC])
        #expect(h.sent == 0)
    }

    // MARK: - Pane content follows the pane's width (PX-070-G03; §10, §22.4)

    static let longLine = String(repeating: "a line wider than any pane wraps at the pane's width ", count: 8)

    /// `view`'s alignment rect in window coordinates (a text field's frame reaches past it).
    static func windowRect(_ view: NSView) -> NSRect {
        view.superview!.convert(view.alignmentRect(forFrame: view.frame), to: nil)
    }

    /// The field shows all of its text: wrapped inside `pane` horizontally, its wrapped height
    /// inside its frame.
    static func expectWrapped(_ field: NSTextField, in pane: NSView, _ when: String) {
        let rect = windowRect(field), paneRect = pane.convert(pane.bounds, to: nil)
        #expect(rect.minX >= paneRect.minX - 0.5 && rect.maxX <= paneRect.maxX + 0.5,
                "\(when): the text \(rect) stays inside its pane \(paneRect)")
        let wrapped = field.cell!.cellSize(forBounds: NSRect(x: 0, y: 0, width: field.frame.width, height: 100_000))
        #expect(wrapped.height <= field.frame.height + 1, "\(when): wrapped height \(wrapped.height) fits the frame \(field.frame.height)")
        #expect(field.frame.height > 40, "\(when): the line wrapped onto several lines: \(field.frame)")
    }

    @Test
    func aTextWiderThanItsPaneWrapsAtThePanesWidth() throws {
        for axis in [EnumToken.splitAxisSideBySide, .splitAxisStacked] {
            let h = try Harness(Self.base(axis: axis, panes: [
                .createNode(id: Self.paneA, nodeType: .text, parentID: Self.splitID, properties: [(.text, .string(Self.longLine))]),
                Self.text(Self.paneB),
            ]))
            defer { h.tearDown() }
            let field = try #require(h.renderer.registry.view(for: Self.paneA) as? NSTextField)
            let pane = try #require(h.paneView(Self.paneA))
            for width in [CGFloat(1240), 840, 560] {
                h.place(size: NSSize(width: width, height: 640))
                Self.expectWrapped(field, in: pane, "\(axis) at \(width)")
                #expect(abs(h.proportion(Self.paneA) - 0.5) < 0.01, "\(axis) at \(width): the line moved no divider: \(h.proportion(Self.paneA))")
            }
            #expect(h.sent == 0)
        }
    }

    /// A Scroll pane holding a fill Column with a long line and, when `rigidWidth` is given, a
    /// Text with that minimum width (content that cannot narrow).
    static func scrollPane(axis: EnumToken, rigidWidth: Double?) -> [SemanticModel.Operation] {
        var panes: [SemanticModel.Operation] = [
            .createNode(id: 20, nodeType: .scroll, parentID: splitID),
            .createNode(id: 21, nodeType: .column, parentID: 20,
                        properties: [(.horizontalAlignment, .enumToken(.horizontalAlignmentFill))]),
            .createNode(id: 22, nodeType: .text, parentID: 21, properties: [(.text, .string(longLine))]),
        ]
        if let rigidWidth {
            panes.append(.createNode(id: 23, nodeType: .text, parentID: 21, properties: [
                (.text, .string("rigid")), (.minimumSize, .size(Size(width: rigidWidth, height: 0))),
            ]))
        }
        return base(axis: axis, panes: panes + [text(paneB)])
    }

    @Test
    func aScrollPaneWrapsItsTextAtThePanesWidth() throws {
        for axis in [EnumToken.splitAxisSideBySide, .splitAxisStacked] {
            let h = try Harness(Self.scrollPane(axis: axis, rigidWidth: nil))
            defer { h.tearDown() }
            let scrollView = try #require(h.renderer.registry.view(for: NodeId(20)) as? NSScrollView)
            let field = try #require(h.renderer.registry.view(for: NodeId(22)) as? NSTextField)
            let pane = try #require(h.paneView(NodeId(20)))
            for width in [CGFloat(1240), 840, 560] {
                h.place(size: NSSize(width: width, height: 640))
                let when = "\(axis) at \(width)"
                let paneRect = pane.convert(pane.bounds, to: nil)
                let scrollRect = scrollView.convert(scrollView.bounds, to: nil)
                #expect(abs(scrollRect.width - paneRect.width) < 0.5 && abs(scrollRect.minX - paneRect.minX) < 0.5,
                        "\(when): the scroll view \(scrollRect) keeps its pane's width \(paneRect)")
                Self.expectWrapped(field, in: scrollView.contentView, when)
                #expect(scrollView.documentView!.frame.width <= scrollView.contentView.bounds.width + 0.5,
                        "\(when): nothing to scroll sideways: \(scrollView.documentView!.frame)")
                #expect(abs(h.proportion(NodeId(20)) - 0.5) < 0.01, "\(when): no divider moved: \(h.proportion(NodeId(20)))")
            }
            // The divider still moves locally, sends nothing, and the text follows it.
            try h.drag(divider: 0, by: -80)
            h.layout()
            Self.expectWrapped(field, in: scrollView.contentView, "\(axis) after a drag")
            #expect(h.sent == 0)
        }
    }

    @Test
    func aScrollPaneScrollsWhatCannotNarrowSidewaysWithoutMovingADivider() throws {
        for axis in [EnumToken.splitAxisSideBySide, .splitAxisStacked] {
            let h = try Harness(Self.scrollPane(axis: axis, rigidWidth: 900))
            defer { h.tearDown() }
            let scrollView = try #require(h.renderer.registry.view(for: NodeId(20)) as? NSScrollView)
            let document = try #require(scrollView.documentView)
            let rigid = try #require(h.renderer.registry.view(for: NodeId(23)))
            let pane = try #require(h.paneView(NodeId(20)))
            let clip = scrollView.contentView
            for width in [CGFloat(1240), 840, 560] {
                h.place(size: NSSize(width: width, height: 640))
                let when = "\(axis) at \(width)"
                let paneRect = pane.convert(pane.bounds, to: nil)
                let scrollRect = scrollView.convert(scrollView.bounds, to: nil)
                #expect(abs(scrollRect.width - paneRect.width) < 0.5, "\(when): the scroll view \(scrollRect) keeps its pane's width \(paneRect)")
                #expect(abs(h.proportion(NodeId(20)) - 0.5) < 0.01, "\(when): the 900 pt minimum moved no divider: \(h.proportion(NodeId(20)))")
                // A horizontal scroller exactly while the document is wider than the pane (PX-070-G04).
                #expect(scrollView.hasHorizontalScroller == (document.frame.width > clip.bounds.width + 0.5),
                        "\(when): horizontal scroller \(scrollView.hasHorizontalScroller), document \(document.frame) in \(clip.bounds)")
                #expect(document.frame.width >= 900 - 0.5, "\(when): document \(document.frame)")
                if clip.bounds.width < 900 {
                    // Scrolled sideways to its end, the document shows the rigid line's end.
                    clip.scroll(to: NSPoint(x: document.frame.width - clip.bounds.width, y: clip.bounds.minY))
                    scrollView.reflectScrolledClipView(clip)
                    let shown = clip.convert(clip.bounds, to: nil), rigidRect = Self.windowRect(rigid)
                    #expect(rigidRect.maxX <= shown.maxX + 0.5 && rigidRect.maxX >= shown.maxX - 40,
                            "\(when): scrolled sideways, the rigid line's end \(rigidRect) is shown in \(shown)")
                    clip.scroll(to: NSPoint(x: 0, y: clip.bounds.minY))
                    scrollView.reflectScrolledClipView(clip)
                } else {
                    #expect(document.frame.width <= clip.bounds.width + 0.5, "\(when): \(document.frame) in \(clip.bounds)")
                }
            }
            #expect(h.sent == 0)
        }
    }

    /// A long Text that is a pane, or under a Scroll pane, with `shrink` set when `shrunk`.
    static func shrinkCase(underScroll: Bool, shrunk: Bool) -> (textID: NodeId, operations: [SemanticModel.Operation]) {
        let properties: [(PropertyRef, Value)] = [(.text, .string(longLine))] + (shrunk ? [(.shrink, .float64(1))] : [])
        guard underScroll else {
            return (paneA, base(panes: [.createNode(id: paneA, nodeType: .text, parentID: splitID, properties: properties), text(paneB)]))
        }
        return (NodeId(22), base(panes: [
            .createNode(id: 20, nodeType: .scroll, parentID: splitID),
            .createNode(id: 21, nodeType: .column, parentID: 20,
                        properties: [(.horizontalAlignment, .enumToken(.horizontalAlignmentFill))]),
            .createNode(id: 22, nodeType: .text, parentID: 21, properties: properties),
            text(paneB),
        ]))
    }

    /// Clearing `shrink` is applied in place, and the Text takes back the pane-aware compression
    /// resistance a mount of the cleared state gives it: rendering does not depend on the
    /// transaction history (PX-070-G03).
    @Test
    func clearingShrinkRestoresThePaneAwareTextCompression() throws {
        for (underScroll, paneDefault) in [(false, SplitPaneView.paneTextCompressionPriority),
                                           (true, SplitPaneView.scrollPaneTextCompressionPriority)] {
            let when = underScroll ? "Text under a Scroll pane" : "Text pane"
            let cleared = Self.shrinkCase(underScroll: underScroll, shrunk: false)
            let fresh = try Harness(cleared.operations)
            let freshField = try #require(fresh.renderer.registry.view(for: cleared.textID) as? NSTextField)
            let mounted = (freshField.contentCompressionResistancePriority(for: .horizontal),
                           freshField.contentCompressionResistancePriority(for: .vertical))
            fresh.tearDown()
            #expect(mounted.0 == paneDefault, "\(when): a mount without shrink resists at \(mounted.0)")

            let shrunk = Self.shrinkCase(underScroll: underScroll, shrunk: true)
            let h = try Harness(shrunk.operations)
            defer { h.tearDown() }
            let field = try #require(h.renderer.registry.view(for: shrunk.textID) as? NSTextField)
            #expect(field.contentCompressionResistancePriority(for: .horizontal) == .defaultLow, "\(when): shrink set")

            let classifications = try h.commit([.clearProperty(id: shrunk.textID, property: .shrink)])
            let structural = classifications.contains(where: \.isStructureAffecting)
            #expect(!structural, "\(when): \(classifications)")
            #expect(h.renderer.registry.view(for: shrunk.textID) === field, "\(when): the clear was applied in place")
            #expect(field.contentCompressionResistancePriority(for: .horizontal) == mounted.0,
                    "\(when): after the clear \(field.contentCompressionResistancePriority(for: .horizontal)), a mount gives \(mounted.0)")
            #expect(field.contentCompressionResistancePriority(for: .vertical) == mounted.1, "\(when): vertical")
            let container: NSView
            if underScroll {
                container = try #require(h.renderer.registry.view(for: NodeId(20)) as? NSScrollView).contentView
            } else {
                container = try #require(h.paneView(Self.paneA))
            }
            Self.expectWrapped(field, in: container, "\(when) after the clear")
            #expect(h.sent == 0)
        }
    }

    // MARK: - Accessibility (suites 10 and 12, §22.8)

    @Test
    func theAccessibilityTreeExposesAdjustableSplitters() throws {
        let h = try Harness(Self.base(axis: .splitAxisStacked, panes: [Self.text(Self.paneA), Self.text(Self.paneB), Self.text(Self.paneC)]))
        defer { h.tearDown() }
        #expect(h.split.accessibilityRole() == .splitGroup)
        let children = h.split.accessibilityChildren() ?? []
        // AppKit's own splitters (no increment/decrement) are replaced, not duplicated.
        let splitterRoles = children.compactMap { ($0 as? NSAccessibilityElement)?.accessibilityRole() }.filter { $0 == .splitter }
        let splitters = children.compactMap { $0 as? SplitDividerAccessibilityElement }
        #expect(splitters.count == 2)
        #expect(splitterRoles.count == 2)
        for (index, splitter) in splitters.enumerated() {
            #expect(splitter.accessibilityRole() == .splitter)
            #expect(splitter.accessibilityParent() as? SemanticSplitView === h.split)
            #expect(splitter.accessibilityOrientation() == .horizontal, "stacked panes have horizontal dividers")
            #expect(splitter.isAccessibilitySelectorAllowed(#selector(NSAccessibilityElement.accessibilityPerformIncrement)))
            #expect(splitter.isAccessibilitySelectorAllowed(#selector(NSAccessibilityElement.accessibilityPerformDecrement)))
            let value = try #require(splitter.accessibilityValue() as? NSNumber)
            #expect(abs(CGFloat(value.doubleValue) - (h.split.positionOfDivider(at: index) ?? -1)) < 0.5)
            #expect(splitter.accessibilityFrame().height > 0)
        }
        let first = splitters[0]
        let start = try #require((first.accessibilityValue() as? NSNumber)?.doubleValue)
        #expect(first.accessibilityPerformIncrement())
        h.layout()
        let up = try #require((first.accessibilityValue() as? NSNumber)?.doubleValue)
        #expect(up > start, "increment moved the divider down: \(start) -> \(up)")
        #expect(first.accessibilityPerformDecrement())
        #expect(first.accessibilityPerformDecrement())
        h.layout()
        let down = try #require((first.accessibilityValue() as? NSNumber)?.doubleValue)
        #expect(down < start, "decrement moved it back up past the start: \(down)")
        #expect(h.sent == 0)
    }

    // MARK: - split_axis is structure-affecting for that Split (§23)

    @Test
    func changingTheAxisRebuildsThePanesOnTheOtherAxisAndKeepsTheirProportions() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: -170)
        let proportion = h.proportion(Self.paneA)
        let set = SemanticModel.Operation.setProperty(id: Self.splitID, property: .splitAxis, value: .enumToken(.splitAxisStacked))
        let classifications = try h.commit([set])
        #expect(classifications == [.structureAffecting(operation: set)])
        #expect(h.split.isVertical == false)
        #expect(abs(h.proportion(Self.paneA) - proportion) < 0.01)
        // A pane hint change is layout, not structure.
        #expect(DirtyClassifier.classify(.setProperty(id: Self.paneA, property: .minimumSize, value: .size(Size(width: 10, height: 10))))
            == [.layoutAffecting(nodeID: Self.paneA, property: .minimumSize)])
        let batch = SemanticModel.Operation.batchPropertySet(
            id: Self.splitID, properties: [Property(property: .label, value: .string("x")), Property(property: .splitAxis, value: .enumToken(.splitAxisSideBySide))]
        )
        #expect(DirtyClassifier.classify(batch) == [.contentOnly(nodeID: Self.splitID, property: .label), .structureAffecting(operation: batch)])
    }

    @Test
    func rememberedProportionsAreDroppedWhenTheSplitIsGone() throws {
        let h = try Harness(Self.base(panes: [Self.text(Self.paneA), Self.text(Self.paneB)]))
        defer { h.tearDown() }
        try h.drag(divider: 0, by: 90)
        #expect(h.renderer.controlFactory.splitProportionMemory[Self.splitID] != nil)
        var next = h.store
        try SemanticModel.Operation.deleteNode(id: Self.splitID).apply(to: &next)
        try h.renderer.apply(
            transaction: Transaction(baseRevision: h.store.revision, operations: [.deleteNode(id: Self.splitID)]),
            newStore: next
        )
        #expect(h.renderer.controlFactory.splitProportionMemory.isEmpty, "no proportions outlive their Split")
    }
}
