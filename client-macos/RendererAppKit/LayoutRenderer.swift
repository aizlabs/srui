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
/// handles in place; graph mutations and model creation take a conservative full-remount path.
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
@MainActor
public final class LayoutRenderer {
    public let registry: RenderRegistry
    public let controlFactory: ControlFactory

    /// Whether surfaces have been ordered on screen, so a remount can restore visibility.
    private var surfacesShown = false

    /// Whether the commit being applied changed a Dialog's `visibility`. Dialogs are presented
    /// and dismissed once the whole commit is applied, so a sheet is sized from its committed
    /// content whatever the order of the commit's operations (PX-016-G03).
    private var dialogsNeedReconcile = false

    /// The frame of each Surface window a remount closed, keyed by its Surface node (PX-073-G07).
    /// Written by `tearDown()`, read when `mount(nodeID:from:)` creates that node's window again.
    /// Pruned to the mounted Surfaces by every mount of a non-empty tree, so it holds at most one
    /// entry per Surface of the last tree; never sent (§7.6, §22.5).
    public private(set) var surfaceFrameMemory: [NodeId: NSRect] = [:]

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

    public init(
        registry: RenderRegistry = RenderRegistry(),
        controlFactory: ControlFactory = ControlFactory()
    ) {
        self.registry = registry
        self.controlFactory = controlFactory
        let router = ShortcutRouter(registry: registry)
        self.shortcutRouter = router
        controlFactory.shortcutKeyEquivalentHandler = { [weak router] event, window in
            router?.handleKeyEquivalent(event, in: window) ?? false
        }
    }

    /// Rebuilds every handle from `store`.
    ///
    /// - Parameter promotedNodeIDs: collections whose `value` the committed transaction set or
    ///   cleared; their promoted selection is applied as a new promotion (§6.3). Every other
    ///   collection restores its selection from semantic state and local memory.
    public func mount(
        store: SemanticStore,
        preserveLocalText: Bool = false,
        promotedNodeIDs: Set<NodeId> = [],
        keepVisibleNodeIDs: Set<NodeId> = []
    ) throws {
        RendererDiagnostics.log(
            "mount begin revision=\(store.revision) roots=\(store.rootIDs.count)"
        )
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
            showWindows()
        }
        // A remount rebuilds every view, so the Tab order is recomputed from the new hierarchy.
        recalculateKeyViewLoops()
        // A presented Dialog's sheet goes up on the rebuilt window (PX-016-G03).
        reconcileDialogs(in: store)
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
        }
        controlFactory.textEditingSession.syncPresentNodes(present)
        Task {
            await controlFactory.terminalSession.syncPresentNodes(present)
        }
        RendererDiagnostics.log("mount complete handles=\(registry.count)")
    }

    @discardableResult
    public func apply(
        transaction: Transaction,
        newStore: SemanticStore
    ) throws -> [DirtyClassification] {
        let classifications = DirtyClassifier.classify(transaction)
        let promotedNodeIDs = Self.promotionTargets(of: transaction, in: newStore)
        let keepVisibleNodeIDs = Self.keepVisibleTargets(of: transaction, in: newStore)
        shortcutRouter.store = newStore
        if classifications.contains(where: \.isStructureAffecting) {
            RendererDiagnostics.log(
                "transaction revision=\(transaction.newRevision) structural; remounting"
            )
            try mount(
                store: newStore,
                preserveLocalText: true,
                promotedNodeIDs: promotedNodeIDs,
                keepVisibleNodeIDs: keepVisibleNodeIDs
            )
            return classifications
        }

        RendererDiagnostics.log(
            "transaction revision=\(transaction.newRevision) non-structural operations=\(transaction.operations.count)"
        )

        let changedModelIDs = Set(classifications.compactMap { classification -> ModelId? in
            if case .modelContent(let modelID) = classification {
                return modelID
            }
            return nil
        })

        dialogsNeedReconcile = false
        var affectedCollectionNodeIDs: Set<NodeId> = []
        for operation in transaction.operations {
            switch operation {
            case .setProperty(let nodeID, let property, _),
                 .clearProperty(let nodeID, let property):
                guard !controlFactory.extensionMountResolver.isSuppressedFallbackNode(
                    nodeID,
                    in: newStore
                ) else { continue }
                if isColumnMetadataProperty(property) {
                    // Replica-only metadata: the renderer draws nothing from it (PX-094-G01).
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
                guard !controlFactory.extensionMountResolver.isSuppressedFallbackNode(
                    nodeID,
                    in: newStore
                ) else { continue }
                for property in properties {
                    if isColumnMetadataProperty(property.property) {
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
            for handle in registry.allHandles {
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

        // After the model refresh, so the promoted item's row reflects this commit (§6.3, §8).
        if !promotedNodeIDs.isEmpty {
            applyPromotedSelections(store: newStore, explicit: promotedNodeIDs, only: promotedNodeIDs)
        }
        // Also after the model refresh: a commit that moved the hinted item reveals its new row;
        // a collection this commit neither refreshed nor hinted cannot have moved it (§6.3, §22.7).
        let keepVisibleCandidates = affectedCollectionNodeIDs.union(keepVisibleNodeIDs)
        if !keepVisibleCandidates.isEmpty {
            applyKeepVisible(store: newStore, explicit: keepVisibleNodeIDs, only: keepVisibleCandidates)
        }
        // Last, after every property, model and collection of this commit reached its view.
        if dialogsNeedReconcile {
            dialogsNeedReconcile = false
            reconcileDialogs(in: newStore)
        }

        return classifications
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
        let presentation = SurfacePresentation.forHostApplication()
        for handle in registry.surfaceHandles {
            guard let window = handle.window else { continue }
            presentation.present(window)
        }
        // A sheet needs its window on screen: Dialogs mounted before now are presented here.
        reconcileDialogs(in: shortcutRouter.store)
        RendererDiagnostics.log(
            "showWindows presentation=\(presentation) surfaces=\(registry.surfaceHandles.count)"
        )
    }

    /// Sets or, with `nil` or an empty string, clears the client-owned status line on every Surface
    /// window, now and for every window mounted later (PX-022-G01).
    public func setSessionWindowStatus(_ status: String?) {
        sessionWindowStatus = status?.isEmpty == false ? status : nil
        controlFactory.allowsUserSelectionChange = sessionWindowStatus == nil
        controlFactory.allowsEventSendingControls = sessionWindowStatus == nil
        for handle in registry.allHandles where ControlFactory.holdsActionWhileStale(handle.nodeType) {
            controlFactory.applyEnabledState(to: handle)
        }
        for handle in registry.surfaceHandles {
            guard let window = handle.window else { continue }
            applySessionWindowStatus(to: window)
        }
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
        if let window = handle.window {
            // PX-073-G07: the window a remount rebuilds opens where its predecessor was.
            if let frame = surfaceFrameMemory[node.id] {
                window.setFrame(frame, display: false)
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
            // A container in a Scroll takes the visible width (PX-070-G04): its width never
            // follows its widest line, so its Text and Rows wrap at the Scroll's width, and
            // content that cannot narrow still widens the document (a required minimum wins).
            if Self.isContainerView(child) {
                let fill = child.widthAnchor.constraint(equalTo: documentStack.widthAnchor)
                fill.priority = .init(999)
                fill.isActive = true
            }
            return
        }

        guard parent.nodeType != .list,
              parent.nodeType != .table,
              parent.nodeType != .tree else {
            return
        }

        parent.view.addSubview(child)
        let inset: CGFloat = parent.nodeType == .surface ? 16 : 0
        NSLayoutConstraint.activate([
            child.leadingAnchor.constraint(equalTo: parent.view.leadingAnchor, constant: inset),
            child.trailingAnchor.constraint(equalTo: parent.view.trailingAnchor, constant: -inset),
            child.topAnchor.constraint(equalTo: parent.view.topAnchor, constant: inset),
            child.bottomAnchor.constraint(equalTo: parent.view.bottomAnchor, constant: -inset),
        ])
    }

    private func apply(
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
        // A Dialog is presented and dismissed in place through its `visibility` (PX-016-G03),
        // once the rest of the commit is applied.
        if property == .visibility, handle.nodeType == .dialog {
            dialogsNeedReconcile = true
        }
        // Clearing `shrink` resets compression resistance to the generic default; a Text in a
        // Split pane takes its pane-aware default back, as a remount would (PX-070-G03).
        if property == .shrink {
            applySplitPaneTextCompression(to: handle, node: node)
        }
        // A new text, title, visibility or size hint can change where an enclosing wrapping
        // Row breaks its lines, which does not lay that Row out by itself (PX-070-G04).
        WrappingRowView.contentDidChange(in: handle.view)
        // `grow` and `visibility` decide whether this child, and every container above it, takes
        // the available width (`WrappingRowView.takesAvailableWidth`, recursive): reconcile each
        // ancestor's fill constraints, as a remount would build them.
        if property == .grow || property == .visibility {
            reconcileAncestorFillConstraints(of: handle)
        }
        // `.paddingRole` rewrites the stack's `edgeInsets`, and the fill constraints hold that
        // inset as a constant: without a rebuild children stay sized for the previous padding.
        if property == .horizontalAlignment
            || property == .verticalAlignment
            || property == .paddingRole {
            reconcileFillConstraints(for: handle)
        }
        RendererDiagnostics.log(
            "updated node=\(nodeID) property=\(property) view=\(ObjectIdentifier(handle.view))"
        )
    }

    private func reconcileFillConstraints(for handle: RenderHandle) {
        guard let stack = handle.view as? NSStackView else { return }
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
            // A child without a width of its own (a graph, a table, a Column holding one) takes
            // the Column's width rather than an ambiguous one.
            for child in stack.arrangedSubviews where !(child is SemanticSplitView || child is SemanticTabsView)
                && (child is WrappingRowView || WrappingRowView.takesAvailableWidth(child)) {
                let fill = child.widthAnchor.constraint(equalTo: stack.widthAnchor, constant: -inset)
                fill.priority = .init(999)
                rowFills.append(fill)
            }
        }
        NSLayoutConstraint.activate(splitFills + rowFills)
        handle.propertyConstraints[.paddingRole] = splitFills + rowFills

        handle.propertyConstraints[property]?.forEach { $0.isActive = false }
        guard shouldFill else {
            handle.propertyConstraints[property] = []
            return
        }

        let constraints = stack.arrangedSubviews.map { child in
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
                window.close()
            }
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
        return LocalWindowPresentation(
            surfaceFrames: frames,
            splitProportions: controlFactory.splitProportionMemory
        )
    }

    /// Takes `presentation` as this renderer's remembered geometry, for a renderer that replaces
    /// another one of the same saved connection (PX-073-G07). Applied to windows mounted from now
    /// on; pruned like the renderer's own memory by the next non-empty tree.
    public func adoptLocalWindowPresentation(_ presentation: LocalWindowPresentation) {
        surfaceFrameMemory.merge(presentation.surfaceFrames) { _, adopted in adopted }
        controlFactory.splitProportionMemory.merge(presentation.splitProportions) { _, adopted in adopted }
    }
}

/// Local, never-sent window geometry of one session's renderer (PX-073-G07; §7.6, §22.5).
public struct LocalWindowPresentation: Equatable, Sendable {
    /// Surface node → window frame.
    public var surfaceFrames: [NodeId: NSRect]
    /// Split node → pane node → fraction of the panes' length.
    public var splitProportions: [NodeId: [NodeId: Double]]

    public init(surfaceFrames: [NodeId: NSRect] = [:], splitProportions: [NodeId: [NodeId: Double]] = [:]) {
        self.surfaceFrames = surfaceFrames
        self.splitProportions = splitProportions
    }
}
