//
// SplitPaneReach.swift
// SRUITests
//
// PX-070-G03: whether a node's content can be read inside its Split pane (D1 §10, §22.4). Shared
// by PX-073-G02's `clippingCheck` (the R-Dashboard gate) and the local dashboard pane-width test.
//
// A node is reachable when the horizontal extent it needs lies inside every clip on the way up
// to its pane: a clip view that does not scroll sideways shows only its visible rect, a scroll
// view that does scroll sideways shows its whole document (then the scroll view itself must be
// shown), and the pane shows only its own bounds. What a text field needs is its single-line
// width when it does not wrap; a wrapping field needs only its frame width, provided its wrapped
// height fits the frame.
//

import AppKit

@MainActor
enum SplitPaneReach {
    /// `nil` when `view`'s content is reachable inside `pane`, otherwise what is cut.
    static func clipping(of view: NSView, in pane: NSView) -> String? {
        let frame = view.convert(view.bounds, to: nil)
        var needed = frame.width
        if let field = view as? NSTextField, let cell = field.cell {
            if cell.wraps {
                let wrapped = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: frame.width, height: 100_000))
                if wrapped.height > frame.height + 1 {
                    return "wrapped to \(Int(wrapped.height)) pt in a \(Int(frame.height)) pt frame"
                }
            } else {
                needed = max(needed, cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: 10_000, height: frame.height)).width)
            }
        }
        // A text field's frame reaches past its alignment rect (its text inset); the alignment rect
        // is what is laid out against the pane.
        let insets = view.alignmentRectInsets
        var minX = frame.minX + insets.left, maxX = frame.minX + needed - insets.right
        let origin = minX
        let paneRect = pane.convert(pane.bounds, to: nil)
        var ancestor = view.superview
        while let current = ancestor, current !== pane {
            if let clip = current as? NSClipView, let scroll = clip.superview as? NSScrollView,
               let document = clip.documentView {
                if scroll.hasHorizontalScroller {
                    let extent = document.convert(document.bounds, to: nil)
                    if minX < extent.minX - 0.5 || maxX > extent.maxX + 0.5 {
                        return "needs \(Int(needed)) pt from x=\(Int(origin - paneRect.minX)), beyond its scrolling document"
                    }
                    // The document scrolls sideways: the scroll view itself must then be shown.
                    let shown = scroll.convert(scroll.bounds, to: nil)
                    minX = shown.minX
                    maxX = shown.maxX
                } else {
                    let visible = clip.convert(clip.bounds, to: nil)
                    if minX < visible.minX - 0.5 || maxX > visible.maxX + 0.5 {
                        return "needs \(Int(needed)) pt from x=\(Int(origin - paneRect.minX)), clip view \(Int(visible.width)) pt"
                    }
                }
            }
            ancestor = current.superview
        }
        guard ancestor === pane else { return "not inside the pane" }
        if minX < paneRect.minX - 0.5 || maxX > paneRect.maxX + 0.5 {
            return "needs \(Int(needed)) pt from x=\(Int(origin - paneRect.minX)), pane \(Int(paneRect.width)) pt"
        }
        return nil
    }

    /// Checks every shown node of `nodes` that lies in one of `split`'s panes.
    static func check(split: NSSplitView, nodes: [(name: String, view: NSView?)]) -> (checked: Int, clipped: [String]) {
        split.window?.contentView?.layoutSubtreeIfNeeded()
        var checked = 0
        var clipped: [String] = []
        for (name, view) in nodes {
            guard let view, !view.isHiddenOrHasHiddenAncestor,
                  let pane = split.arrangedSubviews.first(where: { view.isDescendant(of: $0) }) else { continue }
            checked += 1
            if let cut = clipping(of: view, in: pane) {
                clipped.append("\(name) \(cut)")
            }
        }
        return (checked, clipped)
    }
}
