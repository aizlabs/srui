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
//   without one, when the cells the collection holds for it are numbers (integer or float
//   values; a column with no rows yet and no unit is text until rows arrive). A numeric
//   column's cells and heading are right-aligned and its cells use tabular (monospaced-digit)
//   figures. Every other column stays left-aligned. Setting, changing or clearing
//   `column_units` restyles the existing cells in place.
// - Column widths: each column is as wide as its heading and the cells of the rows in view
//   (the first rows before the table is laid out), at most `maximumMeasuredWidth`. The first
//   column that is not numeric takes the spare width; when every column is numeric the last one
//   does. When the table is narrower than its columns ask for, they give up their content
//   width in proportion before any heading is cut, and the flexible column keeps
//   `readableTextWidth` of its content; what still does not fit scrolls sideways. A column with
//   no heading and nothing in its measured cells is hidden until it has either. Widths are computed again when rows or headings change and when the
//   table's width changes; a column only widens for new rows (it never narrows while its
//   heading stays, so a refreshing figure does not make the columns jitter), and it starts over
//   when its heading changes. Nothing is computed while the user drags a column divider, and
//   never again once the user has resized a column by hand: the widths are then the user's.
// - Sort indicators are not drawn here: the server writes them into the heading text.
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
    /// The disclosure control of a tree-shaped outline cell.
    static let disclosureWidth: CGFloat = 18

    static func applyChrome(to tableView: NSTableView) {
        tableView.rowHeight = rowHeight
        tableView.usesAlternatingRowBackgroundColors = true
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
        var content: CGFloat
    }
    private var naturals: [NSUserInterfaceItemIdentifier: Natural] = [:]
    private var isApplying = false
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

    /// Observes what changes the widths without a commit: the table's width, and the user.
    func attach(to table: NSTableView) {
        let center = NotificationCenter.default
        center.removeObserver(self)
        self.table = table
        center.addObserver(
            self, selector: #selector(columnDidResize(_:)), name: NSTableView.columnDidResizeNotification, object: table
        )
        guard let clip = table.superview as? NSClipView else { return }
        clip.postsFrameChangedNotifications = true
        observedClip = clip
        center.addObserver(
            self, selector: #selector(clipFrameDidChange(_:)), name: NSView.frameDidChangeNotification, object: clip
        )
    }

    @objc private func columnDidResize(_ notification: Notification) {
        guard !isApplying, let table, isUserResizing(table) else { return }
        userSized = true
    }

    @objc private func clipFrameDidChange(_ notification: Notification) {
        guard let table else { return }
        fit(table)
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
        guard !userSized else { return }
        var kept: [NSUserInterfaceItemIdentifier: Natural] = [:]
        for (index, column) in columns.enumerated() {
            let isNumber = isNumeric(column: index)
            let font = isNumber ? TablePresentation.numericFont : TablePresentation.textFont
            var content: CGFloat = 0
            if index < samples.count {
                for text in samples[index] where !text.isEmpty {
                    content = max(content, (text as NSString).size(withAttributes: [.font: font]).width)
                }
            }
            content = content > 0 ? ceil(content) + TablePresentation.cellPadding : 0
            if index == 0 { content += outlineIndent }
            var natural = Natural(
                title: column.title, numeric: isNumber,
                heading: ceil(column.headerCell.cellSize.width), content: content
            )
            // A column only widens while its heading stays: a refreshing figure does not make
            // the columns jitter.
            if let previous = naturals[column.identifier], previous.title == natural.title,
               previous.numeric == natural.numeric {
                natural.content = max(previous.content, natural.content)
            }
            kept[column.identifier] = natural
        }
        naturals = kept
        fit(table)
    }

    /// The widths of the columns for `available` points. With room for every heading and
    /// cell, the flexible column takes the rest. Without it, every column gives up content
    /// width in proportion, down to its heading; the flexible column, which holds the names,
    /// keeps `readableTextWidth` of its content, so a name is not cut to its heading's width
    /// while the figures beside it stay whole. What still does not fit scrolls sideways.
    static func distribute(
        headings: [CGFloat], contents: [CGFloat], flexible: Int, available: CGFloat
    ) -> [CGFloat] {
        var widths = zip(headings, contents).map { heading, content in
            max(heading, min(content, TablePresentation.maximumMeasuredWidth))
        }
        let total = widths.reduce(0, +)
        guard total > available else {
            widths[flexible] += (available - total).rounded(.down)
            return widths
        }
        let floors = widths.indices.map { index in
            index == flexible
                ? max(headings[index], min(widths[index], TablePresentation.readableTextWidth))
                : headings[index]
        }
        let reducible = zip(widths, floors).map { $0 - $1 }.reduce(0, +)
        guard reducible > 0 else { return widths }
        let share = min(1, (total - available) / reducible)
        for index in widths.indices {
            widths[index] = (widths[index] - (widths[index] - floors[index]) * share).rounded(.down)
        }
        return widths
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
        // What the table's style puts beside its columns, and the gap each column carries.
        let inset = table.numberOfColumns > 0 ? max(0, table.rect(ofColumn: 0).minX) : 0
        let available = clip.bounds.width - 2 * inset - CGFloat(shown) * table.intercellSpacing.width
        let widths = Self.distribute(
            // A column's own least width (an outline column's) is a floor like its heading.
            headings: columns.enumerated().map { empty[$0] ? 0 : max(naturals[$1.identifier]?.heading ?? 0, $1.minWidth) },
            contents: columns.enumerated().map { empty[$0] ? 0 : naturals[$1.identifier]?.content ?? 0 },
            flexible: flexible,
            available: available
        )
        // AppKit's own resizing agrees with this while the table is resized live.
        if table.columnAutoresizingStyle != .uniformColumnAutoresizingStyle {
            table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        }
        for (index, column) in columns.enumerated() where !empty[index] {
            let mask: NSTableColumn.ResizingOptions = index == flexible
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
        func isNumber(_ value: Value) -> Bool {
            switch value {
            case .signedInt, .unsignedInt, .float64: true
            default: false
            }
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
            return !present.isEmpty && present.allSatisfy(isNumber)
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
        if outlineAdapter?.isHierarchical == true, let outline = table as? NSOutlineView {
            outlineIndent = CGFloat(deepest) * outline.indentationPerLevel + TablePresentation.disclosureWidth
        }
        layout.update(numeric: numeric, samples: samples, outlineIndent: outlineIndent, in: table)
    }
}
