//
// TableRendering.swift
// RendererAppKit
//
// How a standard Table, and a Tree that declares `columns`, look (PX-073-G15; §8, §10, §22.4,
// §22.5, §22.7, §23). Everything here is local presentation computed from the replica: nothing
// is sent, no row, selection, focus or scroll position changes, and a column keeps the identity
// `TableCollectionAdapter.columnIdentifiers(for:)` gives it.
//
// - Rows are 22 pt high for the 13 pt system font (`TablePresentation.rowHeight`) with
//   alternating backgrounds; the header is the size AppKit gives it. A cell's text is centred
//   in its row.
// - A column is numeric when its `column_units` entry names a unit (anything but `none`), or,
//   without one, when the cells the collection holds for it are figures: every held cell is a
//   number (an integer or float value), a figure string (a number, optionally followed by a
//   unit: `2`, `18.4%`, `12.0/s`, `460.0 KiB/s`, `0 B`), a lone dash or empty, and at least one
//   of them is a number or a figure string (`TableColumnLayout.Evidence`; a name such as
//   `3proxy` or `nvme0n1` and a date such as `2026-12-30` are text, and a column with no rows
//   yet and no unit is text until rows arrive). The rows in view, the first
//   `classifiedRowLimit` rows and every row that is scrolled to are read, never the whole
//   collection, so a column of dashes becomes numeric when its first figure comes into view. A numeric column's cells and heading are
//   right-aligned and its cells use tabular (monospaced-digit) figures. Every other column
//   stays left-aligned. Setting, changing or clearing `column_units` restyles the existing
//   cells in place.
// - Column widths: each column is as wide as its heading and the cells of the rows in view
//   (the first rows before the table is laid out); a text column at most
//   `maximumMeasuredWidth`. The first column that is not numeric and holds words takes the
//   spare width, so a column of marks ahead of the names (its cells are symbols or empty)
//   stays as narrow as its heading and its marks (PX-073-G20); when every column is numeric
//   the last one does.
// - No figure is ever cut (`TableColumnLayout.ColumnDemand`, `distribute`): a numeric column
//   is never narrower than its heading, nor than its widest measured figure with one digit of
//   headroom, and it gives up no width, however narrow the table. A column of dashes only is
//   as wide as its heading. When the table is narrower than its columns ask for, the text
//   columns' padding goes down to the least that keeps neighbours apart, then the flexible
//   column, which holds the names, gives up content down to `readableTextWidth` of it. No
//   other text column gives up content: a cell of a few words (`partition of nvme0n1`) cut
//   to its heading's width read `p…` in a window of the default size. What still does not
//   fit scrolls sideways: the table
//   is then wider than its clip view, its header scrolls with it, and its scroll view has a
//   horizontal scroller exactly while that is so (also when the widths are the user's).
// - A column with no heading and nothing in its measured cells is hidden until it has either,
//   whoever sized the columns.
// - Widths are computed again when rows or headings change and when the table's width changes; a column only widens for new rows (it never narrows while its
//   heading stays, so a refreshing figure does not make the columns jitter), and it starts over
//   when its heading changes. Nothing is computed while the user drags a column divider, and
//   never again once the user has resized a column by hand: the widths are then the user's, and
//   AppKit's own resizing with the window is off too.
// - A column keeps its kind, alignment and measure by its declared identity, so a Tree whose
//   columns the user dragged into another order keeps them with their cells. A Tree whose
//   `columns` are cleared goes back to the one column without a heading it is mounted with.
// - Sort indicators are not drawn here: the server writes them into the heading text (`CPU`
//   becomes `CPU ↓`; the registry has no sort property a native indicator could follow). A
//   heading that changes is never cut for it: the column is measured again for its new heading,
//   and in a table the user has sized, where nothing is measured, the one column whose heading
//   changed is widened to it when it is narrower (never narrowed, and no other column moves).
//
// The adapters (`Collections`) build each cell by asking the table view for a reusable view
// first; `SemanticTableView` and `SemanticOutlineView` answer with a styled cell, so the
// adapters stay unaware of presentation. A Tree's outline cell (its first column, when the
// model is tree-shaped) is the adapter's own view and is styled when its row is added.
//
// RendererAppKit is the only AppKit-touching client layer.
//

import AppKit
import Collections
import SemanticModel

/// The constants of a Table's presentation.
@MainActor
public enum TablePresentation {
    /// The row height for the 13 pt system font.
    public static let rowHeight: CGFloat = 22
    public static let textFont = NSFont.systemFont(ofSize: 13)
    /// Tabular figures, so digits line up down a numeric column.
    public static let numericFont = NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .regular)
    /// The most a column is widened for its content; a wider cell truncates.
    static let maximumMeasuredWidth: CGFloat = 480
    /// The rows measured for the columns' widths, and the rows read to tell numbers from text.
    static let measuredRowLimit = 200
    static let unmeasuredRowCount = 50
    static let classifiedRowLimit = 64
    /// What the flexible column keeps of its content when the table is too narrow for it.
    static let readableTextWidth: CGFloat = 96
    /// A label's own text inset on both sides, and a little air.
    static let cellPadding: CGFloat = 8
    /// A label's own text inset on both sides and nothing more: the least a column keeps
    /// around its widest cell's text without cutting it.
    static let leastCellPadding: CGFloat = 4
    /// One tabular digit: the headroom of a numeric column.
    static let digitWidth = ceil(("0" as NSString).size(withAttributes: [.font: numericFont]).width)
    /// The disclosure control of a tree-shaped outline cell.
    static let disclosureWidth: CGFloat = 18

    static func applyChrome(to tableView: NSTableView) {
        tableView.rowHeight = rowHeight
        tableView.usesAlternatingRowBackgroundColors = true
    }

    /// A number, optionally followed by a unit: `2`, `-3.5`, `1,024`, `18.4%`, `12.0/s`,
    /// `460.0 KiB/s`, `0 B`. The unit is one word after one space, or starts at `%` or `/`.
    private static let figurePattern = try? NSRegularExpression(
        pattern: #"^[+\-\u2212]?\d[\d.,]*( [^\s\d]\S*|[%/]\S*)?$"#
    )
    /// The strings a table shows where it has no figure.
    private static let dashes: Set<String> = ["\u{2014}", "-", "\u{2013}"]

    /// Whether a cell's string shows no figure: empty, or a lone dash.
    static func isBlank(_ text: String) -> Bool {
        text.isEmpty || dashes.contains(text)
    }

    /// What a held cell is to the value rule of a column without a unit.
    enum CellKind: Equatable {
        /// A number value or a figure string.
        case figure
        /// An empty string or a lone dash: it says nothing either way.
        case blank
        case text
    }

    static func cellKind(of value: Value) -> CellKind {
        switch value {
        case .signedInt, .unsignedInt, .float64:
            return .figure
        case .string(let text):
            if text.isEmpty || dashes.contains(text) { return .blank }
            let whole = NSRange(text.startIndex..., in: text)
            return figurePattern?.firstMatch(in: text, range: whole) != nil ? .figure : .text
        default:
            return .text
        }
    }

    /// Aligns a cell and gives it tabular figures when its column is numeric.
    static func style(_ view: NSView?, numeric: Bool) {
        let field = (view as? NSTextField) ?? (view as? NSTableCellView)?.textField
        guard let field else { return }
        let alignment: NSTextAlignment = numeric ? .right : .natural
        let font = numeric ? numericFont : textFont
        if field.alignment != alignment { field.alignment = alignment }
        if field.font != font { field.font = font }
    }
}

/// A table cell's label: its text is centred in the row's height.
@MainActor
final class TableCellLabel: NSTextField {
    override class var cellClass: AnyClass? {
        get { CenteredTextFieldCell.self }
        set {}
    }
}

/// Draws one line of text centred vertically in the cell.
final class CenteredTextFieldCell: NSTextFieldCell {
    override func drawingRect(forBounds rect: NSRect) -> NSRect {
        let base = super.drawingRect(forBounds: rect)
        guard let font else { return base }
        let line = ceil(font.ascender - font.descender + font.leading)
        let slack = base.height - line
        guard slack > 1 else { return base }
        let offset = floor(slack / 2)
        return NSRect(x: base.minX, y: base.minY + offset, width: base.width, height: base.height - offset)
    }
}

/// A native table that styles its cells and sizes its columns.
@MainActor
protocol ColumnPresentingTable: NSTableView {
    var columnLayout: TableColumnLayout { get }
}

/// Where a table reads what it shows: its declared columns and the rows its adapter holds.
@MainActor
struct TableColumnSource {
    /// What names a row while other rows come and go: its item, or its position when the rows
    /// are the node's own `items`.
    enum RowKey: Hashable {
        case item(ItemId)
        case inline(Int)
    }

    struct Row {
        var key: RowKey
        /// The row's cells in declared column order.
        var cells: [Value]
        /// The row's outline level (0 for a flat collection).
        var level: Int
    }

    /// The identifiers of the declared columns, in declared order. The user may have dragged
    /// the native columns into another order.
    var columns: [NSUserInterfaceItemIdentifier]
    /// Per declared column: whether its `column_units` entry names a unit.
    var units: [Bool]
    /// The model the rows come from; `nil` for inline items.
    var modelID: ModelId?
    /// The row the table shows at an index now; `nil` for one that is not loaded.
    var row: (Int) -> Row?
    /// The cells a row holds now, wherever it is; `nil` when it is not held.
    var cells: (RowKey) -> [Value]?
    /// What a tree-shaped outline puts before its first column's text at a level; `nil` for
    /// every other table.
    var outlineIndentation: ((Int) -> CGFloat)?
}

/// Which columns of one table are numeric, which are shown and how wide each is. Owned by the
/// table view.
///
/// Everything is kept in one record per declared column (`Column`), in declared order, never by
/// the place a native column has now or by the native column itself: columns stay where the user
/// dragged them, and the adapters may show a declared column in another native one (a Tree's
/// outline column is always the first declared one's). A native column's kind, width and
/// whether it is hidden are written from its record.
@MainActor
public final class TableColumnLayout: NSObject {
    /// What the cells seen so far say of a column without a unit (PX-073-G15): it holds figures
    /// once a cell was one, unless a held cell is text. A figure stays seen while the heading
    /// stays, so a column does not turn back to text because its figures became dashes or were
    /// scrolled away; a text cell counts for as long as its row holds it.
    // lc-debt: at most `knownTextLimit` text rows are remembered, so a column loses its text
    // evidence when all of them turn into figures while another one, out of the rows a refresh
    // reads, does not (it is seen again when it is scrolled to); upgrade path: count the text
    // cells of each column where the model's operations are applied.
    @MainActor
    struct Evidence {
        static let knownTextLimit = 16
        var figures = false
        var texts: Set<TableColumnSource.RowKey> = []

        var holdsFigures: Bool { figures && texts.isEmpty }

        mutating func note(_ cell: Value, in row: TableColumnSource.RowKey) {
            guard cell != .null else { return }
            switch TablePresentation.cellKind(of: cell) {
            case .figure: figures = true
            case .text: if texts.count < Self.knownTextLimit { texts.insert(row) }
            case .blank: break
            }
        }
    }

    @MainActor
    private struct Column {
        let identifier: NSUserInterfaceItemIdentifier
        /// The native column that shows it now.
        let native: NSTableColumn
        var title: String
        var unit: Bool
        var evidence = Evidence()
        var numeric = false
        /// Whether a cell that was read showed anything.
        var hasContent = false
        /// Whether a cell that was read held a letter or a digit: a column without one holds
        /// marks beside the names.
        var hasWords = false
        /// The width it was last given, by this layout or by the user; `nil` until it is shown.
        /// Once the user has sized a column this is the user's: only a column without one is
        /// still measured, and only a changed heading widens it.
        var width: CGFloat?
        var heading: CGFloat = 0
        /// The widest measured cell's text, 0 without one (a tree's outline indent included).
        var content: CGFloat = 0
        /// The widest measured cell's text that is not blank (a lone dash): what a numeric
        /// column gives a digit of headroom.
        var figure: CGFloat = 0
    }

    /// The declared columns, in declared order, and the place of each identifier among them.
    private var columns: [Column] = []
    private var places: [NSUserInterfaceItemIdentifier: Int] = [:]
    /// Per column, in declared order: whether it is numeric.
    public var numericColumns: [Bool] { columns.map(\.numeric) }
    /// Whether the user resized a column by hand; the widths are then never computed again.
    public private(set) var userSized = false
    /// Whether the user is dragging a column divider now. Replaceable for tests, which cannot
    /// drag one.
    var isUserResizing: @MainActor (NSTableView) -> Bool = { ($0.headerView?.resizedColumn ?? -1) >= 0 }
    private var source: TableColumnSource?
    private var isApplying = false
    /// Whether the collection is being replaced: its rows are not those of `source` until
    /// `update` brings the new one.
    private var isReplacing = false
    /// Rows that came into the table since the last layout pass and are still to be read.
    private var appearedRows = IndexSet()
    /// Whether the last update found a header: a Tree that loses its headings goes back to the
    /// one autoresizing column it is mounted with.
    private var hadHeader = false
    /// Called in the table's own layout: an inline table that is as high as its rows makes room
    /// for a horizontal scroller that came, went or changed its style. Not called while the
    /// views above the table are being laid out (a clip view's frame changes then): a height
    /// changed there would be taken for laid out.
    var makeRoomForScroller: (@MainActor () -> Void)?
    private weak var table: NSTableView?

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    /// Whether the column declared at `index` is numeric.
    public func isNumeric(column index: Int) -> Bool {
        columns.indices.contains(index) && columns[index].numeric
    }

    private func isNumeric(_ column: NSTableColumn) -> Bool {
        places[column.identifier].map { columns[$0].numeric } ?? false
    }

    /// The column that takes the spare width: the first declared that is not numeric, has a
    /// heading and holds words, else the first that is not numeric and has a heading, else the
    /// first that is not numeric, else the last. Cells without a letter or a digit are marks
    /// beside the names, and the spare width would push the names away from them.
    public func flexibleColumn(of count: Int) -> Int? {
        guard count > 0 else { return nil }
        let texts = (0..<count).filter { !isNumeric(column: $0) }
        let named = texts.filter { columns.indices.contains($0) && Self.holdsWords(columns[$0].title) }
        return named.first { columns[$0].hasWords } ?? named.first ?? texts.first ?? count - 1
    }

    private static func holdsWords(_ text: String) -> Bool {
        text.unicodeScalars.contains(where: CharacterSet.alphanumerics.contains)
    }

    /// Whether the column a reusable cell identifier belongs to is numeric; `nil` when it is no
    /// column's.
    private func kind(for identifier: NSUserInterfaceItemIdentifier, in table: NSTableView) -> Bool? {
        if identifier == OutlineCollectionAdapter.cellIdentifier, let outline = table as? NSOutlineView,
           let column = outline.outlineTableColumn {
            return isNumeric(column)
        }
        if let place = places[identifier] { return columns[place].numeric }
        return table.tableColumn(withIdentifier: identifier) == nil ? nil : false
    }

    /// The cell for `identifier`: the reusable one `made`, or a new label, styled for its column.
    /// Anything that is not a column's cell (a row view, a Tree's outline cell) is `made` as is.
    func cell(_ made: NSView?, for identifier: NSUserInterfaceItemIdentifier, in table: NSTableView) -> NSView? {
        guard let numeric = kind(for: identifier, in: table) else { return made }
        if let made {
            TablePresentation.style(made, numeric: numeric)
            return made
        }
        // What the adapters build when the table has nothing to reuse, with a centred cell.
        let field = TableCellLabel(labelWithString: "")
        field.identifier = identifier
        field.lineBreakMode = .byTruncatingTail
        field.maximumNumberOfLines = 1
        TablePresentation.style(field, numeric: numeric)
        return field
    }

    /// Styles the cells of a row that was just added (a Tree's outline cell is built by its
    /// adapter, not by `cell(_:for:in:)`).
    func styleCells(of rowView: NSTableRowView, in table: NSTableView) {
        for (place, column) in table.tableColumns.enumerated() where place < rowView.numberOfColumns {
            TablePresentation.style(rowView.view(atColumn: place) as? NSView, numeric: isNumeric(column))
        }
    }

    /// Notes a row AppKit just built a view for. A commit reads the rows in view; a row that is
    /// scrolled to later is read when it appears, in the same layout pass, so no figure further
    /// down is cut, a column whose first figure it holds is numeric, and a column that was
    /// hidden for being empty shows its first cell.
    func rowAppeared(_ row: Int, in table: NSTableView) {
        guard source != nil, !columns.isEmpty else { return }
        appearedRows.insert(row)
        table.needsLayout = true
    }

    /// The collection is about to be reconciled with a commit: a layout pass AppKit makes in the
    /// middle of it must not read the new rows by the old declarations. `update` ends this.
    func collectionWillChange() {
        isReplacing = true
    }

    /// Reads the rows noted by `rowAppeared`: they can only widen a column whose kind stays.
    func measureAppearedRows(in table: NSTableView) {
        guard !appearedRows.isEmpty, !isApplying, !isReplacing else { return }
        let indexes = appearedRows
        appearedRows = IndexSet()
        guard let source else { return }
        let rows = indexes.filter { $0 < table.numberOfRows }.compactMap(source.row)
        let empty = columns.filter { !$0.hasContent }.count
        let changed = classify(rows)
        let grew = measure(rows, columns: columnsToMeasure, source: source)
        guard grew || !changed.isEmpty || columns.filter({ !$0.hasContent }).count != empty else { return }
        applyKinds(changed, restyle: !changed.isEmpty, source: source, in: table)
        present(in: table)
    }

    /// Observes what changes the widths without a commit: the table's width, and the user.
    func attach(to table: NSTableView) {
        let center = NotificationCenter.default
        center.removeObserver(self)
        self.table = table
        center.addObserver(
            self, selector: #selector(columnDidResize(_:)), name: NSTableView.columnDidResizeNotification, object: table
        )
        // An outline view posts its own notification for the same thing: without it a Tree
        // never learned that the user had sized a column.
        if table is NSOutlineView {
            center.addObserver(
                self, selector: #selector(columnDidResize(_:)), name: NSOutlineView.columnDidResizeNotification, object: table
            )
        }
        guard let clip = table.superview as? NSClipView else { return }
        clip.postsFrameChangedNotifications = true
        center.addObserver(
            self, selector: #selector(clipFrameDidChange(_:)), name: NSView.frameDidChangeNotification, object: clip
        )
    }

    @objc private func columnDidResize(_ notification: Notification) {
        guard !isApplying, !isReplacing, let table else { return }
        if !userSized, isUserResizing(table) {
            userSized = true
            // The widths are the user's from here on: AppKit's own resizing, which gave the
            // flexible column the spare width, would take them back with the next window resize.
            isApplying = true
            table.columnAutoresizingStyle = .noColumnAutoresizing
            for column in table.tableColumns { column.resizingMask = .userResizingMask }
            isApplying = false
            for index in columns.indices where !columns[index].native.isHidden { columns[index].width = columns[index].native.width }
        }
        guard userSized else { return }
        // Only the column that was resized: another may be wider than its own width just now (a
        // Tree's outline column has a least width).
        if let resized = notification.userInfo?["NSTableColumn"] as? NSTableColumn, let place = places[resized.identifier] {
            columns[place].width = resized.width
        }
        // The user's own widths can leave the columns wider than the table, or fit them again.
        reconcileSidewaysScroller(of: table)
    }

    @objc private func clipFrameDidChange(_ notification: Notification) {
        guard let table else { return }
        present(in: table)
    }

    /// Takes the collection as it is after its rows, headings or units changed.
    func update(_ source: TableColumnSource, in table: NSTableView) {
        let sameRows = self.source.map { $0.modelID == source.modelID } ?? false
        let previous = columns, previousPlaces = places
        self.source = source
        isReplacing = false
        let native = Dictionary(table.tableColumns.map { ($0.identifier, $0) }) { first, _ in first }
        // A column without a heading is known by its place alone, as the adapters know it
        // (`TableCollectionAdapter.claimColumns`).
        let unnamed = Set(
            previous.filter(\.title.isEmpty).map(\.identifier) + table.tableColumns.filter(\.title.isEmpty).map(\.identifier)
        )
        let renamed = Self.renamedColumns(from: previous.map(\.identifier), to: source.columns, unnamed: unnamed)
        columns = source.columns.enumerated().compactMap { index, identifier in
            guard let native = native[identifier] else { return nil }
            var column = Column(
                identifier: identifier, native: native, title: native.title,
                unit: index < source.units.count && source.units[index]
            )
            guard let known = (unnamed.contains(identifier) ? renamed[identifier] : previousPlaces[identifier] ?? renamed[identifier]).map({ previous[$0] }) else { return column }
            column.width = known.width
            // The user's widths stay the user's, but a heading that changed is not cut for it,
            // now or when the column is shown again: a sort arrow the server wrote into it is
            // state and must be readable. Nothing else that is known of a column outlives its
            // heading.
            guard known.title == column.title else {
                if userSized, let width = known.width { column.width = max(width, ceil(native.headerCell.cellSize.width)) }
                return column
            }
            (column.numeric, column.hasContent, column.hasWords) = (known.numeric, known.hasContent, known.hasWords)
            (column.content, column.figure) = (known.content, known.figure)
            guard sameRows else { return column }
            column.evidence.figures = known.evidence.figures
            // A text cell counts only while its row still holds one.
            for row in known.evidence.texts {
                guard let cells = source.cells(row), index < cells.count else { continue }
                column.evidence.note(cells[index], in: row)
            }
            return column
        }
        places = Dictionary(columns.enumerated().map { ($0.element.identifier, $0.offset) }) { first, _ in first }

        // The rows in view; before the table is laid out, its first rows.
        let rowCount = table.numberOfRows
        let visible = table.rows(in: table.visibleRect)
        let shown = visible.length > 0
            ? visible.location..<min(rowCount, visible.location + min(visible.length, TablePresentation.measuredRowLimit))
            : 0..<min(rowCount, TablePresentation.unmeasuredRowCount)
        let rows = shown.compactMap(source.row)
        // A column's kind, and whether it holds anything, is also read from the collection's
        // first rows, wherever it is scrolled.
        let first = (0..<min(rowCount, TablePresentation.classifiedRowLimit)).filter { !shown.contains($0) }.compactMap(source.row)
        let empty = columns.indices.filter { !columns[$0].hasContent }
        let changed = classify(rows + first)
        let toMeasure = columnsToMeasure
        measure(rows, columns: toMeasure, source: source)
        // The first width of a column is for every row that was read: one of the first rows may
        // be what it is shown for.
        let revealed = Set(empty.filter { columns[$0].hasContent })
        measure(first, columns: toMeasure.filter { userSized || revealed.contains($0) }, source: source)
        applyKinds(changed, restyle: !changed.isEmpty || previous.map(\.identifier) != source.columns, source: source, in: table)
        for index in toMeasure {
            // Its alignment, set above, is part of the cell's size.
            columns[index].heading = ceil(columns[index].native.headerCell.cellSize.width)
        }
        if hadHeader, table.headerView == nil { presentWithoutHeadings(table) }
        hadHeader = table.headerView != nil
        present(in: table)
    }

    /// Which of the columns that are no longer declared each new one was: the one that stood in
    /// its place, after the same column that is still declared. A heading that changes (a sort
    /// arrow) keeps its column's width; a column inserted elsewhere is a new one. Those in
    /// `unnamed` have no heading: they are never the same by their identifier, which only numbers
    /// them. Of several in one place they are each other's first, and one that stands where none
    /// was is the first that is left: a column without a heading that moved.
    // lc-debt: a column renamed and moved in one commit (`CPU` second to `CPU ↓` first) counts as
    // a new one and is sized afresh: nothing but the wording ties the two headings together;
    // upgrade path: column identities declared by the server, apart from the headings.
    static func renamedColumns(
        from old: [NSUserInterfaceItemIdentifier], to new: [NSUserInterfaceItemIdentifier],
        unnamed: Set<NSUserInterfaceItemIdentifier> = []
    ) -> [NSUserInterfaceItemIdentifier: Int] {
        let kept = Set(old).intersection(new).subtracting(unnamed)
        var gone: [NSUserInterfaceItemIdentifier?: [Int]] = [:]
        var before: NSUserInterfaceItemIdentifier?
        for (place, identifier) in old.enumerated() {
            if kept.contains(identifier) { before = identifier } else { gone[before, default: []].append(place) }
        }
        var renamed: [NSUserInterfaceItemIdentifier: Int] = [:]
        before = nil
        for identifier in new {
            if kept.contains(identifier) {
                before = identifier
            } else if let places = gone[before], !places.isEmpty {
                let alike = places.firstIndex { unnamed.contains(old[$0]) == unnamed.contains(identifier) }
                renamed[identifier] = gone[before]?.remove(at: alike ?? 0)
            }
        }
        var left = gone.values.joined().filter { unnamed.contains(old[$0]) }.sorted()
        for identifier in new where unnamed.contains(identifier) && renamed[identifier] == nil && !left.isEmpty {
            renamed[identifier] = left.removeFirst()
        }
        return renamed
    }

    /// Reads what `rows` say of each column's kind; returns the columns whose kind changed.
    private func classify(_ rows: [TableColumnSource.Row]) -> Set<Int> {
        var changed: Set<Int> = []
        for index in columns.indices {
            var column = columns[index]
            for row in rows where index < row.cells.count {
                column.evidence.note(row.cells[index], in: row.key)
                guard !column.hasWords else { continue }
                let text = CollectionCells.cellString(from: row.cells[index])
                column.hasContent = column.hasContent || !text.isEmpty
                column.hasWords = Self.holdsWords(text)
            }
            let numeric = column.unit || column.evidence.holdsFigures
            if numeric != column.numeric {
                column.numeric = numeric
                // Measured in the other kind's font: it starts over (`applyKinds`).
                (column.content, column.figure) = (0, 0)
                changed.insert(index)
            }
            columns[index] = column
        }
        return changed
    }

    /// The columns `fit` may still give a width: every one, or, once the user has sized a
    /// column, those that have none yet. No text of any other is measured.
    private var columnsToMeasure: [Int] {
        columns.indices.filter { !userSized || columns[$0].width == nil }
    }

    /// How many cells were measured: a measure costs a text layout, and tests hold it down.
    private(set) var measuredCellCount = 0
    /// The widths already measured, by font and text: most cells a commit brings say what they
    /// said before. It keeps no text longer than `measuredTextLimit` UTF-8 bytes, and is emptied
    /// when it holds `measuredWidthLimit`.
    private(set) var measuredWidths: [MeasuredText: CGFloat] = [:]
    static let measuredWidthLimit = 2048, measuredTextLimit = 256
    struct MeasuredText: Hashable {
        let numeric: Bool
        let text: String
    }

    private func textWidth(_ text: String, numeric: Bool) -> CGFloat {
        let key = MeasuredText(numeric: numeric, text: text)
        if let known = measuredWidths[key] { return known }
        measuredCellCount += 1
        let font = numeric ? TablePresentation.numericFont : TablePresentation.textFont
        let width = ceil((text as NSString).size(withAttributes: [.font: font]).width)
        guard text.utf8.count <= Self.measuredTextLimit else { return width }
        if measuredWidths.count >= Self.measuredWidthLimit { measuredWidths = [:] }
        measuredWidths[key] = width
        return width
    }

    /// Widens the columns declared at `indexes` for the cells of `rows`; never narrows one.
    /// Returns whether one grew.
    @discardableResult
    private func measure(_ rows: [TableColumnSource.Row], columns indexes: [Int], source: TableColumnSource) -> Bool {
        var grew = false
        for index in indexes {
            var column = columns[index]
            for row in rows where index < row.cells.count {
                let text = CollectionCells.cellString(from: row.cells[index])
                guard !text.isEmpty else { continue }
                var width = textWidth(text, numeric: column.numeric)
                if index == 0, let indentation = source.outlineIndentation { width += indentation(row.level) }
                column.content = max(column.content, width)
                if !TablePresentation.isBlank(text) { column.figure = max(column.figure, width) }
            }
            guard (column.content, column.figure) != (columns[index].content, columns[index].figure) else { continue }
            columns[index] = column
            grew = true
        }
        return grew
    }

    /// Aligns the headings, and with `restyle` the cells AppKit holds views for as they are
    /// (§23); measures those rows for the columns whose kind `changed`, in their new font.
    private func applyKinds(_ changed: Set<Int>, restyle: Bool, source: TableColumnSource, in table: NSTableView) {
        for column in table.tableColumns {
            let alignment: NSTextAlignment = isNumeric(column) ? .right : .left
            if column.headerCell.alignment != alignment {
                column.headerCell.alignment = alignment
                table.headerView?.needsDisplay = true
            }
        }
        guard restyle else { return }
        var realized: [TableColumnSource.Row] = []
        table.enumerateAvailableRowViews { rowView, row in
            self.styleCells(of: rowView, in: table)
            if row >= 0, row < table.numberOfRows, let sample = source.row(row) { realized.append(sample) }
        }
        measure(realized, columns: columnsToMeasure.filter(changed.contains), source: source)
    }

    /// The columns, their widths and the sideways scroller for the table as it is now.
    private func present(in table: NSTableView) {
        fit(table)
        reconcileSidewaysScroller(of: table)
    }

    /// A Tree whose `columns` were cleared is what a mount without them gives: no header, and
    /// one column as wide as the tree.
    private func presentWithoutHeadings(_ table: NSTableView) {
        isApplying = true
        defer { isApplying = false }
        userSized = false
        for index in columns.indices { columns[index].width = nil }
        if let scroll = table.enclosingScrollView, scroll.hasHorizontalScroller {
            scroll.hasHorizontalScroller = false
            scroll.tile()
        }
        table.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        for column in table.tableColumns {
            column.isHidden = false
            column.resizingMask = .autoresizingMask
        }
        table.sizeLastColumnToFit()
        table.needsLayout = true
    }

    /// What one column asks of the table's width (PX-073-G15): the width it wants, the width it
    /// has once its padding is down to the least, and the width it never goes below.
    struct ColumnDemand: Equatable {
        var natural: CGFloat
        var tight: CGFloat
        var floor: CGFloat

        /// A hidden column's: nothing.
        static let none = ColumnDemand(natural: 0, tight: 0, floor: 0)

        /// - `heading`: the heading's width; no column is narrower.
        /// - `content`: the widest measured cell's text, 0 without one.
        /// - `figure`: the widest measured cell's text that is not blank, 0 without one.
        ///
        /// A numeric column is rigid: its heading, or its widest figure with one digit of
        /// headroom (figures are tabular, so a value that gains a digit still fits) and the
        /// padding, whichever is wider; a column of dashes only is its heading (or the dash).
        /// It gives nothing up, so no figure is ever cut. A text column wants its content
        /// (at most `maximumMeasuredWidth`) with the padding and gives the padding up down to
        /// `leastCellPadding`; only the flexible column, which holds the names, then gives up
        /// content, down to `readableTextWidth` of it. Every other text column keeps its
        /// content: the table scrolls sideways before a cell of it is cut.
        @MainActor
        static func column(
            heading: CGFloat, content: CGFloat, figure: CGFloat, numeric: Bool, flexible: Bool
        ) -> ColumnDemand {
            if numeric {
                let figures = figure > 0 ? figure + TablePresentation.digitWidth + TablePresentation.cellPadding : 0
                let blanks = content > 0 ? content + TablePresentation.cellPadding : 0
                let width = max(heading, figures, blanks)
                return ColumnDemand(natural: width, tight: width, floor: width)
            }
            let most = TablePresentation.maximumMeasuredWidth
            let natural = max(heading, content > 0 ? min(content + TablePresentation.cellPadding, most) : 0)
            let tight = max(heading, content > 0 ? min(content + TablePresentation.leastCellPadding, most) : 0)
            let floor = flexible ? max(heading, min(tight, TablePresentation.readableTextWidth)) : tight
            return ColumnDemand(natural: natural, tight: tight, floor: floor)
        }
    }

    /// The widths of the columns for `available` points. With room for what every column
    /// wants, the flexible column takes the rest. Without it: first the columns' padding goes
    /// down to the least that keeps a cell's text off its neighbour's, in proportion; then the
    /// flexible column gives up content towards its floor (no other text column has any to give:
    /// its floor is its content). A numeric column's three widths are one, so it is never touched. What still does not fit is left wider than
    /// `available`: the table then scrolls sideways.
    static func distribute(_ demands: [ColumnDemand], flexible: Int, available: CGFloat) -> [CGFloat] {
        var widths = demands.map(\.natural)
        var deficit = widths.reduce(0, +) - available
        guard deficit > 0 else {
            if widths.indices.contains(flexible) { widths[flexible] += (-deficit).rounded(.down) }
            return widths
        }
        for bound in [\ColumnDemand.tight, \ColumnDemand.floor] {
            let room = widths.indices.map { max(0, widths[$0] - demands[$0][keyPath: bound]) }
            let total = room.reduce(0, +)
            guard total > 0 else { continue }
            let share = min(1, deficit / total)
            for index in widths.indices {
                widths[index] -= room[index] * share
            }
            deficit -= total * share
            if deficit <= 0.001 { break }
        }
        // Whole points, and never below a floor (every floor is a whole number of points).
        return widths.indices.map { max(demands[$0].floor, widths[$0].rounded(.down)) }
    }

    /// The clip view's width less what the table's style puts beside its columns and the gap
    /// each shown column carries.
    private func availableWidth(in table: NSTableView, clip: NSClipView, shown: Int) -> CGFloat {
        let inset = table.numberOfColumns > 0 ? max(0, table.rect(ofColumn: 0).minX) : 0
        return clip.bounds.width - 2 * inset - CGFloat(shown) * table.intercellSpacing.width
    }

    /// Whether the shown columns are wider than the table's clip view.
    public func columnsOverflow(_ table: NSTableView) -> Bool {
        guard let clip = table.enclosingScrollView?.contentView, clip.bounds.width > 1 else { return false }
        let shown = table.tableColumns.filter { !$0.isHidden }
        guard !shown.isEmpty else { return false }
        return shown.map(\.width).reduce(0, +) > availableWidth(in: table, clip: clip, shown: shown.count) + 0.5
    }

    /// The table's scroll view shows a horizontal scroller when, and only when, its columns are
    /// wider than its clip view (PX-073-G15): what does not fit scrolls sideways, header and
    /// all, whoever sized the columns. A table without a header is not sized here and is left
    /// alone.
    func reconcileSidewaysScroller(of table: NSTableView) {
        guard table.headerView != nil, let scroll = table.enclosingScrollView,
              scroll.contentView.bounds.width > 1 else { return }
        let sideways = columnsOverflow(table)
        if scroll.hasHorizontalScroller != sideways {
            scroll.hasHorizontalScroller = sideways
        }
        table.needsLayout = true
    }

    /// Shows the columns that have something to read and gives each its width for the table's
    /// current width. Does nothing before the table has a width or while the user drags a
    /// divider. Once the user has sized a column no width changes; only a column that has not
    /// been given one, because it is new or was never shown, gets its own.
    func fit(_ table: NSTableView) {
        guard !isApplying, !isReplacing, table.headerView != nil, !isUserResizing(table),
              let clip = table.enclosingScrollView?.contentView, clip.bounds.width > 1,
              columns.count == table.numberOfColumns, let flexible = flexibleColumn(of: columns.count) else { return }
        isApplying = true
        defer { isApplying = false }
        // A column with no heading and nothing in its measured cells is not shown: it would be
        // a sliver with a divider and nothing to read. It returns with its heading or a cell,
        // whoever sized the columns.
        let empty = columns.indices.map { $0 != flexible && columns[$0].title.isEmpty && !columns[$0].hasContent }
        let demands = columns.enumerated().map { index, column -> ColumnDemand in
            guard !empty[index] else { return .none }
            return .column(
                // A column's own least width (an outline column's) is a floor like its heading.
                heading: max(column.heading, column.native.minWidth), content: column.content, figure: column.figure,
                numeric: column.numeric, flexible: index == flexible
            )
        }
        for (index, column) in columns.enumerated() where column.native.isHidden != empty[index] {
            column.native.isHidden = empty[index]
        }
        let widths: [CGFloat]
        // The column AppKit's own resizing may change while the table is resized live, so that
        // it agrees with this: none while the columns are wider than the table (nothing is spare,
        // and it must not squeeze the flexible column to make them fit), or the user's.
        var elastic: Int?
        if userSized {
            widths = columns.indices.map { columns[$0].width ?? demands[$0].natural }
        } else {
            let available = availableWidth(in: table, clip: clip, shown: empty.filter { !$0 }.count)
            widths = Self.distribute(demands, flexible: flexible, available: available)
            if widths.reduce(0, +) <= available + 0.5 { elastic = flexible }
            if table.columnAutoresizingStyle != .uniformColumnAutoresizingStyle {
                table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
            }
        }
        for index in columns.indices where !empty[index] {
            let native = columns[index].native
            let mask: NSTableColumn.ResizingOptions = index == elastic
                ? [.autoresizingMask, .userResizingMask] : [.userResizingMask]
            if native.resizingMask != mask { native.resizingMask = mask }
            if native.maxWidth < 100_000 { native.maxWidth = 100_000 }
            let width = max(native.minWidth, widths[index])
            if abs(native.width - width) > 0.5 { native.width = width }
            columns[index].width = widths[index]
        }
    }
}

/// The native view of a standard Table.
@MainActor
public final class SemanticTableView: NSTableView, ColumnPresentingTable {
    public let columnLayout = TableColumnLayout()

    public override func makeView(withIdentifier identifier: NSUserInterfaceItemIdentifier, owner: Any?) -> NSView? {
        columnLayout.cell(super.makeView(withIdentifier: identifier, owner: owner), for: identifier, in: self)
    }

    public override func didAdd(_ rowView: NSTableRowView, forRow row: Int) {
        super.didAdd(rowView, forRow: row)
        columnLayout.styleCells(of: rowView, in: self)
        columnLayout.rowAppeared(row, in: self)
    }

    public override func layout() {
        super.layout()
        columnLayout.measureAppearedRows(in: self)
        columnLayout.makeRoomForScroller?()
    }

    public override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        columnLayout.attach(to: self)
    }
}

/// The native view of a standard Tree.
@MainActor
public final class SemanticOutlineView: NSOutlineView, ColumnPresentingTable {
    public let columnLayout = TableColumnLayout()

    public override func makeView(withIdentifier identifier: NSUserInterfaceItemIdentifier, owner: Any?) -> NSView? {
        columnLayout.cell(super.makeView(withIdentifier: identifier, owner: owner), for: identifier, in: self)
    }

    public override func didAdd(_ rowView: NSTableRowView, forRow row: Int) {
        super.didAdd(rowView, forRow: row)
        columnLayout.styleCells(of: rowView, in: self)
        columnLayout.rowAppeared(row, in: self)
    }

    public override func layout() {
        super.layout()
        columnLayout.measureAppearedRows(in: self)
        columnLayout.makeRoomForScroller?()
    }

    public override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        columnLayout.attach(to: self)
    }
}

extension ControlFactory {
    /// Tells the `TableColumnLayout` of a Table or Tree which columns the node declares, which
    /// of them name a unit, and where to read the rows the collection's adapter holds. Called
    /// after every change of the collection's rows, columns or `column_units`, and of the label
    /// that is the heading of a Table without columns, once the adapter holds the same commit
    /// (`LayoutRenderer.apply`): new declarations are never read against old rows.
    // lc-debt: every refresh reads up to `measuredRowLimit` rows of every column again (one
    // string measure per cell); upgrade path: read only the rows a model operation changed.
    func refreshColumnPresentation(in handle: RenderHandle, for node: Node, store: SemanticStore?) {
        guard handle.nodeType == .table || handle.nodeType == .tree,
              let table = (handle.view as? NSScrollView)?.documentView as? NSTableView,
              let layout = (table as? ColumnPresentingTable)?.columnLayout else { return }
        let titles = node.getProperty(.columns)?.asList?.compactMap { $0.asString } ?? []
        let columns = titles.isEmpty
            ? table.tableColumns.map(\.identifier) : TableCollectionAdapter.columnIdentifiers(for: titles)
        let units = node.getProperty(.columnUnits).flatMap { try? parseColumnUnits($0).get() } ?? []
        let tableAdapter = handle.modelAdapter as? TableCollectionAdapter
        let outlineAdapter = handle.modelAdapter as? OutlineCollectionAdapter
        /// The model as the adapter shows it, so a row here is the row of the table.
        let model: () -> Model? = { [weak tableAdapter, weak outlineAdapter] in tableAdapter?.model ?? outlineAdapter?.model }
        let inline = node.modelRef == nil ? (node.getProperty(.items)?.asList ?? []) : []

        func cells(_ value: Value) -> [Value] {
            if case .list(let items) = value { return items }
            return [value]
        }
        var outlineIndentation: ((Int) -> CGFloat)?
        if outlineAdapter?.isHierarchical == true, let perLevel = (table as? NSOutlineView)?.indentationPerLevel {
            outlineIndentation = { CGFloat($0) * perLevel + TablePresentation.disclosureWidth }
        }
        // Looked up row by row: the model's cache is neither sorted nor copied for a refresh.
        layout.update(TableColumnSource(
            columns: columns,
            units: units.map { $0 != .none },
            modelID: node.modelRef,
            row: { [weak outlineAdapter] row in
                if let model = model() {
                    let index = outlineAdapter?.modelIndex(forRow: row) ?? UInt64(row)
                    guard let item = model.getItemByIndex(index) else { return nil }
                    return .init(
                        key: .item(item.itemID), cells: cells(item.value), level: outlineAdapter?.outlineLevel(forRow: row) ?? 0
                    )
                }
                return inline.indices.contains(row) ? .init(key: .inline(row), cells: cells(inline[row]), level: 0) : nil
            },
            cells: { key in
                switch key {
                case .item(let id): model()?.getItemById(id).map { cells($0.value) }
                case .inline(let row): inline.indices.contains(row) ? cells(inline[row]) : nil
                }
            },
            outlineIndentation: outlineIndentation
        ), in: table)
        layout.makeRoomForScroller = { [weak tableAdapter, weak outlineAdapter, weak table] in
            guard let table else { return }
            tableAdapter?.refreshFitHeight(of: table)
            outlineAdapter?.refreshFitHeight(of: table)
        }
    }
}
