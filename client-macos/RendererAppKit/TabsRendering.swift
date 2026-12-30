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
        addSubview(strip)
        addSubview(pageContainer)
        NSLayoutConstraint.activate([
            strip.leadingAnchor.constraint(equalTo: leadingAnchor),
            strip.topAnchor.constraint(equalTo: topAnchor),
            strip.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
            pageContainer.topAnchor.constraint(equalTo: strip.bottomAnchor, constant: 8),
            pageContainer.leadingAnchor.constraint(equalTo: leadingAnchor),
            pageContainer.trailingAnchor.constraint(equalTo: trailingAnchor),
            pageContainer.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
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
