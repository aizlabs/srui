//
// CommitRenderCostTests.swift
// RendererAppKitTests
//
// What rendering one commit costs, counted in work and not in time (§12.2, §23; PX-073-G18):
// every commit is reconciled on its own, and only what it changed is rebuilt, measured or drawn
// again. The random chains show that the work left out changes nothing: after every commit the
// views, the selection, the scroll position, the pending ranges, the focus and the accessibility
// notifications are those of a renderer whose tables and rows are all built again each time.
//

import AppKit
import Metrics
import SemanticModel
import Testing

@testable import Collections
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct CommitRenderCostTests {
    private typealias Op = SemanticModel.Operation

    private static let surface = NodeId(1), column = NodeId(2), row = NodeId(3), nested = NodeId(4)
    private static let texts = [NodeId(5), NodeId(6), NodeId(7), NodeId(8)]
    private static let toggle = NodeId(9), progress = NodeId(10), input = NodeId(11), table = NodeId(12)
    private static let button = NodeId(13)
    private static let model = ModelId(1)

    private static func item(_ id: UInt64, _ text: String) -> ModelItem {
        ModelItem(itemID: ItemId(id), value: .list([.string(text), .string("\(id)")]))
    }

    private static let base: [Op] = [
        .createModel(id: model, modelType: .table, itemCount: 300),
        .modelResetRange(id: model, startIndex: 0, items: (1...100).map { item($0, "row \($0)") }, totalCount: 300),
        .createNode(id: surface, nodeType: .surface),
        .createNode(id: column, nodeType: .column, parentID: surface),
        .createNode(id: row, nodeType: .row, parentID: column),
        .createNode(id: texts[0], nodeType: .text, parentID: row, properties: [(.text, .string("first"))]),
        .createNode(id: nested, nodeType: .column, parentID: row),
        .createNode(id: texts[1], nodeType: .text, parentID: nested, properties: [(.text, .string("second"))]),
        .createNode(id: texts[2], nodeType: .text, parentID: nested, properties: [(.text, .string("third"))]),
        .createNode(id: button, nodeType: .button, parentID: row, properties: [(.label, .string("Press"))]),
        .createNode(id: texts[3], nodeType: .text, parentID: column, properties: [(.text, .string("fourth"))]),
        .createNode(id: toggle, nodeType: .toggle, parentID: column, properties: [(.label, .string("t")), (.value, .bool(false))]),
        .createNode(id: progress, nodeType: .progress, parentID: column, properties: [(.value, .float64(0))]),
        .createNode(id: input, nodeType: .textInput, parentID: column, properties: [(.value, .string("in"))]),
        .createNode(id: table, nodeType: .table, parentID: column, properties: [
            (.columns, .list([.string("Name"), .string("Key")])), (.modelRef, .unsignedInt(model.value)),
            (.selectionMode, .enumToken(.selectionModeSingle)),
        ]),
    ]

    private func applier(_ operations: [Op] = Self.base, limits: StoreLimits = StoreLimits()) throws -> TransactionApplier {
        let applier = TransactionApplier(limits: limits)
        _ = try applier.applyDelivered(record: Transaction(baseRevision: .initial, operations: operations)).get()
        return applier
    }

    /// A renderer and what it told assistive technology and asked the server for.
    @MainActor
    private final class Shown {
        let renderer = AppKitRenderer()
        var notifications: [String] = []
        var requests: [CollectionRangeRequest] = []

        init(_ store: SemanticStore) throws {
            renderer.onCollectionRangeRequest = { [weak self] in self?.requests.append($0) }
            try renderer.attach(store: store)
            window.setFrame(NSRect(x: 0, y: 0, width: 520, height: 420), display: false)
            renderer.showWindows()
            try #require(adapter).postAccessibilityNotification = { [weak self] _, name in self?.notifications.append(name.rawValue) }
            window.layoutIfNeeded()
        }

        var window: NSWindow { renderer.registry.handle(for: surface)!.window! }
        var adapter: TableCollectionAdapter? { renderer.registry.handle(for: table)?.modelAdapter as? TableCollectionAdapter }
        var native: NSTableView { (renderer.registry.view(for: table) as! NSScrollView).documentView as! NSTableView }

        /// Every node's view, where it is, and what it shows.
        var views: [String] {
            renderer.registry.allHandles.filter { $0.nodeID != table }.map { handle in
                // A collapsed view has no place.
                let collapsed = handle.view.isHiddenOrHasHiddenAncestor
                var line = "\(handle.nodeID) \(collapsed ? "collapsed" : "\(handle.view.convert(handle.view.bounds, to: nil))")"
                if let button = handle.view as? NSButton {
                    line += " title=\(button.title) state=\(button.state.rawValue) enabled=\(button.isEnabled)"
                } else if let control = handle.view as? NSControl {
                    line += " string=\(control.stringValue)"
                } else if let indicator = handle.view as? NSProgressIndicator {
                    line += " value=\(indicator.doubleValue)"
                }
                return line
            }
        }

        /// The cells of every row AppKit holds views for.
        var cells: [String] {
            var found: [Int: [String]] = [:]
            native.enumerateAvailableRowViews { rowView, row in
                guard row >= 0 else { return }
                found[row] = (0..<rowView.numberOfColumns).map { (rowView.view(atColumn: $0) as? NSTextField)?.stringValue ?? "-" }
                    + [rowView.accessibilityLabel() ?? "-", "\(rowView.isAccessibilitySelected())"]
            }
            return found.sorted { $0.key < $1.key }.map { "\($0.key) \($0.value)" }
        }

        /// What the user may select, as the adapter and the native table each hold it.
        var mode: String {
            "mode \(String(describing: adapter?.selectionMode)) highlight \(native.selectionHighlightStyle.rawValue)"
                + " multiple \(native.allowsMultipleSelection) empty \(native.allowsEmptySelection)"
        }

        /// What depends on the commits before, not only on the state now.
        var history: [String] {
            let clip = native.enclosingScrollView!.contentView
            return ["columns \(native.tableColumns.map { "\($0.title) \($0.width)" })", "rows \(native.numberOfRows)",
                    "selected \(Array(native.selectedRowIndexes))", mode,
                    "scroll \(clip.bounds.origin)", "promoted \(String(describing: adapter?.promotedItemID))",
                    "waiting \(String(describing: adapter?.pendingPromotion))",
                    "focus \(renderer.layoutRenderer.focusedViews(in: renderer.registry.allHandles).map(\.nodeID))",
                    "notifications \(notifications)", "requests \(requests.map { "\($0.startIndex)+\($0.count)" })"]
        }

        /// Undoes what a commit left out: every realized row and every line is built again.
        func rebuild() {
            var rows = IndexSet()
            native.enumerateAvailableRowViews { _, row in if row >= 0 { rows.insert(row) } }
            native.reloadData(forRowIndexes: rows, columnIndexes: IndexSet(integersIn: 0..<native.numberOfColumns))
            for handle in renderer.registry.allHandles { (handle.view as? WrappingRowView)?.setNeedsArrange() }
        }
    }

    /// The places that held an item before a commit and hold none after it. Only an eviction
    /// does that to a model no item was inserted into or deleted from.
    private func evictedRows(by transaction: Transaction, _ before: SemanticStore, _ after: SemanticStore) -> IndexSet {
        let moved = transaction.operations.contains {
            switch $0 {
            case .modelInsert, .modelDelete: true
            default: false
            }
        }
        guard !moved, let old = before.getModel(Self.model), let new = after.getModel(Self.model) else { return [] }
        return IndexSet(old.iterCachedItems().map { Int($0.0) }.filter { new.getItemByIndex(UInt64($0)) == nil })
    }

    /// Some operations on the state the replica holds; the applier may refuse the commit.
    private func randomOperations(_ random: inout SeededGenerator, next: inout UInt64, store: SemanticStore) -> [Op] {
        let count = store.getModel(Self.model)?.itemCount ?? 0
        let held = store.getModel(Self.model)?.iterCachedItems() ?? []
        return (0..<Int.random(in: 1...4, using: &random)).map { _ in
            let word = String(repeating: "w", count: Int.random(in: 0...40, using: &random)) + "\(Int.random(in: 0..<100, using: &random))"
            let text = Self.texts.randomElement(using: &random)!
            let some = held.randomElement(using: &random)
            switch Int.random(in: 0..<17, using: &random) {
            case 0, 1: return .setProperty(id: text, property: .text, value: .string(word))
            case 2: return .setProperty(id: text, property: .text, value: store.getNode(text)?.getProperty(.text) ?? .string(""))
            case 3: return .setProperty(id: [text, Self.nested, Self.row].randomElement(using: &random)!, property: .visibility,
                                        value: .enumToken(Bool.random(using: &random) ? .visibilityVisible : .visibilityCollapsed))
            case 4: return .setProperty(id: Self.button, property: .label, value: .string(word))
            case 5: return .setProperty(id: Self.toggle, property: .value, value: .bool(Bool.random(using: &random)))
            case 6: return .setProperty(id: Self.progress, property: .value, value: .float64(Double.random(in: 0...1, using: &random)))
            case 7: return .setProperty(id: Self.input, property: .value, value: .string(word))
            case 8: return .setProperty(id: Self.table, property: .value, value: .itemID(some?.1.itemID ?? ItemId(9999)))
            case 9: return .clearProperty(id: Self.table, property: .value)
            case 10: return Bool.random(using: &random)
                ? .setProperty(id: Self.table, property: .keepVisible, value: .itemID(some?.1.itemID ?? ItemId(1)))
                : .clearProperty(id: Self.table, property: .keepVisible)
            case 11: return .setProperty(id: Self.table, property: .columns, value: .list(
                ["Name", "Key", "More"].shuffled(using: &random).prefix(Int.random(in: 1...3, using: &random)).map(Value.string)))
            case 12:
                // A distant page comes in, perhaps with items the replica held elsewhere.
                let start = UInt64.random(in: 0...max(1, count), using: &random)
                let items = (0..<min(40, count - min(count, start))).map { Self.item(5000 + start + $0, word) }
                return .modelResetRange(id: Self.model, startIndex: start, items: items, totalCount: count)
            case 13:
                return .modelDelete(id: Self.model, index: some?.0 ?? 0, count: 1, itemIds: [])
            case 14:
                next += 1
                return .modelInsert(id: Self.model, index: UInt64.random(in: 0...count, using: &random), items: [Self.item(next, word)])
            case 15: return .setProperty(id: Self.table, property: .selectionMode, value: .enumToken(
                [.selectionModeSingle, .selectionModeMultiple, .selectionModeNone].randomElement(using: &random)!))
            default:
                guard let some else { return .setProperty(id: text, property: .text, value: .string(word)) }
                return .modelUpdate(id: Self.model, index: nil, items: [Self.item(some.1.itemID.value, Bool.random(using: &random) ? word : "row")])
            }
        }
    }

    @Test("a chain of commits leaves what rebuilding every row and line after each leaves", arguments: 0..<20)
    func whatIsLeftOutChangesNothing(seed: Int) throws {
        var random = SeededGenerator(state: UInt64(seed) &* 7919 &+ 1)
        // Room for ten more items than the replica starts with, so a distant page evicts some.
        let applier = try applier(limits: StoreLimits(maxCachedItemsPerModel: 110))
        let live = try Shown(applier.store), rebuilt = try Shown(applier.store)
        // Pending ranges expire after two seconds: both by one clock, that no slow machine moves.
        var now: UInt64 = 0
        for shown in [live, rebuilt] { try #require(shown.adapter).clock = { now } }
        defer { for shown in [live, rebuilt] { shown.renderer.layoutRenderer.closeForTesting() } }
        // The user's own state: a selection, a scroll position and the focus.
        for shown in [live, rebuilt] {
            shown.native.selectRowIndexes([3], byExtendingSelection: false)
            shown.native.scrollRowToVisible(seed % 2 == 0 ? 0 : 60)
            shown.window.makeFirstResponder(seed % 3 == 0 ? shown.native : shown.renderer.registry.view(for: Self.input))
        }
        var committed = 0, next: UInt64 = 1000, evictedShown = 0
        for step in 0..<40 {
            now += 150_000_000
            let before = applier.store
            var operations = randomOperations(&random, next: &next, store: before)
            if step == 10 || step == 11, let count = before.getModel(Self.model)?.itemCount {
                // Every chain once loses the rows it shows: their own page comes, then one far away
                // that is as large.
                let shown = UInt64(live.native.rows(in: live.native.visibleRect).location)
                let start = step == 10 ? min(shown, count - 100) : shown < count / 2 ? count - 100 : 0
                operations = [.modelResetRange(
                    id: Self.model, startIndex: start,
                    items: (0..<100).map { Self.item(UInt64(step) * 1000 + $0, "page") }, totalCount: count)]
            }
            let transaction = Transaction(baseRevision: before.revision, operations: operations)
            guard case .success(let snapshot) = applier.applyDelivered(record: transaction) else { continue }
            committed += 1
            #expect(snapshot.revision == Revision(UInt64(committed) + 1), "a real chain of revisions")
            let gone = evictedRows(by: transaction, before, snapshot.store)
            live.native.enumerateAvailableRowViews { _, row in if row >= 0, gone.contains(row) { evictedShown += 1 } }
            // AppKit may lay out and draw after a commit, or only after several.
            let laysOut = Bool.random(using: &random)
            // As after a column moved: the whole of a table's update, every realized row in it.
            rebuilt.adapter?.cellsMoved = true
            for shown in [live, rebuilt] {
                try shown.renderer.apply(transaction: transaction, newStore: snapshot.store)
                if shown === rebuilt { shown.rebuild() }
                if laysOut { shown.window.layoutIfNeeded() }
            }
            guard laysOut else { continue }
            try #require(live.cells == rebuilt.cells, "cells at step \(step): \(transaction.operations)")
            try #require(live.views == rebuilt.views, "views at step \(step): \(transaction.operations)")
            try #require(live.history == rebuilt.history, "history at step \(step): \(transaction.operations)")
            try #require(live.adapter?.rangeTracker == rebuilt.adapter?.rangeTracker, "pending ranges at step \(step)")
        }
        #expect(committed > 20)
        #expect(evictedShown > 0, "a page that came in evicted an item of a shown row")

        // And what depends on the state alone is what a mount of that state shows.
        let fresh = try Shown(applier.store)
        defer { fresh.renderer.layoutRenderer.closeForTesting() }
        live.window.layoutIfNeeded()
        #expect(live.views == fresh.views)
        #expect(live.adapter?.materialisedRows == fresh.adapter?.materialisedRows)
        #expect(live.mode == fresh.mode)
    }

    // MARK: - Work counts

    /// Renders one commit and returns what it left.
    private func commit(_ applier: TransactionApplier, _ shown: Shown, _ operations: [Op]) throws {
        let transaction = Transaction(baseRevision: applier.store.revision, operations: operations)
        let snapshot = try applier.applyDelivered(record: transaction).get()
        try shown.renderer.apply(transaction: transaction, newStore: snapshot.store)
    }

    @Test("a commit to a model reloads the realized rows that read otherwise, and no other")
    func onlyChangedRowsAreReloaded() throws {
        let applier = try applier()
        let shown = try Shown(applier.store)
        defer { shown.renderer.layoutRenderer.closeForTesting() }
        let adapter = try #require(shown.adapter)
        try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [Self.item(2, "changed"), Self.item(3, "row 3")])])
        #expect(adapter.lastRowUpdate == .contentReload([1]), "item 3 says what it said")
        // A row nobody sees has no view to reload.
        try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [Self.item(90, "far down")])])
        #expect(adapter.lastRowUpdate == .none)
        // A column shows another declared one: every realized cell moves.
        try commit(applier, shown, [
            .setProperty(id: Self.table, property: .columns, value: .list([.string("Key"), .string("Name")])),
            .modelUpdate(id: Self.model, index: nil, items: [Self.item(2, "again")]),
        ])
        guard case .contentReload(let rows) = adapter.lastRowUpdate else {
            Issue.record("\(adapter.lastRowUpdate)")
            return
        }
        #expect(rows.count > 1 && rows.contains(0))
    }

    @Test("a row is reloaded for what its cells read, which is not always what its item equals")
    func rowsAreComparedByWhatTheyShow() throws {
        let applier = try applier()
        let shown = try Shown(applier.store)
        defer { shown.renderer.layoutRenderer.closeForTesting() }
        func item(_ value: Double) -> ModelItem { ModelItem(itemID: ItemId(1), value: .list([.string("rate"), .float64(value)])) }
        for (value, text) in [(-0.0, "-0.0"), (0.0, "0.0")] {
            try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [item(value)])])
            #expect(shown.adapter?.lastRowUpdate == .contentReload([0]))
            shown.window.layoutIfNeeded()
            let cell = shown.native.view(atColumn: 1, row: 0, makeIfNecessary: false) as? NSTextField
            #expect(cell?.stringValue == text)
            #expect(shown.native.rowView(atRow: 0, makeIfNecessary: false)?.accessibilityLabel() == "rate, \(text)")
        }
    }

    @Test("a value no cell shows, or an empty one where none was, reloads nothing")
    func whatNoColumnShowsIsNotReloaded() throws {
        let applier = try applier()
        let shown = try Shown(applier.store)
        defer { shown.renderer.layoutRenderer.closeForTesting() }
        func update(_ values: [Value]) throws -> TableRowUpdate? {
            try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [ModelItem(itemID: ItemId(1), value: .list(values))])])
            return shown.adapter?.lastRowUpdate
        }
        #expect(try update([.string("name")]) == .contentReload([0]))
        #expect(try update([.string("name"), .null]) == TableRowUpdate.none)
        #expect(try update([.string("name"), .null, .string("a third, of two columns")]) == TableRowUpdate.none)
        #expect(try update([.string("name"), .string("key")]) == .contentReload([0]))
        // The one column left shows the second value, in the first place.
        try commit(applier, shown, [.setProperty(id: Self.table, property: .columns, value: .list([.string("Key")]))])
        #expect(try update([.string("other"), .string("key")]) == .contentReload([0]))
        #expect(try update([.string("other"), .string("again")]) == TableRowUpdate.none)
    }

    @Test("a row whose item a distant page evicted says so")
    func anEvictedRowIsReloaded() throws {
        let applier = try applier(limits: StoreLimits(maxCachedItemsPerModel: 100))
        let shown = try Shown(applier.store)
        defer { shown.renderer.layoutRenderer.closeForTesting() }
        let cell = { shown.native.view(atColumn: 0, row: 0, makeIfNecessary: false) as? NSTextField }
        #expect(cell()?.stringValue == "row 1")
        try commit(applier, shown, [
            .modelResetRange(id: Self.model, startIndex: 200, items: (1...20).map { Self.item(5000 + $0, "far") }, totalCount: 300)])
        #expect(applier.store.getModel(Self.model)?.getItemByIndex(0) == nil)
        shown.window.layoutIfNeeded()
        #expect(cell()?.stringValue == CollectionCells.loadingPlaceholder)
    }

    @Test("a table without a row view is reloaded whole, and says so")
    func aFullReloadIsCounted() throws {
        let model = try #require(try applier().store.getModel(Self.model))
        let adapter = TableCollectionAdapter(nodeID: Self.table, model: model, modelID: Self.model)
        let native = NSTableView()
        native.addTableColumn(NSTableColumn(identifier: TableCollectionAdapter.primaryColumnIdentifier))
        native.dataSource = adapter
        native.delegate = adapter
        // On a page of a Tabs that is not shown.
        native.isHidden = true
        adapter.update(model: model, modelID: Self.model, tableView: native)
        #expect(adapter.lastRowUpdate == .fullReload)
    }

    @Test("a cell's text is measured once, however often its row comes again")
    func cellTextsAreMeasuredOnce() throws {
        let applier = try applier()
        let shown = try Shown(applier.store)
        defer { shown.renderer.layoutRenderer.closeForTesting() }
        let layout = try #require(shown.native as? ColumnPresentingTable).columnLayout
        let measured = layout.measuredCellCount
        try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [Self.item(1, "another text")])])
        #expect(layout.measuredCellCount == measured + 1)
        try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [Self.item(1, "row 1")])])
        #expect(layout.measuredCellCount == measured + 1)
        // The same digits in a text column and in a numeric one are as wide as their own font.
        try commit(applier, shown, [.modelInsert(id: Self.model, index: 0, items: [Self.item(1_111_111, "1111111")])])
        #expect(layout.numericColumns == [false, true])
        #expect(layout.measuredCellCount == measured + 3)
    }

    @Test("the widths kept are bounded: no long text, and no more than the limit")
    func theKeptWidthsAreBounded() throws {
        let applier = try applier()
        let shown = try Shown(applier.store)
        defer { shown.renderer.layoutRenderer.closeForTesting() }
        let layout = try #require(shown.native as? ColumnPresentingTable).columnLayout
        func kept(_ length: Int) -> Bool { layout.measuredWidths.keys.contains { $0.text.utf8.count == length } }
        for length in [TableColumnLayout.measuredTextLimit, TableColumnLayout.measuredTextLimit + 1] {
            let text = String(repeating: "x", count: length)
            try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: [Self.item(1, text)])])
            #expect(kept(length) == (length <= TableColumnLayout.measuredTextLimit))
        }
        // The widest is measured whether it is kept or not.
        #expect(shown.native.tableColumns[0].width > 400)
        var step = 0, most = 0
        let measured = layout.measuredCellCount
        while layout.measuredCellCount - measured <= TableColumnLayout.measuredWidthLimit {
            try commit(applier, shown, [.modelUpdate(id: Self.model, index: nil, items: (1...100).map { Self.item($0, "\(step) \($0)") })])
            step += 1
            most = max(most, layout.measuredWidths.count)
        }
        #expect(most <= TableColumnLayout.measuredWidthLimit && most > TableColumnLayout.measuredWidthLimit / 2)
    }

    @Test("a row measures a child once in a constraints pass, and again when its content changes")
    func aRowMeasuresAChildOncePerPass() throws {
        final class Measured: NSView {
            var width: CGFloat = 40
            var fittings = 0
            override var fittingSize: NSSize {
                fittings += 1
                return NSSize(width: width, height: 10)
            }
            override var intrinsicContentSize: NSSize { NSSize(width: width, height: 10) }
        }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 100), styleMask: [], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        let row = WrappingRowView(), child = Measured()
        row.addArrangedSubview(child)
        let content = try #require(window.contentView)
        content.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: content.leadingAnchor), row.topAnchor.constraint(equalTo: content.topAnchor),
            row.trailingAnchor.constraint(equalTo: content.trailingAnchor),
        ])
        window.layoutIfNeeded()
        child.fittings = 0
        child.width = 70
        WrappingRowView.contentDidChange(in: child)
        window.updateConstraintsIfNeeded()
        #expect(child.fittings == 1)
        // Outside the pass it is measured as it is now, not as it was.
        child.width = 80
        #expect(row.singleLineNaturalWidth == 80)
        // Lines broken in the layout pass, for a new width, leave nothing behind either.
        window.setContentSize(NSSize(width: 200, height: 100))
        window.layoutIfNeeded()
        child.width = 90
        #expect(row.singleLineNaturalWidth == 90)
    }

    @Test("the handles are listed in id order, whatever was mounted or removed since")
    func theHandleListFollowsTheRegistry() throws {
        let registry = RenderRegistry()
        func add(_ id: UInt64, under parent: UInt64? = nil) throws {
            try registry.register(RenderHandle(nodeID: NodeId(id), nodeType: .text, view: NSView(), parentID: parent.map { NodeId($0) }))
            if let parent { registry.handle(for: NodeId(parent))?.childIDs.append(NodeId(id)) }
        }
        func listed() -> [UInt64] { registry.allHandles.map(\.nodeID.value) }
        #expect(listed().isEmpty)
        try add(5); try add(2); try add(9, under: 5)
        #expect(listed() == [2, 5, 9])
        try add(3)
        #expect(listed() == [2, 3, 5, 9])
        registry.remove(NodeId(2))
        #expect(listed() == [3, 5, 9])
        registry.removeSubtree(rootID: NodeId(5))
        #expect(listed() == [3])
        #expect(registry.removeAll().count == 1 && listed().isEmpty)
    }

    @Test("history that arrives faster than it can be followed is not scrolled in sample by sample")
    func aReplayedHistoryJumpsToItsPlace() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        func sample(_ index: UInt64) throws {
            _ = try harness.commit([.modelInsert(id: ModelId(101), index: 5 + index - 1, items: [
                ModelItem(itemID: ItemId(4000 + index * 1000), value: .float64(10))])])
        }
        // A live sample scrolls in, and a commit without one leaves it at that.
        try sample(1)
        #expect(graph.isAnimating && graph.displayedRightOffset == 4000)
        now += 0.05
        _ = try harness.commit([.setProperty(id: NodeId(10), property: .valueDescription, value: .string("CPU busy 10.0%"))])
        #expect(graph.isAnimating)
        // Three more within the same tenth of a second: a replay, drawn where it ends.
        for index in 2...4 {
            now += 0.01
            try sample(UInt64(index))
            #expect(!graph.isAnimating && graph.displayedRightOffset == 4000 + UInt64(index) * 1000)
        }
        // The next live one scrolls again.
        now += 1
        try sample(5)
        #expect(graph.isAnimating && graph.displayedRightOffset == 8000)
    }

    @Test("a sample that would move the plot by less than two points jumps to its place")
    func aMovementTooSmallToSeeIsNotDrawnInFrames() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        let window = Double(try #require(graph.snapshot).windowMs)
        for (width, scrolls) in [(CGFloat(window / 1000) * 2 - 2, false), (CGFloat(window / 1000) * 2 + 2, true)] {
            now += 1
            harness.place(NSSize(width: 400, height: 300))
            graph.setFrameSize(NSSize(width: width + graph.bounds.width - graph.plotRect.width, height: 200))
            let newest = try #require(graph.snapshot?.newestOffset)
            _ = try harness.commit([.modelInsert(id: ModelId(101), index: newest / 1000 + 1, items: [
                ModelItem(itemID: ItemId(newest + 1000), value: .float64(10))])])
            #expect(graph.isAnimating == scrolls && graph.displayedRightOffset == (scrolls ? newest : newest + 1000), "\(graph.plotRect.width) pt")
            while graph.isAnimating { now += 0.1; graph.animationTick() }
        }
    }

    @Test("the first sample of an empty graph counts: one that follows at once is not scrolled in")
    func theFirstSampleCounts() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        _ = try harness.commit([.modelDelete(id: ModelId(101), index: 0, count: 5, itemIds: [])])
        #expect(graph.snapshot != nil && graph.displayedRightOffset == nil)
        func sample(_ index: UInt64) throws {
            _ = try harness.commit([.modelInsert(id: ModelId(101), index: index, items: [
                ModelItem(itemID: ItemId(5000 + index * 1000), value: .float64(10))])])
        }
        now += 1
        try sample(0)
        now += 0.01
        try sample(1)
        #expect(!graph.isAnimating && graph.displayedRightOffset == 6000)
        now += 1
        try sample(2)
        #expect(graph.isAnimating && graph.displayedRightOffset == 6000)
    }
}

/// SplitMix64: the same commits for the same seed.
private struct SeededGenerator: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
