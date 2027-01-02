//
// TableCollectionAdapter.swift
// Collections
//
// NSTableView data source for List (one column) and Table (multi-column). Model-backed
// collections report logical `itemCount` and resolve rows with `getItemByIndex` (§8, §22.7).
//
// Selection highlight is local (§7.6, §22.5) unless the server promotes one item to semantic
// state (§6.3): `applyPromotion` selects that ItemId's row, replacing any local selection, scrolls
// it into view at most once per promotion, and posts the accessibility selection notification
// (§22.8). An ItemId the replica does not hold is never mapped to a row index; the promotion
// waits until the item arrives through the range machinery (§8, §22.7).
//

import AppKit
import SemanticModel

@MainActor
public final class TableCollectionAdapter: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    public struct TableRow: Equatable, Sendable {
        public let itemID: ItemId?
        public let cells: [String]

        public init(itemID: ItemId? = nil, cells: [String]) {
            self.itemID = itemID
            self.cells = cells
        }
    }

    public static let primaryColumnIdentifier = NSUserInterfaceItemIdentifier("srui.column.primary")
    public static let rowIdentifier = NSUserInterfaceItemIdentifier("srui.row")

    public let nodeID: NodeId
    private var inlineRows: [TableRow]
    public private(set) var model: Model?
    public private(set) var modelID: ModelId?
    public var hasExplicitColumns: Bool = false
    public var selectionMode: StandardSelectionMode = .none
    public var onSelectionChanged: (@MainActor (NodeId, ItemId) -> Void)?
    /// A user action left the collection with no selected row: reported as `SELECTION_CHANGED`
    /// with no `value` (§7.6; `spec/registries.md` §4.4). Never called for a server-driven
    /// deselection (a commit, a promotion or its withdrawal), which runs with selection events
    /// suppressed.
    public var onSelectionCleared: (@MainActor (NodeId) -> Void)?
    public var onRangeRequest: (@MainActor (CollectionRangeRequest) -> Void)?
    /// User-originated selection changes, including an empty selection (§22.5). Unlike
    /// `onSelectionChanged` this is not a semantic event; the renderer uses it to keep a local
    /// selection across remounts.
    public var onLocalSelection: (@MainActor (NodeId, [ItemId]) -> Void)?
    /// Whether the user may change the selection now (PX-022-G02). While it says no, a click, an
    /// arrow key or a deselection leaves the selection where it is: the session cannot report the
    /// change (§18: no new semantic events before a continuity decision), and a local selection
    /// the server never heard of would outlive the reconnect and disagree with every server-side
    /// view of it (§22.5). Server-driven selection (a commit, a promotion, its withdrawal, a
    /// `selection_mode` of none) is not a user change and is never held back.
    public var allowsUserSelectionChange: @MainActor () -> Bool = { true }
    /// Accessibility notification sink for promoted selections (§22.8). Replaceable for tests.
    public var postAccessibilityNotification: @MainActor (NSTableView, NSAccessibility.Notification) -> Void = {
        NSAccessibility.post(element: $0, notification: $1)
    }

    /// Server-promoted selection last applied to this adapter (§6.3).
    public private(set) var promotedItemID: ItemId?
    /// Promotion waiting for its item to reach the replica, and whether it should reveal.
    public private(set) var pendingPromotion: CollectionPromotion?
    /// The user changed the selection after the last promotion (§22.5).
    public private(set) var localSelectionSincePromotion = false
    /// Server-hinted keep-in-view item and its displayed row as of the last reveal or
    /// re-baseline, `nil` while hidden or not yet revealed (§6.3, §22.7).
    public private(set) var keepVisible = CollectionKeepVisible()

    /// Nested-scroll chrome. Public so `ControlFactory` (RendererAppKit) can
    /// wire collections that now live in a separate module.
    public var minHeightConstraint: NSLayoutConstraint?
    public var fitHeightConstraint: NSLayoutConstraint?
    public private(set) var isNestedInScroll = false
    private(set) var lastRowUpdate: TableRowUpdate = .none
    private(set) var rangeTracker = CollectionRangeTracker()
    /// The monotonic clock pending ranges expire by; injectable for deterministic tests.
    var clock: () -> UInt64 = { DispatchTime.now().uptimeNanoseconds }

    private var isSuppressingSelectionEvents = false
    private weak var observedTableView: NSTableView?
    private weak var observedClipView: NSClipView?
    private var lastVisibleStart: UInt64 = 0
    private var lastVisibleCount: UInt64 = 0

    public var isModelBacked: Bool { model != nil }

    /// Column identifiers in declared order while the Table has `columns`; a column's cell is its
    /// declared one wherever the user dragged it.
    public private(set) var columnIdentifiers: [NSUserInterfaceItemIdentifier] = []
    private var declaredIndexes: [NSUserInterfaceItemIdentifier: Int] = [:]
    /// What `setColumns` last applied.
    private var configured: (explicit: Bool, headings: [String])?
    /// Whether a native column shows another declared one than when the realized cells were
    /// built, though no row changed. A heading that only reads differently moves no cell.
    /// Tests set it to have the next update reload every realized row.
    var cellsMoved = false

    /// Applies `columns` to the view and to the cell projection, as
    /// `OutlineCollectionAdapter.setColumns` does. Unchanged columns are a no-op, so the order
    /// the user dragged them into stays until the declaration changes.
    public func setColumns(_ columns: [String]?, fallbackTitle: String, tableView: NSTableView) {
        let declared = columns?.isEmpty == false ? columns : nil
        hasExplicitColumns = declared != nil
        // A Table with columns does not show its fallback title.
        let headings = declared ?? [fallbackTitle]
        if let configured, configured == (hasExplicitColumns, headings) { return }
        configured = (hasExplicitColumns, headings)
        let shownBefore = declaredColumns(of: tableView)
        Self.reconcileColumns(in: tableView, columns: declared, fallbackTitle: fallbackTitle)
        columnIdentifiers = declared.map(Self.columnIdentifiers(for:)) ?? []
        declaredIndexes = Dictionary(columnIdentifiers.enumerated().map { ($0.element, $0.offset) }) { first, _ in first }
        if declaredColumns(of: tableView) != shownBefore { cellsMoved = true }
    }

    /// The declared column each native one shows.
    private func declaredColumns(of tableView: NSTableView) -> [ObjectIdentifier: Int] {
        Dictionary(uniqueKeysWithValues: tableView.tableColumns.enumerated().map { place, column in
            (ObjectIdentifier(column), declaredIndexes[column.identifier] ?? place)
        })
    }

    /// Inline rows, or cached model rows in index order. Does not densify uncached holes.
    public var materialisedRows: [TableRow] {
        if let model {
            return model.iterCachedItems().map { _, item in
                TableRow(itemID: item.itemID, cells: CollectionCells.cells(from: item.value))
            }
        }
        return inlineRows
    }

    /// Cached or inline rows only — never a dense `0..<itemCount` array (§8).
    public var rows: [TableRow] { materialisedRows }

    public init(
        nodeID: NodeId,
        rows: [TableRow] = [],
        model: Model? = nil,
        modelID: ModelId? = nil,
        hasExplicitColumns: Bool = false,
        selectionMode: StandardSelectionMode = .none,
        onSelectionChanged: (@MainActor (NodeId, ItemId) -> Void)? = nil,
        onRangeRequest: (@MainActor (CollectionRangeRequest) -> Void)? = nil
    ) {
        self.nodeID = nodeID
        self.inlineRows = rows
        self.model = model
        self.modelID = modelID ?? model?.id
        self.hasExplicitColumns = hasExplicitColumns
        self.selectionMode = selectionMode
        self.onSelectionChanged = onSelectionChanged
        self.onRangeRequest = onRangeRequest
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    /// The identifier of the `occurrence`th column headed `title`. No heading spells out that of
    /// a repeated one (a first one's always starts `srui.column.`), so a column keeps its own,
    /// and its width, whatever other headings come beside it.
    public static func columnIdentifier(for title: String, occurrence: Int = 1) -> NSUserInterfaceItemIdentifier {
        let key = title.isEmpty ? "column" : title
        if occurrence <= 1 {
            return NSUserInterfaceItemIdentifier("srui.column.\(key)")
        }
        return NSUserInterfaceItemIdentifier("srui.column#\(occurrence).\(key)")
    }

    /// One identifier per heading, all different whatever the headings are.
    public static func columnIdentifiers(for titles: [String]) -> [NSUserInterfaceItemIdentifier] {
        var seen: [String: Int] = [:]
        return titles.map { title in
            let key = title.isEmpty ? "column" : title
            let occurrence = (seen[key] ?? 0) + 1
            seen[key] = occurrence
            return columnIdentifier(for: title, occurrence: occurrence)
        }
    }

    /// Which column of `old` each column of `new` is, by place; `nil`: a new one. Columns are
    /// given by the identifiers of their headings, `nil` for one without a heading: that one has no
    /// name to be known by (`columnIdentifiers(for:)` only numbers them), so it is known by its
    /// place.
    ///
    /// First the columns that keep their heading: one inserted among them must not take over the
    /// next one. Where there are as many without a heading as before, those are the same ones in
    /// their order, wherever they stand now. Then those that stand between the same two of the
    /// first, in their order: as many as before are the same ones, whatever their headings say
    /// now, and where one came or went it is the one that is unlike the others, named among
    /// unnamed ones or the other way round. Last, a column without a heading that stands where
    /// none was is the next one that is missing. The work is linear in the number of columns.
    public static func pairedColumns(
        _ new: [NSUserInterfaceItemIdentifier?], with old: [NSUserInterfaceItemIdentifier?]
    ) -> [Int?] {
        let places = Dictionary(old.enumerated().compactMap { place, name in name.map { ($0, place) } }) { first, _ in first }
        var paired = new.map { name in name.flatMap { places[$0] } }
        // The columns between two that kept their heading, by the place of the one before them.
        let kept = Set(paired.compactMap { $0 })
        let unnamed = (new: new.indices.filter { new[$0] == nil }, old: old.indices.filter { old[$0] == nil })
        let moved = unnamed.new.count == unnamed.old.count
        if moved { for (index, place) in zip(unnamed.new, unnamed.old) { paired[index] = place } }
        var gone: [Int: [Int]] = [:], come: [Int: [Int]] = [:]
        var before = -1
        for place in old.indices {
            if kept.contains(place) {
                before = place
            } else if old[place] != nil || !moved {
                gone[before, default: []].append(place)
            }
        }
        before = -1
        for index in new.indices {
            if let place = paired[index] {
                if new[index] != nil { before = place }
            } else {
                come[before, default: []].append(index)
            }
        }
        var missing = moved ? [] : Set(unnamed.old)
        for (before, indexes) in come {
            let places = gone[before] ?? []
            var surplus = abs(indexes.count - places.count)
            var index = 0, place = 0
            while index < indexes.count, place < places.count {
                let alike = (new[indexes[index]] == nil) == (old[places[place]] == nil)
                if alike || surplus == 0 {
                    paired[indexes[index]] = places[place]
                    missing.remove(places[place])
                    (index, place) = (index + 1, place + 1)
                } else {
                    surplus -= 1
                    if indexes.count > places.count { index += 1 } else { place += 1 }
                }
            }
        }
        var left = missing.sorted()[...]
        for index in new.indices where new[index] == nil && paired[index] == nil && !left.isEmpty {
            paired[index] = left.removeFirst()
        }
        return paired
    }

    /// The native column of `columns`, in their order, that each heading of `titles` takes
    /// (`nil`: one has to be made), and those left over: the one it is (`pairedColumns`), so that
    /// it keeps its width, and for a new heading one that is no longer wanted.
    static func claimColumns(
        _ titles: [String], _ identifiers: [NSUserInterfaceItemIdentifier], from columns: [NSTableColumn]
    ) -> (claimed: [NSTableColumn?], unused: [NSTableColumn]) {
        let paired = pairedColumns(
            zip(titles, identifiers).map { $0.isEmpty ? nil : $1 },
            with: columns.map { $0.title.isEmpty ? nil : $0.identifier }
        )
        let taken = Set(paired.compactMap { $0 })
        var free = columns.indices.filter { !taken.contains($0) }[...]
        let claimed = paired.map { place in (place ?? free.popFirst()).map { columns[$0] } }
        return (claimed, free.map { columns[$0] })
    }

    /// Makes `ordered` the columns of `tableView`, in that order, and takes `unused` off it. Only
    /// a column that is not in its place is moved.
    static func arrangeColumns(_ ordered: [NSTableColumn], removing unused: [NSTableColumn], in tableView: NSTableView) {
        for leftover in unused { tableView.removeTableColumn(leftover) }
        let held = Set(tableView.tableColumns.map(ObjectIdentifier.init))
        for column in ordered where !held.contains(ObjectIdentifier(column)) { tableView.addTableColumn(column) }
        var places = tableView.tableColumns
        for (target, column) in ordered.enumerated() where target < places.count && places[target] !== column {
            guard let current = places.firstIndex(where: { $0 === column }) else { continue }
            tableView.moveColumn(current, toColumn: target)
            places.insert(places.remove(at: current), at: target)
        }
    }

    public static func reconcileColumns(
        in tableView: NSTableView,
        columns: [String]?,
        fallbackTitle: String
    ) {
        if let columns, !columns.isEmpty {
            let identifiers = columnIdentifiers(for: columns)
            let (claimed, unused) = claimColumns(columns, identifiers, from: tableView.tableColumns)
            var ordered: [NSTableColumn] = []

            for (index, claimed) in claimed.enumerated() {
                let column = claimed ?? NSTableColumn(identifier: identifiers[index])
                if claimed == nil { column.width = max(80, 360 / CGFloat(columns.count)) }
                column.identifier = identifiers[index]
                column.title = columns[index]
                ordered.append(column)
            }

            arrangeColumns(ordered, removing: unused, in: tableView)
            return
        }

        if tableView.tableColumns.isEmpty {
            let column = NSTableColumn(identifier: primaryColumnIdentifier)
            column.title = fallbackTitle
            column.width = 360
            tableView.addTableColumn(column)
            return
        }

        let column = tableView.tableColumns[0]
        column.identifier = primaryColumnIdentifier
        column.title = fallbackTitle
        while tableView.tableColumns.count > 1 {
            guard let last = tableView.tableColumns.last else { break }
            tableView.removeTableColumn(last)
        }
    }

    public static func applySelectionMode(_ mode: StandardSelectionMode, to tableView: NSTableView) {
        switch mode {
        case .none:
            tableView.allowsEmptySelection = true
            tableView.allowsMultipleSelection = false
            tableView.selectionHighlightStyle = .none
            // A server-driven clear, so not `deselectAll(nil)`: that asks the delegate's
            // `selectionShouldChange(in:)` even when called programmatically, and a stale window's
            // gate would keep the row selected (PX-022-G02). `selectRowIndexes` does not ask.
            tableView.selectRowIndexes(IndexSet(), byExtendingSelection: false)
        case .single:
            tableView.allowsEmptySelection = true
            tableView.allowsMultipleSelection = false
            tableView.selectionHighlightStyle = .regular
        case .multiple:
            tableView.allowsEmptySelection = true
            tableView.allowsMultipleSelection = true
            tableView.selectionHighlightStyle = .regular
        }
    }

    public static func applyChrome(isList: Bool, to tableView: NSTableView) {
        if isList {
            tableView.headerView = nil
            tableView.usesAlternatingRowBackgroundColors = false
            tableView.style = .plain
        } else {
            if tableView.headerView == nil {
                tableView.headerView = NSTableHeaderView()
            }
            tableView.usesAlternatingRowBackgroundColors = true
            tableView.style = .fullWidth
        }
    }

    public func setNestedInScroll(_ nested: Bool, scrollView: NSScrollView, tableView: NSTableView) {
        isNestedInScroll = nested
        CollectionScrollEmbedding.apply(
            nested: nested,
            modelBacked: isModelBacked,
            scrollView: scrollView,
            minHeightConstraint: minHeightConstraint,
            fitHeightConstraint: &fitHeightConstraint,
            contentHeight: CollectionScrollEmbedding.tableContentHeight(tableView)
        )
        attachViewportObservation(scrollView: scrollView, tableView: tableView)
    }

    /// The horizontal scroller may have come, gone or changed its style: a table that is as
    /// high as its rows makes room for it (`CollectionScrollEmbedding.fitHeight`).
    public func refreshFitHeight(of table: NSTableView) {
        CollectionScrollEmbedding.refreshFitHeight(of: table, constraint: fitHeightConstraint)
    }

    public func attachViewportObservation(scrollView: NSScrollView, tableView: NSTableView) {
        observedTableView = tableView
        let clipView = scrollView.contentView
        clipView.postsBoundsChangedNotifications = true
        if let previous = observedClipView {
            NotificationCenter.default.removeObserver(
                self,
                name: NSView.boundsDidChangeNotification,
                object: previous
            )
        }
        observedClipView = clipView
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(clipViewBoundsDidChange(_:)),
            name: NSView.boundsDidChangeNotification,
            object: clipView
        )
        emitVisibleRangeRequests(from: tableView)
    }

    @objc private func clipViewBoundsDidChange(_ notification: Notification) {
        emitVisibleRangeRequests()
    }

    public func resetRangeTracker() {
        rangeTracker.reset()
    }

    /// Forget an in-flight window that never reached the server so the next
    /// viewport update can re-emit it.
    public func noteDropped(start: UInt64, count: UInt64) {
        rangeTracker.noteDropped(start: start, count: count)
    }

    /// Re-emits cache-miss requests for the last known visible window (§8, §22.7).
    public func reissueVisibleRangeRequests() {
        if lastVisibleCount > 0 {
            emitRequests(visibleStart: lastVisibleStart, visibleCount: lastVisibleCount)
        } else {
            emitVisibleRangeRequests()
        }
    }

    public func update(rows: [TableRow], tableView: NSTableView) {
        model = nil
        modelID = nil
        rangeTracker.reset()
        let selectedItemIDs = selectedItemIDs(in: tableView)

        isSuppressingSelectionEvents = true
        defer { isSuppressingSelectionEvents = false }

        let oldRows = self.inlineRows
        self.inlineRows = rows
        applyRowUpdate(from: oldRows, to: rows, tableView: tableView)
        restoreSelection(selectedItemIDs, in: tableView)
        refreshRowAccessibility(in: tableView)
        refreshNestedChrome(tableView: tableView)
        resolvePendingPromotion(in: tableView)
    }

    public func update(model: Model?, modelID: ModelId?, tableView: NSTableView) {
        let selectedItemIDs = selectedItemIDs(in: tableView)
        let previousID = self.modelID
        let previous = self.model
        let previousCount = previous?.itemCount

        isSuppressingSelectionEvents = true
        defer { isSuppressingSelectionEvents = false }

        if let model {
            for range in model.cachedRanges() {
                rangeTracker.noteArrived(start: range.start, count: range.length)
            }
        }

        let replaced = previousID != (modelID ?? model?.id) || (model == nil && self.model != nil)
        if replaced {
            rangeTracker.reset()
        }

        self.model = model
        self.modelID = modelID ?? model?.id
        self.inlineRows = []

        let countChanged = previousCount != model?.itemCount
        if countChanged || replaced {
            tableView.reloadData()
            lastRowUpdate = .fullReload
        } else {
            lastRowUpdate = reloadRealizedRows(in: tableView, changedSince: cellsMoved ? nil : previous)
        }
        cellsMoved = false

        restoreSelection(selectedItemIDs, in: tableView)
        refreshRowAccessibility(in: tableView)
        refreshNestedChrome(tableView: tableView)
        resolvePendingPromotion(in: tableView)
        emitVisibleRangeRequests(from: tableView)
    }

    // MARK: - Server-promoted selection (§6.3, §7.6, §8, §22.5, §22.7, §22.8)

    /// Applies a promotion or its withdrawal (`nil`).
    ///
    /// The promoted row replaces any local selection without emitting `SELECTION_CHANGED`: the
    /// server already knows its own state (§7.6). `reveal` scrolls the row into view once. A
    /// collection with `selection_mode` none ignores the promotion; the store refuses it anyway.
    ///
    /// Withdrawal (`nil`) never touches a selection the user made after the promotion: that
    /// selection is local and was already reported with `SELECTION_CHANGED` (§22.5). Only when the
    /// user has not changed the selection since the promotion, and the promoted row is still the
    /// whole selection, is that row deselected. Like any server-driven selection change (a row
    /// removed by a commit, for example) the deselection emits no `SELECTION_CHANGED`.
    public func applyPromotion(_ itemID: ItemId?, reveal: Bool, tableView: NSTableView) {
        let previous = promotedItemID
        let userChangedSelection = localSelectionSincePromotion
        promotedItemID = itemID
        pendingPromotion = nil
        localSelectionSincePromotion = false
        guard let itemID else {
            if !userChangedSelection, let previous, let row = row(of: previous),
               tableView.selectedRowIndexes == IndexSet(integer: row) {
                clearSelectionForPromotion(in: tableView)
            }
            return
        }
        guard selectionMode != .none else { return }
        pendingPromotion = CollectionPromotion(itemID: itemID, reveal: reveal)
        resolvePendingPromotion(in: tableView)
    }

    // MARK: - Server-hinted keep-in-view (§6.3, §8, §22.5, §22.7)

    /// Applies the collection's `keep_visible` after a commit (`CollectionKeepVisible`).
    ///
    /// Reveals the hinted row with the minimum scroll when the commit set the property or moved
    /// the item to another row index. Never reads or changes the selection, never posts an
    /// accessibility notification and never emits an event.
    public func applyKeepVisible(_ itemID: ItemId?, explicit: Bool, tableView: NSTableView) {
        if let row = keepVisible.apply(itemID, explicit: explicit, rowOf: row(of:)) {
            CollectionPromotion.reveal(row: row, in: tableView)
        }
    }

    /// Reselects a user's local selection by ItemId without revealing it (§22.5).
    public func restoreLocalSelection(_ itemIDs: [ItemId], tableView: NSTableView) {
        pendingPromotion = nil
        isSuppressingSelectionEvents = true
        defer { isSuppressingSelectionEvents = false }
        restoreSelection(itemIDs, in: tableView)
        refreshRowAccessibility(in: tableView)
    }

    /// Row currently holding `itemID` in the replica, or `nil`. Never a positional guess (§8).
    public func row(of itemID: ItemId) -> Int? {
        if let model {
            let rowCount = UInt64(CollectionCells.clampedRowCount(model.itemCount))
            guard let index = model.indexOf(itemID), index < rowCount else { return nil }
            return Int(index)
        }
        return inlineRows.firstIndex { $0.itemID == itemID }
    }

    private func resolvePendingPromotion(in tableView: NSTableView) {
        guard let pending = pendingPromotion else { return }
        guard let row = row(of: pending.itemID) else {
            // Not in the replica: no row-index fallback. The selection stays empty until the
            // item arrives (§8, §22.7).
            clearSelectionForPromotion(in: tableView)
            return
        }
        pendingPromotion = nil
        isSuppressingSelectionEvents = true
        tableView.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        isSuppressingSelectionEvents = false
        if pending.reveal {
            CollectionPromotion.reveal(row: row, in: tableView)
        }
        refreshRowAccessibility(in: tableView)
        postAccessibilityNotification(tableView, .selectedRowsChanged)
    }

    private func clearSelectionForPromotion(in tableView: NSTableView) {
        guard tableView.selectedRowIndexes.isEmpty == false else { return }
        isSuppressingSelectionEvents = true
        defer { isSuppressingSelectionEvents = false }
        tableView.deselectAll(nil)
        refreshRowAccessibility(in: tableView)
        postAccessibilityNotification(tableView, .selectedRowsChanged)
    }

    /// Test helper: treat `start..<start+count` as the visible window without a live clip view.
    public func noteVisibleRange(start: UInt64, count: UInt64) {
        emitRequests(visibleStart: start, visibleCount: count)
    }

    public func numberOfRows(in tableView: NSTableView) -> Int {
        if let model {
            return CollectionCells.clampedRowCount(model.itemCount)
        }
        return inlineRows.count
    }

    public func tableView(
        _ tableView: NSTableView,
        viewFor tableColumn: NSTableColumn?,
        row: Int
    ) -> NSView? {
        guard let tableRow = rowContent(at: row) else { return nil }
        let columnIndex: Int
        if let tableColumn, let idx = declaredIndexes[tableColumn.identifier] ?? tableView.tableColumns.firstIndex(of: tableColumn) {
            columnIndex = idx
        } else {
            columnIndex = 0
        }

        let cellText = columnIndex < tableRow.cells.count ? tableRow.cells[columnIndex] : ""
        let identifier = tableColumn?.identifier ?? Self.primaryColumnIdentifier
        let field: NSTextField
        if let reused = tableView.makeView(withIdentifier: identifier, owner: self) as? NSTextField {
            field = reused
        } else {
            field = NSTextField(labelWithString: "")
            field.identifier = identifier
            field.lineBreakMode = .byTruncatingTail
            field.maximumNumberOfLines = 1
        }
        field.stringValue = cellText
        field.setAccessibilityElement(false)
        return field
    }

    public func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        let rowView = tableView.makeView(withIdentifier: Self.rowIdentifier, owner: self) as? NSTableRowView
            ?? NSTableRowView()
        rowView.identifier = Self.rowIdentifier
        return rowView
    }

    public func tableView(_ tableView: NSTableView, didAdd rowView: NSTableRowView, forRow row: Int) {
        applyAccessibility(to: rowView, row: row, selected: tableView.selectedRowIndexes.contains(row))
    }

    /// AppKit asks this before a user-initiated selection change (mouse, keyboard, Cmd-A,
    /// type-select, the `deselectAll(_:)` action, accessibility), never for `selectRowIndexes`,
    /// but also for a programmatic `deselectAll(nil)`. The adapter's own server-driven changes (a
    /// promotion's withdrawal or an absent item clearing it, a reload restoring the selection)
    /// run with selection events suppressed, so they always pass; only the user is held back.
    public func selectionShouldChange(in tableView: NSTableView) -> Bool {
        isSuppressingSelectionEvents || allowsUserSelectionChange()
    }

    public func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
        guard selectionMode != .none else { return false }
        return itemID(at: row) != nil
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        guard !isSuppressingSelectionEvents else { return }
        guard selectionMode != .none else { return }
        guard let tableView = notification.object as? NSTableView else { return }
        refreshRowAccessibility(in: tableView)

        let selectedIDs: [ItemId] = tableView.selectedRowIndexes.compactMap { itemID(at: $0) }
        // A user's choice after a promotion stays local and cancels a promotion still waiting
        // for its item (§22.5).
        pendingPromotion = nil
        localSelectionSincePromotion = true
        onLocalSelection?(nodeID, selectedIDs)
        // The user left nothing selected: tell the server once, with no item (§7.6;
        // spec/registries.md §4.4). A partial deselection in multiple mode is not reported.
        guard tableView.selectedRowIndexes.isEmpty == false else {
            onSelectionCleared?(nodeID)
            return
        }
        guard selectedIDs.isEmpty == false else { return }

        if selectionMode == .single {
            guard selectedIDs.count == 1, let itemID = selectedIDs.first else { return }
            onSelectionChanged?(nodeID, itemID)
            return
        }

        for itemID in selectedIDs {
            onSelectionChanged?(nodeID, itemID)
        }
    }

    public func rowContent(at row: Int) -> TableRow? {
        if let model {
            guard row >= 0 else { return nil }
            let index = UInt64(row)
            guard index < model.itemCount else { return nil }
            if let item = model.getItemByIndex(index) {
                return TableRow(itemID: item.itemID, cells: CollectionCells.cells(from: item.value))
            }
            let columns = max(1, observedTableView?.tableColumns.count ?? 1)
            return TableRow(
                itemID: nil,
                cells: Array(repeating: CollectionCells.loadingPlaceholder, count: columns)
            )
        }
        guard row >= 0 && row < inlineRows.count else { return nil }
        return inlineRows[row]
    }

    public func itemID(at row: Int) -> ItemId? {
        rowContent(at: row)?.itemID
    }

    private func emitVisibleRangeRequests(from tableView: NSTableView? = nil) {
        let tableView = tableView ?? observedTableView
        guard let tableView else { return }
        let rows = tableView.rows(in: tableView.visibleRect)
        guard rows.location != NSNotFound, rows.length > 0 else { return }
        emitRequests(visibleStart: UInt64(rows.location), visibleCount: UInt64(rows.length))
    }

    private func emitRequests(visibleStart: UInt64, visibleCount: UInt64) {
        lastVisibleStart = visibleStart
        lastVisibleCount = visibleCount
        guard let model, let modelID, let onRangeRequest else { return }
        let requests = rangeTracker.requests(
            visibleStart: visibleStart,
            visibleCount: visibleCount,
            itemCount: model.itemCount,
            model: model,
            nodeID: nodeID,
            modelID: modelID,
            nowNanos: clock()
        )
        for request in requests {
            onRangeRequest(request)
        }
    }

    private func selectedItemIDs(in tableView: NSTableView) -> [ItemId] {
        tableView.selectedRowIndexes.compactMap { itemID(at: $0) }
    }

    private func restoreSelection(_ selectedItemIDs: [ItemId], in tableView: NSTableView) {
        if selectedItemIDs.isEmpty {
            tableView.deselectAll(nil)
            return
        }
        var newIndices = IndexSet()
        if let model {
            for (index, item) in model.iterCachedItems() {
                if selectedItemIDs.contains(item.itemID), index <= UInt64(Int.max) {
                    newIndices.insert(Int(index))
                }
            }
        } else {
            for row in 0..<inlineRows.count {
                if let id = inlineRows[row].itemID, selectedItemIDs.contains(id) {
                    newIndices.insert(row)
                }
            }
        }
        tableView.selectRowIndexes(newIndices, byExtendingSelection: false)
    }

    private func applyRowUpdate(from oldRows: [TableRow], to newRows: [TableRow], tableView: NSTableView) {
        defer { cellsMoved = false }
        let columnIndexes = IndexSet(integersIn: 0..<tableView.numberOfColumns)
        if oldRows.map(\.itemID) == newRows.map(\.itemID), oldRows.count == newRows.count {
            if cellsMoved {
                lastRowUpdate = reloadRealizedRows(in: tableView)
                return
            }
            let changed = IndexSet(oldRows.indices.filter { oldRows[$0].cells != newRows[$0].cells })
            if changed.isEmpty || columnIndexes.isEmpty {
                lastRowUpdate = .none
                return
            }
            tableView.reloadData(forRowIndexes: changed, columnIndexes: columnIndexes)
            lastRowUpdate = .contentReload(changed)
            return
        }

        tableView.reloadData()
        lastRowUpdate = .fullReload
    }

    private func visibleRowIndexes(in tableView: NSTableView) -> IndexSet {
        let visible = tableView.rows(in: tableView.visibleRect)
        guard visible.location != NSNotFound, visible.length > 0 else { return IndexSet() }
        let start = visible.location
        let end = start + visible.length
        return IndexSet(integersIn: start..<end)
    }

    /// Reloads every row AppKit holds a view for and returns what it reloaded (§8, §22.7).
    ///
    /// The visible rows are not enough: AppKit also keeps views for rows outside `visibleRect`,
    /// those it prepared around the viewport and any realized on demand by
    /// `view(atColumn:row:makeIfNecessary:)`. A re-sort that keeps the row count must refresh
    /// them too, or one scrolled into view shows the item a previous commit held at that row,
    /// for example on the row a local selection just moved to by ItemId. Rows without a view are
    /// built from the current model when they appear.
    ///
    /// With `previous`, the model those views were built from, only the rows whose cells read
    /// otherwise now, as the inline rows do (`applyRowUpdate`): a table of devices or processes
    /// changes a few of its rows in a commit. The texts are compared, not the values: -0.0 and 0.0
    /// are equal and read differently.
    private func reloadRealizedRows(in tableView: NSTableView, changedSince previous: Model? = nil) -> TableRowUpdate {
        var indexes = visibleRowIndexes(in: tableView)
        let rowCount = tableView.numberOfRows
        tableView.enumerateAvailableRowViews { _, row in
            if row >= 0, row < rowCount { indexes.insert(row) }
        }
        let columnIndexes = IndexSet(integersIn: 0..<tableView.numberOfColumns)
        if let previous, let model, !indexes.isEmpty, !columnIndexes.isEmpty {
            // As `tableView(_:viewFor:row:)` fills them: a value no column shows changes no cell.
            // In declared order, which for a comparison is as good as the one the user dragged.
            let shown = 0..<tableView.numberOfColumns
            func cells(_ row: Int, in model: Model) -> [String] {
                guard let item = model.getItemByIndex(UInt64(row)) else {
                    return shown.map { _ in CollectionCells.loadingPlaceholder }
                }
                let cells = CollectionCells.cells(from: item.value)
                return shown.map { $0 < cells.count ? cells[$0] : "" }
            }
            indexes = indexes.filteredIndexSet { cells($0, in: previous) != cells($0, in: model) }
            guard !indexes.isEmpty else { return .none }
        }
        guard !indexes.isEmpty, !columnIndexes.isEmpty else {
            tableView.reloadData()
            return .fullReload
        }
        tableView.reloadData(forRowIndexes: indexes, columnIndexes: columnIndexes)
        return .contentReload(indexes)
    }

    private func refreshNestedChrome(tableView: NSTableView) {
        if isNestedInScroll, let scrollView = tableView.enclosingScrollView {
            setNestedInScroll(true, scrollView: scrollView, tableView: tableView)
        }
    }

    private func refreshRowAccessibility(in tableView: NSTableView) {
        let selected = tableView.selectedRowIndexes
        tableView.enumerateAvailableRowViews { rowView, row in
            applyAccessibility(to: rowView, row: row, selected: selected.contains(row))
        }
    }

    private func applyAccessibility(to rowView: NSTableRowView, row: Int, selected: Bool) {
        guard let tableRow = rowContent(at: row) else { return }
        let label = tableRow.cells.filter { $0.isEmpty == false }.joined(separator: ", ")
        rowView.setAccessibilityRole(.row)
        rowView.setAccessibilityLabel(label.isEmpty ? nil : label)
        rowView.setAccessibilitySelected(selected)
    }
}
