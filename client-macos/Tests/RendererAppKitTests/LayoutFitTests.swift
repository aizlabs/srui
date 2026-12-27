//
// LayoutFitTests.swift
// RendererAppKitTests
//
// PX-070-G04 (§10, §12.2, §22.4, §23): a dashboard-shaped tree (a stacked Split of two Scroll
// panes, control rows, status lines, a grid of growing panels, a table and an inspector) fits a
// real window at 760 x 560 and at 1728 x 1084: no pane overlaps another and nothing draws past
// its pane, a long status line and a control row wrap at the pane's width, the list pane's width
// does not follow its status text, the panel grid widens with the window, and the inspector is
// reached by scrolling at the default divider. Every tree is mounted through LayoutRenderer into
// a Surface window; nothing here is srtop-specific and nothing is sent.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(1)))
@MainActor
struct LayoutFitTests {
    typealias Harness = SplitRenderingTests.Harness

    static let sizes = [NSSize(width: 760, height: 560), NSSize(width: 1728, height: 1084)]

    static let column = NodeId(5)
    static let panelPane = NodeId(10)
    static let panels = NodeId(11)
    static let samplingRow = NodeId(12)
    static let meterControls = NodeId(13)
    static let panelGroup = NodeId(14)
    static let panelColumns = (0..<4).map { NodeId(150 + UInt64($0)) }
    static let listPane = NodeId(20)
    static let listColumn = NodeId(21)
    static let filterRow = NodeId(22)
    static let filterStatus = NodeId(221)
    static let chooserRow = NodeId(23)
    static let chooserButtons = (0..<13).map { NodeId(230 + UInt64($0)) }
    static let table = NodeId(24)
    static let inspector = NodeId(25)
    static let historyLine = NodeId(251)
    static let inspectorEnd = NodeId(252)

    static let longStatus = "Filter: none · showing all 133 processes of 133 collected · "
        + String(repeating: "a status line longer than any pane wraps at the pane's width ", count: 12)
    static let shortStatus = "Filter: none"

    static func node(_ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []) -> SemanticModel.Operation {
        .createNode(id: id, nodeType: type, parentID: parent, properties: properties)
    }

    static func text(_ id: NodeId, _ parent: NodeId, _ text: String) -> SemanticModel.Operation {
        node(id, .text, parent, [(.text, .string(text))])
    }

    static func button(_ id: NodeId, _ parent: NodeId, _ label: String) -> SemanticModel.Operation {
        node(id, .button, parent, [(.label, .string(label))])
    }

    static let fill: (PropertyRef, Value) = (.horizontalAlignment, .enumToken(.horizontalAlignmentFill))
    static let normalSpacing: (PropertyRef, Value) = (.spacingRole, .enumToken(.spacingRoleNormal))

    /// The dashboard's shape, built from standard nodes only.
    /// With `chooser` false the list pane holds no row and no line wider than the pane (no column
    /// chooser, a short history line), so nothing but the renderer's own rule sets the list's width.
    static func dashboard(status: String = longStatus, chooser: Bool = true) -> [SemanticModel.Operation] {
        var ops: [SemanticModel.Operation] = [
            .createNode(id: SplitRenderingTests.surfaceID, nodeType: .surface),
            node(column, .column, SplitRenderingTests.surfaceID, [
                fill, normalSpacing, (.paddingRole, .enumToken(.paddingRoleNormal)), (.grow, .float64(1)),
            ]),
            text(NodeId(6), column, "Process Explorer"),
            node(SplitRenderingTests.splitID, .split, column, [
                (.splitAxis, .enumToken(.splitAxisStacked)), (.label, .string("Host activity and processes")),
                (.grow, .float64(1)),
            ]),
            // The panel pane.
            node(panelPane, .scroll, SplitRenderingTests.splitID),
            node(panels, .column, panelPane, [normalSpacing]),
            node(samplingRow, .row, panels, [normalSpacing]),
            button(NodeId(120), samplingRow, "Pause view"),
            button(NodeId(121), samplingRow, "Refresh now"),
            node(NodeId(122), .textInput, samplingRow, [(.label, .string("Interval"))]),
            button(NodeId(123), samplingRow, "Apply interval"),
            text(NodeId(124), samplingRow, "Live · sampling every 1 s · " + String(repeating: "the view follows the host ", count: 4)),
            node(meterControls, .row, panels, [normalSpacing]),
        ]
        for (index, name) in ["CPU", "Memory", "Swap"].enumerated() {
            for (offset, verb) in ["Hide", "Move earlier", "Move later", "Show as text"].enumerated() {
                ops.append(button(NodeId(130 + UInt64(index * 4 + offset)), meterControls, "\(verb) \(name) meter"))
            }
        }
        ops.append(node(panelGroup, .row, panels, [normalSpacing]))
        for (index, id) in panelColumns.enumerated() {
            ops += [
                node(id, .column, panelGroup, [(.grow, .float64(1)), (.minimumSize, .size(Size(width: 440, height: 0)))]),
                text(NodeId(160 + UInt64(index)), id, "Panel \(index)"),
                button(NodeId(170 + UInt64(index)), id, "Expand panel \(index)"),
            ]
        }
        // The process pane.
        ops += [
            node(listPane, .scroll, SplitRenderingTests.splitID, [
                (.grow, .float64(1)), (.minimumSize, .size(Size(width: 0, height: 160))),
            ]),
            node(listColumn, .column, listPane, [fill, normalSpacing]),
            node(filterRow, .row, listColumn, [normalSpacing]),
            node(NodeId(220), .textInput, filterRow, [(.label, .string("Filter"))]),
            text(filterStatus, filterRow, status),
            node(chooserRow, .row, listColumn, [normalSpacing]),
        ]
        let verbs = ["Hide", "Move left", "Move right"]
        for (index, id) in chooserButtons.enumerated() where chooser {
            let label = index == 12 ? "Restore default columns" : "\(verbs[index % 3]) \(["PID", "Name", "Resident", "CPU"][index / 3]) column"
            ops.append(button(id, chooserRow, label))
        }
        ops += [
            node(table, .table, listColumn, [(.minimumSize, .size(Size(width: 0, height: 280)))]),
            node(inspector, .column, listColumn, [(.label, .string("Inspector"))]),
            text(NodeId(250), inspector, "Selected process: PID 4102 · worker"),
            text(historyLine, inspector, "Process history: recorded since 2026-12-27 07:34:53 UTC; no gaps"
                + (chooser ? " · " + String(repeating: "the history line names what was recorded ", count: 5) : "")),
            text(inspectorEnd, inspector, "End of the inspector"),
        ]
        return ops
    }

    static func view(_ h: Harness, _ id: NodeId) throws -> NSView {
        try #require(h.renderer.registry.view(for: id), "#\(id.value) is mounted")
    }

    static func rect(_ view: NSView) -> NSRect { SplitRenderingTests.windowRect(view) }

    static func paneRect(_ h: Harness, _ id: NodeId) throws -> NSRect {
        let pane = try #require(h.paneView(id))
        return pane.convert(pane.bounds, to: nil)
    }

    /// Every mounted node's view under `pane` (a table's own rows are the table's).
    static func descendants(_ h: Harness, of pane: NodeId) -> [(NodeId, NSView)] {
        h.renderer.registry.allHandles.compactMap { handle in
            guard handle.nodeID != pane, !handle.view.isHiddenOrHasHiddenAncestor else { return nil }
            var id: NodeId? = handle.parentID
            while let current = id {
                if current == pane { return (handle.nodeID, handle.view) }
                id = h.renderer.registry.handle(for: current)?.parentID
            }
            return nil
        }
    }

    // MARK: - No overlap, nothing outside its pane

    @Test
    func panesDoNotOverlapAndNothingDrawsOutsideItsPane() throws {
        let h = try Harness(Self.dashboard())
        defer { h.tearDown() }
        for size in Self.sizes {
            h.place(size: size)
            let when = "window \(size)"
            #expect(h.window.contentView?.bounds.size == size, "\(when): the window has the size asked for")
            let split = h.split.convert(h.split.bounds, to: nil)
            let panes = try [Self.panelPane, Self.listPane].map { try Self.paneRect(h, $0) }
            #expect(panes[0].intersection(panes[1]).height < 0.5, "\(when): panes \(panes) overlap")
            for (id, paneRect) in zip([Self.panelPane, Self.listPane], panes) {
                let pane = try #require(h.paneView(id))
                #expect(split.insetBy(dx: -0.5, dy: -0.5).contains(paneRect), "\(when): pane #\(id.value) \(paneRect) leaves the split \(split)")
                // The pane masks what it holds, layers included (a nested scroll view's).
                #expect(pane.clipsToBounds && pane.layer?.masksToBounds == true, "\(when): pane #\(id.value) masks its bounds")
                // Its Scroll fills it and stays inside it, so its document scrolls to its end.
                let scroll = Self.rect(try Self.view(h, id))
                #expect(paneRect.insetBy(dx: -0.5, dy: -0.5).contains(scroll), "\(when): #\(id.value) \(scroll) inside its pane \(paneRect)")
                // No node's view reaches past its pane sideways: nothing is cut at the right edge.
                for (child, view) in Self.descendants(h, of: id) {
                    let r = Self.rect(view)
                    #expect(r.minX >= paneRect.minX - 0.5 && r.maxX <= paneRect.maxX + 0.5,
                            "\(when): #\(child.value) \(type(of: view)) \(r) reaches past its pane \(paneRect)")
                }
            }
        }
        #expect(h.sent == 0)
    }

    // MARK: - Wrapping

    @Test
    func aLongStatusLineWrapsWithinItsPane() throws {
        let h = try Harness(Self.dashboard())
        defer { h.tearDown() }
        let status = try #require(try Self.view(h, Self.filterStatus) as? NSTextField)
        for size in Self.sizes {
            h.place(size: size)
            let when = "window \(size)"
            let paneRect = try Self.paneRect(h, Self.listPane)
            let r = Self.rect(status)
            #expect(r.width <= paneRect.width + 0.5, "\(when): the status \(r) is no wider than its pane \(paneRect)")
            SplitRenderingTests.expectWrapped(status, in: try #require(h.paneView(Self.listPane)), when)
            // It wraps beside its input, in the width the line leaves, not on a line of its own.
            let input = Self.rect(try Self.view(h, NodeId(220)))
            #expect(r.minX > input.maxX && r.maxY >= input.maxY - 0.5 && r.minY <= input.maxY,
                    "\(when): the status \(r) starts beside its input \(input)")
        }
    }

    @Test
    func aControlRowWrapsInsteadOfClipping() throws {
        let h = try Harness(Self.dashboard())
        defer { h.tearDown() }
        let row = try #require(try Self.view(h, Self.chooserRow) as? WrappingRowView)
        for size in Self.sizes {
            h.place(size: size)
            let when = "window \(size)"
            let paneRect = try Self.paneRect(h, Self.listPane)
            let buttons = try Self.chooserButtons.map { try #require(try Self.view(h, $0) as? NSButton) }
            let natural = buttons.map(\.fittingSize.width).reduce(0, +)
            #expect(natural > paneRect.width, "\(when): the row (\(natural) pt) needs more than one line in \(paneRect.width)")
            #expect(row.lines.count >= 2, "\(when): the row wrapped: \(row.lines.count) line(s)")
            var rows: Set<Int> = []
            for button in buttons {
                let r = Self.rect(button)
                #expect(r.minX >= paneRect.minX - 0.5 && r.maxX <= paneRect.maxX + 0.5, "\(when): \(button.title) \(r) inside \(paneRect)")
                #expect(abs(button.frame.width - button.fittingSize.width) < 1, "\(when): \(button.title) keeps its whole title")
                rows.insert(Int(r.minY.rounded()))
            }
            #expect(rows.count == row.lines.count, "\(when): one y per line: \(rows.sorted())")
            // The row is as tall as its lines: the next node starts below its last line.
            let next = Self.rect(try Self.view(h, Self.table))
            #expect(buttons.allSatisfy { Self.rect($0).minY >= next.maxY - 0.5 }, "\(when): no button overlaps the table below")
        }
    }

    // MARK: - Widths that follow the pane, not the text

    @Test(arguments: [true, false])
    func theListPaneWidthIsUnchangedWhenItsStatusShortens(chooser: Bool) throws {
        let h = try Harness(Self.dashboard(status: Self.shortStatus, chooser: chooser))
        defer { h.tearDown() }
        for size in Self.sizes {
            h.place(size: size)
            let when = "window \(size)"
            let scroll = try #require(try Self.view(h, Self.listPane) as? NSScrollView)
            let column = try Self.view(h, Self.listColumn)
            let before = (pane: try Self.paneRect(h, Self.listPane), column: Self.rect(column), document: scroll.documentView!.frame)
            for status in [Self.shortStatus, Self.longStatus] {
                _ = try h.commit([.setProperty(id: Self.filterStatus, property: .text, value: .string(status))])
                h.place(size: size)
                let column = try Self.view(h, Self.listColumn)
                let scroll = try #require(try Self.view(h, Self.listPane) as? NSScrollView)
                let pane = try Self.paneRect(h, Self.listPane), columnRect = Self.rect(column)
                #expect(abs(pane.width - before.pane.width) < 0.5, "\(when), status \(status.count) chars: pane \(pane) was \(before.pane)")
                #expect(abs(columnRect.width - before.column.width) < 0.5, "\(when), status \(status.count) chars: list \(columnRect) was \(before.column)")
                #expect(abs(scroll.documentView!.frame.width - before.document.width) < 0.5, "\(when): document \(scroll.documentView!.frame)")
                #expect(abs(columnRect.width - scroll.contentView.bounds.width) < 0.5,
                        "\(when): the list \(columnRect) takes the pane's visible width \(scroll.contentView.bounds.width)")
            }
        }
        #expect(h.sent == 0)
    }

    @Test
    func aPanelGridWidensWithTheWindow() throws {
        let h = try Harness(Self.dashboard())
        defer { h.tearDown() }
        var widths: [[CGFloat]] = []
        var perLine: [Int] = []
        for size in Self.sizes {
            h.place(size: size)
            let when = "window \(size)"
            let paneRect = try Self.paneRect(h, Self.panelPane)
            let columns = try Self.panelColumns.map { Self.rect(try Self.view(h, $0)) }
            widths.append(columns.map(\.width))
            for (index, r) in columns.enumerated() {
                #expect(r.width >= 440 - 0.5, "\(when): panel \(index) \(r) keeps its minimum")
                #expect(r.minX >= paneRect.minX - 0.5 && r.maxX <= paneRect.maxX + 0.5, "\(when): panel \(index) \(r) inside \(paneRect)")
            }
            // Each line of panels spans the pane: what a line leaves over goes to its panels.
            let lines = Dictionary(grouping: columns) { Int($0.minY.rounded()) }
            perLine.append(lines.values.map(\.count).max() ?? 0)
            for (_, line) in lines {
                let span = (line.map(\.maxX).max() ?? 0) - (line.map(\.minX).min() ?? 0)
                #expect(span >= paneRect.width - 40, "\(when): a line of panels spans \(span) of \(paneRect.width)")
            }
        }
        // Wider, the grid holds more panels per line, each wider than its minimum, and still
        // spans the pane (above): no panel stays at its minimum beside empty width.
        #expect(perLine[1] > perLine[0], "more panels per line in the wider window: \(perLine)")
        #expect(widths[1].allSatisfy { $0 > 440 + 50 }, "every panel widens past its minimum: \(widths[1])")
    }

    // MARK: - Spacing and padding of a wrapping row

    /// A committed `spacing_role` or `padding_role` reaches the gaps between a wrapping row's lines
    /// and its height even when no child moves sideways (one fixed-width child per line, so every
    /// child keeps its x and width): the line constraints are rebuilt, not kept from before.
    @Test
    func aSpacingOrPaddingChangeMovesTheLinesOfAWrappingRow() throws {
        let surface = NodeId(1), column = NodeId(2), row = NodeId(3)
        let children = (0..<3).map { NodeId(10 + UInt64($0)) }
        var store = SemanticStore()
        var ops: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface),
            Self.node(column, .column, surface, [Self.fill]),
            Self.node(row, .row, column, [(.spacingRole, .enumToken(.spacingRoleTight))]),
        ]
        for (index, id) in children.enumerated() {
            ops.append(Self.node(id, .button, row, [
                (.label, .string("Line \(index)")), (.minimumSize, .size(Size(width: 400, height: 0))),
            ]))
        }
        for op in ops { try op.apply(to: &store) }
        let renderer = LayoutRenderer()
        try renderer.mount(store: store)
        let window = try #require(renderer.registry.handle(for: surface)?.window)
        defer { window.close() }
        func layout() {
            window.setContentSize(NSSize(width: 760, height: 560))
            window.contentView?.layoutSubtreeIfNeeded()
            window.contentView?.layoutSubtreeIfNeeded()
        }
        func commit(_ property: PropertyRef, _ token: EnumToken) throws {
            var next = store
            let op = SemanticModel.Operation.setProperty(id: row, property: property, value: .enumToken(token))
            try op.apply(to: &next)
            _ = try renderer.apply(transaction: Transaction(baseRevision: store.revision, operations: [op]), newStore: next)
            store = next
            layout()
        }
        /// The gap between lines 0 and 1, the first line's inset from the row's top, and the height
        /// from the row's top to its last line's bottom (the column stretches the row itself).
        func measure() throws -> (gap: CGFloat, top: CGFloat, height: CGFloat, lines: Int) {
            let rowView = try #require(renderer.registry.view(for: row) as? WrappingRowView)
            let first = try #require(renderer.registry.view(for: children[0]))
            let second = try #require(renderer.registry.view(for: children[1]))
            let a = first.convert(first.bounds, to: rowView), b = second.convert(second.bounds, to: rowView)
            let last = try #require(renderer.registry.view(for: children[2]))
            let r = rowView.convert(rowView.bounds, to: nil), f = first.convert(first.bounds, to: nil)
            let l = last.convert(last.bounds, to: nil)
            return (abs(b.minY - a.maxY) < abs(a.minY - b.maxY) ? abs(b.minY - a.maxY) : abs(a.minY - b.maxY),
                    r.maxY - f.maxY, r.maxY - l.minY, rowView.lines.count)
        }
        layout()
        let tight = try measure()
        #expect(tight.lines == 3, "one child per line: \(tight)")
        #expect(abs(tight.gap - 4) < 0.5, "tight spacing: \(tight)")

        try commit(.spacingRole, .spacingRoleRelaxed)
        let relaxed = try measure()
        #expect(abs(relaxed.gap - 16) < 0.5, "relaxed spacing moves the lines apart: \(relaxed), was \(tight)")
        #expect(abs(relaxed.height - (tight.height + 2 * 12)) < 0.5, "the lines grow by the two wider gaps: \(relaxed), was \(tight)")

        try commit(.paddingRole, .paddingRoleRelaxed)
        let padded = try measure()
        #expect(abs(padded.top - 16) < 0.5, "the first line starts below the top inset: \(padded)")
        #expect(abs(padded.height - (relaxed.height + 16)) < 0.5, "the lines move down by the top inset: \(padded), was \(relaxed)")
        #expect(abs(padded.gap - 16) < 0.5, "the gaps keep the spacing: \(padded)")
    }

    // MARK: - Reach at the default divider

    @Test
    func theInspectorIsReachableByScrollingAtTheDefaultDivider() throws {
        let h = try Harness(Self.dashboard())
        defer { h.tearDown() }
        // Compact, full width, compact again (a zoom and back): each time at the default divider.
        for size in Self.sizes + [Self.sizes[0]] {
            h.place(size: size)
            let when = "window \(size)"
            let total = h.length(Self.panelPane) + h.length(Self.listPane)
            for pane in [Self.panelPane, Self.listPane] {
                #expect(h.length(pane) >= total * 0.3, "\(when): pane #\(pane.value) has a usable share: \(h.length(pane)) of \(total)")
            }
            for (paneID, targets) in [(Self.listPane, [Self.historyLine, Self.inspectorEnd]), (Self.panelPane, [Self.panelColumns[3]])] {
                let scroll = try #require(try Self.view(h, paneID) as? NSScrollView)
                let paneRect = try Self.paneRect(h, paneID)
                for target in targets {
                    let view = try Self.view(h, target)
                    view.scrollToVisible(view.bounds)
                    h.layout()
                    let visible = scroll.contentView.convert(scroll.contentView.bounds, to: nil).intersection(paneRect)
                    let r = Self.rect(view)
                    #expect(visible.insetBy(dx: -0.5, dy: -0.5).contains(r),
                            "\(when): #\(target.value) \(r) is shown in pane #\(paneID.value) \(visible) after scrolling")
                }
                scroll.contentView.scroll(to: .zero)
                scroll.reflectScrolledClipView(scroll.contentView)
            }
        }
        #expect(h.sent == 0)
    }
}
