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
//   of them is a number or a figure string (`TablePresentation.holdsFigures`; a name such as
//   `3proxy` or `nvme0n1` and a date such as `2026-12-30` are text, and a column with no rows
//   yet and no unit is text until rows arrive). A numeric column's cells and heading are
//   right-aligned and its cells use tabular (monospaced-digit) figures. Every other column
//   stays left-aligned. Setting, changing or clearing `column_units` restyles the existing
//   cells in place.
// - Column widths: each column is as wide as its heading and the cells of the rows in view
//   (the first rows before the table is laid out); a text column at most
//   `maximumMeasuredWidth`. The first column that is not numeric takes the spare width; when
//   every column is numeric the last one does.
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
// - A column with
//   no heading and nothing in its measured cells is hidden until it has either. Widths are computed again when rows or headings change and when the
//   table's width changes; a column only widens for new rows (it never narrows while its
//   heading stays, so a refreshing figure does not make the columns jitter), and it starts over
//   when its heading changes. Nothing is computed while the user drags a column divider, and
//   never again once the user has resized a column by hand: the widths are then the user's.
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

    /// Whether a column that names no unit is numeric by what it holds (PX-073-G15): none of
    /// `cells` (its held cells, nulls left out) is text, and at least one is a figure.
    static func holdsFigures(_ cells: [Value]) -> Bool {
        var figures = false
        for cell in cells {
            switch cellKind(of: cell) {
            case .text: return false
            case .figure: figures = true
            case .blank: break
            }
        }
        return figures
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

/// Which columns of one table are numeric and how wide each is. Owned by the table view.
@MainActor
public final class TableColumnLayout: NSObject {
    /// Per column, in column order: whether it is numeric.
    public private(set) var numericColumns: [Bool] = []
    /// Whether the user resized a column by hand; the widths are then never computed again.
    public private(set) var userSized = false
    /// Whether the user is dragging a column divider now. Replaceable for tests, which cannot
    /// drag one.
    var isUserResizing: @MainActor (NSTableView) -> Bool = { ($0.headerView?.resizedColumn ?? -1) >= 0 }
    private struct Natural {
        var title: String
        var numeric: Bool
        var heading: CGFloat
        /// The widest measured cell's text, 0 without one (a tree's outline indent included).
        var content: CGFloat
        /// The widest measured cell's text that is not blank (a lone dash): what a numeric
        /// column gives a digit of headroom.
        var figure: CGFloat
    }
    private var naturals: [NSUserInterfaceItemIdentifier: Natural] = [:]
    /// The heading each column had at the last update, by column object: a column keeps its
    /// object when its heading changes, though not its identifier. Weak keys, so a removed
    /// column leaves with its entry.
    private let lastHeadings = NSMapTable<NSTableColumn, NSString>.weakToStrongObjects()
    private var isApplying = false
    /// The cell strings of a row as the table's adapter holds it now and its outline level;
    /// `nil` for a row that is not loaded. Set by `ControlFactory.refreshColumnPresentation`.
    var rowSample: (@MainActor (Int) -> (cells: [String], level: Int)?)?
    /// Rows that came into the table since the last layout pass and are still to be measured.
    private var appearedRows = IndexSet()
    /// What a tree-shaped outline puts before its first column's text at a level; `nil` for
    /// every other table.
    var outlineIndentation: (@MainActor (Int) -> CGFloat)?
    private weak var table: NSTableView?
    private weak var observedClip: NSView?

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    public func isNumeric(column index: Int) -> Bool {
        index >= 0 && index < numericColumns.count && numericColumns[index]
    }

    /// The column that takes the spare width: the first that is not numeric, else the last.
    public func flexibleColumn(of count: Int) -> Int? {
        guard count > 0 else { return nil }
        return (0..<count).first { !isNumeric(column: $0) } ?? count - 1
    }

    /// The column a reusable cell identifier belongs to, if it is a column's.
    func column(for identifier: NSUserInterfaceItemIdentifier, in table: NSTableView) -> Int? {
        if identifier == OutlineCollectionAdapter.cellIdentifier, let outline = table as? NSOutlineView,
           let column = outline.outlineTableColumn {
            return table.tableColumns.firstIndex(of: column)
        }
        let index = table.column(withIdentifier: identifier)
        return index >= 0 ? index : nil
    }

    /// The cell for `identifier`: the reusable one `made`, or a new label, styled for its column.
    /// Anything that is not a column's cell (a row view, a Tree's outline cell) is `made` as is.
    func cell(_ made: NSView?, for identifier: NSUserInterfaceItemIdentifier, in table: NSTableView) -> NSView? {
        guard let column = column(for: identifier, in: table) else { return made }
        if let made {
            TablePresentation.style(made, numeric: isNumeric(column: column))
            return made
        }
        // What the adapters build when the table has nothing to reuse, with a centred cell.
        let field = TableCellLabel(labelWithString: "")
        field.identifier = identifier
        field.lineBreakMode = .byTruncatingTail
        field.maximumNumberOfLines = 1
        TablePresentation.style(field, numeric: isNumeric(column: column))
        return field
    }

    /// Styles the cells of a row that was just added (a Tree's outline cell is built by its
    /// adapter, not by `cell(_:for:in:)`).
    func styleCells(of rowView: NSTableRowView, in table: NSTableView) {
        for column in 0..<min(rowView.numberOfColumns, table.numberOfColumns) {
            TablePresentation.style(rowView.view(atColumn: column) as? NSView, numeric: isNumeric(column: column))
        }
    }

    /// Notes a row AppKit just built a view for. A commit measures the rows in view; a row that
    /// is scrolled to later is measured when it appears, in the same layout pass, so no figure
    /// further down is cut and a column that was hidden for being empty shows its first cell.
    func rowAppeared(_ row: Int, in table: NSTableView) {
        guard !userSized, rowSample != nil, !naturals.isEmpty else { return }
        appearedRows.insert(row)
        table.needsLayout = true
    }

    /// Widens the columns for the rows noted by `rowAppeared`; never narrows one.
    func measureAppearedRows(in table: NSTableView) {
        guard !appearedRows.isEmpty, !isApplying else { return }
        let rows = appearedRows
        appearedRows = IndexSet()
        guard !userSized, let rowSample else { return }
        let columns = table.tableColumns
        var grew = false
        for row in rows where row < table.numberOfRows {
            guard let sample = rowSample(row) else { continue }
            for (index, text) in sample.cells.prefix(columns.count).enumerated() where !text.isEmpty {
                guard var natural = naturals[columns[index].identifier] else { continue }
                let font = natural.numeric ? TablePresentation.numericFont : TablePresentation.textFont
                var width = ceil((text as NSString).size(withAttributes: [.font: font]).width)
                if index == 0, let outlineIndentation {
                    width += outlineIndentation(sample.level)
                }
                let figure = TablePresentation.isBlank(text) ? 0 : width
                guard width > natural.content || figure > natural.figure else { continue }
                natural.content = max(natural.content, width)
                natural.figure = max(natural.figure, figure)
                naturals[columns[index].identifier] = natural
                grew = true
            }
        }
        guard grew else { return }
        fit(table)
        reconcileSidewaysScroller(of: table)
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
        observedClip = clip
        center.addObserver(
            self, selector: #selector(clipFrameDidChange(_:)), name: NSView.frameDidChangeNotification, object: clip
        )
    }

    @objc private func columnDidResize(_ notification: Notification) {
        guard !isApplying, let table else { return }
        if isUserResizing(table) { userSized = true }
        // The user's own widths can leave the columns wider than the table, or fit them again.
        if userSized { reconcileSidewaysScroller(of: table) }
    }

    @objc private func clipFrameDidChange(_ notification: Notification) {
        guard let table else { return }
        fit(table)
        reconcileSidewaysScroller(of: table)
    }

    /// Takes the columns' kinds and the cells to measure after rows, headings or units changed.
    /// `samples[column]` are the cell strings of the measured rows; `outlineIndent` is added to
    /// the first column of a tree-shaped outline.
    func update(numeric: [Bool], samples: [[String]], outlineIndent: CGFloat, in table: NSTableView) {
        let changed = numeric != numericColumns
        numericColumns = numeric
        let columns = table.tableColumns
        for (index, column) in columns.enumerated() {
            let alignment: NSTextAlignment = isNumeric(column: index) ? .right : .left
            if column.headerCell.alignment != alignment {
                column.headerCell.alignment = alignment
                table.headerView?.needsDisplay = true
            }
        }
        if changed {
            // The cells AppKit already holds views for are restyled as they are (§23).
            table.enumerateAvailableRowViews { rowView, _ in
                self.styleCells(of: rowView, in: table)
            }
        }
        // A column hidden for being empty is shown again as soon as it has a heading, whoever
        // sized the columns.
        for column in columns where column.isHidden && !column.title.isEmpty {
            column.isHidden = false
        }
        // The user's widths stay the user's, but a heading that changed is not cut for it
        // (PX-073-G15): a sort arrow the server wrote into it is state and must be readable.
        if userSized {
            isApplying = true
            for column in columns where !column.isHidden {
                guard let previous = lastHeadings.object(forKey: column), previous as String != column.title else { continue }
                let needed = ceil(column.headerCell.cellSize.width)
                if column.width < needed { column.width = needed }
            }
            isApplying = false
        }
        for column in columns {
            lastHeadings.setObject(column.title as NSString, forKey: column)
        }
        guard !userSized else {
            reconcileSidewaysScroller(of: table)
            return
        }
        var kept: [NSUserInterfaceItemIdentifier: Natural] = [:]
        for (index, column) in columns.enumerated() {
            let isNumber = isNumeric(column: index)
            let font = isNumber ? TablePresentation.numericFont : TablePresentation.textFont
            var content: CGFloat = 0
            var figure: CGFloat = 0
            if index < samples.count {
                for text in samples[index] where !text.isEmpty {
                    let width = ceil((text as NSString).size(withAttributes: [.font: font]).width)
                    content = max(content, width)
                    if !TablePresentation.isBlank(text) { figure = max(figure, width) }
                }
            }
            if index == 0, outlineIndent > 0 {
                content += outlineIndent
                if figure > 0 { figure += outlineIndent }
            }
            var natural = Natural(
                title: column.title, numeric: isNumber,
                heading: ceil(column.headerCell.cellSize.width), content: content, figure: figure
            )
            // A column only widens while its heading stays: a refreshing figure does not make
            // the columns jitter.
            if let previous = naturals[column.identifier], previous.title == natural.title,
               previous.numeric == natural.numeric {
                natural.content = max(previous.content, natural.content)
                natural.figure = max(previous.figure, natural.figure)
            }
            kept[column.identifier] = natural
        }
        naturals = kept
        fit(table)
        reconcileSidewaysScroller(of: table)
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
    }

    /// Gives each column its width for the table's current width. Does nothing before the table
    /// has a width, while the user drags a divider, or once the user has sized a column.
    func fit(_ table: NSTableView) {
        guard !userSized, !isApplying, table.headerView != nil, !isUserResizing(table),
              let clip = table.enclosingScrollView?.contentView, clip.bounds.width > 1 else { return }
        let columns = table.tableColumns
        guard !columns.isEmpty, let flexible = flexibleColumn(of: columns.count),
              columns.allSatisfy({ naturals[$0.identifier] != nil }) else { return }
        isApplying = true
        defer { isApplying = false }
        // A column with no heading and nothing in its measured cells is not shown: it would be
        // a sliver with a divider and nothing to read. It returns with its heading or a cell.
        let empty = columns.indices.map { index -> Bool in
            guard index != flexible, let natural = naturals[columns[index].identifier] else { return false }
            return natural.title.isEmpty && natural.content == 0
        }
        for (index, column) in columns.enumerated() where column.isHidden != empty[index] {
            column.isHidden = empty[index]
        }
        let shown = empty.filter { !$0 }.count
        let available = availableWidth(in: table, clip: clip, shown: shown)
        let demands = columns.enumerated().map { index, column -> ColumnDemand in
            guard !empty[index], let natural = naturals[column.identifier] else { return .none }
            return .column(
                // A column's own least width (an outline column's) is a floor like its heading.
                heading: max(natural.heading, column.minWidth), content: natural.content, figure: natural.figure,
                numeric: natural.numeric, flexible: index == flexible
            )
        }
        let widths = Self.distribute(demands, flexible: flexible, available: available)
        let overflows = widths.reduce(0, +) > available + 0.5
        // AppKit's own resizing agrees with this while the table is resized live.
        if table.columnAutoresizingStyle != .uniformColumnAutoresizingStyle {
            table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        }
        for (index, column) in columns.enumerated() where !empty[index] {
            // While the columns are wider than the table nothing is spare: AppKit must not
            // squeeze the flexible column to make them fit.
            let mask: NSTableColumn.ResizingOptions = index == flexible && !overflows
                ? [.autoresizingMask, .userResizingMask] : [.userResizingMask]
            if column.resizingMask != mask { column.resizingMask = mask }
            if index == flexible, column.maxWidth < 100_000 { column.maxWidth = 100_000 }
            let width = max(column.minWidth, widths[index])
            if abs(column.width - width) > 0.5 { column.width = width }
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
    }

    public override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        columnLayout.attach(to: self)
    }
}

extension ControlFactory {
    /// Reads from the replica which columns of a Table or Tree are numeric and the cells to
    /// measure, and hands both to the table's `TableColumnLayout`. Called after every change
    /// of the collection's rows, columns or `column_units`.
    // lc-debt: every refresh measures up to `measuredRowLimit` rows of every column again (one
    // string measure per cell); upgrade path: measure only the rows a model operation changed.
    func refreshColumnPresentation(in handle: RenderHandle, for node: Node, store: SemanticStore?) {
        guard handle.nodeType == .table || handle.nodeType == .tree,
              let table = (handle.view as? NSScrollView)?.documentView as? NSTableView,
              let layout = (table as? ColumnPresentingTable)?.columnLayout else { return }
        let columnCount = table.tableColumns.count
        let units = node.getProperty(.columnUnits).flatMap { try? parseColumnUnits($0).get() } ?? []
        let model = node.modelRef.flatMap { store?.getModel($0) }
        let inline = model == nil ? (node.getProperty(.items)?.asList ?? []) : []
        let outlineAdapter = handle.modelAdapter as? OutlineCollectionAdapter

        func cells(_ value: Value) -> [Value] {
            if case .list(let items) = value { return items }
            return [value]
        }
        // A unit decides first; without one, the cells the collection holds decide.
        let held: [[Value]] = model.map { model in
            model.iterCachedItems().prefix(TablePresentation.classifiedRowLimit).map { cells($0.1.value) }
        } ?? inline.prefix(TablePresentation.classifiedRowLimit).map(cells)
        let numeric = (0..<columnCount).map { column -> Bool in
            if column < units.count, units[column] != .none { return true }
            let present = held.compactMap { row in
                column < row.count && row[column] != .null ? row[column] : nil
            }
            return TablePresentation.holdsFigures(present)
        }

        var samples = [[String]](repeating: [], count: columnCount)
        var deepest: UInt64 = 0
        if !layout.userSized, columnCount > 0 {
            // The rows in view; before the table is laid out, its first rows.
            let rowCount = table.numberOfRows
            let visible = table.rows(in: table.visibleRect)
            let range = visible.length > 0
                ? visible.location..<min(rowCount, visible.location + min(visible.length, TablePresentation.measuredRowLimit))
                : 0..<min(rowCount, TablePresentation.unmeasuredRowCount)
            for row in range {
                let value: Value?
                if let model {
                    let index = outlineAdapter.map { $0.modelIndex(forRow: row) } ?? UInt64(row)
                    let item = model.getItemByIndex(index)
                    value = item?.value
                    if let item, outlineAdapter?.isHierarchical == true {
                        deepest = max(deepest, UInt64(item.treeDepth))
                    }
                } else {
                    value = row < inline.count ? inline[row] : nil
                }
                guard let value else { continue }
                for (column, cell) in cells(value).prefix(columnCount).enumerated() {
                    samples[column].append(CollectionCells.cellString(from: cell))
                }
            }
        }
        var outlineIndent: CGFloat = 0
        layout.outlineIndentation = nil
        if outlineAdapter?.isHierarchical == true, let outline = table as? NSOutlineView {
            let perLevel = outline.indentationPerLevel
            let indentation: @MainActor (Int) -> CGFloat = { CGFloat($0) * perLevel + TablePresentation.disclosureWidth }
            layout.outlineIndentation = indentation
            outlineIndent = indentation(Int(clamping: deepest))
        }
        // Rows scrolled to later are measured as they appear, from what the adapter holds then.
        let modelBacked = model != nil
        if let outlineAdapter {
            layout.rowSample = { [weak outlineAdapter, weak table] row in
                guard let outlineAdapter,
                      let item = (table as? NSOutlineView)?.item(atRow: row) as? OutlineCollectionAdapter.Item,
                      !modelBacked || item.itemID != nil else { return nil }
                return (item.cells, outlineAdapter.outlineLevel(forRow: row))
            }
        } else if let tableAdapter = handle.modelAdapter as? TableCollectionAdapter {
            layout.rowSample = { [weak tableAdapter] row in
                guard let content = tableAdapter?.rowContent(at: row),
                      !modelBacked || content.itemID != nil else { return nil }
                return (content.cells, 0)
            }
        }
        layout.update(numeric: numeric, samples: samples, outlineIndent: outlineIndent, in: table)
    }
}
