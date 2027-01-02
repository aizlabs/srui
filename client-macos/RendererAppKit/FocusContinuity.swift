//
// FocusContinuity.swift
// RendererAppKit
//
// Keyboard focus across what a session's connection does to its windows (PX-073-G12; §18,
// §22.5 "focus", §22.6).
//
// Focus is local interaction state: nothing here is sent, and the server neither sees nor sets
// it. Two things take it away without the user:
//
// - A remount rebuilds every window (a resume's or a replacement's snapshot). AppKit gives a new
//   window's focus to its first text field, with its text selected, so the next key would edit a
//   field the user never chose.
// - While the session is stale the controls that would send an event are not enabled
//   (`ControlFactory.holdsActionWhileStale`), and a control that is not enabled loses the focus.
//
// So the renderer notes, per window, the node that has the focus (and a text editor's selection)
// just before either, and afterwards gives it back to that node's control. When the control is
// only held back by the stale session, the window's main collection has the focus meanwhile and
// the control gets it back when the session is live, unless the user moved the focus, even back
// to where it was put. When the control is gone, or is another one under the same node id (another
// incarnation's), or not shown or not enabled any more, the focus stays with the main
// collection: the first shown List, Table or Tree with a selection, else the first shown one.
// Without one nothing has it. A text field the user was not in is never chosen.
//
// A toolbar's search field is, in a new window, the button AppKit collapses it to, until the
// title bar has settled. AppKit is asked to open it, and it has the focus when it is open.
//
// A third thing is a commit that disables or collapses the Button or Toggle that has the focus
// (PX-073-G20): one that another replaces in its place, or that waits a moment before it can be
// pressed again. AppKit's choice is then the next view that takes the focus wherever in the window
// that is, a text field included. Here the focus stays in its place: with the control, which has it
// again once it is enabled; for one that is not shown any more, with the shown control of its type
// nearest to its place, in its own container first and then in those around it up to what scrolls,
// the following ones before the preceding ones. Until that one is enabled nothing has the focus,
// and the user's own choice meanwhile ends the wait. Where a commit takes away or replaces the
// control that is waited for, the same rule finds another one at once, or ends the wait: a control
// that comes back later, for something else, is not the one it was.
//
// A window that opens for the first time has no predecessor, and AppKit's own choice stands.
// A structural commit applied in place keeps the focus itself (`LayoutRenderer.applyStructure`).
//
// What is remembered is one entry per window of the last tree (a Surface's, or a presented
// Dialog's sheet), consumed when the focus is given back and pruned with the tree like
// `surfaceFrameMemory`.
//
// RendererAppKit is the only AppKit-touching client layer.
//

import AppKit
import SemanticModel

/// The focus of one window: the node that has it, and a text editor's selection.
public struct RememberedFocus: Equatable, Sendable {
    /// `nil` when nothing in the window had the focus.
    public var nodeID: NodeId?
    /// What the node was: a node id names one node only within a session (§6.2), so another
    /// incarnation's node of that id is the same control only when it is of the same type and
    /// takes text as before.
    public var nodeType: TypeRef?
    public var isEditable: Bool
    public var selection: NSRange?

    public init(nodeID: NodeId? = nil, nodeType: TypeRef? = nil, isEditable: Bool = false, selection: NSRange? = nil) {
        self.nodeID = nodeID
        self.nodeType = nodeType
        self.isEditable = isEditable
        self.selection = selection
    }
}

extension LayoutRenderer {
    /// The windows of this renderer, each by the node that owns it: the Surfaces', and the sheets
    /// of the presented Dialogs.
    private var ownedWindows: [(owner: NodeId, window: NSWindow)] {
        registry.allHandles.compactMap { handle in
            if let window = handle.window { return (handle.nodeID, window) }
            guard handle.nodeType == .dialog, let controller = controlFactory.dialogController(of: handle),
                  controller.isPresented else { return nil }
            return (handle.nodeID, controller.sheet)
        }
    }

    /// What has the focus in each window now, by the window's owner.
    var currentFocus: [NodeId: RememberedFocus] {
        let focused = focusedViews(in: registry.allHandles)
        return Dictionary(ownedWindows.map { owner, window in
            guard let focus = focused.first(where: { $0.window === window }),
                  let handle = registry.handle(for: focus.nodeID) else { return (owner, RememberedFocus()) }
            return (owner, RememberedFocus(
                nodeID: focus.nodeID, nodeType: handle.nodeType, isEditable: takesText(handle), selection: focus.selection
            ))
        }) { first, _ in first }
    }

    /// Whether the user can type in the control of `handle`, as its node says: a stale session's
    /// fields take no typing for the moment.
    private func takesText(_ handle: RenderHandle) -> Bool {
        (handle.nodeType == .textInput || handle.nodeType == .textArea) && !handle.publishedReadOnly
    }

    /// Notes what has the focus in each window. A focus that is waiting for its control stays
    /// noted: the user has not moved it.
    func rememberFocus() {
        for (owner, focus) in currentFocus where focusWaits[owner] == nil {
            focusMemory[owner] = focus
        }
    }

    /// Gives each window the focus noted for it (see the file header). `rebuilt` windows are new:
    /// whatever has the focus in them, and its selection, is AppKit's choice.
    func returnFocus(rebuilt: Bool = false) {
        for (owner, window) in ownedWindows {
            guard let wanted = focusMemory[owner] else { continue }
            let isNew = rebuilt || focusWaits[owner] != nil
            let wasMoving = isMovingFocus
            isMovingFocus = true
            defer { isMovingFocus = wasMoving }
            if let nodeID = wanted.nodeID, let handle = registry.handle(for: nodeID),
               handle.nodeType == wanted.nodeType, takesText(handle) == wanted.isEditable {
                controlFactory.placeToolbarItems(of: window)
                if openSearch(handle, of: owner, in: window) { continue }
                if focus(handle, in: window, selection: wanted.selection, isNew: isNew) {
                    forgetFocus(of: owner)
                    continue
                }
                if handle.showsStaleReason, !shortcutRouter.isHiddenInCommittedTree(nodeID) {
                    // Already waiting: the focus is where it was put.
                    if focusWaits[owner] != nil { continue }
                    focusCollection(mainCollection(of: owner, in: window), in: window)
                    awaitFocus(of: owner, in: window)
                    continue
                }
            }
            focusCollection(mainCollection(of: owner, in: window), in: window)
            forgetFocus(of: owner)
        }
    }

    /// Keeps the focus of `owner` noted until its control can take it, or until the first change
    /// of the window's focus that is not the renderer's: the user's choice is the newer one,
    /// also when it is where the focus was put.
    private func awaitFocus(of owner: NodeId, in window: NSWindow) {
        focusWaits[owner] = window.observe(\.firstResponder) { [weak self] _, _ in
            MainActor.assumeIsolated {
                guard let self, !self.isMovingFocus,
                      // AppKit opening a search field puts the focus where it is wanted.
                      self.currentFocus[owner]?.nodeID != self.focusMemory[owner]?.nodeID
                          || self.focusMemory[owner] == nil else { return }
                self.forgetFocus(of: owner)
            }
        }
    }

    /// Whether `transaction` may take the focus from a control that stays mounted.
    static func mayTakeFocus(_ transaction: Transaction) -> Bool {
        transaction.operations.contains { operation in
            switch operation {
            case .setProperty(_, let property, _), .clearProperty(_, let property):
                property == .enabled || property == .visibility
            case .batchPropertySet(_, let properties):
                properties.contains { $0.property == .enabled || $0.property == .visibility }
            default: false
            }
        }
    }

    /// Keeps the focus where it was before a commit that disabled or collapsed the control that had
    /// it, `focused`, or gives it to the control that waited for it (see the file header).
    func keepFocus(of focused: [Focus], in store: SemanticStore) {
        for (owner, window) in ownedWindows {
            var wanted: NodeId?
            if focusWaits[owner] != nil, let waiting = focusMemory[owner], let nodeID = waiting.nodeID {
                let hasPlace = waiting.nodeType == .button || waiting.nodeType == .toggle
                wanted = hasPlace ? shownControl(nearestTo: nodeID, in: store) : nodeID
                if wanted == nil { forgetFocus(of: owner) }
            }
            if let before = focused.first(where: { $0.window === window }), window.firstResponder !== before.responder,
               let held = registry.handle(for: before.nodeID), held.nodeType == .button || held.nodeType == .toggle {
                wanted = shownControl(nearestTo: before.nodeID, in: store)
                if wanted == nil { window.makeFirstResponder(nil) }
            }
            guard let wanted, let handle = registry.handle(for: wanted) else { continue }
            if focus(handle, in: window, selection: focusMemory[owner]?.selection) {
                forgetFocus(of: owner)
            } else if focusWaits[owner] == nil {
                window.makeFirstResponder(nil)
                focusMemory[owner] = RememberedFocus(nodeID: wanted, nodeType: handle.nodeType)
                awaitFocus(of: owner, in: window)
            } else if focusMemory[owner]?.nodeID != wanted {
                focusMemory[owner] = RememberedFocus(nodeID: wanted, nodeType: handle.nodeType)
            }
        }
    }

    /// `nodeID` while it is shown, else the shown control of its type nearest to its place.
    private func shownControl(nearestTo nodeID: NodeId, in store: SemanticStore) -> NodeId? {
        guard let type = store.getNode(nodeID)?.nodeType else { return nil }
        func isShown(_ id: NodeId) -> Bool { registry.view(for: id)?.isHiddenOrHasHiddenAncestor == false }
        if isShown(nodeID) { return nodeID }
        func first(in nodes: some Sequence<NodeId>, forward: Bool) -> NodeId? {
            for id in nodes where isShown(id) {
                guard let node = store.getNode(id) else { continue }
                if node.nodeType == type { return id }
                let children = node.orderedChildren
                let found = forward ? first(in: children, forward: true) : first(in: children.reversed(), forward: false)
                if let found { return found }
            }
            return nil
        }
        var place = nodeID
        while let parentID = store.getNode(place)?.parentID, let parent = store.getNode(parentID) {
            if let at = parent.orderedChildren.firstIndex(of: place) {
                if let next = first(in: parent.orderedChildren[(at + 1)...], forward: true)
                    ?? first(in: parent.orderedChildren[..<at].reversed(), forward: false) { return next }
            }
            guard parent.nodeType != .scroll, parent.nodeType != .tabs, parent.nodeType != .surface else { return nil }
            place = parentID
        }
        return nil
    }

    /// Forgets the focus of windows this tree does not have; of a Dialog's sheet that is not up,
    /// only once the windows are on screen and it could be.
    func pruneFocusMemory() {
        // No window at all is the gap between two trees, not a tree without these windows.
        guard !registry.surfaceHandles.isEmpty else { return }
        let present = surfacesShown ? Set(ownedWindows.map(\.owner)) : registry.nodeIDs
        focusMemory = focusMemory.filter { present.contains($0.key) }
        focusOpenings = focusOpenings.filter { present.contains($0.key) }
        focusWaits = focusWaits.filter { present.contains($0.key) }
    }

    private func forgetFocus(of owner: NodeId) {
        focusMemory[owner] = nil
        focusWaits[owner] = nil
        focusOpenings[owner] = nil
    }

    /// Has AppKit open the toolbar search field `handle` when it is collapsed to its button; it
    /// gets the focus back, with its selection, once it is open. `false` when it need not be, or
    /// may not be, opened.
    private func openSearch(_ handle: RenderHandle, of owner: NodeId, in window: NSWindow) -> Bool {
        guard let search = handle.toolbarItem as? NSSearchToolbarItem, search.searchField.window === window,
              search.searchField.isHidden, search.searchField.isEnabled,
              !shortcutRouter.isHiddenInCommittedTree(handle.nodeID) else { return false }
        guard focusOpenings[owner] == nil else { return true }
        window.makeFirstResponder(nil)
        awaitFocus(of: owner, in: window)
        focusOpenings[owner] = search.searchField.observe(\.isHidden) { [weak self] _, _ in
            // After the turn in which AppKit shows the field and puts the focus in it.
            DispatchQueue.main.async {
                guard let self, self.focusOpenings[owner] != nil else { return }
                self.focusOpenings[owner] = nil
                self.returnFocus()
            }
        }
        search.beginSearchInteraction()
        return true
    }

    /// Focuses `handle`'s control when it is shown in `window` and takes the focus. A control
    /// that never lost it (not `isNew`) is left alone, with what is being typed in it.
    private func focus(_ handle: RenderHandle, in window: NSWindow, selection: NSRange?, isNew: Bool = true) -> Bool {
        let view = Self.focusView(of: handle)
        guard view.window === window, !view.isHiddenOrHasHiddenAncestor,
              !shortcutRouter.isHiddenInCommittedTree(handle.nodeID) else { return false }
        if focusedViews(in: [handle]).contains(where: { $0.window === window && $0.nodeID == handle.nodeID }) {
            guard isNew else { return true }
        } else {
            guard view.acceptsFirstResponder, window.makeFirstResponder(view) else { return false }
        }
        if let selection, let editor = window.firstResponder as? NSText,
           NSMaxRange(selection) <= (editor.string as NSString).length {
            editor.selectedRange = selection
        }
        return true
    }

    private func focusCollection(_ collection: RenderHandle?, in window: NSWindow) {
        if let collection {
            _ = focus(collection, in: window, selection: nil)
        } else {
            window.makeFirstResponder(nil)
        }
    }

    /// The first shown List, Table or Tree of `owner`'s window with a selection, in document
    /// order, else the first shown one.
    private func mainCollection(of owner: NodeId, in window: NSWindow) -> RenderHandle? {
        let store = shortcutRouter.store
        var first: RenderHandle?
        var pending = [owner]
        while let nodeID = pending.popLast() {
            guard let node = store.getNode(nodeID) else { continue }
            if let handle = registry.handle(for: nodeID),
               node.nodeType == .list || node.nodeType == .table || node.nodeType == .tree,
               let table = Self.focusView(of: handle) as? NSTableView, table.window === window,
               table.acceptsFirstResponder, !table.isHiddenOrHasHiddenAncestor,
               !shortcutRouter.isHiddenInCommittedTree(nodeID) {
                if !table.selectedRowIndexes.isEmpty { return handle }
                first = first ?? handle
            }
            pending += node.orderedChildren.reversed()
        }
        return first
    }

    /// The view of `handle` that takes the keyboard focus: a collection's or a text area's
    /// document, a Tabs' strip, a ChoiceGroup's control, any other node's own view.
    static func focusView(of handle: RenderHandle) -> NSView {
        switch handle.view {
        case let scroll as NSScrollView: scroll.documentView ?? scroll
        case let tabs as SemanticTabsView: tabs.strip
        case let group as SemanticChoiceGroupView:
            group.segmentedControl ?? group.radioButtons.first { $0.state == .on } ?? group.radioButtons.first ?? group
        default: handle.view
        }
    }
}

/// A scroll view whose scrollers take no keyboard focus: with keyboard navigation for all
/// controls on, Tab stopped at each scroller of a table on its way to the next control
/// (PX-073-G12). The arrow and page keys scroll what is focused.
@MainActor
public class UnfocusedScrollerScrollView: NSScrollView {
    /// AppKit tiles after it made or replaced a scroller.
    public override func tile() {
        super.tile()
        for case let scroller? in [verticalScroller, horizontalScroller] where !scroller.refusesFirstResponder {
            scroller.refusesFirstResponder = true
        }
    }
}
