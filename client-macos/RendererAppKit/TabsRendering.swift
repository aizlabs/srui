// TabsRendering.swift
// RendererAppKit
//
// Native mapping of the standard Tabs container (PX-016-G03).
// Implements: §7.2 (mutually exclusive pages), §7.6 (the tab switches locally, then one
// `SELECTION_CHANGED(node_id, item_id)`), §22.4 (`NSTabView`/controller or local equivalent: a
// segmented tab strip above the pages, the arrangement `NSTabViewController` uses), §22.5 (a page
// that is not shown keeps its local state), §22.8 (tab-group role, label and value) and §23
// (titles, the shown page and enabled state change in place).
//
// Each child of the Tabs node is one page, in child order, titled by its own `label`. Every
// page's views stay in the window while another page is shown, only hidden, so a table on a
// hidden page keeps its selection and scroll position and its adapter keeps running.
//
// The strip and a page's first Row on one line (PX-073-G15; §10, §22.5): when the shown
// page is a Column whose first shown child is a Row with its own `horizontal_alignment` of
// `trailing`, and the strip, a gap (`stripSpacing`) and that Row's content fit side by side
// in the Tabs' width, the page starts level with the strip instead of under it. The Row
// still spans the page's width and still is the page's own view, in its Column: it keeps
// the strip's width clear at its leading edge (`WrappingRowView.leadingReserve`), puts its
// content at its trailing edge, and its first line is at least as high as the strip and
// starts at the Row's top (`firstLineLeastHeight`), so the two are one line and what
// follows the Row starts under both. Otherwise the page starts under the strip as before.
// Details:
//
// - A collapsed Row is not a first shown child: the next shown child decides (a `hidden` Row
//   keeps its space and so its place). A page that is not a Column, or whose first shown
//   child is anything else, starts under the strip.
// - It is decided for the page that is shown, from that page's own first child, at every
//   layout pass of the Tabs: when its width changes, when another page is shown, and when a
//   commit changes the page's children, the Row's alignment or visibility, or the natural
//   width of anything in the Row (`firstRowMayHaveChanged`, from
//   `WrappingRowView.contentDidChange`). Nothing of it is sent.
// - The strip is the frontmost view of the Tabs, so a click on a segment lands on the strip
//   although the Row's (empty) leading part lies under it; the Row's controls are clear of
//   it. A page that is not shown is hidden and takes no click. The strip stands left of the
//   Row's content on the same line, so the key-view loop, which follows geometry, visits the
//   strip and then the Row.
//
// RendererAppKit is the only AppKit-touching client layer.
import AppKit
import SemanticModel

/// One page of a `SemanticTabsView`: holds the page node's view, hidden while another page shows.
@MainActor
public final class TabsPageView: NSView {
    public let nodeID: NodeId
    weak var owner: SemanticTabsView?

    init(nodeID: NodeId, content: NSView) {
        self.nodeID = nodeID
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        addSubview(content)
        // A page keeps its lines' height (PX-073-G15): every page of a Tabs is as tall as the
        // page area, so with a required `content.bottom == page.bottom` a short page's Text
        // (hugging 750) held the area to its own height and crushed a taller page's lines to
        // nothing, as in a Scroll, where nothing else gives the area a height. The content
        // must end inside the page (required) and fills it when it can stretch (749, under a
        // Text's hugging): a page that cannot stretch stays at the top at its own height.
        let fill = content.bottomAnchor.constraint(equalTo: bottomAnchor)
        fill.priority = Self.fillPriority
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: leadingAnchor),
            content.trailingAnchor.constraint(equalTo: trailingAnchor),
            content.topAnchor.constraint(equalTo: topAnchor),
            content.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor),
            fill,
        ])
    }

    /// How strongly a page's content fills its page: just under a Text's own hugging (750).
    static let fillPriority = NSLayoutConstraint.Priority(rawValue: 749)

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }
}

/// The area under the tab strip that holds every page, the shown one and the hidden ones.
@MainActor
final class TabsPageAreaView: NSView {}

/// A Tabs container: a native tab strip (`NSSegmentedControl`) above its pages.
@MainActor
public final class SemanticTabsView: NSView {
    private struct Page {
        let view: TabsPageView
        /// What ties the page to the page area. Active only while the page has a tab, so a
        /// collapsed page's own size limits do not size the Tabs container.
        let fill: [NSLayoutConstraint]
        var title: String?
        var collapsed: Bool
    }

    /// The tab strip. One segment per page that is not collapsed, in page order.
    public let strip = NSSegmentedControl(frame: .zero)
    private let pageContainer = TabsPageAreaView(frame: .zero)
    private var pages: [Page] = []
    /// The page the server's `value` or the user's later local change selects.
    private var selectedPageID: NodeId?
    /// Called once for each user change of the shown page, never for `setSelectedPage(_:)`.
    public var onUserSelection: (@MainActor (NodeId) -> Void)?

    public var isEnabled = true {
        didSet { strip.isEnabled = isEnabled }
    }

    public init() {
        super.init(frame: .zero)
        strip.trackingMode = .selectOne
        strip.segmentStyle = .automatic
        strip.target = self
        strip.action = #selector(tabChosen(_:))
        // An `NSControl`'s accessibility element is its cell.
        strip.setAccessibilityRole(.tabGroup)
        strip.cell?.setAccessibilityRole(.tabGroup)
        strip.translatesAutoresizingMaskIntoConstraints = false
        pageContainer.translatesAutoresizingMaskIntoConstraints = false
        // The strip before the pages: Tab visits the views of a window in this order, and AppKit
        // recalculates it by itself, so the strip has to come before what it chooses here
        // (PX-073-G12). The pages are then drawn over the strip: a page that paints does not share
        // its line (`trailingFirstRow`), and a click on the strip is its own (`hitTest`).
        addSubview(strip)
        addSubview(pageContainer)
        stripAtTop = strip.topAnchor.constraint(equalTo: topAnchor)
        pageUnderStrip = pageContainer.topAnchor.constraint(equalTo: strip.bottomAnchor, constant: Self.stripSpacing)
        pageLevelWithStrip = pageContainer.topAnchor.constraint(equalTo: topAnchor)
        NSLayoutConstraint.activate([
            strip.leadingAnchor.constraint(equalTo: leadingAnchor),
            stripAtTop,
            strip.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
            pageUnderStrip,
            pageContainer.leadingAnchor.constraint(equalTo: leadingAnchor),
            pageContainer.trailingAnchor.constraint(equalTo: trailingAnchor),
            pageContainer.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
    }

    /// The page area is in front of the strip: where a page's first Row shares the strip's line, a
    /// click on a segment must still land on the strip.
    public override func hitTest(_ point: NSPoint) -> NSView? {
        guard !isHidden, let superview else { return super.hitTest(point) }
        return strip.hitTest(convert(point, from: superview)) ?? super.hitTest(point)
    }

    // MARK: - The strip and a page's first Row on one line (PX-073-G15)

    /// The gap between the strip and what follows it: the page under it, or the content of a
    /// first Row beside it.
    static let stripSpacing: CGFloat = 8

    private var stripAtTop: NSLayoutConstraint!
    private var pageUnderStrip: NSLayoutConstraint!
    private var pageLevelWithStrip: NSLayoutConstraint!
    /// The Row that shares the strip's line now.
    private weak var sharedRow: WrappingRowView?

    /// Whether the shown page's first Row sits on the strip's line (after the last layout pass).
    public var firstRowSharesStripLine: Bool { sharedRow != nil && pageLevelWithStrip.isActive }

    /// The shown page's first shown child, when the page is a Column and that child is a Row
    /// whose own `horizontal_alignment` is `trailing`. A Row that shows no child has no line to
    /// put beside the strip, so nothing after it would stay clear of the strip; and a page or a
    /// Row that is a card paints its whole width, over the strip.
    func trailingFirstRow() -> (row: WrappingRowView, column: NSStackView)? {
        guard let shown = shownPageID, let page = pageView(for: shown),
              let column = page.subviews.first as? NSStackView, column.orientation == .vertical, !column.isHidden,
              let row = column.arrangedSubviews.first(where: { !$0.isHidden }) as? WrappingRowView,
              row.ownLineAlignment == .trailing,
              row.arrangedSubviews.contains(where: { !$0.isHidden }),
              !(column.subviews + row.subviews).contains(where: { $0 is CardBackgroundView }) else { return nil }
        return (row, column)
    }

    /// Something that decides the first Row's place may have changed (the page's children, the
    /// Row's alignment or visibility, a natural width in it): decided again at the next layout.
    func firstRowMayHaveChanged() {
        needsLayout = true
    }

    public override func layout() {
        placeFirstRow()
        super.layout()
    }

    /// Puts the shown page level with the strip when its first Row can share the strip's line,
    /// and under the strip otherwise. No constraint ties the strip to the Row: the Row is told
    /// what to keep clear and how high its first line is at least, and the strip is moved down
    /// by the Column's own top inset, so the two are one line whatever happens to the Row.
    // lc-debt: every layout pass of a Tabs whose shown page starts with a trailing Row measures
    // that Row's children once more (`singleLineNaturalWidth`, as the Row's own arrange does);
    // upgrade path: the per-child natural-size cache `WrappingRowView.arrange` already asks for.
    private func placeFirstRow() {
        var share: (row: WrappingRowView, reserve: CGFloat, top: CGFloat)?
        if let (row, column) = trailingFirstRow(), bounds.width > 0, strip.segmentCount > 0 {
            let insets = column.edgeInsets
            // The Row starts at the Column's inset; the strip at the Tabs' leading edge.
            let reserve = max(0, ceil(strip.fittingSize.width) + Self.stripSpacing - insets.left)
            let rowWidth = bounds.width - insets.left - insets.right
            if reserve + row.singleLineNaturalWidth <= rowWidth + 0.5 {
                share = (row, reserve, insets.top)
            }
        }
        if let previous = sharedRow, previous !== share?.row {
            previous.leadingReserve = 0
            previous.firstLineLeastHeight = 0
        }
        sharedRow = share?.row
        guard let share else {
            if stripAtTop.constant != 0 { stripAtTop.constant = 0 }
            if !pageUnderStrip.isActive {
                pageLevelWithStrip.isActive = false
                pageUnderStrip.isActive = true
            }
            return
        }
        // The strip's own height, as an alignment rect: the Row's first line is that high at
        // least, its content centred in it, so what follows the Row starts under both.
        let stripSize = strip.fittingSize
        share.row.leadingReserve = share.reserve
        share.row.firstLineLeastHeight = ceil(strip.alignmentRect(forFrame: NSRect(origin: .zero, size: stripSize)).height)
        if stripAtTop.constant != share.top { stripAtTop.constant = share.top }
        if !pageLevelWithStrip.isActive {
            pageUnderStrip.isActive = false
            pageLevelWithStrip.isActive = true
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    /// The page nodes, in page order.
    public var pageIDs: [NodeId] { pages.map(\.view.nodeID) }

    /// The page nodes that have a tab, in strip order.
    public var tabPageIDs: [NodeId] { pages.filter { !$0.collapsed }.map(\.view.nodeID) }

    /// The page shown: the selected one when it has a tab, else the first page that has one.
    public var shownPageID: NodeId? {
        let tabs = tabPageIDs
        if let selectedPageID, tabs.contains(selectedPageID) { return selectedPageID }
        return tabs.first
    }

    public func pageView(for nodeID: NodeId) -> TabsPageView? {
        pages.first { $0.view.nodeID == nodeID }?.view
    }

    /// Whether the page takes part in the container's layout: every page that has a tab does.
    public func pageSizesContainer(_ nodeID: NodeId) -> Bool {
        pages.first { $0.view.nodeID == nodeID }.map { $0.fill.allSatisfy(\.isActive) } ?? false
    }

    /// Adds `content` as the next page. Its title and collapsed state follow the page node's
    /// `label` and `visibility` through `setTitle(_:forPage:)` and `setCollapsed(_:forPage:)`.
    @discardableResult
    public func addPage(content: NSView, nodeID: NodeId, title: String?, collapsed: Bool) -> TabsPageView {
        let page = TabsPageView(nodeID: nodeID, content: content)
        page.owner = self
        pageContainer.addSubview(page)
        let fill = [
            page.leadingAnchor.constraint(equalTo: pageContainer.leadingAnchor),
            page.trailingAnchor.constraint(equalTo: pageContainer.trailingAnchor),
            page.topAnchor.constraint(equalTo: pageContainer.topAnchor),
            page.bottomAnchor.constraint(equalTo: pageContainer.bottomAnchor),
        ]
        pages.append(Page(view: page, fill: fill, title: title, collapsed: collapsed))
        reload()
        return page
    }

    /// Takes `page` out, leaving the other pages, their views and the selection in place
    /// (PX-073-G11): its node was deleted, moved away, or is about to be attached again at another
    /// place among the pages. The selection is by page node, so a page that comes back is shown
    /// again if it was the selected one.
    func removePage(_ page: TabsPageView) {
        guard let index = pages.firstIndex(where: { $0.view === page }) else { return }
        pages.remove(at: index)
        page.subviews.first?.removeFromSuperview()
        page.removeFromSuperview()
        page.owner = nil
        reload()
    }

    /// A page's tab title: its `label`, or its 1-based position when it has none.
    public func setTitle(_ title: String?, forPage nodeID: NodeId) {
        guard let index = pages.firstIndex(where: { $0.view.nodeID == nodeID }) else { return }
        pages[index].title = title
        reload()
    }

    /// A collapsed page has no tab; when it was the shown page, the first remaining page shows.
    public func setCollapsed(_ collapsed: Bool, forPage nodeID: NodeId) {
        guard let index = pages.firstIndex(where: { $0.view.nodeID == nodeID }),
              pages[index].collapsed != collapsed else { return }
        pages[index].collapsed = collapsed
        reload()
    }

    /// Shows the server's selected page. Sends nothing.
    public func setSelectedPage(_ nodeID: NodeId?) {
        selectedPageID = nodeID
        reload()
    }

    public override func setAccessibilityLabel(_ label: String?) {
        strip.setAccessibilityLabel(label)
        strip.cell?.setAccessibilityLabel(label)
    }

    public override func setAccessibilityHelp(_ help: String?) {
        strip.setAccessibilityHelp(help)
    }

    private func title(at index: Int) -> String {
        if let title = pages[index].title, !title.isEmpty { return title }
        return "\(index + 1)"
    }

    private func reload() {
        let tabIndices = pages.indices.filter { !pages[$0].collapsed }
        strip.segmentCount = tabIndices.count
        for (segment, index) in tabIndices.enumerated() {
            strip.setLabel(title(at: index), forSegment: segment)
            strip.setWidth(0, forSegment: segment)
        }
        let shown = shownPageID
        strip.selectedSegment = tabIndices.firstIndex { pages[$0].view.nodeID == shown } ?? -1
        for page in pages {
            page.view.isHidden = page.view.nodeID != shown
            // A page without a tab takes no part in layout: hiding a view leaves its constraints
            // active, so its `minimum_size` would still size the container. A page that has a
            // tab but is not shown keeps them, so switching tabs never resizes the container.
            if page.collapsed {
                NSLayoutConstraint.deactivate(page.fill)
            } else {
                NSLayoutConstraint.activate(page.fill)
            }
        }
        let shownIndex = pages.firstIndex { $0.view.nodeID == shown }
        strip.setAccessibilityValue(shownIndex.map(title(at:)))
        // Another page, another first child; other titles, another strip width.
        firstRowMayHaveChanged()
    }

    @objc private func tabChosen(_ sender: NSSegmentedControl) {
        let tabs = tabPageIDs
        guard isEnabled, tabs.indices.contains(sender.selectedSegment) else {
            reload()
            return
        }
        let nodeID = tabs[sender.selectedSegment]
        // Choosing the shown page's tab again changes nothing, so it reports nothing (§7.6).
        guard nodeID != shownPageID else { return }
        selectedPageID = nodeID
        reload()
        onUserSelection?(nodeID)
    }
}

extension ControlFactory {
    /// Builds the native view of a Tabs node; its pages are attached by `attachTabsPage`.
    func makeTabsView(for node: Node) -> SemanticTabsView {
        let tabs = SemanticTabsView()
        let nodeID = node.id
        tabs.onUserSelection = { [weak self] page in
            self?.reportChoice(nodeID: nodeID, itemID: tabsPageItemID(page))
        }
        // A page container takes the space its parent offers unless `grow` says otherwise.
        tabs.setContentHuggingPriority(.init(NSLayoutConstraint.Priority.defaultLow.rawValue - 1), for: .horizontal)
        tabs.setContentHuggingPriority(.init(NSLayoutConstraint.Priority.defaultLow.rawValue - 1), for: .vertical)
        return tabs
    }

    /// Mounts `child` as the next page of the Tabs rendered by `tabs` (§7.2, §22.4). Later `label`
    /// and `visibility` commits on the page node update its tab in place.
    func attachTabsPage(_ child: RenderHandle, node: Node, to tabs: SemanticTabsView) {
        // A Row/Column page fills its page: its stack hugs below the page's fill priority.
        if let stack = child.view as? NSStackView {
            let low = NSLayoutConstraint.Priority(NSLayoutConstraint.Priority.defaultLow.rawValue - 1)
            stack.setHuggingPriority(low, for: .horizontal)
            stack.setHuggingPriority(low, for: .vertical)
        }
        tabs.addPage(
            content: child.view,
            nodeID: child.nodeID,
            title: node.getProperty(.label)?.asString,
            collapsed: node.getProperty(.visibility)?.asEnumToken == .visibilityCollapsed
        )
    }
}
