//
// CollectionScrollEmbedding.swift
// Collections
//
// Nested-scroll chrome for collection controls. Fit-to-content is only for small inline
// collections; model-backed collections keep a bounded viewport and scroller (§8, Task 16/28).
//

import AppKit

/// How a collection adapter applied the last row mutation. Exposed for tests.
enum TableRowUpdate: Equatable {
    case none
    case fullReload
    case contentReload(IndexSet)
}

/// Shared scrolling chrome for list/table/tree when they sit inside an ancestor `.scroll` node.
@MainActor
enum CollectionScrollEmbedding {
    static func apply(
        nested: Bool,
        modelBacked: Bool,
        scrollView: NSScrollView,
        minHeightConstraint: NSLayoutConstraint?,
        fitHeightConstraint: inout NSLayoutConstraint?,
        contentHeight: CGFloat
    ) {
        let fitToContent = nested && !modelBacked
        scrollView.hasVerticalScroller = !fitToContent
        // The horizontal scroller is not this function's: a table that is too narrow for its
        // columns has one (`TableColumnLayout.reconcileSidewaysScroller`), and this runs again
        // with every refresh of its rows.
        scrollView.verticalScrollElasticity = fitToContent ? .none : .automatic
        scrollView.horizontalScrollElasticity = .none
        scrollView.borderType = fitToContent ? .noBorder : .bezelBorder

        if fitToContent {
            minHeightConstraint?.isActive = false
            let height = fitHeight(contentHeight: contentHeight, scrollView: scrollView)
            if let existing = fitHeightConstraint {
                existing.constant = height
                existing.isActive = true
            } else {
                let constraint = scrollView.heightAnchor.constraint(equalToConstant: height)
                constraint.priority = .defaultHigh
                constraint.isActive = true
                fitHeightConstraint = constraint
            }
        } else {
            fitHeightConstraint?.isActive = false
            minHeightConstraint?.isActive = true
        }
    }

    /// The height of a table that is as high as its rows: the rows, and the horizontal scroller
    /// where it takes room of its own (the legacy style, "always show scroll bars"; an overlay
    /// scroller is drawn over the rows).
    static func fitHeight(contentHeight: CGFloat, scrollView: NSScrollView) -> CGFloat {
        let scroller = scrollView.hasHorizontalScroller && scrollView.scrollerStyle == .legacy
            ? NSScroller.scrollerWidth(for: scrollView.horizontalScroller?.controlSize ?? .regular, scrollerStyle: .legacy) : 0
        return max(contentHeight, 1) + scroller
    }

    /// Gives a table that is as high as its rows its height again, after its horizontal
    /// scroller came, went or changed its style.
    static func refreshFitHeight(of table: NSTableView, constraint: NSLayoutConstraint?) {
        guard let constraint, constraint.isActive, let scrollView = table.enclosingScrollView else { return }
        let height = fitHeight(contentHeight: tableContentHeight(table), scrollView: scrollView)
        if abs(constraint.constant - height) > 0.01 { constraint.constant = height }
    }

    static func tableContentHeight(_ tableView: NSTableView) -> CGFloat {
        let headerHeight = tableView.headerView?.frame.height ?? 0
        let rowHeight = tableView.rowHeight > 0 ? tableView.rowHeight : 17
        let spacing = tableView.intercellSpacing.height
        let rowCount = max(tableView.numberOfRows, 1)
        return headerHeight + CGFloat(rowCount) * (rowHeight + spacing)
    }
}
