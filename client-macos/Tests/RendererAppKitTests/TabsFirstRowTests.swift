//
// TabsFirstRowTests.swift
// RendererAppKitTests
//
// PX-073-G15, second round (§10, §22.4, §22.5, §23): a Tabs' strip and its shown page's
// first Row on one line (`TabsRendering.swift`). Real Tabs mounted through LayoutRenderer in a
// Surface window and driven by commits, window resizes and page switches.
//
//  - The rule: the shown page is a Column whose first shown child is a Row with its own
//    `horizontal_alignment` of `trailing`, and the strip, a gap and the Row's content fit side
//    by side. Then the page starts level with the strip, the Row's content ends at the Tabs'
//    trailing edge and starts clear of the strip, and what follows the Row starts under both.
//    Otherwise the page starts under the strip.
//  - The views stay the page's own; the strip takes a click on a segment and a control of the
//    Row takes a click on itself; the key-view loop visits the strip, then the Row.
//  - It follows a resize both ways, a page switch (by the user's choice and by a committed
//    `value`; each page decided by its own first child), a collapsed Row (not a first shown
//    child), and in-place changes: the Row deleted and created, its alignment cleared and set,
//    its content grown past what fits and shrunk again.
//  - Right after a page switch, with the one layout pass a real event-loop turn makes, a click
//    point on a control of the shown page's first Row reaches that control and its action
//    fires, a click point on a segment reaches the strip, and a hidden page's Row takes none.
//  - A Row's own `horizontal_alignment` wins over its Column's, in any Column.
//
// Geometry is compared on alignment rects in window coordinates, by relation only.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct TabsFirstRowTests {
    static let surface = SplitRenderingTests.surfaceID
    static let tabs = NodeId(5)
    static let processes = NodeId(50)
    static let disks = NodeId(51)
    static let network = NodeId(52)
    static let findRow = NodeId(60)
    static let find = NodeId(61)
    static let previous = NodeId(62)
    static let filters = NodeId(63)
    static let processesBody = NodeId(70)
    static let afterField = NodeId(73)
    static let disksRow = NodeId(64)
    static let disksSummary = NodeId(65)
    static let disksBody = NodeId(71)
    static let networkLead = NodeId(72)
    static let networkRow = NodeId(66)
    static let networkSummary = NodeId(67)

    static let trailing: (PropertyRef, Value) = (.horizontalAlignment, .enumToken(.horizontalAlignmentTrailing))

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    /// Three pages: a Find row of controls first; a summary line first; a Text first and a
    /// trailing Row second.
    /// With `spare`, each page ends in a growing Spacer that takes the page's spare height, as
    /// a page's table does; without, the Row itself is all its Column can stretch.
    static func tree(spare: Bool = true) -> [SemanticModel.Operation] {
        let pages: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface, properties: [
                (.paddingRole, .enumToken(.paddingRoleNone)), LayoutFitTests.fill,
            ]),
            node(tabs, .tabs, surface, [(.label, .string("Pages")), (.grow, .float64(1))]),
            node(processes, .column, tabs, [(.label, .string("Processes")), LayoutFitTests.fill]),
            node(findRow, .row, processes, [trailing]),
            node(find, .textInput, findRow, [
                (.label, .string("Find")), (.maximumSize, .size(Size(width: 200, height: 10_000))),
            ]),
            LayoutFitTests.button(previous, findRow, "Previous"),
            node(filters, .toggle, findRow, [(.label, .string("Filters"))]),
            LayoutFitTests.text(processesBody, processes, "The process table stands here"),
            node(afterField, .textInput, processes, [(.label, .string("After"))]),
            node(disks, .column, tabs, [(.label, .string("Disks")), LayoutFitTests.fill]),
            node(disksRow, .row, disks, [trailing]),
            LayoutFitTests.text(disksSummary, disksRow, "12 devices \u{00B7} 1 counted in the host total"),
            LayoutFitTests.text(disksBody, disks, "The disk table stands here"),
            node(network, .column, tabs, [(.label, .string("Network")), LayoutFitTests.fill]),
            LayoutFitTests.text(networkLead, network, "Rates over 1.0 s"),
            node(networkRow, .row, network, [trailing]),
            LayoutFitTests.text(networkSummary, networkRow, "4 interfaces"),
        ]
        guard spare else { return pages }
        return pages + [(processes, 90), (disks, 91), (network, 92)].map { page, id in
            node(NodeId(id), .spacer, page, [(.grow, .float64(1))])
        }
    }

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store = SemanticStore()
        var interactions: [SemanticInteraction] = []
        let window: NSWindow

        init(_ operations: [SemanticModel.Operation] = TabsFirstRowTests.tree(), width: CGFloat = 900) throws {
            for op in operations { try op.apply(to: &store) }
            try renderer.mount(store: store)
            window = try #require(renderer.registry.handle(for: TabsFirstRowTests.surface)?.window)
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            layout(width: width)
        }

        /// The one layout pass an event-loop turn makes before it delivers an event.
        func settle() {
            window.contentView?.layoutSubtreeIfNeeded()
        }

        func layout(width: CGFloat) {
            window.setContentSize(NSSize(width: width, height: 420))
            settle()
        }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations), newStore: next
            )
            store = next
            settle()
        }

        func view(_ id: NodeId) throws -> NSView { try #require(renderer.registry.view(for: id)) }
        var tabsView: SemanticTabsView { renderer.registry.view(for: TabsFirstRowTests.tabs) as! SemanticTabsView }

        /// A view's alignment rect in window coordinates.
        func rect(_ id: NodeId) throws -> NSRect { SplitRenderingTests.windowRect(try view(id)) }
        func rect(_ view: NSView) -> NSRect { SplitRenderingTests.windowRect(view) }

        /// The view a click at `point` (window coordinates) lands on.
        func hit(_ point: NSPoint) throws -> NSView? {
            let content = try #require(window.contentView)
            let frameView = try #require(content.superview)
            return content.hitTest(frameView.convert(point, from: nil))
        }

        /// The middle of the strip's segment `index`, in window coordinates.
        func segmentPoint(_ index: Int) -> NSPoint {
            let strip = tabsView.strip
            let width = strip.bounds.width / CGFloat(max(1, strip.segmentCount))
            return strip.convert(NSPoint(x: width * (CGFloat(index) + 0.5), y: strip.bounds.midY), to: nil)
        }

        func centre(_ id: NodeId) throws -> NSPoint {
            let rect = try rect(id)
            return NSPoint(x: rect.midX, y: rect.midY)
        }
    }

    /// The page of `pageID` starts level with the strip and `row` shares the strip's line.
    static func expectShared(_ harness: Harness, page pageID: NodeId, row rowID: NodeId, last: NodeId, body: NodeId?, _ what: String) throws {
        let tabs = harness.tabsView
        let strip = harness.rect(tabs.strip)
        let bounds = tabs.convert(tabs.bounds, to: nil)
        let row = try harness.rect(rowID)
        #expect(tabs.firstRowSharesStripLine, "\(what): shared")
        #expect(tabs.shownPageID == pageID, "\(what)")
        // The views are the page's own: the Row in its Column, the Column in its page.
        let rowView = try harness.view(rowID)
        let column = try harness.view(pageID)
        #expect(rowView.superview === column && column.superview is TabsPageView, "\(what): no view was moved out of its page")
        // The page starts level with the strip, and the Row spans the page's width.
        #expect(abs(harness.rect(column).maxY - bounds.maxY) < 0.5, "\(what): the page starts at the Tabs' top: \(harness.rect(column)) in \(bounds)")
        #expect(abs(row.minX - bounds.minX) < 0.5 && abs(row.maxX - bounds.maxX) < 0.5, "\(what): the Row spans the page: \(row)")
        // One line: the Row starts at the strip's top, is as high as the strip at least, and
        // its content is centred on the strip.
        #expect(abs(row.maxY - strip.maxY) < 0.5, "\(what): the Row starts level with the strip: strip \(strip), row \(row)")
        #expect(row.height >= strip.height - 0.5, "\(what): the Row is as high as the strip")
        let lastRect = try harness.rect(last)
        #expect(abs(lastRect.midY - strip.midY) < 1.5, "\(what): the content is on the strip's line: \(lastRect) beside \(strip)")
        // The Row's content ends at the trailing edge and starts clear of the strip.
        let children = (rowView as? WrappingRowView)?.arrangedSubviews.filter { !$0.isHidden } ?? []
        let first = try #require(children.first)
        #expect(abs(try harness.rect(last).maxX - bounds.maxX) < 1, "\(what): the content ends at the trailing edge")
        #expect(harness.rect(first).minX >= strip.maxX + SemanticTabsView.stripSpacing - 0.5, "\(what): clear of the strip: \(harness.rect(first)) after \(strip)")
        #expect((rowView as? WrappingRowView)?.lines.count == 1, "\(what): one line of content")
        // What follows the Row starts under the strip and under the Row.
        if let body {
            let next = try harness.rect(body)
            #expect(next.maxY <= min(strip.minY, row.minY) + 0.5, "\(what): the next child \(next) is under both")
        }
        #expect(LayoutFitTests.brokenRequiredConstraints(under: tabs).isEmpty, "\(what)")
    }

    /// The page of `pageID` starts under the strip, as it always did.
    static func expectUnder(_ harness: Harness, page pageID: NodeId, _ what: String) throws {
        let tabs = harness.tabsView
        let strip = harness.rect(tabs.strip)
        let bounds = tabs.convert(tabs.bounds, to: nil)
        let column = harness.rect(try harness.view(pageID))
        #expect(!tabs.firstRowSharesStripLine, "\(what): not shared")
        #expect(tabs.shownPageID == pageID, "\(what)")
        #expect(abs(strip.maxY - bounds.maxY) < 2, "\(what): the strip is at the Tabs' top: \(strip) in \(bounds)")
        #expect(abs(column.maxY - (strip.minY - SemanticTabsView.stripSpacing)) < 2.5, "\(what): the page \(column) starts under the strip \(strip)")
        for id in [Self.findRow, Self.disksRow, Self.networkRow] {
            if let row = harness.renderer.registry.view(for: id) as? WrappingRowView {
                #expect(row.leadingReserve == 0, "\(what): no Row keeps a reserve")
            }
        }
        #expect(LayoutFitTests.brokenRequiredConstraints(under: tabs).isEmpty, "\(what)")
    }

    // MARK: - The rule, and resizes

    /// What a click on a checkbox sends, without an event loop: the state flips, then its action.
    static func flip(_ toggle: NSButton) {
        toggle.state = toggle.state == .on ? .off : .on
        _ = toggle.sendAction(toggle.action, to: toggle.target)
    }

    @Test
    func aTrailingFirstRowSharesTheStripsLineWhileBothFitAndGoesUnderItWhenTheyDoNot() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "mounted wide")
        // The width the two need side by side, from their own natural widths.
        let tabs = harness.tabsView
        let row = try #require(try harness.view(Self.findRow) as? WrappingRowView)
        let needed = ceil(tabs.strip.fittingSize.width) + SemanticTabsView.stripSpacing + row.singleLineNaturalWidth
        try #require(needed > 330 && needed < 860, "the fixture's threshold is inside the tested widths: \(needed)")
        // Narrower than that: under the strip, as before. Wider: on its line again. Both ways, twice.
        for round in 0..<2 {
            harness.layout(width: (needed - 12).rounded())
            try Self.expectUnder(harness, page: Self.processes, "narrow, round \(round)")
            let narrowRow = try harness.rect(Self.findRow)
            #expect(narrowRow.maxY <= harness.rect(tabs.strip).minY, "the Row is under the strip: \(narrowRow)")
            #expect(abs(try harness.rect(Self.filters).maxX - narrowRow.maxX) < 1, "and still ends at the trailing edge")
            harness.layout(width: (needed + 12).rounded())
            try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "just wide enough, round \(round)")
            harness.layout(width: 1280)
            try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "wide, round \(round)")
        }
        // Sharing the line gives the page the strip's height back.
        let shared = try harness.rect(Self.processesBody).maxY
        harness.layout(width: (needed - 12).rounded())
        let under = try harness.rect(Self.processesBody).maxY
        #expect(under < shared - 10, "under the strip the page's content starts lower: \(under) against \(shared)")
    }

    /// A Row its Column stretches (nothing else in the page can take the spare height) keeps its
    /// line at the top, beside the strip, and the strip stays at the Tabs' top.
    @Test
    func aStretchedRowKeepsItsLineBesideTheStrip() throws {
        let harness = try Harness(Self.tree(spare: false))
        defer { harness.window.close() }
        let tabs = harness.tabsView
        let strip = harness.rect(tabs.strip)
        let row = try harness.rect(Self.findRow)
        try #require(row.height > strip.height * 3, "the fixture stretches the Row: \(row)")
        #expect(tabs.firstRowSharesStripLine)
        #expect(abs(strip.maxY - tabs.convert(tabs.bounds, to: nil).maxY) < 0.5, "the strip is at the Tabs' top: \(strip)")
        for id in [Self.find, Self.previous, Self.filters] {
            let control = try harness.rect(id)
            #expect(abs(control.midY - strip.midY) < 1.5, "\(id) is on the strip's line: \(control) beside \(strip)")
        }
        // Under the strip again, the Row is centred in its height as any stretched Row is.
        try harness.commit([.clearProperty(id: Self.findRow, property: .horizontalAlignment)])
        #expect(!tabs.firstRowSharesStripLine)
        #expect(abs(try harness.rect(Self.filters).midY - harness.rect(Self.findRow).midY) < 1.5)
    }

    /// A page with padding: its Row starts at the inset, and the strip comes down to its line.
    @Test
    func aPaddedPagesRowAndTheStripAreStillOneLine() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        let tabs = harness.tabsView
        try harness.commit([.setProperty(id: Self.processes, property: .paddingRole, value: .enumToken(.paddingRoleRelaxed))])
        let inset = try #require(try harness.view(Self.processes) as? NSStackView).edgeInsets
        try #require(inset.top > 4 && inset.left > 4)
        #expect(tabs.firstRowSharesStripLine)
        let strip = harness.rect(tabs.strip)
        let bounds = tabs.convert(tabs.bounds, to: nil)
        let row = try harness.rect(Self.findRow)
        #expect(abs(strip.maxY - (bounds.maxY - inset.top)) < 0.5, "the strip is down by the page's inset: \(strip)")
        #expect(abs(row.maxY - strip.maxY) < 0.5 && abs(row.minX - (bounds.minX + inset.left)) < 0.5, "the Row starts at the inset: \(row)")
        let toggle = try harness.rect(Self.filters)
        #expect(abs(toggle.midY - strip.midY) < 1.5 && abs(toggle.maxX - (bounds.maxX - inset.right)) < 1)
        #expect(try harness.rect(Self.find).minX >= strip.maxX + SemanticTabsView.stripSpacing - 0.5)
        // Under the strip the strip is at the top again.
        try harness.commit([.clearProperty(id: Self.findRow, property: .horizontalAlignment)])
        #expect(abs(harness.rect(tabs.strip).maxY - bounds.maxY) < 0.5)
        try harness.commit([.clearProperty(id: Self.processes, property: .paddingRole)])
        try Self.expectUnder(harness, page: Self.processes, "no padding, no alignment")
    }

    // MARK: - Hit testing and keyboard order

    @Test
    func theStripTakesAClickOnASegmentAndTheRowsControlsTakeTheirs() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        let tabs = harness.tabsView
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "mounted")
        // The Row really lies under the strip: its frame holds every segment's click point.
        let rowView = try harness.view(Self.findRow)
        let rowFrame = rowView.convert(rowView.bounds, to: nil)
        for segment in 0..<3 {
            let point = harness.segmentPoint(segment)
            #expect(rowFrame.contains(point), "segment \(segment) at \(point) is over the Row \(rowFrame)")
            let hit = try #require(try harness.hit(point))
            #expect(hit === tabs.strip || hit.isDescendant(of: tabs.strip), "segment \(segment): the click lands on \(hit)")
        }
        // Although the strip comes before the pages, for Tab to visit it first (PX-073-G12).
        #expect(tabs.subviews.first === tabs.strip)
        // Each control of the Row takes a click on itself.
        for id in [Self.find, Self.previous, Self.filters] {
            let control = try harness.view(id)
            let hit = try #require(try harness.hit(try harness.centre(id)))
            #expect(hit === control || hit.isDescendant(of: control), "\(id): the click lands on \(hit)")
        }
        // And its action fires.
        let toggle = try #require(try harness.view(Self.filters) as? NSButton)
        Self.flip(toggle)
        #expect(harness.interactions == [.valueChanged(nodeID: Self.filters, value: .bool(true))])

        // A child that takes spare width (a field with no maximum) grows up to the strip, never
        // under it: the Row keeps the strip's width clear.
        try harness.commit([.clearProperty(id: Self.find, property: .maximumSize)])
        let strip = harness.rect(tabs.strip)
        let field = try harness.rect(Self.find)
        #expect(tabs.firstRowSharesStripLine && field.width > 260, "the field took the spare width: \(field)")
        #expect(field.minX >= strip.maxX + SemanticTabsView.stripSpacing - 0.5, "and stops clear of the strip \(strip): \(field)")
        #expect(rowView.frame.minX == 0 && (rowView as? WrappingRowView)?.leadingReserve ?? 0 > strip.width)
        for segment in 0..<3 {
            let hit = try #require(try harness.hit(harness.segmentPoint(segment)))
            #expect(hit === tabs.strip || hit.isDescendant(of: tabs.strip), "segment \(segment) with a grown field: \(hit)")
        }
    }

    @Test
    func theKeyViewLoopVisitsTheStripThenTheRowThenTheRestOfThePage() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "mounted")
        harness.window.recalculateKeyViewLoop()
        let strip = harness.tabsView.strip
        let find = try harness.view(Self.find)
        let after = try harness.view(Self.afterField)
        // From the Tabs forward: the strip, then the Row's field, then the field under it.
        var order: [String] = []
        var current: NSView? = harness.tabsView
        var seen = Set<ObjectIdentifier>()
        while let view = current, seen.insert(ObjectIdentifier(view)).inserted {
            if view === strip { order.append("strip") }
            if view === find { order.append("find") }
            if view === after { order.append("after") }
            current = view.nextKeyView
        }
        #expect(order == ["strip", "find", "after"], "key-view order from the Tabs: \(order)")
    }

    // MARK: - Page switches

    @Test
    func eachPageIsDecidedByItsOwnFirstChild() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        let tabs = harness.tabsView
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "Processes")
        // The server's selection, committed.
        try harness.commit([.setProperty(id: Self.tabs, property: .value, value: .itemID(tabsPageItemID(Self.disks)))])
        try Self.expectShared(harness, page: Self.disks, row: Self.disksRow, last: Self.disksSummary, body: Self.disksBody, "Disks, by a committed value")
        let left = try #require(try harness.view(Self.findRow) as? WrappingRowView)
        #expect(left.leadingReserve == 0, "the Row that left the line keeps no reserve")
        // A page whose first child is a Text starts under the strip, although a trailing Row follows.
        tabs.setSelectedPage(Self.network)
        harness.settle()
        try Self.expectUnder(harness, page: Self.network, "Network: a Text first")
        tabs.setSelectedPage(Self.processes)
        harness.settle()
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "Processes again")
        // The user's own choice of a tab: the strip's action.
        tabs.strip.selectedSegment = 1
        _ = tabs.strip.sendAction(tabs.strip.action, to: tabs.strip.target)
        harness.settle()
        #expect(harness.interactions == [.selectionChanged(nodeID: Self.tabs, itemID: tabsPageItemID(Self.disks))])
        try Self.expectShared(harness, page: Self.disks, row: Self.disksRow, last: Self.disksSummary, body: Self.disksBody, "Disks, by the user's choice")
    }

    /// PX-073-G15 item 18: right after a page switch the shown page's first Row takes its click.
    @Test(arguments: [false, true])
    func rightAfterAPageSwitchAClickReachesTheShownPagesRowAndTheStrip(committed: Bool) throws {
        let harness = try Harness()
        defer { harness.window.close() }
        let tabs = harness.tabsView
        func show(_ page: NodeId) throws {
            if committed {
                // `commit` makes the one layout pass too.
                try harness.commit([.setProperty(id: Self.tabs, property: .value, value: .itemID(tabsPageItemID(page)))])
            } else {
                tabs.setSelectedPage(page)
                harness.settle()
            }
        }
        let processesToggle = try harness.centre(Self.filters)
        try show(Self.disks)
        // The hidden page's Row takes no click, on its control or anywhere on the strip's line.
        let toggle = try #require(try harness.view(Self.filters) as? NSButton)
        let overHidden = try harness.hit(processesToggle)
        let hiddenRow = try harness.view(Self.findRow)
        #expect(overHidden !== toggle && overHidden?.isDescendant(of: hiddenRow) != true, "a hidden page's Row is not hit: \(String(describing: overHidden))")
        let processesPage = try #require(try harness.view(Self.processes).superview)
        #expect(processesPage.isHidden)
        for segment in 0..<3 {
            let hit = try #require(try harness.hit(harness.segmentPoint(segment)))
            #expect(hit === tabs.strip || hit.isDescendant(of: tabs.strip), "Disks shown, segment \(segment): \(hit)")
        }
        // Back: one layout pass, then the click.
        try show(Self.processes)
        #expect(!processesPage.isHidden)
        let point = try harness.centre(Self.filters)
        let hit = try #require(try harness.hit(point))
        #expect(hit === toggle || hit.isDescendant(of: toggle), "the Row's Toggle takes the click at \(point): \(hit)")
        #expect(abs(point.y - harness.segmentPoint(0).y) < 6, "it is on the strip's line")
        Self.flip(toggle)
        #expect(harness.interactions.last == .valueChanged(nodeID: Self.filters, value: .bool(true)), "and its action fires")
        for segment in 0..<3 {
            let hit = try #require(try harness.hit(harness.segmentPoint(segment)))
            #expect(hit === tabs.strip || hit.isDescendant(of: tabs.strip), "Processes shown, segment \(segment): \(hit)")
        }
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "after the switch back")
    }

    // MARK: - Collapse and in-place changes

    @Test
    func aCollapsedRowIsNotAFirstShownChild() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        try harness.commit([.setProperty(id: Self.findRow, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        try Self.expectUnder(harness, page: Self.processes, "the Row collapsed: a Text is the first shown child")
        try harness.commit([.clearProperty(id: Self.findRow, property: .visibility)])
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "shown again")
        // `hidden` keeps the Row's space, and so its place on the line.
        try harness.commit([.setProperty(id: Self.findRow, property: .visibility, value: .enumToken(.visibilityHidden))])
        #expect(harness.tabsView.firstRowSharesStripLine)
        try harness.commit([.clearProperty(id: Self.findRow, property: .visibility)])

        // The other way round: with the Text before it collapsed, a trailing Row is first shown.
        harness.tabsView.setSelectedPage(Self.network)
        harness.settle()
        try Self.expectUnder(harness, page: Self.network, "a Text first")
        try harness.commit([.setProperty(id: Self.networkLead, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        try Self.expectShared(harness, page: Self.network, row: Self.networkRow, last: Self.networkSummary, body: nil, "the Text collapsed")
        try harness.commit([.clearProperty(id: Self.networkLead, property: .visibility)])
        try Self.expectUnder(harness, page: Self.network, "the Text shown again")
    }

    @Test
    func itFollowsInPlaceChangesOfTheRow() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        let tabs = harness.tabsView
        func expectShared(_ what: String) throws {
            try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, what)
        }
        try expectShared("mounted")
        // Its alignment cleared, set to something else, and set to trailing again.
        try harness.commit([.clearProperty(id: Self.findRow, property: .horizontalAlignment)])
        try Self.expectUnder(harness, page: Self.processes, "alignment cleared")
        try harness.commit([.setProperty(id: Self.findRow, property: .horizontalAlignment, value: .enumToken(.horizontalAlignmentLeading))])
        try Self.expectUnder(harness, page: Self.processes, "leading")
        try harness.commit([.setProperty(id: Self.findRow, property: .horizontalAlignment, value: .enumToken(.horizontalAlignmentTrailing))])
        try expectShared("trailing again")

        // Its content grows past what fits beside the strip, and shrinks again.
        let wide = NodeId(69)
        try harness.commit([.createNode(id: wide, nodeType: .text, parentID: Self.findRow, childIndex: 0, properties: [
            (.text, .string(String(repeating: "showing 133 of 133 processes ", count: 4))),
            (.shrink, .float64(0)),
        ])])
        try Self.expectUnder(harness, page: Self.processes, "content too wide")
        try harness.commit([.setProperty(id: wide, property: .text, value: .string("133"))])
        try expectShared("a short text")
        try harness.commit([.setProperty(id: wide, property: .text, value: .string(String(repeating: "showing 133 of 133 processes ", count: 4)))])
        try Self.expectUnder(harness, page: Self.processes, "a long text again")
        try harness.commit([.deleteNode(id: wide)])
        try expectShared("the wide child deleted")

        // The Row deleted: the page's next child is first. Created again at the front: shared.
        let strip = tabs.strip
        try harness.commit([.deleteNode(id: Self.findRow)])
        try Self.expectUnder(harness, page: Self.processes, "the Row deleted")
        #expect(tabs.strip === strip)
        // (A deleted node's id is never used again, §6.2: the new Row has ids of its own.)
        let (newRow, newFind, newToggle) = (NodeId(80), NodeId(81), NodeId(83))
        func expectNewShared(_ what: String) throws {
            try Self.expectShared(harness, page: Self.processes, row: newRow, last: newToggle, body: Self.processesBody, what)
        }
        try harness.commit([
            .createNode(id: newRow, nodeType: .row, parentID: Self.processes, childIndex: 0, properties: [Self.trailing]),
            .createNode(id: newFind, nodeType: .textInput, parentID: newRow, properties: [
                (.label, .string("Find")), (.maximumSize, .size(Size(width: 200, height: 10_000))),
            ]),
            .createNode(id: newToggle, nodeType: .toggle, parentID: newRow, properties: [(.label, .string("Filters"))]),
        ])
        try expectNewShared("a Row created at the front")
        // Moved behind the Text: no longer first. And back.
        try harness.commit([.reorderChildren(parentID: Self.processes, newOrder: [Self.processesBody, newRow, Self.afterField, NodeId(90)])])
        try Self.expectUnder(harness, page: Self.processes, "the Row moved to second place")
        let moved = try #require(try harness.view(newRow) as? WrappingRowView)
        #expect(moved.leadingReserve == 0)
        try harness.commit([.reorderChildren(parentID: Self.processes, newOrder: [newRow, Self.processesBody, Self.afterField, NodeId(90)])])
        try expectNewShared("the Row first again")
        // A tab's title grown so that the strip leaves too little room.
        try harness.commit([.setProperty(id: Self.network, property: .label, value: .string(String(repeating: "Network interfaces ", count: 5)))])
        try Self.expectUnder(harness, page: Self.processes, "a wide strip")
        try harness.commit([.setProperty(id: Self.network, property: .label, value: .string("Network"))])
        try expectNewShared("the strip narrow again")
    }

    // MARK: - A Row's own alignment

    @Test
    func aRowsOwnHorizontalAlignmentWinsOverItsColumns() throws {
        let (column, row, first, last) = (NodeId(4), NodeId(6), NodeId(7), NodeId(8))
        func mounted(column columnAlignment: EnumToken, row rowAlignment: EnumToken?) throws -> Harness {
            var rowProperties: [(PropertyRef, Value)] = []
            if let rowAlignment { rowProperties.append((.horizontalAlignment, .enumToken(rowAlignment))) }
            return try Harness([
                .createNode(id: Self.surface, nodeType: .surface, properties: [(.paddingRole, .enumToken(.paddingRoleNone))]),
                Self.node(column, .column, Self.surface, [(.horizontalAlignment, .enumToken(columnAlignment))]),
                Self.node(row, .row, column, rowProperties),
                LayoutFitTests.button(first, row, "First"),
                LayoutFitTests.button(last, row, "Last"),
                // Something wide, so the Column, and the Row with it, is wider than the Row's content.
                LayoutFitTests.node(NodeId(9), .spacer, column, [(.minimumSize, .size(Size(width: 640, height: 4)))]),
            ], width: 700)
        }
        func edges(_ harness: Harness) throws -> (leading: CGFloat, trailing: CGFloat, width: CGFloat) {
            let rowRect = try harness.rect(row)
            return (try harness.rect(first).minX - rowRect.minX, rowRect.maxX - (try harness.rect(last).maxX), rowRect.width)
        }
        // Its own `trailing` in a leading Column, and its own `leading` in a trailing Column.
        let trailing = try mounted(column: .horizontalAlignmentLeading, row: .horizontalAlignmentTrailing)
        defer { trailing.window.close() }
        var gap = try edges(trailing)
        try #require(gap.width > 600, "the Row is wider than its content: \(gap)")
        #expect(abs(gap.trailing) < 1 && gap.leading > 100, "own trailing: \(gap)")
        let leading = try mounted(column: .horizontalAlignmentTrailing, row: .horizontalAlignmentLeading)
        defer { leading.window.close() }
        gap = try edges(leading)
        #expect(abs(gap.leading) < 1 && gap.trailing > 100, "own leading: \(gap)")
        // Without its own, and with `fill`, the Column's applies; in place.
        try leading.commit([.clearProperty(id: row, property: .horizontalAlignment)])
        gap = try edges(leading)
        #expect(abs(gap.trailing) < 1 && gap.leading > 100, "cleared: the Column's trailing: \(gap)")
        try leading.commit([.setProperty(id: row, property: .horizontalAlignment, value: .enumToken(.horizontalAlignmentCenter))])
        gap = try edges(leading)
        #expect(abs(gap.leading - gap.trailing) < 2 && gap.leading > 100, "own center: \(gap)")
        try leading.commit([.setProperty(id: row, property: .horizontalAlignment, value: .enumToken(.horizontalAlignmentFill))])
        gap = try edges(leading)
        #expect(abs(gap.trailing) < 1, "`fill` says nothing about a line's content: the Column's trailing: \(gap)")
    }

    /// A page, or a first Row, that is a card paints its whole width: it stands under the strip,
    /// which it would hide. In place too, both ways.
    @Test
    func aPageThatPaintsStandsUnderTheStrip() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        try harness.commit([.setProperty(id: Self.findRow, property: .label, value: .string("Find"))])
        for painted in [Self.processes, Self.findRow] {
            try harness.commit([.setProperty(id: painted, property: .role, value: .enumToken(.importanceEmphasized))])
            let background = try #require(try harness.view(painted).subviews.first { $0 is CardBackgroundView })
            #expect(!harness.tabsView.firstRowSharesStripLine, "#\(painted.value)")
            let strip = harness.rect(harness.tabsView.strip)
            #expect(!harness.rect(background).insetBy(dx: 0.5, dy: 0.5).intersects(strip), "#\(painted.value): the strip is drawn on nothing")
            try harness.commit([.clearProperty(id: painted, property: .role)])
            #expect(harness.tabsView.firstRowSharesStripLine, "#\(painted.value), plain again")
        }
    }

    /// A first Row that shows no child has no line beside the strip: the page starts under the
    /// strip, so what follows the Row is clear of it.
    @Test
    func aFirstRowWithNothingToShowDoesNotShareTheStripsLine() throws {
        let harness = try Harness()
        defer { harness.window.close() }
        let children = [Self.find, Self.previous, Self.filters]
        func expectClear(_ what: String) throws {
            try Self.expectUnder(harness, page: Self.processes, what)
            let strip = harness.rect(harness.tabsView.strip), body = try harness.rect(Self.processesBody)
            #expect(body.maxY <= strip.minY + 0.5, "\(what): \(body) under \(strip)")
        }
        try harness.commit(children.map { .setProperty(id: $0, property: .visibility, value: .enumToken(.visibilityCollapsed)) })
        try expectClear("every child collapsed")
        try harness.commit([.clearProperty(id: Self.filters, property: .visibility)])
        try Self.expectShared(harness, page: Self.processes, row: Self.findRow, last: Self.filters, body: Self.processesBody, "one child shown again")
        try harness.commit(children.map { .deleteNode(id: $0) })
        try expectClear("no child left")
    }
}
