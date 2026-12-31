//
// ScrollAnchorRendering.swift
// RendererAppKit
//
// A standard `Scroll` keeps what it shows when its content or its size changes (PX-073-G11;
// §12.2, §22.4, §22.5, §23).
//
// A scroll position is local interaction state (§22.5 "scrolling and momentum"): nothing here is
// sent, stored or read by the server. AppKit keeps a clip view's offset from the top of its
// document, so when content above the visible part grows or shrinks (a panel hidden, moved or
// shown again, a band collapsed, control rows that wrap onto more lines in a narrower window) the
// same offset shows other content, or none of what was in view.
//
// - Before a change, each Scroll notes what it shows: its largest visible leaf views (the
//   *anchor* and a few alternates, in case the anchor's node is rebuilt or collapsed) with their
//   distance from the top of the visible part, and which part of each was visible. The capture
//   points are a committed transaction (`LayoutRenderer.apply`, before it changes any view) and
//   a resize of the Scroll itself (`setFrameSize`: a window resize, a divider, a collapsed
//   sibling pane), which comes before any view under the Scroll is laid out at the new size. A
//   scroll made after the capture and before the next layout pass (a server reveal, a user's
//   scroll) replaces the capture, so it is never undone.
// - After the next layout pass of the window's content (`SurfaceContentView.layout`, once every
//   frame under it is final), each Scroll puts its anchor back at that distance, clamped to the
//   document. A Scroll at its top stays at its top, so content a change adds above the anchor
//   shows (a collapsed band expanded again). When a resize moved the anchor (the rows above it
//   wrapped onto more lines in a narrower window), the part of the anchor that was visible stays
//   in view: all of it, or half the visible height when it is taller, so a shorter pane still
//   shows the rows the user was looking at. A resize that moves nothing in the document changes
//   no offset. Without a surviving anchor the offset from the top is kept, clamped.
// - Commits are not frames (§12.2): a commit only captures; nothing is laid out until AppKit's
//   own layout pass, and several commits before one pass are restored once, from the first
//   capture.
//

import AppKit

/// The native view of a standard `Scroll` node (§22.4): an `NSScrollView` that keeps its visible
/// content across layout changes.
@MainActor
public final class SemanticScrollView: UnfocusedScrollerScrollView {
    /// One leaf view that was visible when the anchor was captured.
    private struct Candidate {
        weak var view: NSView?
        /// Distance from the document's top to the view's top.
        var top: CGFloat
        /// Where the visible part of the view began, from the view's top.
        var visibleTop: CGFloat
        var visibleHeight: CGFloat
    }

    private struct Capture {
        /// Largest visible area first.
        var candidates: [Candidate]
        /// Distance from the document's top to the top of the visible part.
        var top: CGFloat
        var documentSize: NSSize
        var clipSize: NSSize
    }

    /// At most this many leaves are remembered per capture.
    static let maximumAnchorCandidates = 4
    /// The share of the visible height the anchor's visible part keeps, at least, when a resize
    /// moves it (or all of that part, when it was shorter).
    static let keptAnchorShare: CGFloat = 0.5

    private var capture: Capture?
    private var isRestoring = false
    /// A pending capture taken along when the view left its window. A structural commit that
    /// changes this Scroll's place among its siblings (or an ancestor's) takes the view out and
    /// puts it back at once; back in the same window, it still has to be put where it was.
    private var carried: (capture: Capture, window: ObjectIdentifier)?

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        // The content starts at the top (PX-073-G16): a document shorter than the scroll view
        // sits at its top, and a longer one opens at its first line. AppKit's own clip view is
        // not flipped, which puts a short document at the foot and opens a long one at its end.
        // Set before the clip view is observed; the anchoring below reads `isFlipped`.
        contentView = ControlFactory.TopAlignedClipView(frame: .zero)
        contentView.postsBoundsChangedNotifications = true
        NotificationCenter.default.addObserver(
            self, selector: #selector(clipBoundsDidChange(_:)),
            name: NSView.boundsDidChangeNotification, object: contentView
        )
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    private var anchorHost: ScrollAnchorHost? {
        (window?.contentView as? SurfaceContentView)?.scrollAnchors
    }

    public override func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        if let capture, let window, anchorHost != nil {
            carried = (capture, ObjectIdentifier(window))
        }
        anchorHost?.unregister(self)
        capture = nil
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // Out of every window: what was carried waits for the window it comes back to.
        guard let window, let host = anchorHost else { return }
        host.register(self)
        // Only in the window it left: in another one the capture's frames are not this Scroll's.
        if let carried, capture == nil, carried.window == ObjectIdentifier(window) {
            capture = carried.capture
            window.contentView?.needsLayout = true
        }
        carried = nil
    }

    /// A resize of the Scroll (the window resized, a divider moved, a sibling pane collapsed) can
    /// re-wrap its content: what it shows is noted before the new size reaches the clip view,
    /// and the window's content is laid out once more to put it back.
    public override func setFrameSize(_ newSize: NSSize) {
        if newSize != frame.size, captureAnchorIfNeeded() {
            window?.contentView?.needsLayout = true
        }
        super.setFrameSize(newSize)
    }

    var hasPendingAnchor: Bool { capture != nil }

    /// Notes what this Scroll shows, unless a capture is already waiting for its layout pass.
    /// Returns whether a capture was made.
    @discardableResult
    func captureAnchorIfNeeded() -> Bool {
        guard capture == nil, anchorHost != nil else { return false }
        capture = makeCapture()
        return capture != nil
    }

    /// A scroll between a capture and its layout pass is newer than the capture: the frames are
    /// still the captured ones, so the capture is taken again at the new offset. A bounds change
    /// that comes with a new document or clip size is AppKit's own adjustment during layout.
    @objc private func clipBoundsDidChange(_ notification: Notification) {
        guard !isRestoring, let capture, let document = documentView,
              Self.same(document.frame.size, capture.documentSize),
              Self.same(contentView.bounds.size, capture.clipSize) else { return }
        self.capture = makeCapture()
    }

    private static func same(_ a: NSSize, _ b: NSSize) -> Bool {
        abs(a.width - b.width) < 0.5 && abs(a.height - b.height) < 0.5
    }

    /// Distance from the document's top edge to the top edge of `rect` (document coordinates).
    private static func top(of rect: NSRect, in document: NSView) -> CGFloat {
        document.isFlipped ? rect.minY - document.bounds.minY : document.bounds.maxY - rect.maxY
    }

    /// Containers are looked into; every other view is a leaf (a control, a text, a graph, a
    /// table or another scroll view with everything it holds).
    private static func isContainer(_ view: NSView) -> Bool {
        LayoutRenderer.isContainerView(view) || view is SplitPaneView
            // Tabs hold their pages in two wrappers; a hidden page is skipped by the walk.
            || view is TabsPageAreaView || view is TabsPageView
    }

    private func makeCapture() -> Capture? {
        guard let document = documentView else { return nil }
        let viewport = contentView.convert(contentView.bounds, to: document)
        let top = Self.top(of: viewport, in: document)
        var found: [(area: CGFloat, candidate: Candidate)] = []
        // Only containers that reach into the visible part are entered, so the walk is bounded
        // by the children of those, not by the document's size.
        // lc-debt: every child of each entered container is tested on every capture (each
        // commit and resize); upgrade path: bisect a stack's arranged children by position.
        func collect(in container: NSView, viewport: NSRect) {
            // A card's background is as large as its card and keeps its top while the content in
            // front of it moves: it says nothing of what the user reads.
            for subview in container.subviews where !subview.isHidden && !(subview is CardBackgroundView) {
                let visible = subview.frame.intersection(viewport)
                guard visible.width > 0.5, visible.height > 0.5 else { continue }
                if Self.isContainer(subview) {
                    collect(in: subview, viewport: container.convert(viewport, to: subview))
                    continue
                }
                let area = visible.width * visible.height
                guard found.count < Self.maximumAnchorCandidates || area > (found.last?.area ?? 0) else { continue }
                let viewTop = Self.top(of: subview.convert(subview.bounds, to: document), in: document)
                let candidate = Candidate(
                    view: subview, top: viewTop,
                    visibleTop: max(0, top - viewTop), visibleHeight: visible.height
                )
                let index = found.firstIndex { $0.area < area } ?? found.count
                found.insert((area, candidate), at: index)
                if found.count > Self.maximumAnchorCandidates { found.removeLast() }
            }
        }
        if viewport.width > 0.5, viewport.height > 0.5 {
            collect(in: document, viewport: viewport)
        }
        return Capture(
            candidates: found.map(\.candidate), top: top,
            documentSize: document.frame.size, clipSize: contentView.bounds.size
        )
    }

    /// Puts the captured anchor back where it was in the visible part, once the layout that
    /// followed the capture is final. Called by `ScrollAnchorHost.restore(in:)`.
    func restoreAnchor() {
        guard let capture else { return }
        self.capture = nil
        guard let document = documentView, window != nil else { return }
        let clip = contentView
        let viewport = clip.convert(clip.bounds, to: document)
        let current = Self.top(of: viewport, in: document)
        // A Scroll at its top stays at its top: what a change adds above shows.
        let atTop = capture.top < 0.5
        var target = atTop ? 0 : capture.top
        let sameClip = Self.same(clip.bounds.size, capture.clipSize)
        var unchanged = Self.same(document.frame.size, capture.documentSize) && sameClip
        let surviving = capture.candidates.enumerated().first { _, candidate in
            guard let view = candidate.view else { return false }
            return view.isDescendant(of: document) && !view.isHiddenOrHasHiddenAncestor
        }
        if let (index, candidate) = surviving, let view = candidate.view {
            let now = Self.top(of: view.convert(view.bounds, to: document), in: document)
            let moved = abs(now - candidate.top) >= 0.5
            if !atTop {
                // The anchor at the distance from the top of the visible part it had.
                target = now - (candidate.top - capture.top)
            }
            // A resize that moved the anchor (content above it wrapped onto more or fewer
            // lines) keeps the part of it that was visible in view: all of that part, or half
            // the visible height when the part is taller. A resize that moved nothing, and a
            // commit, never scroll for this.
            if moved, !sameClip {
                let partTop = now + candidate.visibleTop
                let partHeight = min(candidate.visibleHeight, viewport.height * Self.keptAnchorShare)
                if partTop + partHeight > target + viewport.height {
                    target = partTop + partHeight - viewport.height
                }
                if partTop < target {
                    target = partTop
                }
            }
            unchanged = unchanged && index == 0 && !moved
        } else {
            unchanged = unchanged && capture.candidates.isEmpty
        }
        // Nothing moved: a layout pass that changes nothing never scrolls.
        if unchanged, abs(current - capture.top) < 0.5 { return }
        var bounds = clip.bounds
        bounds.origin.y += clip.isFlipped ? target - current : current - target
        // Clamped to the document, as AppKit clamps a scroll.
        let origin = clip.constrainBoundsRect(bounds).origin
        guard abs(origin.y - clip.bounds.origin.y) > 0.5 else { return }
        isRestoring = true
        clip.scroll(to: origin)
        reflectScrolledClipView(clip)
        isRestoring = false
    }
}

/// The Scrolls of one Surface window (PX-073-G11), held by its `SurfaceContentView`.
@MainActor
final class ScrollAnchorHost {
    private let scrollViews = NSHashTable<SemanticScrollView>.weakObjects()

    func register(_ scrollView: SemanticScrollView) {
        scrollViews.add(scrollView)
    }

    func unregister(_ scrollView: SemanticScrollView) {
        scrollViews.remove(scrollView)
    }

    /// Notes what every Scroll under `root` shows, before a change reaches its views, and asks
    /// for the layout pass that restores it.
    func capture(in root: NSView) {
        var captured = false
        for scrollView in scrollViews.allObjects where scrollView.captureAnchorIfNeeded() {
            captured = true
        }
        if captured {
            root.needsLayout = true
        }
    }

    /// Restores every captured Scroll. Called from `root`'s `layout()`: the views under it are
    /// laid out first, so every frame the anchors are measured against is final.
    func restore(in root: NSView) {
        let pending = scrollViews.allObjects.filter(\.hasPendingAnchor)
        guard !pending.isEmpty else { return }
        for subview in root.subviews {
            subview.layoutSubtreeIfNeeded()
        }
        for scrollView in pending {
            scrollView.restoreAnchor()
        }
    }
}
