// ToolbarRendering.swift
// RendererAppKit
//
// Native mapping of the standard Toolbar container (PX-016-G02).
// Implements: §7.2 (the primary command strip), §22.4 (`NSToolbar` in the unified title bar),
// §7.6 (an item sends what the same control sends in content: ACTIVATE, VALUE_CHANGED,
// SELECTION_CHANGED, TEXT_EDIT), §22.5 (overflow and focus are local), §22.8 (each item's native
// role, label and state) and §23 (a label, icon, value, choice list, enabled state or visibility
// changes the existing item; the toolbar is not rebuilt for it).
//
// A Toolbar is a child of the window-owning Surface, one per window. Its children are its items,
// in order. Each is the control the same node is in content, hosted by an `NSToolbarItem`:
//
// - Button: a toolbar-bezel push button; with an `icon`, the icon in place of the title;
// - Toggle: a push-on/push-off toolbar button that stays pressed while its `value` is true;
// - ChoiceGroup: a segmented control (`SemanticChoiceGroupView`);
// - Select: a pop-up button (`SemanticSelectButton`);
// - TextInput with the search role: an `NSSearchToolbarItem` whose search field is the node's
//   editor, so it sends TEXT_EDIT as in content and its `shortcut` focuses it;
// - Spacer: AppKit's flexible space.
//
// An item's `label` is its `NSToolbarItem.label`, tooltip, accessibility label and the title of
// its entry in AppKit's overflow menu, where a Button and a Toggle are a menu command and a
// check item and a ChoiceGroup and a Select are submenus of their choices. The user cannot
// customize the toolbar. An item whose `visibility` is `hidden` or `collapsed` is taken out of the
// toolbar and put back in its place. While the session is stale every item is not enabled,
// the search field included (`ControlFactory.holdsActionWhileStale(_:)`).
//
// RendererAppKit is the only AppKit-touching client layer; placement rules are platform-neutral
// data in SemanticModel/Shell.swift.
import AppKit
import SemanticModel

/// Owns the `NSToolbar` of one Toolbar node and its items. Kept by the node's `RenderHandle`
/// (`modelAdapter`).
@MainActor
public final class ToolbarController: NSObject, NSToolbarDelegate {
    public let nodeID: NodeId
    public let toolbar: NSToolbar

    struct Entry {
        let nodeID: NodeId
        let identifier: NSToolbarItem.Identifier
        /// `nil` for a Spacer: AppKit provides the flexible space itself.
        let item: NSToolbarItem?
        /// The item's entry in the overflow menu, kept alive with the item.
        let overflow: ToolbarOverflowItem?
        var shown: Bool
    }

    /// The Toolbar's items in document order, shown or not. At most one entry per child node.
    private(set) var entries: [Entry] = []

    init(nodeID: NodeId) {
        self.nodeID = nodeID
        // Toolbars that share an identifier are kept in step by AppKit, item for item. Two
        // sessions can publish the same node id, and a remount builds a second toolbar for one,
        // so each controller's toolbar has an identifier of its own.
        self.toolbar = NSToolbar(identifier: "srui.toolbar.\(nodeID).\(UUID().uuidString)")
        super.init()
        toolbar.delegate = self
        toolbar.allowsUserCustomization = false
        toolbar.autosavesConfiguration = false
        toolbar.displayMode = .iconOnly
    }

    /// The identifier of the native item of the toolbar item node `nodeID`.
    public static func itemIdentifier(for nodeID: NodeId) -> NSToolbarItem.Identifier {
        NSToolbarItem.Identifier("srui.toolbar.item.\(nodeID)")
    }

    /// The node ids of the items the toolbar shows now, in order.
    public var shownNodeIDs: [NodeId] {
        entries.filter(\.shown).map(\.nodeID)
    }

    func append(nodeID: NodeId, item: NSToolbarItem?, overflow: ToolbarOverflowItem?, shown: Bool) {
        guard !entries.contains(where: { $0.nodeID == nodeID }) else { return }
        let identifier = item?.itemIdentifier ?? .flexibleSpace
        entries.append(Entry(nodeID: nodeID, identifier: identifier, item: item, overflow: overflow, shown: shown))
        if shown {
            toolbar.insertItem(withItemIdentifier: identifier, at: shownNodeIDs.count - 1)
        }
    }

    /// Takes an item out of the toolbar, or puts it back at its place in document order.
    func setShown(_ shown: Bool, for nodeID: NodeId) {
        guard let index = entries.firstIndex(where: { $0.nodeID == nodeID }),
              entries[index].shown != shown else { return }
        let position = entries[..<index].filter(\.shown).count
        entries[index].shown = shown
        if shown {
            toolbar.insertItem(withItemIdentifier: entries[index].identifier, at: position)
        } else if position < toolbar.items.count {
            toolbar.removeItem(at: position)
        }
    }

    public func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        entries.filter(\.shown).map(\.identifier)
    }

    public func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        entries.map(\.identifier)
    }

    public func toolbar(
        _ toolbar: NSToolbar,
        itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
        willBeInsertedIntoToolbar flag: Bool
    ) -> NSToolbarItem? {
        entries.first { $0.identifier == itemIdentifier }?.item
    }
}

/// The native item hosting a toolbar item node's control. AppKit asks for its
/// `menuFormRepresentation` when it builds the overflow menu, so the entry is brought in step
/// with the control right then: a Toggle's mark follows clicks the renderer was never told of.
@MainActor
final class HostedToolbarItem: NSToolbarItem {
    var overflow: ToolbarOverflowItem?

    override var menuFormRepresentation: NSMenuItem? {
        get {
            overflow?.refresh()
            return super.menuFormRepresentation
        }
        set { super.menuFormRepresentation = newValue }
    }
}

/// A toolbar item's entry in AppKit's overflow menu (its `menuFormRepresentation`), titled by the
/// node's `label`. Choosing it does what using the item's control does, through that control.
@MainActor
final class ToolbarOverflowItem: NSObject, NSMenuItemValidation, NSMenuDelegate {
    let menuItem: NSMenuItem
    private weak var handle: RenderHandle?

    init(handle: RenderHandle) {
        self.handle = handle
        menuItem = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        super.init()
        if handle.view is SemanticChoiceGroupView || handle.view is SemanticSelectButton {
            let choices = NSMenu(title: "")
            choices.autoenablesItems = false
            choices.delegate = self
            menuItem.submenu = choices
        } else {
            menuItem.target = self
            menuItem.action = #selector(performControlAction(_:))
        }
    }

    /// A Button's or Toggle's entry: the click its control would take.
    @objc func performControlAction(_ sender: Any?) {
        guard let handle, let button = handle.view as? NSButton, button.isEnabled,
              let action = button.action else { return }
        if handle.nodeType == .toggle {
            button.state = button.state == .on ? .off : .on
        }
        button.sendAction(action, to: button.target)
    }

    /// Shows the control's state on the entry: its title, a Toggle's mark, and whether it is
    /// enabled.
    func refresh() {
        guard let handle else { return }
        menuItem.title = handle.accessibilityMetadata.label ?? ""
        if let button = handle.view as? NSButton {
            menuItem.state = handle.nodeType == .toggle ? button.state : .off
            menuItem.isEnabled = button.isEnabled
        }
    }

    /// A menu that validates its items asks here: the entry is enabled while the control is.
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        refresh()
        return (handle?.view as? NSButton)?.isEnabled ?? false
    }

    /// A ChoiceGroup's or Select's entry: its choices, read when the submenu opens.
    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        let choices: [Choice]
        let selected: ItemId?
        let enabled: Bool
        if let group = handle?.view as? SemanticChoiceGroupView {
            (choices, selected, enabled) = (group.choices, group.selectedID, group.isEnabled)
        } else if let select = handle?.view as? SemanticSelectButton {
            (choices, selected, enabled) = (select.choices, select.selectedID, select.isEnabled)
        } else {
            return
        }
        for (index, choice) in choices.enumerated() {
            let item = NSMenuItem(title: choice.title, action: #selector(choose(_:)), keyEquivalent: "")
            item.target = self
            item.tag = index
            item.state = choice.itemID == selected ? .on : .off
            item.isEnabled = enabled
            menu.addItem(item)
        }
    }

    @objc func choose(_ sender: NSMenuItem) {
        if let group = handle?.view as? SemanticChoiceGroupView {
            group.userChose(index: sender.tag)
        } else if let select = handle?.view as? SemanticSelectButton {
            select.userChose(index: sender.tag)
        }
    }
}

extension ControlFactory {
    /// Whether `handle` shows as not enabled while the session is stale: the action controls of
    /// `holdsActionWhileStale(_:)` wherever they stand, and every item of a Toolbar, its search
    /// field included (PX-016-G02: a toolbar that looks live would take input a stale session
    /// cannot carry).
    func holdsActionWhileStale(_ handle: RenderHandle) -> Bool {
        Self.holdsActionWhileStale(handle.nodeType) || handle.shellPlacement == .toolbarItem
    }

    func makeToolbarHandle(for node: Node, store: SemanticStore?) -> RenderHandle {
        let controller = ToolbarController(nodeID: node.id)
        let handle = RenderHandle(
            nodeID: node.id,
            nodeType: node.nodeType,
            view: Self.makeShellPlaceholderView(),
            parentID: node.parentID,
            childIDs: node.orderedChildren,
            modelAdapter: controller
        )
        handle.shellPlacement = .toolbar
        apply(node: node, to: handle, store: store)
        return handle
    }

    /// The controller of a Toolbar handle.
    func toolbarController(of handle: RenderHandle) -> ToolbarController? {
        handle.modelAdapter as? ToolbarController
    }

    /// Applies a property to the Toolbar node itself. `true` when `handle` is one.
    func applyToolbarProperty(_ property: PropertyRef, value: Value?, to handle: RenderHandle) -> Bool {
        guard handle.shellPlacement == .toolbar else { return false }
        switch property {
        case .label:
            handle.accessibilityMetadata.label = value?.asString
        case .visibility:
            let token = value?.asEnumToken
            handle.isSemanticallyHidden = token == .visibilityHidden || token == .visibilityCollapsed
            toolbarController(of: handle)?.toolbar.isVisible = !handle.isSemanticallyHidden
        default:
            break
        }
        return true
    }

    /// Shows `toolbarHandle`'s toolbar in the unified title bar of `surface`'s window.
    func attachToolbar(_ toolbarHandle: RenderHandle, to surface: RenderHandle) {
        guard let controller = toolbarController(of: toolbarHandle), let window = surface.window else {
            // The stores place a Toolbar only under the window-owning Surface (§4 inv. 13).
            RendererDiagnostics.log("toolbar node=\(toolbarHandle.nodeID) not shown: its parent owns no window")
            return
        }
        guard window.toolbar == nil else {
            RendererDiagnostics.log("toolbar node=\(toolbarHandle.nodeID) not shown: its window already has one")
            return
        }
        window.toolbarStyle = .unified
        window.toolbar = controller.toolbar
        controller.toolbar.isVisible = !toolbarHandle.isSemanticallyHidden
    }

    /// Hosts `child`'s control in an item of `toolbarHandle`'s toolbar, after the items already
    /// there.
    func attachToolbarItem(_ child: RenderHandle, to toolbarHandle: RenderHandle) {
        guard let controller = toolbarController(of: toolbarHandle) else { return }
        guard child.shellPlacement == .toolbarItem else {
            // The stores admit only the item types (§4 inv. 13): anything else is not shown.
            RendererDiagnostics.log("node=\(child.nodeID) is not a toolbar item; not shown in toolbar \(toolbarHandle.nodeID)")
            return
        }
        child.toolbarController = controller
        var item: NSToolbarItem?
        var overflow: ToolbarOverflowItem?
        let identifier = ToolbarController.itemIdentifier(for: child.nodeID)
        if child.nodeType == .spacer {
            item = nil
        } else if let field = child.view as? NSSearchField {
            let search = NSSearchToolbarItem(itemIdentifier: identifier)
            search.searchField = field
            item = search
        } else {
            let hosted = HostedToolbarItem(itemIdentifier: identifier)
            hosted.view = child.view
            let entry = ToolbarOverflowItem(handle: child)
            hosted.menuFormRepresentation = entry.menuItem
            hosted.overflow = entry
            overflow = entry
            item = hosted
        }
        // Each item shows the enabled state its node holds; AppKit validates none of them.
        item?.autovalidates = false
        child.toolbarItem = item
        controller.append(
            nodeID: child.nodeID,
            item: item,
            overflow: overflow,
            shown: !child.isSemanticallyHidden
        )
        // Once more now that the native item exists: an `NSSearchToolbarItem` gives the field it
        // adopts its own enabled state. This also brings the item's label and tooltip in step.
        applyEnabledState(to: child)
    }

    /// Brings a toolbar item's native item in step with its node after a property changed: its
    /// label, tooltip, enabled state and whether the toolbar shows it.
    func refreshToolbarItem(of handle: RenderHandle) {
        guard handle.shellPlacement == .toolbarItem else { return }
        handle.toolbarController?.setShown(!handle.isSemanticallyHidden, for: handle.nodeID)
        guard let item = handle.toolbarItem else { return }
        let label = handle.accessibilityMetadata.label ?? ""
        item.label = label
        item.paletteLabel = label
        item.toolTip = handle.view.toolTip
        (item as? HostedToolbarItem)?.overflow?.refresh()
        if let control = handle.view as? NSControl {
            item.isEnabled = control.isEnabled
        } else if let group = handle.view as? SemanticChoiceGroupView {
            item.isEnabled = group.isEnabled
        }
    }
}
