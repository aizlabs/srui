// DialogRendering.swift
// RendererAppKit
//
// Native mapping of the standard Dialog container (PX-016-G03).
// Implements: §7.2 (a transient surface), §22.4 (panel/sheet/window: a sheet on the window of the
// tree the Dialog belongs to), §22.5 (keyboard focus is local: it enters the sheet when it is
// presented and the window keeps its first responder for when the sheet ends), §7.7 (the dialog
// keys `return` and `escape` are the native default and cancel key equivalents of the Buttons
// that carry them, so they send the same ACTIVATE as a click) and §23 (presenting and dismissing
// through `visibility` rebuilds nothing).
//
// A Dialog is presented while its node exists and its `visibility` is absent or `visible`
// (`SemanticModel/Dialog.swift`). It emits no event and has no close control of its own: the
// server dismisses it by collapsing or removing it.
//
// Escape (PX-073-G15; §7.7, §22.5): a sheet must not trap the keyboard. In a sheet in which no
// Button holds the `escape` dialog key, Escape activates the sheet's default Button, the one
// that holds the `return` dialog key, exactly as a click does: the same ACTIVATE through the
// Button's own target and action, only while the Button is enabled. A sheet that has an
// `escape` Button is unchanged (that Button takes the key, or nobody does while it is not
// enabled), and so is a sheet without a `return` Button (nothing happens; a Button that is
// only the primary action does not hold the dialog key). A server whose default Button is NOT
// a dismissal (a "Delete", a "Send") must therefore publish a cancel Button holding `escape`;
// without one, Escape confirms.
//
// RendererAppKit is the only AppKit-touching client layer.
import AppKit
import SemanticModel

/// Owns the sheet window of one Dialog node. Kept by the node's `RenderHandle` (`modelAdapter`).
@MainActor
public final class DialogSheetController: NSObject {
    public let nodeID: NodeId
    /// The sheet window. Its content is the Dialog node's view.
    public let sheet: NSWindow
    /// The window the sheet is attached to, while presented.
    public private(set) weak var parentWindow: NSWindow?

    init(nodeID: NodeId, content: NSStackView, keyEquivalentHandler: (@MainActor (NSEvent, NSWindow) -> Bool)?) {
        self.nodeID = nodeID
        let frame = NSRect(x: 0, y: 0, width: 420, height: 120)
        let sheet = NSWindow(contentRect: frame, styleMask: [.titled], backing: .buffered, defer: true)
        // RenderHandle keeps the controller, which keeps the window; AppKit must not release it.
        sheet.isReleasedWhenClosed = false
        // Tab order follows the dialog's content, as in a Surface window (§22.5).
        sheet.autorecalculatesKeyViewLoop = true
        // Shortcuts of nodes inside the dialog route through the same `ShortcutRouter`.
        let contentView = SurfaceContentView(frame: frame)
        contentView.keyEquivalentHandler = keyEquivalentHandler
        sheet.contentView = contentView
        content.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(content)
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
            content.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
            content.topAnchor.constraint(equalTo: contentView.topAnchor),
            content.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            // A sheet narrower than this reads as a fragment of one; wider content widens it.
            contentView.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.minimumWidth),
        ])
        self.sheet = sheet
        super.init()
        contentView.unhandledKeyEquivalent = { [weak self] event in
            self?.activateDefaultButtonForEscape(event) ?? false
        }
    }

    /// The Buttons that hold the `return` dialog key (`ControlFactory.refreshKeyEquivalent`):
    /// a primary action's Return key equivalent is not the dialog key.
    static let returnKeyButtons = NSHashTable<NSButton>.weakObjects()

    /// Escape, when no Button of the sheet holds it: the action of the sheet's default Button
    /// (see the file header). `false` when the event is not a bare Escape, a Button holds
    /// `escape`, or no enabled Button holds `return`. The action is sent directly, as the
    /// `ShortcutRouter` sends a dialog key's: `performClick` would pump AppKit events.
    func activateDefaultButtonForEscape(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown, event.keyCode == 53,
              event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty,
              let content = sheet.contentView else { return false }
        var holdsEscape = false
        var defaultButton: NSButton?
        var pending: [NSView] = [content]
        while let view = pending.popLast() {
            if let button = view as? NSButton, !button.isHiddenOrHasHiddenAncestor,
               button.keyEquivalentModifierMask.intersection([.command, .control, .option, .shift]).isEmpty {
                if button.keyEquivalent == "\u{1b}" { holdsEscape = true }
                if defaultButton == nil, Self.returnKeyButtons.contains(button) { defaultButton = button }
            }
            // Reversed, so the first Button in document order is the first found.
            pending.append(contentsOf: view.subviews.reversed())
        }
        guard !holdsEscape, let defaultButton, defaultButton.isEnabled,
              let action = defaultButton.action else { return false }
        return defaultButton.sendAction(action, to: defaultButton.target)
    }

    /// The least width of a dialog's sheet, in points.
    static let minimumWidth: CGFloat = 360

    /// Whether the sheet is attached to a window.
    public var isPresented: Bool { parentWindow != nil }

    /// Sizes the sheet to its content. A presented sheet stays centered on its window, where
    /// AppKit put it (PX-073-G11: a structural commit inside a presented Dialog changes its
    /// content in place, without presenting it again).
    func fitToContent() {
        guard let content = sheet.contentView else { return }
        content.layoutSubtreeIfNeeded()
        let fitting = content.fittingSize
        guard fitting.width > 0, fitting.height > 0 else { return }
        guard let parentWindow else {
            sheet.setContentSize(fitting)
            return
        }
        let old = sheet.frame
        var frame = sheet.frameRect(forContentRect: NSRect(origin: .zero, size: fitting))
        guard abs(frame.width - old.width) > 0.5 || abs(frame.height - old.height) > 0.5 else { return }
        frame.origin = NSPoint(
            x: (parentWindow.frame.midX - frame.width / 2).rounded(),
            y: (parentWindow.frame.midY - frame.height / 2).rounded()
        )
        sheet.setFrame(frame, display: true)
    }

    /// Presents the sheet on `window`, sized to its content.
    func present(on window: NSWindow, presentation: SurfacePresentation) {
        guard parentWindow == nil else { return }
        fitToContent()
        switch presentation {
        case .onScreen:
            sheet.alphaValue = 1
            sheet.ignoresMouseEvents = false
        case .concealed:
            // A host that presents no UI gets a real, attached, but invisible sheet, as its
            // Surface windows are (`SurfacePresentation`).
            sheet.alphaValue = 0
            sheet.ignoresMouseEvents = true
        }
        parentWindow = window
        // AppKit moves keyboard focus into the sheet (its first key view) and leaves `window`'s
        // own first responder alone, so focus is back where it was when the sheet ends (§22.5).
        window.beginSheet(sheet) { _ in }
    }

    /// Ends the sheet. The window it was attached to keeps the first responder it had.
    func dismiss() {
        guard let window = parentWindow else { return }
        parentWindow = nil
        window.endSheet(sheet)
        sheet.orderOut(nil)
    }

}

extension ControlFactory {
    /// Builds a Dialog: a content stack laid out like a Surface's, inside a sheet window that
    /// `LayoutRenderer.reconcileDialogs` presents and dismisses.
    func makeDialog(for node: Node) -> (NSView, DialogSheetController) {
        let content = NSStackView()
        content.orientation = .vertical
        content.alignment = .leading
        content.distribution = .fill
        content.spacing = SemanticSpacing.windowDefaultSpacing
        let padding = SemanticSpacing.windowDefaultPadding
        content.edgeInsets = NSEdgeInsets(top: padding, left: padding, bottom: padding, right: padding)
        let controller = DialogSheetController(
            nodeID: node.id,
            content: content,
            keyEquivalentHandler: { [weak self] event, window in
                self?.shortcutKeyEquivalentHandler?(event, window) ?? false
            }
        )
        return (content, controller)
    }

    /// The sheet controller of a Dialog handle.
    func dialogController(of handle: RenderHandle) -> DialogSheetController? {
        handle.modelAdapter as? DialogSheetController
    }

    /// The native key equivalent of a Button: its dialog key (`return`, `escape`), else Return
    /// for the primary action role, else none. Both `shortcut` and `role` write it, so neither
    /// clears what the other set.
    func refreshKeyEquivalent(of handle: RenderHandle) {
        guard handle.nodeType == .button, let button = handle.view as? NSButton else { return }
        // The sheet's default Button, which Escape activates when no Button holds `escape`.
        if handle.dialogKey == .return {
            DialogSheetController.returnKeyButtons.add(button)
        } else {
            DialogSheetController.returnKeyButtons.remove(button)
        }
        switch handle.dialogKey {
        case .return?: button.keyEquivalent = "\r"
        case .escape?: button.keyEquivalent = "\u{1b}"
        default: button.keyEquivalent = handle.isPrimaryAction ? "\r" : ""
        }
        button.keyEquivalentModifierMask = []
    }
}

extension LayoutRenderer {
    /// Presents every Dialog whose node is presented and whose window is on screen, and dismisses
    /// every other one (§22.4). Called after each mount, after the windows are shown, and after a
    /// commit changes a Dialog's `visibility` or creates a Dialog in place (PX-073-G11); it
    /// rebuilds nothing.
    func reconcileDialogs(in store: SemanticStore) {
        let presentation = SurfacePresentation.forHostApplication()
        // Dismiss first, so a commit that swaps two dialogs frees the window for the new one.
        var wanted: [(DialogSheetController, NSWindow)] = []
        for handle in registry.allHandles where handle.nodeType == .dialog {
            guard let controller = controlFactory.dialogController(of: handle) else { continue }
            let window = hostWindow(of: handle)
            let presented = store.getNode(handle.nodeID).map {
                dialogIsPresented(visibility: $0.getProperty(.visibility))
            } ?? false
            if presented, let window, window.isVisible {
                wanted.append((controller, window))
            } else {
                controller.dismiss()
            }
        }
        for (controller, window) in wanted where !controller.isPresented {
            // The stores admit one presented Dialog per window. A second one here signals a
            // replica bypass: it is not stacked on the first (§4 inv. 13).
            guard window.attachedSheet == nil else {
                RendererDiagnostics.log(
                    "dialog node=\(controller.nodeID) not presented: its window already shows a sheet"
                )
                continue
            }
            controller.present(on: window, presentation: presentation)
        }
    }

    /// The window a Dialog belongs to: that of the root Surface of its tree.
    func hostWindow(of handle: RenderHandle) -> NSWindow? {
        // The root's window: a nested Surface is laid out inside the enclosing window.
        var root: RenderHandle?
        var parentID = handle.parentID
        while let id = parentID, let parent = registry.handle(for: id) {
            root = parent
            parentID = parent.parentID
        }
        return root?.window
    }

    /// Ends every presented sheet. A remount calls this before it closes the windows.
    func dismissDialogs(of handles: [RenderHandle]) {
        for handle in handles where handle.nodeType == .dialog {
            controlFactory.dialogController(of: handle)?.dismiss()
        }
    }
}
