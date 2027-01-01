import AppKit
import SemanticModel
import Collections
import Text
import Terminal
import Metrics

public enum ControlFactoryError: Error, Equatable, Sendable {
    case unsupportedNodeType(TypeRef)
}


/// Target-action trampoline for interactive AppKit controls (§7.6, §7.7, §22).
@MainActor
public final class ActionTrampoline: NSObject {
    public let nodeID: NodeId
    public let handler: @MainActor (SemanticInteraction) -> Void
    /// Consulted before a menu item's action is sent (PX-016-G02, `MenuRendering.swift`): `false`
    /// refuses it. AppKit fires the key equivalent of a hidden menu item and of an item in a
    /// hidden menu, so the node's committed visibility is checked here.
    public var mayPerform: (@MainActor () -> Bool)?

    public init(
        nodeID: NodeId,
        handler: @escaping @MainActor (SemanticInteraction) -> Void
    ) {
        self.nodeID = nodeID
        self.handler = handler
    }

    @objc public func performButtonAction(_ sender: Any?) {
        handler(.activate(nodeID: nodeID))
    }

    @objc public func performToggleAction(_ sender: Any?) {
        let isOn = (sender as? NSButton)?.state == .on
        handler(.valueChanged(nodeID: nodeID, value: .bool(isOn)))
    }

    @objc public func performAction(_ sender: Any?) {
        performButtonAction(sender)
    }
}

/// Creates native controls for the required §7.3 tier, and for Split, ChoiceGroup, Select, Tabs,
/// Dialog, Menu and Toolbar (`SplitRendering.swift`, `ChoiceRendering.swift`, `TabsRendering.swift`,
/// `DialogRendering.swift`, `MenuRendering.swift`, `ToolbarRendering.swift`), and applies scalar
/// properties in place. A RichText is a text view as high as its text (`RichTextRendering.swift`). A Menu, a menu item and the Toolbar have no view of their own; a toolbar
/// item is the control the node is in content, restyled (`makeShellHandle(for:store:)`). Both
/// need the store the node is in, to see its parent.
@MainActor
public final class ControlFactory {

    /// Semantic interaction callback invoked when a native interactive control is activated or changed (§7.6, §7.7).
    public var onInteraction: (@MainActor (SemanticInteraction) -> Void)?

    /// Primitive cache-miss callback. Session encodes this as `ClientModelRangeRequest` (§8, §22.7).
    public var onCollectionRangeRequest: (@MainActor (CollectionRangeRequest) -> Void)?

    /// Synchronous main-actor resolver from content hash to a retained `NSImage` (§14).
    ///
    /// Supplied by `AppKitRenderer` so a property apply that references an already-committed
    /// resource paints immediately; a missing hash keeps the system placeholder.
    public var resolveResourceImage: (@MainActor (ResourceHash) -> NSImage?)?

    public let textEditingSession: TextEditingSession
    public let terminalSession: TerminalSession
    public var onTerminalInput: (@MainActor (NodeId, Data) -> Void)?
    public var onTerminalResize: (@MainActor (NodeId, UInt32, UInt32, UInt32, UInt32) -> Void)?

    public let extensionMountResolver: ExtensionMountResolver

    /// Presentation offset from UTC for the sample times native metrics graphs show and read aloud
    /// (PX-073). Local presentation only: the client's time zone unless a caller pins it.
    public var metricsUTCOffsetSeconds: Int32 = MetricsPresentationClock.currentUTCOffsetSeconds()
    /// What shows the readings of native metrics graphs (PX-073-G19); `nil`: the application's own.
    public var metricsReadoutPanel: MetricsReadoutPanel?

    /// Promoted and local selection per collection node, kept across remounts (§6.3, §22.5).
    var collectionSelectionMemory: [NodeId: CollectionSelectionMemory] = [:]

    /// Locally collapsed Tree items per node and model, kept across remounts (§22.5). Pruned
    /// with `pruneCollectionSelectionMemory(keeping:)`; an empty set removes the entry.
    var collectionDisclosureMemory: [NodeId: (modelID: ModelId?, collapsed: Set<ItemId>)] = [:]

    /// Local pane proportions per Split node (pane id → fraction of the panes' length), kept
    /// across remounts and never sent (PX-070-G02; §7.6, §22.5). At most `maxSplitPanes` entries
    /// per Split; pruned with `pruneSplitProportionMemory(keeping:)` when the Split is gone.
    var splitProportionMemory: [NodeId: [NodeId: Double]] = [:]

    /// Whether users may change collection selections (PX-022-G02). `LayoutRenderer` clears it while
    /// its session windows carry a client-owned status, that is, while the session cannot carry a
    /// new selection report; every List/Table/Tree adapter consults it before a user change.
    public internal(set) var allowsUserSelectionChange = true

    /// Whether action controls may show as enabled (PX-022-G03). `LayoutRenderer` clears it while
    /// its session windows carry a client-owned status: the session generates no new semantic event
    /// until a continuity decision (§18) and keeps no click for later, so a Button or Toggle shows as
    /// not enabled, natively and to accessibility (§22.8), instead of taking a click that is dropped.
    /// Each control's server-published `enabled` stays in `RenderHandle.publishedEnabled`, so
    /// reopening restores it rather than enabling all. See `holdsActionWhileStale(_:)`.
    public internal(set) var allowsEventSendingControls = true

    /// Key-equivalent hook every Surface window's content view consults first (PX-016-G01).
    /// `LayoutRenderer` points it at its `ShortcutRouter`.
    public var shortcutKeyEquivalentHandler: (@MainActor (NSEvent, NSWindow) -> Bool)?

    /// Escape hook of a Dialog's sheet, asked when nothing in the sheet took the key (PX-073-G15).
    /// `LayoutRenderer` points it at `ShortcutRouter.activateOnlyButton(ofDialog:for:in:)`.
    var dialogEscapeHandler: (@MainActor (NSEvent, NodeId, NSWindow) -> Bool)?

    /// Whether a menu item's node may act now: `false` while the committed tree keeps it from
    /// acting (`ShortcutRouter.committedRefusal(for:)`: it, a Menu that holds it, or a node above
    /// them is disabled or hidden; PX-016-G02). `LayoutRenderer` points it at its
    /// `ShortcutRouter`, which holds that tree.
    public var shellItemMayPerform: (@MainActor (NodeId) -> Bool)?

    public init(
        textEditingSession: TextEditingSession = TextEditingSession(),
        terminalSession: TerminalSession = TerminalSession(),
        extensionMountResolver: ExtensionMountResolver = ExtensionMountResolver()
    ) {
        self.textEditingSession = textEditingSession
        self.terminalSession = terminalSession
        self.extensionMountResolver = extensionMountResolver
        self.textEditingSession.onCommit = { [weak self] nodeID, text, seq, epoch in
            self?.onInteraction?(.textEdit(nodeID: nodeID, text: text, editSeq: seq, laneEpoch: epoch))
        }
    }

    public func registerExtension(typeRef: TypeRef, kind: ExtensionControlKind) throws {
        try extensionMountResolver.register(typeRef: typeRef, kind: kind)
    }

    public func resetExtensionRegistry() {
        extensionMountResolver.reset()
    }

    public func extensionKind(for typeRef: TypeRef) -> ExtensionControlKind? {
        extensionMountResolver.extensionKind(for: typeRef)
    }

    public func makeHandle(for node: Node, store: SemanticStore? = nil) throws -> RenderHandle {
        try makeHandle(
            for: node,
            store: store,
            mountDecision: extensionMountResolver.decision(for: node, in: store)
        )
    }

    func makeHandle(
        for node: Node,
        store: SemanticStore?,
        mountDecision: ExtensionMountDecision
    ) throws -> RenderHandle {
        var inToolbar = false
        if case .standard = mountDecision {
            // A Menu, a menu item and the Toolbar are not views (PX-016-G02).
            if let shell = try makeShellHandle(for: node, store: store) {
                return shell
            }
            // A toolbar item is the node's ordinary control, hosted by an `NSToolbarItem`.
            if let parent = node.parentID.flatMap({ store?.getNode($0) }), isToolbar(parent.nodeType) {
                inToolbar = admitsToolbarItem(node.nodeType, role: node.getProperty(.role))
            }
        }
        let result: (view: NSView, window: NSWindow?, adapter: AnyObject?, trampoline: AnyObject?)
        var textAdapter: NativeTextEditorAdapter?

        switch mountDecision {
        case .native(let kind):
            switch kind {
            case .terminal:
                let view = makeTerminalView(for: node)
                result = (view, nil, nil, nil)
            case .metricsGauge:
                let view = MetricsGaugeView(frame: .zero)
                view.utcOffsetSeconds = metricsUTCOffsetSeconds
                result = (view, nil, nil, nil)
            case .metricsSeriesGraph:
                let view = MetricsGraphView(frame: .zero)
                view.utcOffsetSeconds = metricsUTCOffsetSeconds
                view.readoutPanel = metricsReadoutPanel
                // The graph's least height follows its presentation (48 full, 37 plain).
                view.leastHeightConstraint.isActive = true
                result = (view, nil, nil, nil)
            }
        case .fallback:
            let stack = NSStackView()
            stack.orientation = .vertical
            stack.alignment = .leading
            stack.distribution = .fill
            stack.spacing = SemanticSpacing.normal
            result = (stack, nil, nil, nil)
        case .rejected(let error):
            throw error
        case .standard:
            switch node.nodeType {
        case .surface:
            let initialFrame = NSRect(x: 0, y: 0, width: 440, height: 320)
            let surfaceView = NSStackView(frame: initialFrame)
            surfaceView.orientation = .vertical
            surfaceView.alignment = .leading
            surfaceView.distribution = .fill
            surfaceView.spacing = SemanticSpacing.windowDefaultSpacing
            let surfacePadding = SemanticSpacing.windowDefaultPadding
            surfaceView.edgeInsets = NSEdgeInsets(
                top: surfacePadding, left: surfacePadding, bottom: surfacePadding, right: surfacePadding
            )
            let window = KeyViewLoopWindow(
                contentRect: initialFrame,
                styleMask: [.titled, .closable, .miniaturizable, .resizable],
                backing: .buffered,
                defer: false
            )
            // Keep window geometry independent from the semantic stack's intrinsic fitting size.
            // Otherwise content growth can resize the NSWindow and user resizing never reaches
            // flexible descendants such as Terminal.
            let windowContentView = SurfaceContentView(frame: initialFrame)
            windowContentView.autoresizingMask = [.width, .height]
            windowContentView.keyEquivalentHandler = { [weak self] event, window in
                self?.shortcutKeyEquivalentHandler?(event, window) ?? false
            }
            window.contentView = windowContentView
            // Tab order follows the semantic tree's geometry after every mount (§22.5).
            window.autorecalculatesKeyViewLoop = true
            // Semantic minimum-size constraints may raise the window's fitting minimum, but they
            // must never collapse its maximum to that same value. Keep both resize axes open.
            window.contentMaxSize = NSSize(width: 10_000, height: 10_000)
            window.maxSize = NSSize(width: 10_000, height: 10_000)
            surfaceView.translatesAutoresizingMaskIntoConstraints = false
            windowContentView.addSubview(surfaceView)
            NSLayoutConstraint.activate([
                surfaceView.leadingAnchor.constraint(equalTo: windowContentView.leadingAnchor),
                surfaceView.trailingAnchor.constraint(equalTo: windowContentView.trailingAnchor),
                surfaceView.topAnchor.constraint(equalTo: windowContentView.topAnchor),
                surfaceView.bottomAnchor.constraint(equalTo: windowContentView.bottomAnchor),
            ])
            // RenderHandle keeps a strong reference and LayoutRenderer.tearDown() closes the
            // window on remount; AppKit's default would then release it a second time.
            window.isReleasedWhenClosed = false
            window.center()
            result = (surfaceView, window, nil, nil)

        case .row:
            if wrapsRows, Self.rowWraps(node, store: store) {
                // A Row in a vertical container wraps at the container's width (PX-070-G04).
                result = (WrappingRowView(), nil, nil, nil)
            } else {
                let stack = NSStackView()
                stack.orientation = .horizontal
                stack.alignment = .centerY
                stack.distribution = .fill
                stack.spacing = SemanticSpacing.normal
                result = (stack, nil, nil, nil)
            }

        case .column:
            let stack = NSStackView()
            stack.orientation = .vertical
            stack.alignment = .leading
            stack.distribution = .fill
            stack.spacing = SemanticSpacing.normal
            result = (stack, nil, nil, nil)

        case .grid:
            let grid = NSGridView(views: [[NSView]]())
            grid.rowSpacing = SemanticSpacing.normal
            grid.columnSpacing = SemanticSpacing.normal
            result = (grid, nil, nil, nil)

        case .spacer:
            let spacer = NSView(frame: .zero)
            spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
            spacer.setContentHuggingPriority(.defaultLow, for: .vertical)
            result = (spacer, nil, nil, nil)

        case .separator:
            let separator = NSBox(frame: .zero)
            separator.boxType = .separator
            result = (separator, nil, nil, nil)

        case .text:
            let label = SizeReportingLabel(labelWithString: "")
            label.maximumNumberOfLines = 0
            label.lineBreakMode = .byWordWrapping
            result = (label, nil, nil, nil)

        case .richText:
            // As high as its text, up to a bound, and its text starts where a Text's does
            // (PX-073-G15, `RichTextRendering.swift`).
            result = (RichTextScrollView(), nil, nil, nil)

        case .button:
            let button = HoverFeedbackButton(title: "Button", target: nil, action: nil)
            button.bezelStyle = .rounded
            let trampoline = ActionTrampoline(nodeID: node.id) { [weak self] interaction in
                self?.onInteraction?(interaction)
            }
            button.target = trampoline
            button.action = #selector(ActionTrampoline.performButtonAction(_:))
            result = (button, nil, nil, trampoline)

        case .toggle:
            let toggle = SizeReportingCheckbox(checkboxWithTitle: "Toggle", target: nil, action: nil)
            let trampoline = ActionTrampoline(nodeID: node.id) { [weak self] interaction in
                self?.onInteraction?(interaction)
            }
            toggle.target = trampoline
            toggle.action = #selector(ActionTrampoline.performToggleAction(_:))
            result = (toggle, nil, nil, trampoline)

        case .textInput:
            // In a Toolbar the search-role TextInput is the field of an `NSSearchToolbarItem`,
            // which sizes it (PX-016-G02); in content it is a text field at least 180 points wide.
            let field: NSTextField = inToolbar ? NSSearchField(frame: .zero) : NSTextField(frame: .zero)
            if !inToolbar {
                // Just under required, so a `maximum_size` hint narrower than this (a field for
                // a few digits) wins without a conflict and the field is the width its row
                // places it at (PX-073-G15).
                let least = field.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.textInputLeastWidth)
                least.priority = .init(999)
                least.isActive = true
            }
            let adapter = NativeTextEditorAdapter(
                nodeID: node.id,
                session: textEditingSession,
                textField: field
            )
            textAdapter = adapter
            result = (field, nil, nil, nil)

        case .textArea:
            let scrollView = UnfocusedScrollerScrollView(frame: .zero)
            scrollView.hasVerticalScroller = true
            scrollView.borderType = .bezelBorder
            let textView = NSTextView(frame: .zero)
            textView.isRichText = false
            textView.isEditable = true
            textView.isSelectable = true
            textView.textContainerInset = NSSize(width: 6, height: 6)
            scrollView.documentView = textView
            scrollView.widthAnchor.constraint(greaterThanOrEqualToConstant: 280).isActive = true
            scrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 88).isActive = true
            let adapter = NativeTextEditorAdapter(
                nodeID: node.id,
                session: textEditingSession,
                textView: textView
            )
            textAdapter = adapter
            result = (scrollView, nil, nil, nil)

        case .progress:
            let progress = NSProgressIndicator(frame: .zero)
            progress.style = .bar
            progress.minValue = 0
            progress.maxValue = 1
            progress.isIndeterminate = false
            // A bar's default least width. Below required, so a `maximum_size` hint (§10) can
            // ask for a narrower bar, such as a compact meter's (PX-073-G16).
            let leastWidth = progress.widthAnchor.constraint(greaterThanOrEqualToConstant: 150)
            leastWidth.priority = .defaultHigh
            leastWidth.isActive = true
            result = (progress, nil, nil, nil)

        case .image:
            let imageView = SizeReportingImageView(frame: .zero)
            imageView.imageScaling = .scaleProportionallyUpOrDown
            imageView.image = Self.placeholderImage
            imageView.widthAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
            imageView.heightAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
            result = (imageView, nil, nil, nil)

        case .scroll:
            // Keeps what it shows across layout changes (PX-073-G11, `ScrollAnchorRendering.swift`),
            // and its content starts at the top (PX-073-G16, `TopAlignedClipView`).
            let scrollView = SemanticScrollView(frame: .zero)
            scrollView.hasVerticalScroller = true
            scrollView.hasHorizontalScroller = false
            // A scroll bar that takes room (the system's setting) does so only where there is
            // something to scroll (PX-073-G20).
            scrollView.autohidesScrollers = true
            scrollView.drawsBackground = false
            // An NSScrollView holds exactly one documentView, so children are attached to an
            // implicit stack; otherwise every child but the last would be evicted silently.
            let documentStack = NSStackView()
            documentStack.orientation = .vertical
            documentStack.alignment = .leading
            documentStack.distribution = .fill
            documentStack.spacing = SemanticSpacing.normal
            documentStack.translatesAutoresizingMaskIntoConstraints = false
            scrollView.documentView = documentStack
            // Holds the document to the scroll view's width; a Split pane replaces these two
            // (`SplitPaneView.letScrollContentScrollSideways`, PX-070-G03).
            let trailing = documentStack.trailingAnchor.constraint(equalTo: scrollView.contentView.trailingAnchor)
            let width = documentStack.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor)
            trailing.identifier = Self.scrollDocumentWidthIdentifier
            width.identifier = Self.scrollDocumentWidthIdentifier
            NSLayoutConstraint.activate([
                documentStack.leadingAnchor.constraint(equalTo: scrollView.contentView.leadingAnchor),
                trailing,
                documentStack.topAnchor.constraint(equalTo: scrollView.contentView.topAnchor),
                width,
            ])
            result = (scrollView, nil, nil, nil)

        case .list, .table:
            let table = makeTable(for: node, store: store)
            result = (table.0, table.1, table.2, nil)

        case .tree:
            let outline = makeOutline(for: node, store: store)
            result = (outline.0, outline.1, outline.2, nil)

        case .split:
            result = (makeSplitView(for: node), nil, nil, nil)

        case .choiceGroup:
            let group = makeChoiceGroupView(for: node)
            // A toolbar has no room for a column of radio buttons.
            group.alwaysSegmented = inToolbar
            result = (group, nil, nil, nil)

        case .select:
            result = (makeSelectButton(for: node), nil, nil, nil)

        case .tabs:
            result = (makeTabsView(for: node), nil, nil, nil)

        case .dialog:
            let dialog = makeDialog(for: node)
            result = (dialog.0, nil, dialog.1, nil)

        default:
            throw ControlFactoryError.unsupportedNodeType(node.nodeType)
        }
        }

        if node.nodeType != .surface {
            result.view.translatesAutoresizingMaskIntoConstraints = false
        }
        let handle = RenderHandle(
            nodeID: node.id,
            nodeType: node.nodeType,
            view: result.view,
            window: result.window,
            parentID: node.parentID,
            childIDs: node.orderedChildren,
            modelAdapter: result.adapter,
            actionTrampoline: result.trampoline,
            textAdapter: textAdapter
        )
        if inToolbar {
            handle.shellPlacement = .toolbarItem
        }
        apply(node: node, to: handle, store: store)
        if inToolbar {
            // A toolbar Button or Toggle takes the toolbar's bezel even with no property set.
            refreshButtonFace(of: handle)
        }
        if holdsActionWhileStale(handle) {
            // A node without `enabled` is enabled, but not in a stale window (PX-022-G03).
            applyEnabledState(to: handle)
        }
        return handle
    }

    /// Standard node types shown not enabled while the session is stale (PX-022-G03): a Button's
    /// ACTIVATE and a Toggle's VALUE_CHANGED (§7.6, §7.7) are discrete events that a detached
    /// session drops (§18). TextInput and TextArea stay editable: their edit is pending text state
    /// the client keeps and replays when the same session resumes (§18.3, §22.6), not a dropped
    /// event. List/Table/Tree selection is held by `allowsUserSelectionChange` (PX-022-G02), and
    /// they send no other user event. A ChoiceGroup's, a Select's and a Tabs' SELECTION_CHANGED is
    /// such a discrete event too, and a choice changed locally while detached would disagree with
    /// the server's `value` after the reconnect, so the three are held as well (PX-016-G03).
    public static func holdsActionWhileStale(_ nodeType: TypeRef) -> Bool {
        nodeType == .button || nodeType == .toggle
            || nodeType == .choiceGroup || nodeType == .select || nodeType == .tabs
    }

    /// Why a control is not enabled while the session is stale, in the client's own words
    /// (PX-073-G12): the server cannot say it. What the server says of the control, its own
    /// reason for not enabling it included, is kept and comes first.
    static let staleReason = "Unavailable while the session is not connected and live: this window shows stale data."

    /// `help`, what assistive technology says of `handle`, and after it the client's reason while
    /// a stale session holds the control back.
    func withStaleReason(_ help: String?, of handle: RenderHandle) -> String? {
        guard handle.showsStaleReason else { return help }
        guard let help, !help.isEmpty else { return Self.staleReason }
        return help + (help.last.map { ".!?…".contains($0) } == true ? " " : ". ") + Self.staleReason
    }

    /// Shows `handle`'s server-published `enabled` state, or not enabled for an action control while
    /// `allowsEventSendingControls` is false (PX-022-G03). The semantic replica is not touched; an
    /// `NSControl`'s accessibility enabled state follows `isEnabled` (§22.8).
    func applyEnabledState(to handle: RenderHandle) {
        let enabled = handle.publishedEnabled
            && (allowsEventSendingControls || !holdsActionWhileStale(handle))
        let heldBack = !allowsEventSendingControls && holdsActionWhileStale(handle)
        let reasonChanged = handle.showsStaleReason != heldBack
        handle.showsStaleReason = heldBack
        if let placement = handle.shellPlacement, placement.isMenu || placement.isMenuItem {
            // A Menu or a menu item has no view: its native item shows the state (PX-016-G02).
            handle.menuItem?.isEnabled = enabled
            refreshMenuHelp(of: handle)
            refreshContextMenuAttachment(of: handle)
            return
        }
        defer { refreshToolbarItem(of: handle) }
        if let adapter = handle.textAdapter {
            adapter.applyEnabled(enabled)
        }
        if let control = handle.view as? NSControl {
            control.isEnabled = enabled
            if isDestructive(handle) { refreshButtonFace(of: handle) }
        }
        if let group = handle.view as? SemanticChoiceGroupView {
            group.isEnabled = enabled
        }
        if let tabs = handle.view as? SemanticTabsView {
            tabs.isEnabled = enabled
        }
        // The reason comes and goes with the state it explains.
        if reasonChanged { refreshShortcutDiscoverability(of: handle) }
    }

    /// Property entries of `node` in the order they are applied to a handle.
    ///
    /// `Node.properties` is a dictionary, so its iteration order varies between processes.
    /// Properties that write the same AppKit state (`text`/`value`, `selected`/`value`) would
    /// otherwise resolve nondeterministically; ascending `PropertyRef` order fixes the outcome.
    public static func orderedPropertyEntries(of node: Node) -> [(PropertyRef, Value)] {
        node.propertyEntries.sorted { $0.0 < $1.0 }
    }

    /// Returns whether canonical editor `.value` should suppress the legacy `.text` fallback.
    public static func shouldSkipTextFallback(for handle: RenderHandle, node: Node) -> Bool {
        handle.textAdapter != nil && node.getProperty(.value) != nil
    }

    /// Displayed editor string: canonical `.value` when present, otherwise `.text`.
    ///
    /// Incremental clears of `.value` must reapply this so they match a remount, which
    /// stops skipping `.text` once `.value` is gone.
    public static func displayedEditorText(for node: Node) -> Value? {
        node.getProperty(.value) ?? node.getProperty(.text)
    }

    public func apply(node: Node, to handle: RenderHandle, store: SemanticStore? = nil) {
        let entries = Self.orderedPropertyEntries(of: node)
        for (property, value) in entries {
            if property == .text, Self.shouldSkipTextFallback(for: handle, node: node) {
                continue
            }
            apply(property: property, value: value, to: handle, store: store)
        }
        if let adapter = handle.textAdapter, Self.displayedEditorText(for: node) == nil {
            // Neither `.value` nor `.text` is defined. Seed the empty store baseline so a
            // later rejection-only ack can revert and a remount can keepLocal (§22.6).
            adapter.applyAuthoritativeString("")
        }
        if handle.nodeType == .table || handle.nodeType == .list || handle.nodeType == .tree {
            refreshCollection(in: handle, for: node, store: store ?? SemanticStore())
        }
        refreshMetrics(in: handle, for: node, store: store ?? SemanticStore())
    }

    /// Re-reads a native metrics view's node and models from the committed replica (PX-073). A
    /// no-op for every other handle.
    public func refreshMetrics(in handle: RenderHandle, for node: Node, store: SemanticStore) {
        guard let ns = MetricsNamespace(node.nodeType.namespaceID) else { return }
        if let graph = handle.view as? MetricsGraphView {
            graph.update(snapshot: MetricsGraphSnapshot(node: node, store: store, namespace: ns))
        } else if let gauge = handle.view as? MetricsGaugeView {
            gauge.update(snapshot: MetricsGaugeSnapshot(node: node, namespace: ns))
        }
    }

    public func apply(property: PropertyRef, value: Value?, to handle: RenderHandle, store: SemanticStore? = nil) {
        // A Menu, a menu item and the Toolbar have no view: their native items take the property.
        if applyMenuProperty(property, value: value, to: handle)
            || applyToolbarProperty(property, value: value, to: handle) {
            return
        }
        applyViewProperty(property, value: value, to: handle, store: store)
        // A toolbar item's native item follows its control (label, tooltip, enabled, shown).
        refreshToolbarItem(of: handle)
    }

    private func applyViewProperty(
        _ property: PropertyRef,
        value: Value?,
        to handle: RenderHandle,
        store: SemanticStore?
    ) {
        switch property {
        case .label:
            let label = value?.asString
            handle.accessibilityMetadata.label = label
            handle.view.setAccessibilityLabel(label)
            if handle.nodeType == .row || handle.nodeType == .column {
                applyContainerGrouping(label: label, to: handle)
                // A labelled group whose role is Importance `emphasized` is a card (PX-073-G15).
                refreshCard(of: handle)
            }
            handle.window?.title = label ?? "SRUI"
            // A Dialog's label is its sheet's title, which accessibility announces (§22.8).
            dialogController(of: handle)?.sheet.title = label ?? ""
            // A page's label is its tab's title.
            if let page = handle.view.superview as? TabsPageView {
                page.owner?.setTitle(label, forPage: page.nodeID)
            }
            // With an `icon` the title is not drawn; the label is then the tooltip (PX-016-G02).
            refreshButtonFace(of: handle)
            if handle.accessibilityMetadata.shortcut != nil || namesItselfByToolTip(handle) {
                refreshShortcutDiscoverability(of: handle)
            }
            if let table = tableView(in: handle) {
                let adapter = handle.modelAdapter as? TableCollectionAdapter
                let hasExplicitColumns = adapter?.hasExplicitColumns ?? false
                if !hasExplicitColumns {
                    // The heading; `LayoutRenderer.apply` has its column measured for it.
                    table.tableColumns.first?.title = label ?? defaultLabel(for: handle.nodeType)
                }
            }

        case .accessibleDescription:
            let description = value?.asString
            handle.accessibilityMetadata.description = description
            handle.view.setAccessibilityHelp(description)
            if handle.accessibilityMetadata.shortcut != nil || namesItselfByToolTip(handle) || handle.showsStaleReason
                || explainsItselfWhileDisabled(handle) {
                refreshShortcutDiscoverability(of: handle)
            }

        case .valueDescription:
            let description = value?.asString
            handle.accessibilityMetadata.valueDescription = description
            handle.view.setAccessibilityValueDescription(description)

        case .actions:
            handle.accessibilityMetadata.actions = value?.asList?.compactMap { $0.asString } ?? []

        case .visibility:
            // §7.4: `hidden` is invisible but retains layout space; only `collapsed` is
            // removed from layout calculation.
            switch value?.asEnumToken {
            case .visibilityHidden:
                handle.view.isHidden = false
                handle.view.alphaValue = 0
                handle.isSemanticallyHidden = true
            case .visibilityCollapsed:
                handle.view.isHidden = true
                handle.view.alphaValue = 1
                handle.isSemanticallyHidden = true
            default:
                handle.view.isHidden = false
                handle.view.alphaValue = 1
                handle.isSemanticallyHidden = false
            }
            if handle.shellPlacement == .toolbarItem {
                // A toolbar item that is not shown is taken out of the toolbar (`hidden` keeps no
                // space there), so its control is left as it would be when shown.
                handle.view.isHidden = false
                handle.view.alphaValue = 1
            }
            // A collapsed child collapses its Split pane; `hidden` keeps the pane's space.
            if let pane = handle.view.superview as? SplitPaneView {
                pane.owner?.setPane(pane, collapsed: handle.view.isHidden)
            }
            // A collapsed page has no tab; `hidden` keeps its tab.
            if let page = handle.view.superview as? TabsPageView {
                page.owner?.setCollapsed(handle.view.isHidden, forPage: page.nodeID)
            }

        case .enabled:
            let explained = explainsItselfWhileDisabled(handle)
            handle.publishedEnabled = value?.asBool ?? true
            applyEnabledState(to: handle)
            if explained != explainsItselfWhileDisabled(handle) {
                refreshShortcutDiscoverability(of: handle)
            }

        case .readOnly:
            let readOnly = value?.asBool ?? false
            handle.publishedReadOnly = readOnly
            if let adapter = handle.textAdapter {
                adapter.applyReadOnly(readOnly)
            } else {
                if let field = handle.view as? NSTextField {
                    field.isEditable = !readOnly
                }
                if let textView = (handle.view as? NSScrollView)?.documentView as? NSTextView {
                    textView.isEditable = !readOnly
                }
            }

        case .busy:
            let busy = value?.asBool ?? false
            if let progress = handle.view as? NSProgressIndicator {
                progress.isIndeterminate = busy
                if busy {
                    progress.startAnimation(nil)
                } else {
                    progress.stopAnimation(nil)
                }
            }

        case .selected:
            let selected = value?.asBool ?? false
            if handle.nodeType == .button || handle.nodeType == .toggle, let button = handle.view as? NSButton {
                button.state = selected ? .on : .off
            }

        case .text:
            if let adapter = handle.textAdapter {
                adapter.applyAuthoritative(value)
            } else {
                if let field = handle.view as? NSTextField {
                    field.stringValue = value?.asString ?? ""
                }
                if let textView = (handle.view as? NSScrollView)?.documentView as? NSTextView {
                    textView.string = value?.asString ?? ""
                }
                if let textView = handle.view as? NSTextView {
                    textView.string = value?.asString ?? ""
                }
            }

        case .value:
            if let adapter = handle.textAdapter {
                adapter.applyAuthoritative(resolvedEditorValue(value, handle: handle, store: store))
            } else if !applyChoiceSelection(value, to: handle) {
                applyValue(value, to: handle)
            }

        case .placeholder:
            if let field = handle.view as? NSTextField {
                field.placeholderString = value?.asString
            }

        case .resource:
            applyResourceProperty(value?.asResourceHash, to: handle)

        case .items, .modelRef, .columns, .selectionMode:
            if property == .items, applyChoices(value, to: handle) {
                break
            }
            if let adapter = handle.modelAdapter as? TableCollectionAdapter,
               let tableView = tableView(in: handle) {
                if property == .columns {
                    let colStrings = value?.asList?.compactMap { $0.asString }
                    let fallbackTitle = handle.accessibilityMetadata.label ?? defaultLabel(for: handle.nodeType)
                    adapter.setColumns(colStrings, fallbackTitle: fallbackTitle, tableView: tableView)
                    tableView.reloadData()
                } else if property == .selectionMode {
                    let mode = value?.asEnumToken.flatMap(StandardSelectionMode.init(enumToken:)) ?? .none
                    adapter.selectionMode = mode
                    applySelectionMode(mode, to: tableView)
                } else if property == .modelRef {
                    let modelID = value?.asUnsignedInt.map { ModelId($0) }
                    let model = modelID.flatMap { store?.getModel($0) }
                    adapter.update(model: model, modelID: modelID, tableView: tableView)
                } else if property == .items {
                    if adapter.isModelBacked { break }
                    let rows = (value?.asList ?? []).map { val in
                        TableCollectionAdapter.TableRow(itemID: nil, cells: cells(from: val))
                    }
                    adapter.update(rows: rows, tableView: tableView)
                }
            } else if let adapter = handle.modelAdapter as? OutlineCollectionAdapter,
                      let outlineView = outlineView(in: handle) {
                if property == .columns {
                    adapter.setColumns(value?.asList?.compactMap { $0.asString }, outlineView: outlineView)
                } else if property == .modelRef {
                    let modelID = value?.asUnsignedInt.map { ModelId($0) }
                    let model = modelID.flatMap { store?.getModel($0) }
                    adapter.update(model: model, modelID: modelID, outlineView: outlineView)
                } else if property == .selectionMode {
                    adapter.selectionMode = value?.asEnumToken.flatMap(StandardSelectionMode.init(enumToken:)) ?? .none
                    applySelectionMode(adapter.selectionMode, to: outlineView)
                } else if property == .items {
                    if adapter.isModelBacked { break }
                    let rows = inlineOutlineRows(from: value)
                    adapter.update(rows: rows, cells: inlineOutlineCells(from: value), outlineView: outlineView)
                }
            }

        case .horizontalAlignment:
            handle.layoutMetadata.horizontalAlignment = value?.asEnumToken
            applyAlignment(to: handle)

        case .verticalAlignment:
            handle.layoutMetadata.verticalAlignment = value?.asEnumToken
            applyAlignment(to: handle)

        case .grow:
            let priority: NSLayoutConstraint.Priority =
                (numericValue(value) ?? 0) > 0 ? Self.flexibleHuggingPriority : Self.rigidHuggingPriority
            // A wrapping Row takes the width it is given whether or not it grows.
            handle.view.setContentHuggingPriority(
                handle.view is WrappingRowView ? SplitPaneView.flexibleHuggingPriority : priority, for: .horizontal
            )
            handle.view.setContentHuggingPriority(priority, for: .vertical)
            // In a Split pane, `grow` weighs the pane's first share of the length (a hint).
            (handle.view.superview as? SplitPaneView)?.growWeight = numericValue(value)
            // In a wrapping Row, it is the child's grow factor (PX-070-G04).
            if let weight = numericValue(value) {
                WrappingRowView.growWeights.setObject(NSNumber(value: weight), forKey: handle.view)
            } else {
                WrappingRowView.growWeights.removeObject(forKey: handle.view)
            }

        case .shrink:
            // The view's own resistance before any `shrink` (a wrapping Row's and a graph's are
            // not AppKit's defaults), so that clearing `shrink` is what a mount without it gives.
            let own = handle.ownCompressionResistance ?? (
                handle.view.contentCompressionResistancePriority(for: .horizontal),
                handle.view.contentCompressionResistancePriority(for: .vertical)
            )
            handle.ownCompressionResistance = value == nil ? nil : own
            let priority = numericValue(value).map { $0 > 0 ? NSLayoutConstraint.Priority.defaultLow : .defaultHigh }
            handle.view.setContentCompressionResistancePriority(priority ?? own.horizontal, for: .horizontal)
            handle.view.setContentCompressionResistancePriority(priority ?? own.vertical, for: .vertical)
            if let weight = numericValue(value) {
                WrappingRowView.shrinkWeights.setObject(NSNumber(value: weight), forKey: handle.view)
            } else {
                WrappingRowView.shrinkWeights.removeObject(forKey: handle.view)
            }

        case .minimumSize:
            handle.layoutMetadata.minimumSize = value?.asSize
            replaceSizeConstraints(for: property, size: value?.asSize, relation: .minimum, handle: handle)
            (handle.view.superview as? SplitPaneView)?.minimumSize = value?.asSize

        case .maximumSize:
            handle.layoutMetadata.maximumSize = value?.asSize
            replaceSizeConstraints(for: property, size: value?.asSize, relation: .maximum, handle: handle)

        case .preferredSize:
            handle.layoutMetadata.preferredSize = value?.asSize
            // A Surface's `preferred_size` is the content size its window opens with
            // (`LayoutRenderer.applyInitialFrame`, PX-073-G15), never a constraint: the user's
            // resize wins, and a later change of the hint does not resize an open window.
            if handle.window == nil {
                replaceSizeConstraints(for: property, size: value?.asSize, relation: .preferred, handle: handle)
            }
            (handle.view.superview as? SplitPaneView)?.preferredSize = value?.asSize

        case .splitAxis:
            // Only a Split admits it (the store refuses it elsewhere); a change is structural.
            (handle.view as? SemanticSplitView)?.apply(axis: effectiveSplitAxis(value) ?? .sideBySide)

        case .spacingRole:
            handle.spacingRoleToken = value?.asEnumToken
            applyContainerSpacing(to: handle)

        case .paddingRole:
            handle.paddingRoleToken = value?.asEnumToken
            applyContainerPadding(to: handle)

        // A numeric column is right-aligned with tabular figures (PX-073-G15; `TableRendering.swift`),
        // once the collection holds the same commit: `refreshCollection` at mount,
        // `LayoutRenderer.apply` afterwards.
        case .columnUnits:
            break

        case .role:
            applyRole(value?.asEnumToken, to: handle)

        case .presentationHint, .actionKey:
            break

        case .shortcut:
            applyShortcut(value, to: handle)

        case .icon:
            applyIcon(value, to: handle)

        case .validationState:
            handle.textAdapter?.applyValidation(value)

        default:
            break
        }
    }

    public static func columnIdentifier(for title: String, occurrence: Int = 1) -> NSUserInterfaceItemIdentifier {
        TableCollectionAdapter.columnIdentifier(for: title, occurrence: occurrence)
    }

    public func reconcileColumns(
        in tableView: NSTableView,
        columns: [String]?,
        fallbackTitle: String
    ) {
        TableCollectionAdapter.reconcileColumns(
            in: tableView,
            columns: columns,
            fallbackTitle: fallbackTitle
        )
    }

    public func applySelectionMode(_ mode: StandardSelectionMode, to tableView: NSTableView) {
        TableCollectionAdapter.applySelectionMode(mode, to: tableView)
    }

    func configureCollectionScrolling(nested: Bool, handle: RenderHandle) {
        guard let scrollView = handle.view as? NSScrollView else { return }
        if let adapter = handle.modelAdapter as? TableCollectionAdapter,
           let tableView = tableView(in: handle) {
            adapter.setNestedInScroll(nested, scrollView: scrollView, tableView: tableView)
        } else if let adapter = handle.modelAdapter as? OutlineCollectionAdapter,
                  let outlineView = outlineView(in: handle) {
            adapter.setNestedInScroll(nested, scrollView: scrollView, outlineView: outlineView)
        }
    }

    public func refreshCollection(
        in handle: RenderHandle,
        for node: Node,
        store: SemanticStore
    ) {
        ((handle.view as? NSScrollView)?.documentView as? ColumnPresentingTable)?.columnLayout.collectionWillChange()
        if let adapter = handle.modelAdapter as? TableCollectionAdapter,
           let tableView = tableView(in: handle) {
            let columnValues = node.getProperty(.columns)?.asList?.compactMap { $0.asString }
            let fallbackTitle = node.getProperty(.label)?.asString ?? defaultLabel(for: handle.nodeType)
            adapter.setColumns(columnValues, fallbackTitle: fallbackTitle, tableView: tableView)

            let mode = node.getProperty(.selectionMode)?.asEnumToken.flatMap(StandardSelectionMode.init(enumToken:)) ?? .none
            adapter.selectionMode = mode
            applySelectionMode(mode, to: tableView)

            let newRows = tableRows(for: node, store: store)
            if let modelID = node.modelRef {
                adapter.update(model: store.getModel(modelID), modelID: modelID, tableView: tableView)
            } else {
                adapter.update(rows: newRows, tableView: tableView)
            }
        } else if let adapter = handle.modelAdapter as? OutlineCollectionAdapter,
                  let outlineView = outlineView(in: handle) {
            adapter.setColumns(
                node.getProperty(.columns)?.asList?.compactMap { $0.asString },
                outlineView: outlineView
            )
            if let modelID = node.modelRef {
                adapter.update(model: store.getModel(modelID), modelID: modelID, outlineView: outlineView)
            } else {
                let items = node.getProperty(.items)
                adapter.update(rows: inlineOutlineRows(from: items), cells: inlineOutlineCells(from: items), outlineView: outlineView)
            }
            let mode = node.getProperty(.selectionMode)?.asEnumToken.flatMap(StandardSelectionMode.init(enumToken:)) ?? .none
            adapter.selectionMode = mode
            applySelectionMode(mode, to: outlineView)
        }
        // Rows or headings changed: which columns are numeric, and how wide each is (PX-073-G15).
        refreshColumnPresentation(in: handle, for: node, store: store)
    }

    private func applyResourceProperty(_ hash: ResourceHash?, to handle: RenderHandle) {
        let previous = handle.pendingResourceHash
        handle.pendingResourceHash = hash

        guard let imageView = handle.view as? NSImageView else { return }

        // Clearing or replacing the hash must drop any previously displayed bitmap so a stale
        // image cannot outlive the property that authorized it (§14).
        guard let hash else {
            imageView.image = Self.placeholderImage
            if previous != nil {
                RendererDiagnostics.log("resource node=\(handle.nodeID) cleared (§14)")
            }
            return
        }

        if let resolved = resolveResourceImage?(hash) {
            imageView.image = resolved
            RendererDiagnostics.log("resource node=\(handle.nodeID) hash=\(hash) resolved (§14)")
        } else {
            imageView.image = Self.placeholderImage
            RendererDiagnostics.log(
                "resource node=\(handle.nodeID) hash=\(hash) unresolved (§14)"
            )
        }
    }

    private static let placeholderImage: NSImage =
        NSImage(systemSymbolName: "photo", accessibilityDescription: "Image")
        ?? NSImage(size: NSSize(width: 48, height: 48))

    private func makeTable(for node: Node, store: SemanticStore?) -> (NSView, NSWindow?, AnyObject?) {
        let scrollView = UnfocusedScrollerScrollView(frame: .zero)
        scrollView.hasVerticalScroller = true
        scrollView.borderType = .bezelBorder

        // A Table's native view styles its own cells and sizes its columns (PX-073-G15;
        // `TableRendering.swift`); a List is the plain one-column table it always was.
        let tableView = node.nodeType == .list ? NSTableView(frame: .zero) : SemanticTableView(frame: .zero)
        TableCollectionAdapter.applyChrome(isList: node.nodeType == .list, to: tableView)
        if node.nodeType != .list {
            TablePresentation.applyChrome(to: tableView)
        }

        let columnValues = node.getProperty(.columns)?.asList?.compactMap { $0.asString }
        let fallbackTitle = node.getProperty(.label)?.asString ?? defaultLabel(for: node.nodeType)

        let modeToken = node.getProperty(.selectionMode)?.asEnumToken
        let selectionMode = modeToken.flatMap(StandardSelectionMode.init(enumToken:)) ?? .none
        applySelectionMode(selectionMode, to: tableView)

        let modelID = node.modelRef
        let model = modelID.flatMap { store?.getModel($0) }
        let rows = modelID == nil ? tableRows(for: node, store: store) : []
        let adapter = TableCollectionAdapter(
            nodeID: node.id,
            rows: rows,
            model: model,
            modelID: modelID,
            selectionMode: selectionMode,
            onSelectionChanged: { [weak self] nodeID, itemID in
                self?.onInteraction?(.selectionChanged(nodeID: nodeID, itemID: itemID))
            },
            onRangeRequest: { [weak self] request in
                self?.onCollectionRangeRequest?(request)
            }
        )
        adapter.onLocalSelection = { [weak self] nodeID, itemIDs in
            self?.noteLocalSelection(nodeID: nodeID, itemIDs: itemIDs)
        }
        adapter.onSelectionCleared = { [weak self] nodeID in
            self?.onInteraction?(.selectionCleared(nodeID: nodeID))
        }
        adapter.allowsUserSelectionChange = { [weak self] in self?.allowsUserSelectionChange ?? true }
        adapter.setColumns(columnValues, fallbackTitle: fallbackTitle, tableView: tableView)
        tableView.dataSource = adapter
        tableView.delegate = adapter
        scrollView.documentView = tableView
        // Just under what places a child on its Row's line (999; PX-073-G20): in a narrower column a
        // table scrolls sideways, where it would reach over the column beside it.
        let leastWidth = scrollView.widthAnchor.constraint(greaterThanOrEqualToConstant: 320)
        leastWidth.priority = .init(998)
        leastWidth.isActive = true
        let minHeight = scrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 100)
        minHeight.isActive = true
        adapter.minHeightConstraint = minHeight
        adapter.attachViewportObservation(scrollView: scrollView, tableView: tableView)
        return (scrollView, nil, adapter)
    }

    /// One NSOutlineView per Tree (§8, §22.7). `columns` are reconciled like a Table's with the
    /// first as the outline column and a visible header; without `columns` the Tree keeps one
    /// header-less column. Local disclosure is reported as `.expansionChanged` (§7.6, §22.5), and
    /// the collapsed set survives remounts through `collectionDisclosureMemory`.
    private func makeOutline(for node: Node, store: SemanticStore?) -> (NSView, NSWindow?, AnyObject?) {
        let scrollView = UnfocusedScrollerScrollView(frame: .zero)
        scrollView.hasVerticalScroller = true
        scrollView.borderType = .bezelBorder
        let outlineView = SemanticOutlineView(frame: .zero)
        outlineView.columnAutoresizingStyle = .lastColumnOnlyAutoresizingStyle
        TablePresentation.applyChrome(to: outlineView)
        let columnValues = node.getProperty(.columns)?.asList?.compactMap { $0.asString }

        let modelID = node.modelRef
        let model = modelID.flatMap { store?.getModel($0) }
        let modeToken = node.getProperty(.selectionMode)?.asEnumToken
        let selectionMode = modeToken.flatMap(StandardSelectionMode.init(enumToken:)) ?? .none
        TableCollectionAdapter.applySelectionMode(selectionMode, to: outlineView)
        let rows = modelID == nil ? inlineOutlineRows(from: node.getProperty(.items)) : []
        let adapter = OutlineCollectionAdapter(
            nodeID: node.id,
            rows: rows,
            model: model,
            modelID: modelID,
            selectionMode: selectionMode,
            onSelectionChanged: { [weak self] nodeID, itemID in
                self?.onInteraction?(.selectionChanged(nodeID: nodeID, itemID: itemID))
            },
            onRangeRequest: { [weak self] request in
                self?.onCollectionRangeRequest?(request)
            }
        )
        adapter.onLocalSelection = { [weak self] nodeID, itemIDs in
            self?.noteLocalSelection(nodeID: nodeID, itemIDs: itemIDs)
        }
        adapter.onSelectionCleared = { [weak self] nodeID in
            self?.onInteraction?(.selectionCleared(nodeID: nodeID))
        }
        adapter.allowsUserSelectionChange = { [weak self] in self?.allowsUserSelectionChange ?? true }
        adapter.onExpansionChanged = { [weak self] nodeID, itemID, expanded in
            self?.onInteraction?(.expansionChanged(nodeID: nodeID, itemID: itemID, expanded: expanded))
        }
        adapter.onCollapsedItemsChanged = { [weak self] nodeID, modelID, collapsed in
            self?.noteCollapsedItems(nodeID: nodeID, modelID: modelID, collapsed: collapsed)
        }
        if let memory = collectionDisclosureMemory[node.id], memory.modelID == modelID {
            adapter.seedCollapsedItems(memory.collapsed)
        }
        adapter.setColumns(columnValues, outlineView: outlineView)
        outlineView.dataSource = adapter
        outlineView.delegate = adapter
        scrollView.documentView = outlineView
        scrollView.widthAnchor.constraint(greaterThanOrEqualToConstant: 180).isActive = true
        let minHeight = scrollView.heightAnchor.constraint(greaterThanOrEqualToConstant: 100)
        minHeight.isActive = true
        adapter.minHeightConstraint = minHeight
        adapter.attachViewportObservation(scrollView: scrollView, outlineView: outlineView)
        return (scrollView, nil, adapter)
    }

    private func cells(from value: Value) -> [String] {
        CollectionCells.cells(from: value)
    }

    public func tableRows(for node: Node, store: SemanticStore?) -> [TableCollectionAdapter.TableRow] {
        if let modelID = node.modelRef {
            if let store, let model = store.getModel(modelID) {
                return model.iterCachedItems().map { (_, item) in
                    TableCollectionAdapter.TableRow(
                        itemID: item.itemID,
                        cells: cells(from: item.value)
                    )
                }
            } else {
                return []
            }
        } else {
            guard let values = node.getProperty(.items)?.asList else { return [] }
            return values.map { val in
                TableCollectionAdapter.TableRow(itemID: nil, cells: cells(from: val))
            }
        }
    }

    private func inlineOutlineRows(from value: Value?) -> [String] {
        guard let values = value?.asList else { return [] }
        return values.map { $0.asString ?? ($0 == .null ? "" : $0.description) }
    }

    /// Inline Tree items projected into column cells like Table rows (§8).
    private func inlineOutlineCells(from value: Value?) -> [[String]] {
        (value?.asList ?? []).map(cells(from:))
    }

    func noteCollapsedItems(nodeID: NodeId, modelID: ModelId?, collapsed: Set<ItemId>) {
        if collapsed.isEmpty {
            collectionDisclosureMemory.removeValue(forKey: nodeID)
        } else {
            collectionDisclosureMemory[nodeID] = (modelID, collapsed)
        }
    }

    func tableView(in handle: RenderHandle) -> NSTableView? {
        guard let table = (handle.view as? NSScrollView)?.documentView as? NSTableView,
              !(table is NSOutlineView) else {
            return nil
        }
        return table
    }

    func outlineView(in handle: RenderHandle) -> NSOutlineView? {
        (handle.view as? NSScrollView)?.documentView as? NSOutlineView
    }


    private func textView(in handle: RenderHandle) -> NSTextView? {
        if let textView = handle.view as? NSTextView {
            return textView
        }
        return (handle.view as? NSScrollView)?.documentView as? NSTextView
    }

    /// When canonical `.value` is cleared, reapply remaining `.text` from the updated node.
    private func resolvedEditorValue(
        _ value: Value?,
        handle: RenderHandle,
        store: SemanticStore?
    ) -> Value? {
        if value != nil {
            return value
        }
        guard let node = store?.getNode(handle.nodeID) else {
            return nil
        }
        return Self.displayedEditorText(for: node)
    }

    private func applyValue(_ value: Value?, to handle: RenderHandle) {
        if let progress = handle.view as? NSProgressIndicator {
            progress.doubleValue = numericValue(value) ?? 0
        } else if let button = handle.view as? NSButton, handle.nodeType == .toggle {
            button.state = (value?.asBool ?? false) ? .on : .off
        } else if let field = handle.view as? NSTextField {
            // A cleared property blanks the control, but a `value` of some other type is not a
            // string this control can show: ignore it rather than wiping the rendered text on a
            // type mismatch (§4 inv. 13).
            if let value {
                if let string = value.asString { field.stringValue = string }
            } else {
                field.stringValue = ""
            }
        } else if let textView = textView(in: handle) {
            if let value {
                if let string = value.asString { textView.string = string }
            } else {
                textView.string = ""
            }
        }
    }

    private func numericValue(_ value: Value?) -> Double? {
        if let float = value?.asFloat64 { return float }
        if let signed = value?.asSignedInt { return Double(signed) }
        if let unsigned = value?.asUnsignedInt { return Double(unsigned) }
        return nil
    }

    func defaultLabel(for type: TypeRef) -> String {
        switch type {
        case .button: "Button"
        case .toggle: "Toggle"
        case .list: "List"
        case .table: "Table"
        default: ""
        }
    }

    /// A Row or Column carrying a non-empty `label` is an accessibility group (`AXGroup`) named by
    /// that label, its `accessible_description` the group's help (set by `.accessibleDescription`
    /// on the same view) and its children the group's children (PX-073-G04; §7.4, §22.4, §22.8).
    /// Without a label, or with an empty one, the stack view stays ignored, as an unlabelled
    /// container always was, so assistive technology sees its children directly. Called on every
    /// set and clear of `label`, at build and in place; it never touches focus or the key-view loop.
    private func applyContainerGrouping(label: String?, to handle: RenderHandle) {
        let grouped = label?.isEmpty == false
        handle.view.setAccessibilityElement(grouped)
        // Setting `nil` would leave no role at all, not AppKit's default: restore that default.
        handle.view.setAccessibilityRole(grouped ? .group : Self.ungroupedStackRole)
    }

    /// The role AppKit gives an `NSStackView` nobody configured (`AXUnknown` on macOS 26).
    private static let ungroupedStackRole = NSStackView().accessibilityRole()

    private func applyRole(_ token: EnumToken?, to handle: RenderHandle) {
        handle.roleToken = token
        // A toolbar item keeps the toolbar's bezel whatever its role (PX-016-G02); a quiet
        // Button or Toggle with an icon has no bezel; a labelled group whose role is Importance
        // `emphasized` is a card (PX-073-G15).
        defer {
            refreshButtonFace(of: handle)
            refreshCard(of: handle)
        }
        let textRole = token.flatMap(StandardTextRole.init(enumToken:))
        let actionRole = token.flatMap(StandardActionRole.init(enumToken:))
        // A wrapping Row keeps a caption on the line of what follows it (PX-073-G15).
        if handle.nodeType == .text {
            let wasCaption = WrappingRowView.captionViews.contains(handle.view)
            if textRole == .caption {
                WrappingRowView.captionViews.add(handle.view)
            } else {
                WrappingRowView.captionViews.remove(handle.view)
            }
            if wasCaption != (textRole == .caption) {
                WrappingRowView.contentDidChange(in: handle.view)
            }
        }

        // An Importance on a Text is the emphasis of body text (PX-073-G20; §7.5): a name or a
        // figure among captions. Its digits are all as wide, so that what follows a figure on its
        // line stays where it is.
        let importance = handle.nodeType == .text ? token.flatMap(StandardImportance.init(enumToken:)) : nil
        // A cleared role must restore defaults, otherwise the previous role's styling sticks.
        if textRole != nil || importance != nil || token == nil {
            let style: (font: NSFont, color: NSColor) = switch textRole ?? .body {
            case .body where importance == .emphasized:
                (NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .semibold), .labelColor)
            case .body where importance == .deEmphasized:
                (NSFont.systemFont(ofSize: 13), SemanticPalette.secondaryText)
            case .title:
                (NSFont.systemFont(ofSize: 24, weight: .bold), .labelColor)
            case .heading:
                (NSFont.systemFont(ofSize: 18, weight: .semibold), .labelColor)
            case .body:
                (NSFont.systemFont(ofSize: 13), .labelColor)
            case .caption:
                (NSFont.systemFont(ofSize: 11), SemanticPalette.secondaryText)
            case .code:
                (NSFont.monospacedSystemFont(ofSize: 13, weight: .regular), .labelColor)
            // Small and secondary, like a caption (PX-073-G15): a status line is not content.
            case .status:
                (NSFont.systemFont(ofSize: 11), SemanticPalette.secondaryText)
            case .warning:
                (NSFont.systemFont(ofSize: 13, weight: .semibold), SemanticPalette.warningText)
            case .error:
                (NSFont.systemFont(ofSize: 13, weight: .semibold), SemanticPalette.errorText)
            }
            (handle.view as? NSTextField)?.font = style.font
            (handle.view as? NSTextField)?.textColor = style.color
            textView(in: handle)?.font = style.font
            textView(in: handle)?.textColor = style.color
        }

        guard actionRole != nil || token == nil,
              handle.nodeType == .button || handle.nodeType == .toggle,
              let button = handle.view as? NSButton else {
            return
        }
        // AppKit's own mark of a destructive action (PX-073-G21).
        button.hasDestructiveAction = actionRole == .destructive
        switch actionRole ?? .normal {
        case .normal:
            button.bezelStyle = .rounded
            button.contentTintColor = nil
        case .primary:
            button.bezelStyle = .rounded
            button.contentTintColor = .controlAccentColor
        case .destructive:
            button.bezelStyle = .rounded
            button.contentTintColor = .systemRed
        case .quiet:
            button.bezelStyle = .inline
            button.contentTintColor = nil
        }
        // Return is the primary action's key equivalent, unless a dialog key says otherwise.
        handle.isPrimaryAction = actionRole == .primary
        refreshKeyEquivalent(of: handle)
    }

    private func applyAlignment(to handle: RenderHandle) {
        if let row = handle.view as? WrappingRowView {
            switch handle.layoutMetadata.verticalAlignment {
            case nil, .verticalAlignmentCenter: row.alignment = .center
            case .verticalAlignmentTop: row.alignment = .top
            case .verticalAlignmentBottom: row.alignment = .bottom
            case .verticalAlignmentFill: row.alignment = .fill
            default: break
            }
            // The Row's own horizontal alignment says where its lines' content sits and wins
            // over its container's (PX-073-G15); absent or `fill`, the container's applies.
            switch handle.layoutMetadata.horizontalAlignment {
            case .horizontalAlignmentLeading: row.ownLineAlignment = .leading
            case .horizontalAlignmentCenter: row.ownLineAlignment = .center
            case .horizontalAlignmentTrailing: row.ownLineAlignment = .trailing
            default: row.ownLineAlignment = nil
            }
            return
        }
        // A Text aligns its text within its own frame (PX-073-G15): where a `minimum_size`
        // makes the frame wider than the text, `trailing` and `center` say where the text sits
        // (a column of right-aligned labels). Leading, fill and absent keep the natural edge.
        if handle.nodeType == .text, let field = handle.view as? NSTextField {
            switch handle.layoutMetadata.horizontalAlignment {
            case .horizontalAlignmentTrailing: field.alignment = .right
            case .horizontalAlignmentCenter: field.alignment = .center
            default: field.alignment = .natural
            }
            return
        }
        guard let stack = handle.view as? NSStackView else { return }

        // A cleared alignment restores the platform default; a *known* token maps to its AppKit
        // equivalent; an unrecognized or wrong-family token is ignored rather than coerced into an
        // alignment the server never asked for (§4 inv. 13).
        if stack.orientation == .vertical {
            switch handle.layoutMetadata.horizontalAlignment {
            case nil: stack.alignment = .centerX
            case .horizontalAlignmentLeading: stack.alignment = .leading
            case .horizontalAlignmentCenter: stack.alignment = .centerX
            case .horizontalAlignmentTrailing: stack.alignment = .trailing
            case .horizontalAlignmentFill: stack.alignment = .width
            default: break
            }
        } else if stack.orientation == .horizontal {
            switch handle.layoutMetadata.verticalAlignment {
            case nil: stack.alignment = .centerY
            case .verticalAlignmentTop: stack.alignment = .top
            case .verticalAlignmentCenter: stack.alignment = .centerY
            case .verticalAlignmentBottom: stack.alignment = .bottom
            case .verticalAlignmentFill: stack.alignment = .height
            default: break
            }
        }
    }

    private enum SizeRelation {
        case minimum
        case maximum
        case preferred
    }

    private func replaceSizeConstraints(
        for property: PropertyRef,
        size: Size?,
        relation: SizeRelation,
        handle: RenderHandle
    ) {
        handle.propertyConstraints[property]?.forEach { $0.isActive = false }
        guard let size else {
            handle.propertyConstraints[property] = []
            return
        }

        let constraints: [NSLayoutConstraint]
        switch relation {
        case .minimum:
            constraints = [
                handle.view.widthAnchor.constraint(greaterThanOrEqualToConstant: max(0, size.width)),
                handle.view.heightAnchor.constraint(greaterThanOrEqualToConstant: max(0, size.height)),
            ]
        case .maximum:
            constraints = [
                handle.view.widthAnchor.constraint(lessThanOrEqualToConstant: max(0, size.width)),
                handle.view.heightAnchor.constraint(lessThanOrEqualToConstant: max(0, size.height)),
            ]
        case .preferred:
            constraints = [
                // A length of zero prefers nothing on its axis, as for a Split's pane.
                size.width > 0 ? handle.view.widthAnchor.constraint(equalToConstant: size.width) : nil,
                size.height > 0 ? handle.view.heightAnchor.constraint(equalToConstant: size.height) : nil,
            ].compactMap { $0 }
            constraints.forEach { $0.priority = .defaultHigh }
        }
        // A wrapping Row reads a child's size hints by this tag (PX-070-G04): a Text's cell knows
        // nothing of them, and the view's other width constraints (content size) are not hints.
        constraints.forEach { $0.identifier = Self.sizeHintIdentifier }
        NSLayoutConstraint.activate(constraints)
        handle.propertyConstraints[property] = constraints
    }

    /// A TextInput's least width in content, where no `maximum_size` hint asks for less.
    static let textInputLeastWidth: CGFloat = 180

    /// Identifies the constraints of `minimum_size`, `maximum_size` and `preferred_size`.
    static let sizeHintIdentifier = "srui.size-hint"

    /// A `Scroll`'s clip view: flipped, so its document is placed from the top. AppKit's own
    /// clip view is not, which puts a short document at the bottom of the scroll view and
    /// opens a long one scrolled to its end.
    final class TopAlignedClipView: NSClipView {
        override var isFlipped: Bool { true }
    }

    /// Whether a Row in a vertical container is a `WrappingRowView` (PX-070-G04). Only tests turn
    /// it off, to render the one-line `NSStackView` row a wrapping row must match whenever it fits
    /// on one line. (The PX-068 sideways scroller around that stack is no oracle: its row was at
    /// least as wide as the scroller, and AppKit gave the spare width to an arbitrary child.)
    var wrapsRows = true

    /// Whether `node`, a Row, is rendered as a `WrappingRowView` (PX-070-G04): its parent lays its
    /// children out vertically (a Column, a Surface, a Scroll's content, or an extension node
    /// shown as its fallback column), so the Row takes that container's width and wraps there.
    /// A Row in a Row, a Grid or a Split pane stays a one-line stack.
    static func rowWraps(_ node: Node, store: SemanticStore?) -> Bool {
        guard let parentID = node.parentID, let parent = store?.getNode(parentID) else { return false }
        let type = parent.nodeType
        return type == .column || type == .surface || type == .scroll || !type.isStandard
    }

    /// Identifies a `Scroll` document's width constraints (PX-070-G03).
    static let scrollDocumentWidthIdentifier = "srui.scroll.document-width"

    private static let flexibleHuggingPriority = NSLayoutConstraint.Priority(
        rawValue: NSLayoutConstraint.Priority.defaultLow.rawValue - 1
    )

    /// Hugging for `grow == 0`. AppKit pins a window's current size in the layout engine at
    /// `windowSizeStayPut` (500), so any content hugging above that overrules an interactive
    /// resize and snaps the window back to its fitting size on the next layout pass. Staying
    /// below 500 keeps `grow` a sibling-ordering hint (it still outranks
    /// `flexibleHuggingPriority`) instead of a hard cap on the surface window.
    private static let rigidHuggingPriority = NSLayoutConstraint.Priority(
        rawValue: NSLayoutConstraint.Priority.windowSizeStayPut.rawValue - 1
    )

    /// A standard Split as `NSSplitView` (§22.4; `SplitRendering.swift`). Its pane proportions
    /// live in `splitProportionMemory`, so a remount that rebuilds this view restores them.
    private func makeSplitView(for node: Node) -> SemanticSplitView {
        let split = SemanticSplitView(nodeID: node.id)
        let id = node.id
        split.loadProportions = { [weak self] in self?.splitProportionMemory[id] ?? [:] }
        split.storeProportions = { [weak self] proportions in
            self?.splitProportionMemory[id] = proportions.isEmpty ? nil : proportions
        }
        // A split container takes the space its parent offers unless `grow` says otherwise.
        split.setContentHuggingPriority(Self.flexibleHuggingPriority, for: .horizontal)
        split.setContentHuggingPriority(Self.flexibleHuggingPriority, for: .vertical)
        return split
    }

    /// Mounts `child` as the next pane of the Split rendered by `split` (§10, §22.4).
    ///
    /// The pane takes the child's collapsed state, `grow` and `preferred_size`; later property
    /// commits update them in place through `apply(property:value:to:store:)`.
    func attachSplitPane(_ child: RenderHandle, node: Node, to split: SemanticSplitView) {
        // A Row/Column pane fills its pane: its stack hugs below the pane's fill priority.
        if let stack = child.view as? NSStackView {
            stack.setHuggingPriority(Self.flexibleHuggingPriority, for: .horizontal)
            stack.setHuggingPriority(Self.flexibleHuggingPriority, for: .vertical)
        }
        let pane = split.addPane(content: child.view, nodeID: child.nodeID)
        // A Scroll pane scrolls sideways rather than outgrowing its pane (PX-070-G03).
        if child.nodeType == .scroll {
            pane.letScrollContentScrollSideways()
        }
        pane.preferredSize = child.layoutMetadata.preferredSize
        pane.minimumSize = child.layoutMetadata.minimumSize
        pane.growWeight = numericValue(node.getProperty(.grow))
        if child.view.isHidden {
            split.setPane(pane, collapsed: true)
        }
    }

    /// Drops remembered pane proportions of Splits that are no longer mounted.
    func pruneSplitProportionMemory(keeping present: Set<NodeId>) {
        splitProportionMemory = splitProportionMemory.filter { present.contains($0.key) }
    }

    private func makeTerminalView(for node: Node) -> TerminalView {
        let view = TerminalView(nodeID: node.id)
        view.setContentHuggingPriority(Self.flexibleHuggingPriority, for: .horizontal)
        view.setContentHuggingPriority(Self.flexibleHuggingPriority, for: .vertical)
        view.heightAnchor.constraint(greaterThanOrEqualToConstant: 160).isActive = true
        view.onInput = { [weak self] data in
            self?.onTerminalInput?(node.id, data)
        }
        view.onResize = { [weak self] cols, rows, width, height in
            Task { @MainActor in
                await self?.terminalSession.resize(streamID: node.id, columns: Int(cols), rows: Int(rows))
            }
            self?.onTerminalResize?(node.id, cols, rows, width, height)
        }
        let session = terminalSession
        let streamID = node.id
        view.onAcknowledgeRedraw = {
            Task { @MainActor in
                await session.acknowledgeRedraw(streamID: streamID)
            }
        }
        view.snapshotSubscriptionTask = Task { @MainActor [weak view] in
            if let current = await session.snapshot(for: streamID) {
                view?.apply(current)
            }
            for await snapshot in await session.snapshots(for: streamID) {
                guard let view else { break }
                view.apply(snapshot)
            }
        }
        return view
    }

    /// The gap between a container's children: its `spacing_role` on the scale of
    /// `SemanticSpacing`, or without one the container's default (a Surface's and a Dialog's
    /// window default, `normal` for every other container). The same after a clear as after a
    /// mount of a node that never had the property.
    func applyContainerSpacing(to handle: RenderHandle) {
        let isWindowContent = handle.nodeType == .surface || handle.nodeType == .dialog
        let spacing = SemanticSpacing.points(for: handle.spacingRoleToken)
            ?? (isWindowContent ? SemanticSpacing.windowDefaultSpacing : SemanticSpacing.normal)
        if let stack = handle.view as? NSStackView {
            stack.spacing = spacing
        } else if let row = handle.view as? WrappingRowView {
            row.spacing = spacing
        } else if let grid = handle.view as? NSGridView {
            grid.rowSpacing = spacing
            grid.columnSpacing = spacing
        } else if let document = scrollDocumentStack(of: handle) {
            document.spacing = spacing
        }
    }

    /// The inset of a container's content: its `padding_role` on the scale of `SemanticSpacing`,
    /// or without one the container's default (a Surface's and a Dialog's window default,
    /// `normal` for a card, none for every other container).
    func applyContainerPadding(to handle: RenderHandle) {
        let isWindowContent = handle.nodeType == .surface || handle.nodeType == .dialog
        let fallback = isWindowContent ? SemanticSpacing.windowDefaultPadding
            : isCard(handle) ? SemanticSpacing.normal : SemanticSpacing.none
        let padding = SemanticSpacing.points(for: handle.paddingRoleToken) ?? fallback
        let insets = NSEdgeInsets(top: padding, left: padding, bottom: padding, right: padding)
        if let row = handle.view as? WrappingRowView {
            row.edgeInsets = insets
        } else if let stack = handle.view as? NSStackView {
            stack.edgeInsets = insets
        } else if let document = scrollDocumentStack(of: handle) {
            document.edgeInsets = insets
            // A container in a Scroll takes the visible width less the inset.
            for fill in handle.scrollFillConstraints {
                fill.constant = -2 * padding
            }
        }
    }

    /// The stack a standard Scroll's children are arranged in.
    func scrollDocumentStack(of handle: RenderHandle) -> NSStackView? {
        guard handle.nodeType == .scroll else { return nil }
        return (handle.view as? NSScrollView)?.documentView as? NSStackView
    }
}
