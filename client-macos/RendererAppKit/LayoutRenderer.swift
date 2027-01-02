import AppKit
import SemanticModel
import Text
import Metrics

public enum LayoutRendererError: Error, Equatable, Sendable {
    case missingSemanticNode(NodeId)
    case missingRenderHandle(NodeId)
    case missingParentHandle(NodeId)
}

/// Retained hierarchy coordinator. Scalar mutations and model content updates update existing
/// handles in place. A graph mutation (CREATE_NODE, DELETE_NODE, MOVE_NODE, REORDER_CHILDREN) is
/// applied in place too (PX-073-G11; §23's structure-affecting class): only the subtree it names
/// is rebuilt, under its surviving parent, so no Surface window is closed or recreated by a
/// commit, and every view outside that subtree keeps its identity, scroll position, selection and
/// keyboard focus (`applyStructure`). A full remount (`mount(store:)`) is the attach and
/// replacement path, and a resume's only when the mounted tree is not that session's at the state
/// it resumes at, or lacks what only a mount restores (§18; `MountedTreeAdoption.swift`).
///
/// A standard Scroll keeps what it shows across a layout change (`ScrollAnchorRendering.swift`):
/// each commit notes it before changing any view, and the window's next layout pass restores it.
///
/// A committed operation on a List/Table/Tree `value` is a server promotion of its selection
/// (§6.3): it is applied after that commit's model refresh and reveals the row once. Other commits
/// and remounts restore the selection without revealing (`CollectionSelectionPromotion.swift`).
///
/// A List/Table/Tree `keep_visible` is a server hint, never selection (§6.3, §22.7): after the
/// model refresh (and after any promotion) each refreshed or hinted collection reveals the hinted
/// row when the commit set the property or moved the item (`CollectionKeepVisibleRendering.swift`).
///
/// A Split's children are mounted as its panes (`SplitRendering.swift`, PX-070-G02). Its divider
/// positions are local: a non-structural commit leaves the split view and its dividers alone, and
/// a remount restores the remembered pane proportions (§7.6, §22.5).
///
/// A Surface window's frame is local too (PX-073-G07; §7.6 "resize locally", §22.5): a remount
/// that rebuilds the window, as a resume's or a replacement's snapshot does (§18), gives the new
/// window the frame its predecessor had. Neither memory is dropped by a mount of a store with no
/// roots (the gap a REPLACED decision or a fresh WELCOME leaves between two trees, §18), only by
/// the next tree that lacks the node, so a replaced incarnation that rebuilds the same window keeps
/// its frame and divider. `localWindowPresentation` / `adoptLocalWindowPresentation` carry both to
/// another renderer of the same saved connection.
///
/// Where a Surface window opens (PX-073-G15; §10, §22.5), first match wins: the frame its
/// predecessor had in this session (the remount memory above); the frame the user last gave it
/// in an earlier launch (`surfaceFrameStore`, when it still intersects a screen); the content
/// size of the Surface's `preferred_size`, capped to the screen's visible frame; else AppKit's
/// default. The hint is an initial size only: it is never a constraint, so the user's resize
/// wins and a later change of the hint leaves an open window alone.
///
/// A metrics graph is drawn plain inside an emphasized or de-emphasized group
/// (`metricsGraphPresentation(for:in:)`, `MetricsRendering.swift`): read from the committed tree
/// when the graph is mounted and whenever a Row's or Column's `role` changes, in place. The same
/// role gives the graph its natural height (`applyMetricsGraphContext`). Graphs in a de-emphasized
/// group of a de-emphasized group are parts of that figure and share its time axis
/// (`metricsFigure(for:in:)`, `alignMetricsFigures`; PX-073-G20). No child of a Column is
/// wider than the Column less its padding (`reconcileFillConstraints`). The Texts of a one-line
/// Row (the stack a Row is in a Grid, a Row or a Split pane) share a first baseline
/// (`reconcileRowBaseline`), as the Texts of a wrapping Row's line do.
@MainActor
public final class LayoutRenderer {
    public let registry: RenderRegistry
    public let controlFactory: ControlFactory

    /// Whether surfaces have been ordered on screen, so a remount can restore visibility.
    private(set) var surfacesShown = false

    /// What the mounted tree is a mount of (PX-073-G18, `MountedTreeAdoption.swift`); `nil` before
    /// the first mount, from the start of a mount or commit until it has succeeded, so never set
    /// for a tree a failure left half built, and once a Surface window was closed.
    var mountedTree: MountedTree?

    /// Whether the commit being applied changed a Dialog's `visibility`. Dialogs are presented
    /// and dismissed once the whole commit is applied, so a sheet is sized from its committed
    /// content whatever the order of the commit's operations (PX-016-G03).
    private var dialogsNeedReconcile = false

    /// Presented Dialogs whose content the commit being applied changed: a structural change
    /// inside one, or a property of a node in its sheet. Each is fitted to its content once, at
    /// the end of the commit, for the same reason (PX-073-G11).
    private var dialogsNeedFit: Set<NodeId> = []

    /// Whether the commit being applied changed what `reconcileKeyEquivalents` reads.
    private var keyEquivalentsNeedReconcile = false

    /// The frame of each Surface window a remount closed, keyed by its Surface node (PX-073-G07).
    /// Written by `tearDown()`, read when `mount(nodeID:from:)` creates that node's window again.
    /// Pruned to the mounted Surfaces by every mount of a non-empty tree, so it holds at most one
    /// entry per Surface of the last tree; never sent (§7.6, §22.5).
    public private(set) var surfaceFrameMemory: [NodeId: NSRect] = [:]

    /// For each Surface window a remount closed, whether it was the key window (or had the key
    /// sheet), until its successor is presented (PX-073-G12).
    private var closedSurfaces: [NodeId: Bool] = [:]

    /// The key window AppKit was left with when a remount closed the one that was key.
    private weak var keyWindowAfterClosing: NSWindow?

    /// The application's key window, and how a window is presented, as key or not. Replaceable: a
    /// test host has no key window and shows none.
    var keyWindow: @MainActor () -> NSWindow? = { SurfacePresentation.keyWindow }
    var presentWindow: @MainActor (NSWindow, Bool) -> Void = {
        SurfacePresentation.forHostApplication().present($0, asKey: $1)
    }

    /// What had the keyboard focus in each window before a remount or a stale session took it
    /// away, by the window's owner (PX-073-G12, `FocusContinuity.swift`); never sent.
    var focusMemory: [NodeId: RememberedFocus] = [:]

    /// The windows whose focus waits for its own control (for the session to be live, or for a
    /// search field to open), by owner: each watches for the user moving the focus meanwhile.
    var focusWaits: [NodeId: NSKeyValueObservation] = [:]
    /// Whether the renderer is moving the focus itself.
    var isMovingFocus = false

    /// The toolbar search fields being opened to take the focus back, by the window's owner; each
    /// ends when its field is open, or with its window.
    var focusOpenings: [NodeId: NSKeyValueObservation] = [:]

    /// The frames the user gave this connection's Surface windows, kept across launches
    /// (PX-073-G15, `SurfaceFramePersistence.swift`); `nil` keeps nothing. Set by the connection
    /// manager, which owns the connection's stable identity, before the first mount.
    public var surfaceFrameStore: SurfaceFrameStore?

    /// The visible frames of the screens a window may open on, the main one first. A window's
    /// `preferred_size` is capped to one of them and a stored frame is used only while it
    /// intersects one. Replaceable, so tests need no particular screen.
    public var screenVisibleFrames: @MainActor () -> [NSRect] = {
        ([NSScreen.main].compactMap { $0 } + NSScreen.screens.filter { $0 !== NSScreen.main }).map(\.visibleFrame)
    }

    /// The observer of each Surface window's moves and resizes, dropped when this renderer closes
    /// the window, and with this renderer when its owner lets go of both.
    private(set) var frameObservers: [ObjectIdentifier: SurfaceFrameObserver] = [:]

    /// Whether this renderer is placing a window itself: such a frame is not the user's.
    private var isPlacingWindow = false

    /// Client-owned status line on every Surface window of this session (PX-022-G01), or `nil`.
    ///
    /// The connection manager, never the server, sets it from the transport state it owns (§17
    /// DETACHED, §18 continuity decisions), so a window can say its data is stale without trusting
    /// a remote claim. It is drawn as `NSWindow.subtitle`, which no Surface property writes: the
    /// server-owned `label` keeps `NSWindow.title`, and neither overwrites the other. It also sets
    /// the window's accessibility help, because whether AppKit folds the subtitle into the window's
    /// accessibility title varies by macOS release (§22.8). It lives as long as this renderer and
    /// is applied to every Surface window `mount(nodeID:from:)` creates, so a remount that rebuilds
    /// the windows, or a later commit that adds one, keeps it.
    ///
    /// While it is set, users cannot change a collection's selection (PX-022-G02): the status says the
    /// session is not live, so a selection could not be reported (§18), and kept locally it would
    /// disagree with the server's view of the selection after the reconnect (§22.5). Everything
    /// else the window caches stays readable and scrollable.
    ///
    /// While it is set, every action control (Button, Toggle) also shows as not enabled, natively
    /// and to accessibility (PX-022-G03; §18, §22.8): the session sends no new event until a
    /// continuity decision and keeps no click for later, so an enabled-looking button would take a
    /// click that goes nowhere. Text inputs stay editable, because an edit is kept and replayed on
    /// resume (§18.3). Clearing the status shows each control's server-published `enabled` again,
    /// including a value the server committed while the window was stale.
    public private(set) var sessionWindowStatus: String?

    /// Client-owned identity line on every Surface window of this session (PX-095), or `nil`.
    ///
    /// The connection manager sets it from its own saved endpoint and the session ID its transport
    /// attached to, so windows of two hosts that serve the same application, node IDs, process IDs
    /// and names still say which host, account and incarnation each belongs to. Like the status, it
    /// lives as long as this renderer and reaches every window `mount(nodeID:from:)` creates. It is
    /// drawn by a titlebar accessory (`SessionWindowIdentity`), so neither the server's title nor
    /// the status subtitle is touched.
    public private(set) var sessionWindowIdentity: SessionWindowIdentity?

    /// Local dispatch of the standard `shortcut` property for this renderer's surfaces.
    public let shortcutRouter: ShortcutRouter

    /// The nodes `mount(nodeID:from:)` mounts while a structural commit is applied in place
    /// (PX-073-G11); `nil` outside `applyStructure`.
    private var mountedInPlace: Set<NodeId>?

    /// Where this renderer's menu-bar Menus are shown (PX-016-G02): the process's one menu bar
    /// unless a caller, such as a test, supplies its own.
    public let menuBar: ServerMenuBar

    public init(
        registry: RenderRegistry = RenderRegistry(),
        controlFactory: ControlFactory = ControlFactory(),
        menuBar: ServerMenuBar = .shared
    ) {
        self.registry = registry
        self.controlFactory = controlFactory
        self.menuBar = menuBar
        let router = ShortcutRouter(registry: registry)
        self.shortcutRouter = router
        controlFactory.shortcutKeyEquivalentHandler = { [weak router] event, window in
            router?.handleKeyEquivalent(event, in: window) ?? false
        }
        controlFactory.dialogEscapeHandler = { [weak router] event, dialogID, window in
            router?.activateOnlyButton(ofDialog: dialogID, for: event, in: window) ?? false
        }
        controlFactory.shellItemMayPerform = { [weak router] nodeID in
            router.map { $0.committedRefusal(for: nodeID) == nil } ?? true
        }
    }

    /// Rebuilds every handle from `store`.
    ///
    /// - Parameter promotedNodeIDs: collections whose `value` the committed transaction set or
    ///   cleared; their promoted selection is applied as a new promotion (§6.3). Every other
    ///   collection restores its selection from semantic state and local memory.
    /// - Parameter owner: whose tree this is, for `adoptMountedTree(for:owner:)`.
    public func mount(
        store: SemanticStore,
        preserveLocalText: Bool = false,
        promotedNodeIDs: Set<NodeId> = [],
        keepVisibleNodeIDs: Set<NodeId> = [],
        owner: AnyHashable? = nil
    ) throws {
        RendererDiagnostics.log(
            "mount begin revision=\(store.revision) roots=\(store.rootIDs.count)"
        )
        mountedTree = nil
        let remount: () throws -> Void = {
            // Window close emits end-editing synchronously. That callback must not flush
            // pending drafts before rebuild, or the new adapter reapplies the stale store string (§22.6).
            self.tearDown()
            for rootID in store.rootIDs {
                try self.mount(nodeID: rootID, from: store)
            }
        }
        shortcutRouter.store = store
        if preserveLocalText {
            try controlFactory.textEditingSession.withPreservedLocalText(remount)
        } else {
            try remount()
        }
        // tearDown() closed the previous surfaces; a remount must not leave the UI invisible.
        if surfacesShown {
            presentWindows()
        }
        reconcileKeyEquivalents()
        // A remount rebuilds every view, so the Tab order is recomputed from the new hierarchy.
        recalculateKeyViewLoops()
        // A presented Dialog's sheet goes up on the rebuilt window (PX-016-G03).
        reconcileDialogs(in: store)
        // The rebuilt windows' menu-bar Menus are registered for when each is key (PX-016-G02).
        reconcileMenuBar()
        let present = Set(registry.allHandles.map(\.nodeID))
        applyPromotedSelections(store: store, explicit: promotedNodeIDs, only: nil)
        applyKeepVisible(store: store, explicit: keepVisibleNodeIDs, only: nil)
        controlFactory.pruneCollectionSelectionMemory(keeping: present)
        // PX-073-G07: a store with no roots is the gap between two trees (a REPLACED reset, a
        // fresh WELCOME, a dropped context's close), not a tree without these nodes, so the
        // window frames and divider positions wait for the next tree to say which survive.
        if !store.rootIDs.isEmpty {
            controlFactory.pruneSplitProportionMemory(keeping: present)
            surfaceFrameMemory = surfaceFrameMemory.filter { present.contains($0.key) }
            // The windows are up and the selections are back: the focus goes where it was.
            if surfacesShown { returnFocus(rebuilt: true) }
            pruneFocusMemory()
            closedSurfaces = closedSurfaces.filter { present.contains($0.key) }
        }
        controlFactory.textEditingSession.syncPresentNodes(present)
        Task {
            await controlFactory.terminalSession.syncPresentNodes(present)
        }
        alignMetricsFigures(in: store)
        mountedTree = MountedTree(
            store: store, extensionKinds: controlFactory.extensionMountResolver.extensionKinds, owner: owner
        )
        RendererDiagnostics.log("mount complete handles=\(registry.count)")
    }

    @discardableResult
    public func apply(
        transaction: Transaction,
        newStore: SemanticStore
    ) throws -> [DirtyClassification] {
        let shown = mountedTree
        mountedTree = nil
        let classifications = DirtyClassifier.classify(transaction)
        let promotedNodeIDs = Self.promotionTargets(of: transaction, in: newStore)
        let keepVisibleNodeIDs = Self.keepVisibleTargets(of: transaction, in: newStore)
        shortcutRouter.store = newStore
        dialogsNeedReconcile = false
        dialogsNeedFit = []
        // A commit that takes a view out of the window moves the focus; the user did not.
        isMovingFocus = true
        defer { isMovingFocus = false }
        let focused = Self.mayTakeFocus(transaction) ? focusedViews(in: registry.allHandles) : []
        // PX-073-G11: what each Scroll shows, before this commit changes a view under it.
        captureScrollAnchors()
        let structural = classifications.contains(where: \.isStructureAffecting)
        keyEquivalentsNeedReconcile = structural
        // Nodes this commit mounted: built from the committed store, so no operation is applied
        // to them again.
        var mounted: Set<NodeId> = []
        if structural {
            RendererDiagnostics.log(
                "transaction revision=\(transaction.newRevision) structural; applying in place"
            )
            mounted = try applyStructure(of: transaction, store: newStore)
            // Putting the changed hierarchy in place can lay the window out (the key view loop
            // is recalculated), which restores the Scrolls and uses up what was noted above. The
            // commit's property operations come next and can move content as well: note again
            // whatever is no longer pending.
            captureScrollAnchors()
        } else {
            RendererDiagnostics.log(
                "transaction revision=\(transaction.newRevision) non-structural operations=\(transaction.operations.count)"
            )
        }

        var changedModelIDs = Set(classifications.compactMap { classification -> ModelId? in
            if case .modelContent(let modelID) = classification {
                return modelID
            }
            return nil
        })
        // A model created by this commit is new content for the mounted nodes that name it.
        for case .createModel(let modelID, _, _) in transaction.operations {
            changedModelIDs.insert(modelID)
        }

        /// Whether an operation on `nodeID` is already shown: the node was mounted by this
        /// commit, or a later operation of the commit deleted it.
        func isSettled(_ nodeID: NodeId) -> Bool {
            structural && (mounted.contains(nodeID) || newStore.getNode(nodeID) == nil)
        }

        var affectedCollectionNodeIDs: Set<NodeId> = []
        // Tables and Trees whose units, or label (a Table's heading without `columns`), changed.
        // Their columns are measured once the collections below hold this commit's rows.
        var changedColumnNodeIDs: Set<NodeId> = []
        for operation in transaction.operations {
            switch operation {
            case .setProperty(let nodeID, let property, _),
                 .clearProperty(let nodeID, let property):
                guard !isSettled(nodeID) else { continue }
                guard !controlFactory.extensionMountResolver.isSuppressedFallbackNode(
                    nodeID,
                    in: newStore
                ) else { continue }
                if property == .columnUnits || property == .label { changedColumnNodeIDs.insert(nodeID) }
                if property == .columnSensitivities {
                    // Replica-only metadata: the renderer draws nothing from it (PX-094-G01).
                    // (`column_units` aligns its columns, PX-073-G15, and is applied below.)
                    continue
                } else if isCollectionProperty(property), !isChoiceNode(nodeID, in: newStore) {
                    affectedCollectionNodeIDs.insert(nodeID)
                } else if promotedNodeIDs.contains(nodeID), property == .value {
                    continue
                } else if keepVisibleNodeIDs.contains(nodeID), property == .keepVisible {
                    continue
                } else {
                    try apply(property: property, nodeID: nodeID, store: newStore)
                }

            case .batchPropertySet(let nodeID, let properties):
                guard !isSettled(nodeID) else { continue }
                guard !controlFactory.extensionMountResolver.isSuppressedFallbackNode(
                    nodeID,
                    in: newStore
                ) else { continue }
                for property in properties {
                    if property.property == .columnUnits || property.property == .label { changedColumnNodeIDs.insert(nodeID) }
                    if property.property == .columnSensitivities {
                        continue
                    } else if isCollectionProperty(property.property), !isChoiceNode(nodeID, in: newStore) {
                        affectedCollectionNodeIDs.insert(nodeID)
                    } else if promotedNodeIDs.contains(nodeID), property.property == .value {
                        continue
                    } else if keepVisibleNodeIDs.contains(nodeID), property.property == .keepVisible {
                        continue
                    } else {
                        try apply(property: property.property, nodeID: nodeID, store: newStore)
                    }
                }

            default:
                break
            }
        }

        if !changedModelIDs.isEmpty {
            for handle in registry.allHandles where !mounted.contains(handle.nodeID) {
                if let node = newStore.getNode(handle.nodeID),
                   let modelRef = node.modelRef,
                   changedModelIDs.contains(modelRef) {
                    affectedCollectionNodeIDs.insert(handle.nodeID)
                }
            }
        }
        refreshMetricsViews(transaction: transaction, changedModelIDs: changedModelIDs, store: newStore)

        for nodeID in affectedCollectionNodeIDs {
            guard let handle = registry.handle(for: nodeID) else {
                throw LayoutRendererError.missingRenderHandle(nodeID)
            }
            guard let node = newStore.getNode(nodeID) else {
                throw LayoutRendererError.missingSemanticNode(nodeID)
            }
            controlFactory.refreshCollection(in: handle, for: node, store: newStore)
            configureCollectionScrolling(for: handle)
            RendererDiagnostics.log(
                "refreshed collection node=\(nodeID) view=\(ObjectIdentifier(handle.view))"
            )
        }

        for nodeID in changedColumnNodeIDs.subtracting(affectedCollectionNodeIDs) {
            guard let handle = registry.handle(for: nodeID), let node = newStore.getNode(nodeID) else { continue }
            controlFactory.refreshColumnPresentation(in: handle, for: node, store: newStore)
        }

        // A collection this commit mounted takes its selection and its hinted row from semantic
        // state and local memory, as after a remount (§6.3, §22.5).
        let mountedCollections = mounted.filter { nodeID in
            registry.handle(for: nodeID).map { isSelectableCollection($0.nodeType) } ?? false
        }
        // After the model refresh, so the promoted item's row reflects this commit (§6.3, §8).
        let promotionCandidates = promotedNodeIDs.union(mountedCollections)
        if !promotionCandidates.isEmpty {
            applyPromotedSelections(store: newStore, explicit: promotedNodeIDs, only: promotionCandidates)
        }
        // Also after the model refresh: a commit that moved the hinted item reveals its new row;
        // a collection this commit neither refreshed nor hinted cannot have moved it (§6.3, §22.7).
        let keepVisibleCandidates = affectedCollectionNodeIDs.union(keepVisibleNodeIDs).union(mountedCollections)
        if !keepVisibleCandidates.isEmpty {
            applyKeepVisible(store: newStore, explicit: keepVisibleNodeIDs, only: keepVisibleCandidates)
        }
        if keyEquivalentsNeedReconcile {
            keyEquivalentsNeedReconcile = false
            reconcileKeyEquivalents()
        }
        // Last, after every property, model and collection of this commit reached its view.
        if dialogsNeedReconcile {
            dialogsNeedReconcile = false
            reconcileDialogs(in: newStore)
        }
        // A sheet that was already up follows its committed content; one just presented is fitted
        // by its presentation, and fitting again changes nothing.
        for dialogID in dialogsNeedFit {
            if let handle = registry.handle(for: dialogID),
               let controller = controlFactory.dialogController(of: handle), controller.isPresented {
                controller.fitToContent()
            }
        }
        dialogsNeedFit = []
        // Each window's menu-bar Menus as a structural commit left them: created, deleted, moved
        // or in a new order (PX-016-G02). Registered here, with the Dialogs, so a Menu enters the
        // menu bar with the title and visibility the whole commit gave it; the main menu changes
        // only if the list of the window that owns it did.
        if structural {
            reconcileMenuBar()
        }
        keepFocus(of: focused, in: newStore)
        if var shown {
            shown.store = newStore
            mountedTree = shown
        }

        return classifications
    }

    /// Notes what every Scroll of this renderer's windows shows (PX-073-G11); the windows' next
    /// layout pass restores it (`ScrollAnchorRendering.swift`). Nothing is laid out here: a
    /// commit is not a frame (§12.2).
    private func captureScrollAnchors() {
        for handle in registry.surfaceHandles {
            guard let content = handle.window?.contentView as? SurfaceContentView else { continue }
            content.scrollAnchors.capture(in: content)
        }
        // A Dialog's sheet is a window of its own, with its own content view and anchor host: a
        // Scroll in a presented sheet registers there, not with its Surface's window.
        for handle in registry.allHandles where handle.nodeType == .dialog {
            guard let controller = controlFactory.dialogController(of: handle), controller.isPresented,
                  let content = controller.sheet.contentView as? SurfaceContentView else { continue }
            content.scrollAnchors.capture(in: content)
        }
    }

    // MARK: - Structure in place (PX-073-G11; §23)

    /// Applies the graph mutations of `transaction` to the mounted tree in place and returns the
    /// nodes it mounted.
    ///
    /// The result is read from `store`, the committed state, not replayed operation by
    /// operation, so a node an operation creates and a later one moves or deletes is handled
    /// once:
    ///
    /// - A node that was deleted, moved under another parent, or whose `split_axis` changed is
    ///   torn down with its subtree. A node moved under another parent is mounted again there
    ///   rather than re-parented: what a view is depends on where it sits (a Row wraps only in a
    ///   vertical container, a Text or a collection behaves differently inside a Scroll or a
    ///   Split pane, an extension may suppress its children), and mounting it again gives exactly
    ///   what a mount of the committed tree gives.
    ///   lc-debt: a node moved to another parent loses its views' local state (a nested table's
    ///   scroll position); upgrade path: re-parent the same views when the old and the new place
    ///   give the same view classes and pane/scroll context.
    /// - Every parent whose children an operation changed is reconciled with its committed child
    ///   order: children that kept their place are untouched, a child that changed place among the
    ///   same siblings is attached again as the same view, and a missing child is mounted.
    /// - A root (Surface) is mounted or closed only when the commit creates or deletes it. No
    ///   other window is closed, shown again or made key.
    /// - A Dialog (PX-016-G03) is not in its parent's layout: creating one mounts its sheet and
    ///   presents it, deleting one ends its sheet, and neither moves a sibling or touches the
    ///   window under it. A commit inside a presented Dialog changes the sheet's content in place
    ///   and sizes the sheet to it again. A Tabs page is removed, added or attached again like any
    ///   child; the other pages, hidden ones included, keep their views, and the selection stays
    ///   with its page.
    /// - A Menu and the Toolbar (PX-016-G02) are not in their parent's layout either, and their
    ///   children are their native items: a created, deleted or moved Menu, Toolbar or item
    ///   changes the menu bar, a menu, a collection's context menu or the toolbar and no content
    ///   view, and items that change place are the same native items
    ///   (`ShellStructureRendering.swift`).
    ///
    /// Keyboard focus that was in a view this takes out of the window returns to that node's
    /// view. Local text is preserved, as across a remount (§22.6), when an editor is rebuilt or
    /// loses focus by being re-attached.
    private func applyStructure(of transaction: Transaction, store: SemanticStore) throws -> Set<NodeId> {
        var dirtyParents: [NodeId] = []
        var seenParents: Set<NodeId> = []
        var rootsChanged = false
        func markParent(_ parentID: NodeId?) {
            guard let parentID else {
                rootsChanged = true
                return
            }
            if seenParents.insert(parentID).inserted {
                dirtyParents.append(parentID)
            }
        }
        // Mounted nodes an operation deletes, moves or rebuilds, and those among them that are
        // never kept (deleted or rebuilt; a moved one is kept when its parent is the same).
        var candidates: [NodeId] = []
        var replaced: Set<NodeId> = []
        func rebuild(_ nodeID: NodeId) {
            guard registry.handle(for: nodeID) != nil else { return }
            candidates.append(nodeID)
            replaced.insert(nodeID)
        }
        for operation in transaction.operations {
            switch operation {
            case .createNode(_, _, let parentID, _, _):
                markParent(parentID)
            case .deleteNode(let nodeID):
                rebuild(nodeID)
            case .moveNode(let nodeID, let newParentID, _):
                markParent(newParentID)
                if registry.handle(for: nodeID) != nil {
                    candidates.append(nodeID)
                }
            case .reorderChildren(let parentID, _):
                markParent(parentID)
            // A Split's axis re-lays out its panes: that Split is rebuilt, nothing above it.
            case .setProperty(let nodeID, .splitAxis, _), .clearProperty(let nodeID, .splitAxis):
                rebuild(nodeID)
            case .batchPropertySet(let nodeID, let properties)
                where properties.contains(where: { $0.property == .splitAxis }):
                rebuild(nodeID)
            default:
                break
            }
        }

        var teardownRoots: [RenderHandle] = []
        var teardownIDs: Set<NodeId> = []
        for nodeID in candidates {
            guard let handle = registry.handle(for: nodeID), !teardownIDs.contains(nodeID) else { continue }
            let node = store.getNode(nodeID)
            if replaced.contains(nodeID) || node == nil || node?.parentID != handle.parentID {
                teardownIDs.insert(nodeID)
                teardownRoots.append(handle)
                markParent(handle.parentID)
                if let node {
                    markParent(node.parentID)
                }
            } else {
                // Moved among the same siblings: its parent's order is reconciled.
                markParent(handle.parentID)
            }
        }

        // What this takes out of its window: the torn-down subtrees, and the children of a
        // reconciled parent that changed place (they are attached again).
        var affected = teardownRoots
        for parentID in dirtyParents {
            guard let parent = registry.handle(for: parentID), let node = store.getNode(parentID) else { continue }
            affected += placement(of: parent, desired: laidOutChildren(of: node, in: store), without: teardownIDs)
                .reattached.compactMap { registry.handle(for: $0) }
            // A toolbar item that changes place leaves its window too, with the field in it.
            affected += displacedShellItems(of: parent, order: node.orderedChildren)
                .compactMap { registry.handle(for: $0) }
        }
        let focus = focusedViews(in: affected)
        // The editors whose views leave their window: every one in a torn-down subtree, and a
        // focused one that is attached again. Only these lose a composition (§22.6).
        var editors = textEditors(in: teardownRoots)
        editors.formUnion(focus.filter(\.isTextEditor).map(\.nodeID))

        // The Dialogs a commit inside them changed, to size their sheets to the new content.
        let changedDialogs = Set(dirtyParents.compactMap { enclosingDialog(of: $0) })

        let body: () throws -> Set<NodeId> = {
            for root in teardownRoots where self.registry.handle(for: root.nodeID) === root {
                self.tearDownSubtree(root)
            }
            self.mountedInPlace = []
            defer { self.mountedInPlace = nil }
            for parentID in dirtyParents {
                try self.reconcileChildren(of: parentID, store: store)
            }
            if rootsChanged {
                for rootID in store.rootIDs where self.registry.handle(for: rootID) == nil {
                    try self.mount(nodeID: rootID, from: store)
                }
            }
            return self.mountedInPlace ?? []
        }
        // Taking an editor's view out of its window ends editing synchronously; that callback
        // must not flush a draft the rebuilt or re-attached editor still shows (§22.6).
        let mounted = editors.isEmpty
            ? try body()
            : try controlFactory.textEditingSession.withPreservedLocalText(abandoningCompositionsOf: editors, body)

        // Only a window this commit created is brought on screen; the others stay as they are.
        if surfacesShown {
            for nodeID in mounted {
                if let window = registry.handle(for: nodeID)?.window {
                    presentWindow(window, !takesKeyFromAnotherSession())
                }
            }
        }
        // The Tab order follows the changed hierarchy (§22.5).
        recalculateKeyViewLoops()
        // A toolbar item that changed place, or was mounted, is in its window again only once
        // AppKit has placed the toolbar's items (PX-016-G02); focus can go back to it then.
        for entry in focus {
            controlFactory.placeToolbarItems(of: entry.window)
        }
        restore(focus)
        // A Dialog this commit created is presented on its window; nothing else is touched, and
        // a sheet already up stays up (PX-016-G03). One this commit deleted ended with its handle.
        // Presented once the rest of the commit is applied (`apply(transaction:newStore:)`), so a
        // Dialog the same commit also makes visible is sized from its committed content.
        if mounted.contains(where: { registry.handle(for: $0)?.nodeType == .dialog }) {
            dialogsNeedReconcile = true
        }
        // Fitted at the end of the commit, after its property operations reached the views.
        dialogsNeedFit.formUnion(changedDialogs.subtracting(mounted))
        let present = registry.nodeIDs
        controlFactory.pruneCollectionSelectionMemory(keeping: present)
        controlFactory.pruneSplitProportionMemory(keeping: present)
        surfaceFrameMemory = surfaceFrameMemory.filter { present.contains($0.key) }
        controlFactory.textEditingSession.syncPresentNodes(present)
        Task {
            await controlFactory.terminalSession.syncPresentNodes(present)
        }
        RendererDiagnostics.log(
            "structure applied in place: removed=\(teardownRoots.count) subtrees mounted=\(mounted.count) nodes handles=\(registry.count)"
        )
        return mounted
    }

    /// Removes `root` and its subtree from the registry and the window. A Surface among them
    /// closes its window, and a Dialog among them ends its sheet: the commit deleted it.
    private func tearDownSubtree(_ root: RenderHandle) {
        let parent = root.parentID.flatMap { registry.handle(for: $0) }
        let removed = registry.removeSubtree(rootID: root.nodeID)
        // Sheets end before their content is taken out and before their window closes.
        dismissDialogs(of: removed)
        // A Menu, a menu item, the Toolbar or a toolbar item leaves its menu, collection, window
        // or toolbar (PX-016-G02); anything else leaves its parent's view.
        detachShell(root, from: parent)
        detach(root.view)
        for handle in removed {
            guard let window = handle.window else { continue }
            // The window's menus leave the menu bar with it (PX-016-G02).
            menuBar.removeMenus(for: window)
            stopObservingFrame(of: window)
            window.close()
        }
        parent?.childIDs.removeAll { $0 == root.nodeID }
    }

    /// The children of `node` that have a place in its view. A Dialog has none: its view is its
    /// own sheet's content (`DialogRendering.swift`). Nor has a Menu or the Toolbar, which stand
    /// in the window's shell, nor any child of one: those are its native items
    /// (`ShellStructureRendering.swift`, PX-016-G02).
    private func laidOutChildren(of node: Node, in store: SemanticStore) -> [NodeId] {
        if isMenu(node.nodeType) || isToolbar(node.nodeType) {
            return []
        }
        return node.orderedChildren.filter { childID in
            guard let type = store.getNode(childID)?.nodeType else { return true }
            return type != .dialog && !isMenu(type) && !isToolbar(type)
        }
    }

    /// The Dialog `nodeID` is, or is inside of, if any.
    private func enclosingDialog(of nodeID: NodeId) -> NodeId? {
        var current = registry.handle(for: nodeID)
        while let handle = current {
            if handle.nodeType == .dialog { return handle.nodeID }
            current = handle.parentID.flatMap { registry.handle(for: $0) }
        }
        return nil
    }

    /// Takes a mounted child's view out of its parent's view, leaving both intact.
    private func detach(_ view: NSView) {
        if let pane = view.superview as? SplitPaneView, let split = pane.owner {
            split.removePane(pane)
        } else if let page = view.superview as? TabsPageView, let tabs = page.owner {
            tabs.removePage(page)
        } else if let grid = view.superview as? NSGridView, let row = grid.cell(for: view)?.row {
            view.removeFromSuperview()
            grid.removeRow(at: grid.index(of: row))
        } else if let scroll = view.enclosingScrollView, scroll.documentView === view {
            scroll.removeFromSuperview()
        }
        view.removeFromSuperview()
    }

    /// How the mounted children of `parent` stand against the committed order `desired`: how
    /// many keep their place at the front, and which mounted ones after those are attached
    /// again. `removed` are children about to be torn down.
    private func placement(
        of parent: RenderHandle,
        desired: [NodeId],
        without removed: Set<NodeId> = []
    ) -> (kept: Int, reattached: [NodeId]) {
        let wanted = Set(desired)
        let attached = parent.childIDs.filter {
            wanted.contains($0) && !removed.contains($0) && registry.handle(for: $0) != nil
        }
        var kept = 0
        while kept < attached.count, kept < desired.count, attached[kept] == desired[kept] {
            kept += 1
        }
        return (kept, Array(attached[kept...]))
    }

    /// Makes the mounted children of `parentID` the committed ones, in the committed order.
    ///
    /// The children that kept their place at the front are untouched. From the first difference
    /// on, mounted children are attached again in order (the same views; `attach` appends) and
    /// missing ones are mounted. Nothing is done for a parent this commit mounted or removed.
    private func reconcileChildren(of parentID: NodeId, store: SemanticStore) throws {
        guard let parent = registry.handle(for: parentID), let node = store.getNode(parentID),
              mountedInPlace?.contains(parentID) != true else { return }
        switch controlFactory.extensionMountResolver.decision(for: node, in: store) {
        case .native:
            // A native extension shows none of its fallback children (§11.1).
            return
        case .rejected(let error):
            throw error
        case .standard, .fallback:
            break
        }
        let desired = node.orderedChildren
        let wanted = Set(desired)
        // A mounted child the committed parent no longer lists was deleted or moved by an
        // operation, and so already torn down; this only keeps the bookkeeping exact.
        for childID in parent.childIDs where !wanted.contains(childID) {
            if let stray = registry.handle(for: childID), stray.parentID == parentID {
                tearDownSubtree(stray)
            }
        }
        // A Menu's or the Toolbar's children are its native items (PX-016-G02): the missing ones
        // are mounted, and the items take the committed order as the same native items.
        if holdsShellItems(parent) {
            parent.childIDs = desired
            var fresh: Set<NodeId> = []
            for childID in desired where registry.handle(for: childID) == nil {
                try mount(nodeID: childID, from: store)
                fresh.insert(childID)
            }
            orderShellItems(of: parent, fresh: fresh)
            return
        }
        // A Dialog, a Menu or the Toolbar has no place among its siblings' views, so it never
        // makes one move.
        let laidOut = laidOutChildren(of: node, in: store)
        let (kept, reattached) = placement(of: parent, desired: laidOut)
        if !reattached.isEmpty || kept < laidOut.count {
            for childID in reattached {
                if let child = registry.view(for: childID) {
                    detach(child)
                }
            }
            for childID in laidOut[kept...] {
                if let child = registry.handle(for: childID), let childNode = store.getNode(childID) {
                    attach(child, node: childNode, to: parent)
                } else {
                    try mount(nodeID: childID, from: store)
                }
            }
        }
        // A Dialog the commit created is mounted into its own sheet, a Menu or the Toolbar where
        // its placement says; a mounted one stays as it is.
        if laidOut.count != desired.count {
            for childID in desired where registry.handle(for: childID) == nil {
                try mount(nodeID: childID, from: store)
            }
        }
        parent.childIDs = desired
        // Whether a container takes the available width depends on its children (PX-070-G04):
        // the fill constraints of this parent and of every container above it are rebuilt, and
        // the wrapping rows around it break their lines again, as a mount would.
        reconcileFillConstraints(for: parent)
        reconcileAncestorFillConstraints(of: parent)
        WrappingRowView.contentDidChange(in: parent.view)
    }

    /// The text editors mounted in the subtrees of `roots`.
    private func textEditors(in roots: [RenderHandle]) -> Set<NodeId> {
        var pending = roots
        var visited: Set<NodeId> = []
        var editors: Set<NodeId> = []
        while let handle = pending.popLast() {
            guard visited.insert(handle.nodeID).inserted else { continue }
            if handle.textAdapter != nil { editors.insert(handle.nodeID) }
            pending += handle.childIDs.compactMap { registry.handle(for: $0) }
        }
        return editors
    }

    /// Keyboard focus a structural commit may take out of its window (PX-073-G11).
    struct Focus {
        let window: NSWindow
        let responder: NSResponder
        /// The view that holds the focus: the responder, or the control a field editor edits.
        let view: NSView
        /// The node whose view holds the focus, to focus again when that view was rebuilt.
        let nodeID: NodeId
        let isTextEditor: Bool
        /// A text editor's selection (its caret), put back with the focus.
        let selection: NSRange?
    }

    /// The first responders of this renderer's windows that are in the view of one of `handles`
    /// or under it.
    func focusedViews(in handles: [RenderHandle]) -> [Focus] {
        guard !handles.isEmpty else { return [] }
        var affected: [ObjectIdentifier: RenderHandle]?
        var found: [Focus] = []
        // A presented Dialog's sheet holds its own keyboard focus (PX-016-G03).
        let windows = registry.surfaceHandles.flatMap { [$0.window, $0.window?.attachedSheet].compactMap { $0 } }
        for window in windows {
            guard let responder = window.firstResponder as? NSView else { continue }
            var view = responder
            if let editor = responder as? NSText, editor.isFieldEditor, let edited = editor.delegate as? NSView {
                view = edited
            }
            // Is the focus in one of the views, or under one? Its ancestors are walked once.
            let byView = affected ?? Dictionary(handles.map { (ObjectIdentifier($0.view), $0) }) { first, _ in first }
            affected = byView
            var ancestor: NSView? = view
            while let candidate = ancestor, byView[ObjectIdentifier(candidate)] == nil {
                ancestor = candidate.superview
            }
            guard let ancestor, var current = byView[ObjectIdentifier(ancestor)] else { continue }
            // The deepest mounted node under it whose view holds the focus.
            while let next = current.childIDs.lazy.compactMap({ self.registry.handle(for: $0) })
                .first(where: { view === $0.view || view.isDescendant(of: $0.view) }) {
                current = next
            }
            found.append(Focus(
                window: window, responder: responder, view: view, nodeID: current.nodeID,
                isTextEditor: responder is NSText, selection: (responder as? NSText)?.selectedRange
            ))
        }
        return found
    }

    /// Gives keyboard focus back where a structural commit took it out of the window: to the same
    /// view when it was attached again, to its node's new view when it was rebuilt.
    private func restore(_ focus: [Focus]) {
        for entry in focus where entry.window.firstResponder !== entry.responder {
            if entry.view.window === entry.window {
                entry.window.makeFirstResponder(entry.view)
            } else if let handle = registry.handle(for: entry.nodeID), handle.view.window === entry.window {
                entry.window.makeFirstResponder(Self.focusView(of: handle))
            } else {
                continue
            }
            if let selection = entry.selection, let editor = entry.window.firstResponder as? NSText,
               NSMaxRange(selection) <= (editor.string as NSString).length {
                editor.selectedRange = selection
            }
        }
    }

    /// Native metrics views (PX-073) re-read their node and models after a non-structural commit
    /// that wrote the node's properties or changed one of its models (a graph's `SeriesSet` and its
    /// 18 sample slots). Each view refreshes once per commit; nothing is sent.
    private func refreshMetricsViews(
        transaction: Transaction,
        changedModelIDs: Set<ModelId>,
        store: SemanticStore
    ) {
        // Sessions without the profile never mount a metrics view: skip the handle scan.
        // lc-debt: with the profile active this scans every mounted handle per non-structural
        // commit (type checks only); upgrade path: keep the metrics handles in a set at mount.
        guard controlFactory.extensionMountResolver.hasMetricsKinds else { return }
        var written: Set<NodeId> = []
        for operation in transaction.operations {
            switch operation {
            case .setProperty(let id, _, _), .clearProperty(let id, _), .batchPropertySet(let id, _):
                written.insert(id)
            default:
                break
            }
        }
        for handle in registry.allHandles
        where handle.view is MetricsGraphView || handle.view is MetricsGaugeView {
            guard let node = store.getNode(handle.nodeID) else { continue }
            let models = MetricsNamespace(node.nodeType.namespaceID)
                .map { MetricsGraphSnapshot.modelIDs(of: node, namespace: $0) } ?? []
            if written.contains(handle.nodeID) || !models.isDisjoint(with: changedModelIDs) {
                controlFactory.refreshMetrics(in: handle, for: node, store: store)
            }
        }
        alignMetricsFigures(in: store)
    }

    /// Gives every graph that is a part of a larger figure the end of that figure's time axis
    /// (PX-073-G20): the newest value of any part with the same timeline, or the newest gap where
    /// there is no value. After every commit and mount, when each graph has read its own models.
    /// lc-debt: one more scan of every mounted handle per commit with the profile active, as in
    /// `refreshMetricsViews`; upgrade path: the same set of metrics handles.
    private func alignMetricsFigures(in store: SemanticStore) {
        struct Timeline: Hashable {
            let figure: NodeId
            let epoch, window: UInt64
        }
        var parts: [Timeline: [MetricsGraphView]] = [:]
        for handle in registry.allHandles {
            guard let graph = handle.view as? MetricsGraphView, graph.isPart, let snapshot = graph.snapshot,
                  let figure = Self.metricsFigure(for: handle.nodeID, in: store) else { continue }
            parts[Timeline(figure: figure, epoch: snapshot.epochUnixMs, window: snapshot.windowMs), default: []].append(graph)
        }
        for graphs in parts.values {
            let end = graphs.compactMap { $0.snapshot?.newestValueOffset }.max()
                ?? graphs.compactMap { $0.snapshot?.newestOffset }.max()
            for graph in graphs { graph.axisEnd = end }
        }
    }

    /// Collections whose `keep_visible` an operation of `transaction` sets or clears (§6.3).
    static func keepVisibleTargets(of transaction: Transaction, in store: SemanticStore) -> Set<NodeId> {
        var targets: Set<NodeId> = []
        for operation in transaction.operations {
            let nodeID: NodeId
            switch operation {
            case .setProperty(let id, let property, _), .clearProperty(let id, let property):
                guard property == .keepVisible else { continue }
                nodeID = id
            case .batchPropertySet(let id, let properties):
                guard properties.contains(where: { $0.property == .keepVisible }) else { continue }
                nodeID = id
            default:
                continue
            }
            if let node = store.getNode(nodeID), isSelectableCollection(node.nodeType) {
                targets.insert(nodeID)
            }
        }
        return targets
    }

    private func applyKeepVisible(
        store: SemanticStore,
        explicit: Set<NodeId>,
        only: Set<NodeId>?
    ) {
        for handle in registry.allHandles where isSelectableCollection(handle.nodeType) {
            if let only, !only.contains(handle.nodeID) { continue }
            guard let node = store.getNode(handle.nodeID) else { continue }
            controlFactory.applyKeepVisible(
                in: handle,
                for: node,
                explicit: explicit.contains(handle.nodeID)
            )
        }
    }

    /// Collections whose promoted selection (`value`) an operation of `transaction` sets or clears.
    static func promotionTargets(of transaction: Transaction, in store: SemanticStore) -> Set<NodeId> {
        var targets: Set<NodeId> = []
        for operation in transaction.operations {
            let nodeID: NodeId
            switch operation {
            case .setProperty(let id, let property, _), .clearProperty(let id, let property):
                guard property == .value else { continue }
                nodeID = id
            case .batchPropertySet(let id, let properties):
                guard properties.contains(where: { $0.property == .value }) else { continue }
                nodeID = id
            default:
                continue
            }
            if let node = store.getNode(nodeID), isSelectableCollection(node.nodeType) {
                targets.insert(nodeID)
            }
        }
        return targets
    }

    private func applyPromotedSelections(
        store: SemanticStore,
        explicit: Set<NodeId>,
        only: Set<NodeId>?
    ) {
        for handle in registry.allHandles where isSelectableCollection(handle.nodeType) {
            if let only, !only.contains(handle.nodeID) { continue }
            guard let node = store.getNode(handle.nodeID) else { continue }
            controlFactory.applyPromotedSelection(
                in: handle,
                for: node,
                explicit: explicit.contains(handle.nodeID)
            )
        }
    }

    /// Rebuilds each Surface window's key-view loop from its current view hierarchy (§22.5).
    func recalculateKeyViewLoops() {
        for handle in registry.surfaceHandles {
            guard let window = handle.window else { continue }
            window.autorecalculatesKeyViewLoop = true
            window.recalculateKeyViewLoop()
        }
    }

    public func showWindows() {
        surfacesShown = true
        presentWindows()
        // A renderer that took over another one's windows mounted before it showed its own.
        returnFocus(rebuilt: true)
        pruneFocusMemory()
    }

    /// Brings the windows in front of every other window of the application, for a user who asked
    /// for this session: the one in front of the others is key.
    public func bringWindowsToFront() {
        showWindows()
        let windows = registry.surfaceHandles.compactMap(\.window)
        let front = NSApplication.shared.orderedWindows.first { window in windows.contains { $0 === window } } ?? windows.first
        for window in windows where window !== front { window.orderFront(nil) }
        if let front { presentWindow(front, true) }
    }

    private func takesKeyFromAnotherSession() -> Bool {
        SurfacePresentation.takesKeyFromAnotherSession(
            own: registry.surfaceHandles.compactMap(\.window), keyWindow: keyWindow()
        )
    }

    /// Orders the windows in that are not, and the sheets on them (PX-073-G12). At most one becomes
    /// key. A rebuilt window does only when the one it replaces was, and the user has not gone to
    /// another window since; one that opens for the first time, unless that would take the keyboard
    /// from another session's window. Every other window comes in behind the key one.
    private func presentWindows() {
        var givesKey = true
        let replacesKeyWindow = registry.surfaceHandles.contains { closedSurfaces[$0.nodeID] == true }
        for handle in registry.surfaceHandles {
            guard let window = handle.window else { continue }
            var asKey = false
            if !window.isVisible, givesKey {
                switch closedSurfaces[handle.nodeID] {
                case true?:
                    if let left = keyWindowAfterClosing {
                        let current = keyWindow()
                        asKey = current == nil || current === left
                    } else {
                        asKey = !takesKeyFromAnotherSession()
                    }
                case false?: asKey = false
                case nil: asKey = !replacesKeyWindow && !takesKeyFromAnotherSession()
                }
            }
            closedSurfaces[handle.nodeID] = nil
            givesKey = givesKey && !asKey
            presentWindow(window, asKey)
        }
        if closedSurfaces.isEmpty { keyWindowAfterClosing = nil }
        // A sheet needs its window on screen: Dialogs mounted before now are presented here.
        reconcileDialogs(in: shortcutRouter.store)
        RendererDiagnostics.log(
            "showWindows surfaces=\(registry.surfaceHandles.count)"
        )
    }

    /// Sets or, with `nil` or an empty string, clears the client-owned status line on every Surface
    /// window, now and for every window mounted later (PX-022-G01).
    public func setSessionWindowStatus(_ status: String?) {
        // Before the controls that a stale session holds back lose the focus (PX-073-G12).
        if surfacesShown, sessionWindowStatus == nil, status?.isEmpty == false {
            rememberFocus()
            // Where nothing had the focus there is nothing to give back. (A window that is closed
            // now, between two trees, is not one of these: it will be rebuilt.)
            for (owner, focus) in currentFocus where focus.nodeID == nil { focusMemory[owner] = nil }
        }
        // A control held back while it has the focus loses it to AppKit's choice.
        isMovingFocus = true
        defer { isMovingFocus = false }
        sessionWindowStatus = status?.isEmpty == false ? status : nil
        controlFactory.allowsUserSelectionChange = sessionWindowStatus == nil
        controlFactory.allowsEventSendingControls = sessionWindowStatus == nil
        for handle in registry.allHandles where controlFactory.holdsActionWhileStale(handle) {
            controlFactory.applyEnabledState(to: handle)
        }
        for handle in registry.surfaceHandles {
            guard let window = handle.window else { continue }
            applySessionWindowStatus(to: window)
        }
        if surfacesShown { returnFocus() }
        RendererDiagnostics.log(
            "sessionWindowStatus=\(sessionWindowStatus ?? "<none>") surfaces=\(registry.surfaceHandles.count)"
        )
    }

    private func applySessionWindowStatus(to window: NSWindow) {
        window.subtitle = sessionWindowStatus ?? ""
        window.setAccessibilityHelp(sessionWindowStatus)
    }

    /// Sets or, with `nil`, removes the client-owned identity line on every Surface window, now and
    /// for every window mounted later (PX-095).
    public func setSessionWindowIdentity(_ identity: SessionWindowIdentity?) {
        sessionWindowIdentity = identity
        for handle in registry.surfaceHandles {
            handle.window?.applySessionWindowIdentity(identity)
        }
        RendererDiagnostics.log(
            // Whether, not what: the line names a host and an account.
            "sessionWindowIdentity=\(identity == nil ? "<none>" : "set") surfaces=\(registry.surfaceHandles.count)"
        )
    }

    /// Validates extension negotiation and fallback structure without mutating AppKit state.
    public func validateExtensionMounts(in store: SemanticStore) throws {
        try controlFactory.extensionMountResolver.validateMountableExtensions(in: store)
    }
    private func mount(nodeID: NodeId, from store: SemanticStore) throws {
        guard let node = store.getNode(nodeID) else {
            throw LayoutRendererError.missingSemanticNode(nodeID)
        }

        let mountDecision = controlFactory.extensionMountResolver.decision(for: node, in: store)
        let handle = try controlFactory.makeHandle(
            for: node,
            store: store,
            mountDecision: mountDecision
        )
        try registry.register(handle)
        mountedInPlace?.insert(node.id)
        if let graph = handle.view as? MetricsGraphView {
            // Plain inside an emphasized or de-emphasized group (PX-073-G15).
            applyMetricsGraphContext(to: graph, nodeID: node.id, in: store)
        }
        if let window = handle.window {
            // PX-073-G07: the window a remount rebuilds opens where its predecessor was.
            if let frame = rememberedFrame(of: node.id) {
                isPlacingWindow = true
                window.setFrame(frame, display: false)
                isPlacingWindow = false
            }
            applySessionWindowStatus(to: window)
            if let sessionWindowIdentity {
                window.applySessionWindowIdentity(sessionWindowIdentity)
            }
        }
        RendererDiagnostics.log(
            "mounted node=\(node.id) type=\(node.nodeType) parent=\(node.parentID?.description ?? "root")"
        )

        if let parentID = node.parentID {
            guard let parentHandle = registry.handle(for: parentID) else {
                throw LayoutRendererError.missingParentHandle(parentID)
            }
            attach(handle, node: node, to: parentHandle)
        }
        if case .native = mountDecision {
            return
        }
        for childID in node.orderedChildren {
            try mount(nodeID: childID, from: store)
        }
        if let window = handle.window {
            // PX-073-G07 for a window with a Toolbar (PX-016-G02): the Toolbar is a child, attached
            // after the frame above was restored, and AppKit grows a window by its toolbar's
            // height when it gets one. The remembered frame is the whole window's, toolbar
            // included, so it is restored again now that the window's shell is in place; without
            // this every remount made the window one toolbar taller. A window with no
            // predecessor opens at its stored frame or its `preferred_size` (PX-073-G15), for
            // the same reason only now.
            placeWindow(window, of: handle)
            observeFrame(of: window, nodeID: node.id)
        }
        // Whether a child takes the available width depends on its own children, mounted only now.
        if !node.orderedChildren.isEmpty {
            reconcileFillConstraints(for: handle)
        }
        configureCollectionScrolling(for: handle)
    }

    private func attach(_ childHandle: RenderHandle, node: Node, to parent: RenderHandle) {
        // A Dialog's view lives in its own sheet window (`DialogRendering.swift`), never in its
        // parent's layout.
        if childHandle.nodeType == .dialog {
            return
        }
        // A Menu, a menu item, the Toolbar and a toolbar item are mounted where their placement
        // says (`MenuRendering.swift`, `ToolbarRendering.swift`), never in a layout.
        if attachShellChild(childHandle, node: node, to: parent) {
            return
        }
        let child = childHandle.view
        applySplitPaneTextCompression(to: childHandle, node: node)
        if let tabs = parent.view as? SemanticTabsView {
            controlFactory.attachTabsPage(childHandle, node: node, to: tabs)
            return
        }
        if let split = parent.view as? SemanticSplitView {
            controlFactory.attachSplitPane(childHandle, node: node, to: split)
            return
        }
        // A Row in a vertical container is a `WrappingRowView` that takes the container's width
        // and wraps there (PX-070-G04), no longer a one-line stack in its own sideways scroller.
        if let row = parent.view as? WrappingRowView {
            row.addArrangedSubview(child)
            return
        }
        if let stack = parent.view as? NSStackView {
            stack.addArrangedSubview(child)
            reconcileFillConstraints(for: parent)
            return
        }

        if let grid = parent.view as? NSGridView {
            grid.addRow(with: [child])
            return
        }

        if parent.nodeType == .scroll,
           let documentStack = (parent.view as? NSScrollView)?.documentView as? NSStackView {
            documentStack.addArrangedSubview(child)
            reconcileScrollFill(of: parent)
            // A container in a Scroll takes the visible width (PX-070-G04): its width never
            // follows its widest line, so its Text and Rows wrap at the Scroll's width, and
            // content that cannot narrow still widens the document (a required minimum wins).
            if Self.isContainerView(child) {
                // Less the Scroll's own inset (`padding_role`), which `ControlFactory` keeps in
                // step when the property changes.
                let inset = documentStack.edgeInsets.left + documentStack.edgeInsets.right
                let fill = child.widthAnchor.constraint(equalTo: documentStack.widthAnchor, constant: -inset)
                fill.priority = .init(999)
                fill.isActive = true
                parent.scrollFillConstraints = parent.scrollFillConstraints.filter(\.isActive) + [fill]
            }
            return
        }

        guard parent.nodeType != .list,
              parent.nodeType != .table,
              parent.nodeType != .tree else {
            return
        }

        parent.view.addSubview(child)
        let inset: CGFloat = parent.nodeType == .surface ? SemanticSpacing.relaxed : 0
        NSLayoutConstraint.activate([
            child.leadingAnchor.constraint(equalTo: parent.view.leadingAnchor, constant: inset),
            child.trailingAnchor.constraint(equalTo: parent.view.trailingAnchor, constant: -inset),
            child.topAnchor.constraint(equalTo: parent.view.topAnchor, constant: inset),
            child.bottomAnchor.constraint(equalTo: parent.view.bottomAnchor, constant: -inset),
        ])
    }

    func apply(
        property: PropertyRef,
        nodeID: NodeId,
        store: SemanticStore
    ) throws {
        guard let handle = registry.handle(for: nodeID) else {
            throw LayoutRendererError.missingRenderHandle(nodeID)
        }
        guard let node = store.getNode(nodeID) else {
            throw LayoutRendererError.missingSemanticNode(nodeID)
        }
        if property == .text, ControlFactory.shouldSkipTextFallback(for: handle, node: node) {
            return
        }
        let appliedValue: Value?
        if property == .value, handle.textAdapter != nil {
            appliedValue = ControlFactory.displayedEditorText(for: node)
        } else {
            appliedValue = node.getProperty(property)
        }
        controlFactory.apply(
            property: property,
            value: appliedValue,
            to: handle,
            store: store
        )
        if property == .visibility || property == .role || property == .shortcut {
            keyEquivalentsNeedReconcile = true
        }
        // A Dialog is presented and dismissed in place through its `visibility` (PX-016-G03),
        // once the rest of the commit is applied.
        if property == .visibility, handle.nodeType == .dialog {
            dialogsNeedReconcile = true
        }
        // A property of a node in a presented sheet can change the size the sheet needs.
        if handle.view.window?.isSheet == true, let dialogID = enclosingDialog(of: nodeID) {
            dialogsNeedFit.insert(dialogID)
        }
        // Clearing `shrink` resets compression resistance to the generic default; a Text in a
        // Split pane takes its pane-aware default back, as a remount would (PX-070-G03).
        if property == .shrink {
            applySplitPaneTextCompression(to: handle, node: node)
        }
        // A new text, title, visibility or size hint can change where an enclosing wrapping
        // Row breaks its lines, which does not lay that Row out by itself (PX-070-G04).
        WrappingRowView.contentDidChange(in: handle.view)
        // `grow`, `visibility` and the width bounds decide whether this child, and every container
        // above it, takes the available width (`WrappingRowView.takesAvailableWidth`, recursive;
        // a child whose bounds fix its width does not): reconcile each ancestor's fill
        // constraints, as a remount would build them.
        if property == .grow || property == .visibility || property == .minimumSize || property == .maximumSize {
            reconcileAncestorFillConstraints(of: handle)
        }
        // `.paddingRole` rewrites the stack's `edgeInsets`, and the fill constraints hold that
        // inset as a constant: without a rebuild children stay sized for the previous padding.
        // A Row's or Column's `label` and `role` make it a card, whose default inset is not a
        // plain group's (PX-073-G15): the same rebuild.
        let isGroup = handle.nodeType == .row || handle.nodeType == .column
        if property == .horizontalAlignment
            || property == .verticalAlignment
            || property == .paddingRole
            || (isGroup && (property == .role || property == .label)) {
            reconcileFillConstraints(for: handle)
        }
        // A group's Importance decides how the graphs under it are drawn (PX-073-G15).
        if isGroup, property == .role {
            refreshMetricsGraphPresentations(in: store)
        }
        RendererDiagnostics.log(
            "updated node=\(nodeID) property=\(property) view=\(ObjectIdentifier(handle.view))"
        )
    }

    /// The Texts of a one-line Row share a first baseline (PX-073-G15): the Row a Grid, a Row
    /// or a Split pane holds is a stack, which centres each child (or puts it at the top) by
    /// its frame, so an 11 pt caption sat a point or two above the baseline of a 13 pt value.
    /// With the default (center) alignment and with `top`, every shown Text after the first is
    /// held on the first one's first baseline; the stack still places the first Text and every
    /// other child. Rebuilt with the fill constraints: when a child is added, removed, shown or
    /// collapsed and when the Row's alignment changes. A wrapping Row does the same for each of
    /// its lines (`WrappingRowRendering.swift`).
    private func reconcileRowBaseline(for handle: RenderHandle, stack: NSStackView) {
        NSLayoutConstraint.deactivate(handle.rowBaselineConstraints)
        handle.rowBaselineConstraints = []
        guard handle.nodeType == .row, stack.orientation == .horizontal,
              stack.alignment == .centerY || stack.alignment == .top else { return }
        let texts = stack.arrangedSubviews.filter { !$0.isHidden && WrappingRowView.isText($0) }
        guard texts.count > 1, let first = texts.first else { return }
        let constraints = texts.dropFirst().map { $0.firstBaselineAnchor.constraint(equalTo: first.firstBaselineAnchor) }
        NSLayoutConstraint.activate(constraints)
        handle.rowBaselineConstraints = constraints
    }

    /// The shown children of a Column with `grow > 0` are as high as their weights say, one to
    /// another (PX-073-G20), where nothing else decides it: the height a Column has to spare went
    /// to one of several children that grow alike, whichever AppKit's stack view chose. Weaker
    /// than every hugging, so a child that has a height of its own to keep keeps it.
    private func growShares(in stack: NSStackView) -> [NSLayoutConstraint] {
        let growing = stack.arrangedSubviews.compactMap { child -> (view: NSView, weight: CGFloat)? in
            guard !child.isHidden, let weight = WrappingRowView.growWeights.object(forKey: child)?.doubleValue,
                  weight > 0, weight.isFinite else { return nil }
            return (child, CGFloat(weight))
        }
        return zip(growing, growing.dropFirst()).map { first, next in
            // Two weights that are numbers can have a quotient that is none, or one no height
            // can follow: more than a thousandfold is the same as a thousandfold.
            let ratio = min(max(next.weight / first.weight, 0.001), 1000)
            let share = next.view.heightAnchor.constraint(equalTo: first.view.heightAnchor, multiplier: ratio)
            share.priority = Self.growSharePriority
            return share
        }
    }

    /// Below the hugging of a child that grows (249).
    private static let growSharePriority = NSLayoutConstraint.Priority(rawValue: 248)

    /// A Scroll whose shown child has `grow > 0` gives it the height its content leaves over
    /// (PX-073-G20; §10), as a Column does: the document is at least as high as what is seen of it.
    /// Content that needs more keeps its height and scrolls; without such a child a short document
    /// keeps its own height at the top.
    private func reconcileScrollFill(of handle: RenderHandle) {
        guard let scroll = handle.view as? NSScrollView, let document = scroll.documentView as? NSStackView else { return }
        let fills = document.arrangedSubviews.contains { child in
            !child.isHidden && (WrappingRowView.growWeights.object(forKey: child)?.doubleValue ?? 0) > 0
        }
        guard fills != (handle.scrollHeightConstraint != nil) else { return }
        handle.scrollHeightConstraint?.isActive = false
        handle.scrollHeightConstraint = fills
            ? document.heightAnchor.constraint(greaterThanOrEqualTo: scroll.contentView.heightAnchor) : nil
        handle.scrollHeightConstraint?.isActive = true
    }

    private func reconcileFillConstraints(for handle: RenderHandle) {
        if handle.nodeType == .scroll { reconcileScrollFill(of: handle) }
        guard let stack = handle.view as? NSStackView else { return }
        reconcileRowBaseline(for: handle, stack: stack)
        let property: PropertyRef
        let shouldFill: Bool
        let inset: CGFloat
        if stack.orientation == .vertical {
            property = .horizontalAlignment
            shouldFill = handle.layoutMetadata.horizontalAlignment == .horizontalAlignmentFill
                || !handle.nodeType.isStandard
            inset = stack.edgeInsets.left + stack.edgeInsets.right
        } else {
            property = .verticalAlignment
            shouldFill = handle.layoutMetadata.verticalAlignment == .verticalAlignmentFill
            inset = stack.edgeInsets.top + stack.edgeInsets.bottom
        }

        // A Split fills its stack's cross axis, below the explicit fill constraints (999). The
        // constant is the stack's inset, so these are rebuilt with them on a padding change; they
        // are kept under `.paddingRole`, which no other constraint of a stack's handle uses.
        handle.propertyConstraints[.paddingRole]?.forEach { $0.isActive = false }
        let splitFills = stack.arrangedSubviews.filter {
            $0 is SemanticSplitView || $0 is SemanticTabsView
        }.map { child in
            let fill = stack.orientation == .vertical
                ? child.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -inset)
                : child.heightAnchor.constraint(equalTo: stack.heightAnchor, constant: -inset)
            fill.priority = .defaultHigh
            return fill
        }
        // A wrapping Row takes its column's width (999, as an explicit fill) and sits its lines'
        // content at the column's horizontal alignment (PX-070-G04).
        var rowFills: [NSLayoutConstraint] = []
        if stack.orientation == .vertical {
            let lineAlignment: WrappingRowView.LineAlignment = switch stack.alignment {
            case .centerX: .center
            case .trailing: .trailing
            default: .leading
            }
            for case let row as WrappingRowView in stack.arrangedSubviews {
                row.lineAlignment = lineAlignment
            }
            // A Row beside a Scroll is as wide as what the Scroll shows (PX-073-G20): a line of
            // headings stays over the columns of the rows that scroll under it also where the
            // system's scroll bar takes room from those.
            let scrolled = stack.arrangedSubviews.first { $0 is SemanticScrollView && !$0.isHidden } as? NSScrollView
            // A child without a width of its own (a graph, a table, a Column holding one) takes
            // the Column's width rather than an ambiguous one.
            for child in stack.arrangedSubviews where !(child is SemanticSplitView || child is SemanticTabsView)
                && (child is WrappingRowView || WrappingRowView.takesAvailableWidth(child)) {
                let fill = if child is WrappingRowView, let scrolled {
                    child.widthAnchor.constraint(equalTo: scrolled.contentView.widthAnchor)
                } else {
                    child.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -inset)
                }
                fill.priority = .init(999)
                rowFills.append(fill)
                if child is WrappingRowView, scrolled != nil {
                    rowFills.append(child.leadingAnchor.constraint(equalTo: stack.leadingAnchor, constant: stack.edgeInsets.left))
                }
            }
            // No child is wider than the Column less its padding (PX-073-G15). A stack view
            // holds a child inside its bounds, not inside its insets: a Text too long for the
            // padded width (compression resistance below this) would otherwise wrap at the
            // Column's full width and sit in the padding on both sides.
            if inset > 0 {
                for child in stack.arrangedSubviews {
                    let within = child.widthAnchor.constraint(lessThanOrEqualTo: stack.widthAnchor, constant: -inset)
                    within.priority = .init(999)
                    rowFills.append(within)
                }
            }
            rowFills += growShares(in: stack)
        }
        NSLayoutConstraint.activate(splitFills + rowFills)
        handle.propertyConstraints[.paddingRole] = splitFills + rowFills

        handle.propertyConstraints[property]?.forEach { $0.isActive = false }
        guard shouldFill else {
            handle.propertyConstraints[property] = []
            return
        }

        let besideScroll = stack.orientation == .vertical
            && stack.arrangedSubviews.contains { $0 is SemanticScrollView && !$0.isHidden }
        let constraints = stack.arrangedSubviews.filter { !(besideScroll && $0 is WrappingRowView) }.map { child in
            let constraint: NSLayoutConstraint
            if stack.orientation == .vertical {
                constraint = child.widthAnchor.constraint(
                    equalTo: stack.widthAnchor,
                    constant: -inset
                )
            } else {
                constraint = child.heightAnchor.constraint(
                    equalTo: stack.heightAnchor,
                    constant: -inset
                )
            }
            constraint.priority = .init(999)
            return constraint
        }
        NSLayoutConstraint.activate(constraints)
        handle.propertyConstraints[property] = constraints
    }

    /// Rebuilds the fill constraints of every container above `handle`, nearest first, so a
    /// change to whether `handle` takes the available width reaches every ancestor whose own
    /// eligibility depends on it (PX-070-G04).
    private func reconcileAncestorFillConstraints(of handle: RenderHandle) {
        var parentID = handle.parentID
        while let id = parentID, let parent = registry.handle(for: id) {
            reconcileFillConstraints(for: parent)
            parentID = parent.parentID
        }
    }

    /// A Row, Column, Grid, Split or Tabs view: what fills a Scroll's width (PX-070-G04).
    static func isContainerView(_ view: NSView) -> Bool {
        view is NSStackView || view is WrappingRowView || view is NSGridView || view is SemanticSplitView
            || view is SemanticTabsView
    }

    /// A ChoiceGroup's or Select's `items` are its choices, applied in place like any scalar
    /// property, not a collection's rows (PX-016-G03).
    private func isChoiceNode(_ nodeID: NodeId, in store: SemanticStore) -> Bool {
        store.getNode(nodeID).map { isChoiceControl($0.nodeType) } ?? false
    }

    private func isCollectionProperty(_ property: PropertyRef) -> Bool {
        property == .items || property == .modelRef || property == .columns || property == .selectionMode
    }

    private func configureCollectionScrolling(for handle: RenderHandle) {
        guard handle.nodeType == .list || handle.nodeType == .table || handle.nodeType == .tree else {
            return
        }
        controlFactory.configureCollectionScrolling(
            nested: isInsideScrollContainer(handle),
            handle: handle
        )
    }

    private func isInsideScrollContainer(_ handle: RenderHandle) -> Bool {
        var parentID = handle.parentID
        while let id = parentID, let parent = registry.handle(for: id) {
            if parent.nodeType == .scroll {
                return true
            }
            parentID = parent.parentID
        }
        return false
    }

    /// A Text that is a pane, or is under a Scroll pane, wraps at its pane's width (PX-070-G03):
    /// without an explicit `shrink` it resists horizontal compression at the pane-aware priority.
    /// An explicit `shrink` keeps the compression resistance it set. Runs at attachment and after
    /// every incremental `shrink` change, so incremental state matches a remount.
    private func applySplitPaneTextCompression(to handle: RenderHandle, node: Node) {
        guard handle.nodeType == .text, node.getProperty(.shrink) == nil,
              let field = handle.view as? NSTextField, let pane = splitPane(containing: handle)
        else { return }
        if pane === handle {
            field.setContentCompressionResistancePriority(SplitPaneView.paneTextCompressionPriority, for: .horizontal)
        } else if pane.nodeType == .scroll {
            field.setContentCompressionResistancePriority(SplitPaneView.scrollPaneTextCompressionPriority, for: .horizontal)
        }
    }

    /// The handle that is a pane of the nearest Split above `handle` (`handle` itself when it is
    /// a pane), or `nil` outside every Split.
    private func splitPane(containing handle: RenderHandle) -> RenderHandle? {
        var current = handle
        while let id = current.parentID, let parent = registry.handle(for: id) {
            if parent.nodeType == .split {
                return current
            }
            current = parent
        }
        return nil
    }

    private func tearDown() {
        rememberFocus()
        focusWaits = [:]
        focusOpenings = [:]
        let key = keyWindow()
        var closedKeyWindow = false
        for handle in registry.surfaceHandles {
            let wasKey = key != nil && (key === handle.window || key?.sheetParent === handle.window)
            closedSurfaces[handle.nodeID] = wasKey
            closedKeyWindow = closedKeyWindow || wasKey
        }
        defer { if closedKeyWindow { keyWindowAfterClosing = keyWindow() } }
        let handles = registry.removeAll()
        // Sheets end before the windows they are attached to close.
        dismissDialogs(of: handles)
        for handle in handles {
            if let scroll = handle.view.enclosingScrollView, scroll.documentView === handle.view {
                scroll.removeFromSuperview()
            }
            handle.view.removeFromSuperview()
            if let window = handle.window {
                surfaceFrameMemory[handle.nodeID] = window.frame
                // The window's menus leave the menu bar with it (PX-016-G02).
                menuBar.removeMenus(for: window)
                stopObservingFrame(of: window)
                window.close()
            }
        }
    }

    // MARK: - Where a window opens (PX-073-G15; §10, §22.5)

    /// Places a Surface window once its shell (a Toolbar) is in place: at its predecessor's
    /// frame while that is on a screen, else at the frame the user last gave it in an earlier launch
    /// (likewise), else at the content
    /// size of its `preferred_size`. Without any of them the window is left as it is.
    private func placeWindow(_ window: NSWindow, of handle: RenderHandle) {
        isPlacingWindow = true
        defer { isPlacingWindow = false }
        if let frame = rememberedFrame(of: handle.nodeID) {
            if window.frame != frame {
                window.setFrame(frame, display: false)
            }
            return
        }
        let screens = screenVisibleFrames()
        if let stored = surfaceFrameStore?.frame(for: handle.nodeID),
           screens.contains(where: { $0.intersects(stored) }) {
            window.setFrame(stored, display: false)
            return
        }
        guard let size = handle.layoutMetadata.preferredSize, size.width > 0, size.height > 0 else { return }
        window.setFrame(
            Self.initialFrame(
                contentSize: NSSize(width: CGFloat(size.width), height: CGFloat(size.height)),
                window: window,
                visibleFrame: screens.first { $0.intersects(window.frame) } ?? screens.first
            ),
            display: false
        )
    }

    /// The frame `nodeID`'s window had before a remount, while some of it is on a screen: the
    /// screen it was on may have been unplugged since. (Without any screen there is nothing to
    /// check it against, and nothing better to do.)
    private func rememberedFrame(of nodeID: NodeId) -> NSRect? {
        guard let frame = surfaceFrameMemory[nodeID] else { return nil }
        let screens = screenVisibleFrames()
        return screens.isEmpty || screens.contains { $0.intersects(frame) } ? frame : nil
    }

    /// The frame of `window` for a content of `contentSize`, no larger than `visibleFrame` and
    /// inside it (centred across, a third of the spare height above it, as AppKit centres a
    /// window). Without a visible frame the window keeps its top-left corner.
    static func initialFrame(contentSize: NSSize, window: NSWindow, visibleFrame: NSRect?) -> NSRect {
        var frame = window.frameRect(forContentRect: NSRect(origin: .zero, size: contentSize))
        guard let visibleFrame else {
            frame.origin = NSPoint(x: window.frame.minX, y: window.frame.maxY - frame.height)
            return frame
        }
        frame.size.width = min(frame.width, visibleFrame.width)
        frame.size.height = min(frame.height, visibleFrame.height)
        frame.origin.x = visibleFrame.minX + ((visibleFrame.width - frame.width) / 2).rounded(.down)
        frame.origin.y = visibleFrame.minY + ((visibleFrame.height - frame.height) * 2 / 3).rounded(.down)
        return frame
    }

    /// Writes a window's frame to `surfaceFrameStore` when the user ends a resize or a move.
    /// AppKit's own notifications are the debounce: `didEndLiveResize` comes once per resize
    /// and `didMove` once a drag has moved the window. A frame this renderer sets itself is
    /// not written.
    private func observeFrame(of window: NSWindow, nodeID: NodeId) {
        frameObservers[ObjectIdentifier(window)] = SurfaceFrameObserver(window: window) { [weak self] frame in
            guard let self, !self.isPlacingWindow else { return }
            self.surfaceFrameStore?.save(frame, for: nodeID)
        } onClose: { [weak self] in
            // Not by this renderer, which stops observing first: a resume mounts a new window.
            self?.mountedTree = nil
        }
    }

    private func stopObservingFrame(of window: NSWindow) {
        frameObservers.removeValue(forKey: ObjectIdentifier(window))
    }

    // MARK: - Graph presentation by context (PX-073-G15)

    /// The Importance of the nearest Row or Column above `nodeID` that holds one as its `role`.
    static func metricsGraphGroupImportance(for nodeID: NodeId, in store: SemanticStore) -> StandardImportance? {
        importanceGroup(above: nodeID, in: store)?.importance
    }

    /// The figure the graph `nodeID` is a part of (PX-073-G20): the de-emphasized group that the
    /// graph's own de-emphasized group is in, where no group with another Importance is between.
    static func metricsFigure(for nodeID: NodeId, in store: SemanticStore) -> NodeId? {
        guard let own = importanceGroup(above: nodeID, in: store), own.importance == .deEmphasized,
              let outer = importanceGroup(above: own.nodeID, in: store), outer.importance == .deEmphasized else { return nil }
        return outer.nodeID
    }

    /// The nearest Row or Column above `nodeID` that holds an Importance as its `role`.
    private static func importanceGroup(
        above nodeID: NodeId, in store: SemanticStore
    ) -> (nodeID: NodeId, importance: StandardImportance)? {
        var parentID = store.getNode(nodeID)?.parentID
        var depth = 0
        while let id = parentID, let node = store.getNode(id), depth < 4096 {
            if node.nodeType == .row || node.nodeType == .column,
               let importance = node.getProperty(.role)?.asEnumToken.flatMap(StandardImportance.init(enumToken:)) {
                return (id, importance)
            }
            parentID = node.parentID
            depth += 1
        }
        return nil
    }

    /// How the graph `nodeID` is drawn: plain when the nearest Row or Column above it that
    /// holds an Importance `role` holds `emphasized` or `de_emphasized`; the full chart when
    /// that role is `normal` or no group above it holds one.
    static func metricsGraphPresentation(for nodeID: NodeId, in store: SemanticStore) -> MetricsGraphPresentation {
        switch metricsGraphGroupImportance(for: nodeID, in: store) {
        case .emphasized, .deEmphasized: .plain
        default: .full
        }
    }

    /// Gives `graph` the presentation and the natural height of its place in the tree: the full
    /// chart at its own height, a plain graph of an emphasized group (a card's figure) lower,
    /// and a plain graph of a de-emphasized group (a secondary figure) lower still.
    private func applyMetricsGraphContext(to graph: MetricsGraphView, nodeID: NodeId, in store: SemanticStore) {
        let importance = Self.metricsGraphGroupImportance(for: nodeID, in: store)
        graph.presentation = Self.metricsGraphPresentation(for: nodeID, in: store)
        graph.isPart = Self.metricsFigure(for: nodeID, in: store) != nil
        graph.naturalHeight = switch importance {
        case .emphasized: MetricsGraphView.emphasizedPlainHeight
        case .deEmphasized where graph.isPart: MetricsGraphView.partHeight
        case .deEmphasized: MetricsGraphView.deEmphasizedPlainHeight
        default: MetricsGraphView.fullHeight
        }
    }

    /// Reads every mounted graph's presentation again: a group's `role` changed in place.
    private func refreshMetricsGraphPresentations(in store: SemanticStore) {
        guard controlFactory.extensionMountResolver.hasMetricsKinds else { return }
        for handle in registry.allHandles {
            guard let graph = handle.view as? MetricsGraphView else { continue }
            applyMetricsGraphContext(to: graph, nodeID: handle.nodeID, in: store)
        }
    }

    /// The local window geometry of this renderer's session (PX-073-G07): each Surface window's
    /// frame (the open window's, else the one remembered from its last remount) and each Split's
    /// remembered pane proportions.
    public var localWindowPresentation: LocalWindowPresentation {
        var frames = surfaceFrameMemory
        for handle in registry.surfaceHandles {
            if let window = handle.window {
                frames[handle.nodeID] = window.frame
            }
        }
        // A focus that waits for its control is the one to take over, not what stands in for it.
        let focus = currentFocus.filter { focusWaits[$0.key] == nil }
        let key = keyWindow()
        var surfaces = closedSurfaces
        for handle in registry.surfaceHandles {
            surfaces[handle.nodeID] = key != nil && (key === handle.window || key?.sheetParent === handle.window)
        }
        return LocalWindowPresentation(
            surfaceFrames: frames,
            focus: focusMemory.merging(focus) { _, current in current },
            wasKey: surfaces,
            keyWindowAfterClosing: keyWindowAfterClosing.map(WeakWindow.init),
            splitProportions: controlFactory.splitProportionMemory
        )
    }

    /// Takes `presentation` as this renderer's remembered geometry, for a renderer that replaces
    /// another one of the same saved connection (PX-073-G07). Applied to windows mounted from now
    /// on; pruned like the renderer's own memory by the next non-empty tree.
    public func adoptLocalWindowPresentation(_ presentation: LocalWindowPresentation) {
        surfaceFrameMemory.merge(presentation.surfaceFrames) { _, adopted in adopted }
        focusMemory.merge(presentation.focus) { _, adopted in adopted }
        closedSurfaces.merge(presentation.wasKey) { _, adopted in adopted }
        if let left = presentation.keyWindowAfterClosing?.window { keyWindowAfterClosing = left }
        controlFactory.splitProportionMemory.merge(presentation.splitProportions) { _, adopted in adopted }
    }
}

/// A window of this application that is not kept alive.
@MainActor
public final class WeakWindow: Equatable {
    public private(set) weak var window: NSWindow?
    public init(_ window: NSWindow) { self.window = window }
    public nonisolated static func == (lhs: WeakWindow, rhs: WeakWindow) -> Bool { lhs === rhs }
}

/// Local, never-sent window geometry of one session's renderer (PX-073-G07; §7.6, §22.5).
public struct LocalWindowPresentation: Equatable, Sendable {
    /// Surface node → window frame.
    public var surfaceFrames: [NodeId: NSRect]
    /// Surface or Dialog node → what had the keyboard focus in its window (PX-073-G12).
    public var focus: [NodeId: RememberedFocus]
    /// Surface node → whether its window was the key one (PX-073-G12).
    public var wasKey: [NodeId: Bool]
    /// The window AppKit made key when the session's own key window closed: the user did not go
    /// there, so it does not keep the keyboard from the window that comes back (PX-073-G12).
    public var keyWindowAfterClosing: WeakWindow?
    /// Split node → pane node → fraction of the panes' length.
    public var splitProportions: [NodeId: [NodeId: Double]]

    public init(
        surfaceFrames: [NodeId: NSRect] = [:], focus: [NodeId: RememberedFocus] = [:],
        wasKey: [NodeId: Bool] = [:], keyWindowAfterClosing: WeakWindow? = nil,
        splitProportions: [NodeId: [NodeId: Double]] = [:]
    ) {
        self.surfaceFrames = surfaceFrames
        self.focus = focus
        self.wasKey = wasKey
        self.keyWindowAfterClosing = keyWindowAfterClosing
        self.splitProportions = splitProportions
    }
}
