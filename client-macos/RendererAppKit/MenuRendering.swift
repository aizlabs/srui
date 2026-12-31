// MenuRendering.swift
// RendererAppKit
//
// Native mapping of the standard Menu container (PX-016-G02).
// Implements: §7.2 (a command collection), §22.4 (`NSMenu`), §7.6/§7.7 (a command sends the same
// ACTIVATE and a check item the same VALUE_CHANGED as the content Button and Toggle, through the
// same `ActionTrampoline`), §22.5 (menu tracking and key equivalents are local), §22.8 (native
// menu-item role, title, mark and enabled state) and §23 (a title, check mark, enabled state,
// visibility or shortcut changes the existing `NSMenuItem`; no menu is rebuilt for it).
//
// A Menu's parent places it (`SemanticModel/Shell.swift`):
//
// - under a Surface that has no parent it is a menu-bar menu of that Surface's window. The
//   `ServerMenuBar` merges a window's menus into the application's main menu, after the client's
//   own Edit menu, only while that window (or a sheet on it) is the key window, and takes them
//   out when it resigns key or closes;
// - under a Menu it is a submenu;
// - under a List, Table or Tree it is that collection's context menu: right-click, Control-click,
//   the keyboard's context-menu key and VoiceOver's show-menu action all open the `NSMenu` set
//   as the native view's `menu`. A right-click on a row outside the selection selects that row
//   first, through the collection's ordinary selection path, so the commands act on the row the
//   user pointed at.
//
// Items are `NSMenuItem`s: a Button is a command, a Toggle a check item (the user's choice is
// shown at once, then reported; the server enforces any one-of-many rule itself), a Separator a
// separator, a Menu a submenu. An item's `shortcut` is its key equivalent. A menu-bar item's key
// equivalent is fired by AppKit's main menu and is deliberately not bound in the
// `ShortcutRouter`, so one key press reaches one path; a context-menu item is in no main menu, so
// the router fires it while its window is key. A menu item draws no `icon`.
//
// A structural commit is applied in place (PX-073-G11, `ShellStructureRendering.swift`): a created
// Menu or item is mounted where its placement says, a deleted one leaves its menu, its
// collection or the menu bar, and items that change place are the same `NSMenuItem`s in a new
// order. No window, content view or other menu is touched.
//
// RendererAppKit is the only AppKit-touching client layer; placement rules are platform-neutral
// data in SemanticModel/Shell.swift.
import AppKit
import SemanticModel

/// Identifiers the application's own menus carry so the renderer can find them.
public enum SRUIMenuBar {
    /// The client's Edit menu item in the main menu. Server menus follow it.
    public static let editMenuIdentifier = NSUserInterfaceItemIdentifier("srui.menu.edit")
}

/// Merges the server-published menus of the key Surface window into the application's main menu
/// (PX-016-G02).
///
/// One instance serves every renderer of the process (`shared`), because there is one menu bar:
/// each `LayoutRenderer` registers its windows' menus, and the menus of exactly one window, the
/// one that is key or has a key sheet, are in the main menu at a time.
@MainActor
public final class ServerMenuBar: NSObject {
    public static let shared = ServerMenuBar()

    /// The menu the server menus are merged into. A seam: a test host has no main menu.
    public var mainMenu: @MainActor () -> NSMenu? = { NSApp.mainMenu }
    /// Replaces how the key window is found. A seam: a test host's windows are never key. `nil`
    /// (the default) follows AppKit's key-window notifications.
    public var keyWindow: (@MainActor () -> NSWindow?)?
    /// The window AppKit last said became key and has not said resigned. `NSApp.keyWindow` alone
    /// is not enough: while the application is being activated a window becomes key before the
    /// application reports any key window.
    private weak var notifiedKeyWindow: NSWindow?

    private struct Entry {
        weak var window: NSWindow?
        var items: [NSMenuItem]
    }

    /// Registered windows and their menu-bar items, in order. One entry per open Surface window
    /// that has a menu; removed when the window's renderer unmounts it or the window is gone.
    private var entries: [ObjectIdentifier: Entry] = [:]
    /// The server items currently in the main menu, in order.
    public private(set) var installedItems: [NSMenuItem] = []
    /// The window whose menus are installed.
    public private(set) weak var owner: NSWindow?

    public override init() {
        super.init()
        let center = NotificationCenter.default
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            center.addObserver(self, selector: #selector(keyWindowChanged(_:)), name: name, object: nil)
        }
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    @objc private func keyWindowChanged(_ notification: Notification) {
        let window = notification.object as? NSWindow
        if notification.name == NSWindow.didBecomeKeyNotification {
            notifiedKeyWindow = window
        } else if notifiedKeyWindow === window {
            notifiedKeyWindow = nil
        }
        reconcile()
    }

    /// The key window now: the seam's answer when one is set, else the window AppKit last
    /// reported as key, else the application's own answer.
    private func currentKeyWindow() -> NSWindow? {
        if let keyWindow {
            return keyWindow()
        }
        return notifiedKeyWindow ?? NSApp.keyWindow.flatMap { $0.isKeyWindow ? $0 : nil }
    }

    /// Registers `items` as `window`'s menu-bar menus, replacing any it had; none removes it.
    public func setMenus(_ items: [NSMenuItem], for window: NSWindow) {
        if items.isEmpty {
            entries.removeValue(forKey: ObjectIdentifier(window))
        } else {
            entries[ObjectIdentifier(window)] = Entry(window: window, items: items)
        }
        reconcile()
    }

    /// Forgets `window`'s menus and takes them out of the main menu if they are in it.
    public func removeMenus(for window: NSWindow) {
        setMenus([], for: window)
    }

    /// The menu-bar items registered for `window`.
    public func menus(for window: NSWindow) -> [NSMenuItem] {
        entries[ObjectIdentifier(window)]?.items ?? []
    }

    /// Makes the main menu hold exactly the menus of the window that owns the menu bar now.
    public func reconcile() {
        entries = entries.filter { $0.value.window != nil }
        let owner = owningWindow()
        let wanted = owner.flatMap { entries[ObjectIdentifier($0)]?.items } ?? []
        guard let main = mainMenu() else {
            installedItems = []
            self.owner = nil
            return
        }
        let unchanged = wanted.count == installedItems.count
            && zip(wanted, installedItems).allSatisfy { $0 === $1 }
            && installedItems.allSatisfy { $0.menu === main }
        if !unchanged {
            for item in installedItems where item.menu === main {
                main.removeItem(item)
            }
            var index = Self.insertionIndex(in: main)
            for item in wanted {
                item.menu?.removeItem(item)
                main.insertItem(item, at: index)
                index += 1
            }
            installedItems = wanted
            RendererDiagnostics.log(
                "menu bar: \(wanted.count) server menus installed [\(wanted.map(\.title).joined(separator: ", "))]"
            )
        }
        self.owner = wanted.isEmpty ? nil : owner
    }

    /// The registered window that is key, or that the key sheet is attached to.
    private func owningWindow() -> NSWindow? {
        var window = currentKeyWindow()
        while let current = window {
            if entries[ObjectIdentifier(current)] != nil {
                return current
            }
            window = current.sheetParent
        }
        return nil
    }

    /// Where server menus go: right after the client's Edit menu, or at the end without one.
    static func insertionIndex(in main: NSMenu) -> Int {
        if let edit = main.items.firstIndex(where: { $0.identifier == SRUIMenuBar.editMenuIdentifier }) {
            return edit + 1
        }
        return main.numberOfItems
    }
}

/// Delegate of a collection's context `NSMenu`: before the menu opens on a row outside the
/// selection, that row is selected through the collection's ordinary selection path, which
/// reports it like a click (§7.6). Kept by the Menu node's `RenderHandle` (`modelAdapter`).
@MainActor
public final class ContextMenuController: NSObject, NSMenuDelegate {
    public let menu: NSMenu
    /// The table or outline view the menu belongs to.
    public private(set) weak var hostView: NSTableView?
    /// Whether the user may change the host's selection now (the stale-session freeze of
    /// PX-022-G02). Whether a given row may be selected is the collection's own delegate's answer.
    var maySelectClickedRow: @MainActor () -> Bool = { true }

    init(menu: NSMenu, hostView: NSTableView) {
        self.menu = menu
        self.hostView = hostView
        super.init()
        menu.delegate = self
    }

    /// Whether the menu is the host's context menu now.
    public var isAttached: Bool { hostView?.menu === menu }

    func setAttached(_ attached: Bool) {
        guard let hostView else { return }
        if attached {
            hostView.menu = menu
        } else if hostView.menu === menu {
            hostView.menu = nil
        }
    }

    public func menuNeedsUpdate(_ menu: NSMenu) {
        selectClickedRow()
    }

    /// Selects the row the pointer opened the menu on, unless it is already selected. A menu
    /// opened from the keyboard or by VoiceOver has no clicked row and keeps the selection.
    func selectClickedRow() {
        guard let table = hostView, maySelectClickedRow() else { return }
        let row = table.clickedRow
        guard row >= 0, row < table.numberOfRows, !table.selectedRowIndexes.contains(row) else { return }
        // The collection's delegate decides as it does for a click: no row while `selection_mode`
        // is none, and no row without an item identity.
        let selectable: Bool
        if let outline = table as? NSOutlineView {
            selectable = outline.item(atRow: row).map {
                outline.delegate?.outlineView?(outline, shouldSelectItem: $0) ?? true
            } ?? false
        } else {
            selectable = table.delegate?.tableView?(table, shouldSelectRow: row) ?? true
        }
        guard selectable else { return }
        table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
    }
}

extension ActionTrampoline {
    /// A Menu command: the ACTIVATE a content Button's click sends, unless the item is not
    /// enabled or `mayPerform` refuses (the node, or a Menu above it, is hidden).
    @objc public func performMenuCommand(_ sender: Any?) {
        guard let item = sender as? NSMenuItem, item.isEnabled, mayPerform?() != false else { return }
        performButtonAction(sender)
    }

    /// A Menu check item: the mark flips at once, as a checkbox does on a click, then the same
    /// VALUE_CHANGED a content Toggle sends reports the new value.
    @objc public func performMenuCheck(_ sender: Any?) {
        guard let item = sender as? NSMenuItem, item.isEnabled, mayPerform?() != false else { return }
        item.state = item.state == .on ? .off : .on
        handler(.valueChanged(nodeID: nodeID, value: .bool(item.state == .on)))
    }
}

extension ControlFactory {
    /// A view for a node whose native representation is not a view (a Menu, a menu item, the
    /// Toolbar). It is never put in a window.
    static func makeShellPlaceholderView() -> NSView {
        let view = NSView(frame: .zero)
        view.isHidden = true
        return view
    }

    /// Builds the handle of a node that stands in the window's shell rather than its content: a
    /// Menu, an item of a Menu, or the Toolbar. `nil` for every other node (toolbar items are
    /// ordinary controls, restyled by `makeHandle`).
    func makeShellHandle(for node: Node, store: SemanticStore?) throws -> RenderHandle? {
        let parent = node.parentID.flatMap { store?.getNode($0) }
        if isMenu(node.nodeType) {
            let placement = parent.flatMap {
                menuPlacement(parentType: $0.nodeType, parentIsRoot: $0.parentID == nil)
            }
            return makeMenuHandle(for: node, placement: placement, store: store)
        }
        if isToolbar(node.nodeType) {
            return makeToolbarHandle(for: node, store: store)
        }
        if let parent, isMenu(parent.nodeType), admitsMenuItem(node.nodeType) {
            return makeMenuItemHandle(
                for: node,
                inMenuBar: Self.outermostMenuIsInMenuBar(above: parent, store: store),
                store: store
            )
        }
        return nil
    }

    /// Whether the outermost Menu at or above `menu` is a menu-bar menu.
    static func outermostMenuIsInMenuBar(above menu: Node, store: SemanticStore?) -> Bool {
        var outermost = menu
        while let parentID = outermost.parentID, let parent = store?.getNode(parentID),
              isMenu(parent.nodeType) {
            outermost = parent
        }
        guard let parentID = outermost.parentID, let parent = store?.getNode(parentID) else {
            return false
        }
        return menuPlacement(parentType: parent.nodeType, parentIsRoot: parent.parentID == nil) == .menuBar
    }

    private func makeMenuHandle(
        for node: Node,
        placement: MenuPlacement?,
        store: SemanticStore?
    ) -> RenderHandle {
        let menu = NSMenu(title: "")
        // Each item shows the `enabled` its node holds; nothing is validated through a responder.
        menu.autoenablesItems = false
        let item = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        item.submenu = menu
        let handle = RenderHandle(
            nodeID: node.id,
            nodeType: node.nodeType,
            view: Self.makeShellPlaceholderView(),
            parentID: node.parentID,
            childIDs: node.orderedChildren
        )
        handle.shellPlacement = .menu(placement)
        handle.menu = menu
        handle.menuItem = item
        apply(node: node, to: handle, store: store)
        return handle
    }

    private func makeMenuItemHandle(
        for node: Node,
        inMenuBar: Bool,
        store: SemanticStore?
    ) -> RenderHandle {
        let item: NSMenuItem
        var trampoline: ActionTrampoline?
        if node.nodeType == .separator {
            item = .separator()
        } else {
            let target = ActionTrampoline(nodeID: node.id) { [weak self] interaction in
                self?.onInteraction?(interaction)
            }
            let nodeID = node.id
            target.mayPerform = { [weak self] in self?.shellItemMayPerform?(nodeID) ?? true }
            let action = node.nodeType == .toggle
                ? #selector(ActionTrampoline.performMenuCheck(_:))
                : #selector(ActionTrampoline.performMenuCommand(_:))
            item = NSMenuItem(title: "", action: action, keyEquivalent: "")
            item.target = target
            trampoline = target
        }
        let handle = RenderHandle(
            nodeID: node.id,
            nodeType: node.nodeType,
            view: Self.makeShellPlaceholderView(),
            parentID: node.parentID,
            childIDs: node.orderedChildren,
            actionTrampoline: trampoline
        )
        handle.shellPlacement = .menuItem(inMenuBar: inMenuBar)
        handle.menuItem = item
        apply(node: node, to: handle, store: store)
        applyEnabledState(to: handle)
        return handle
    }

    /// Applies a property to a Menu or to an item of one. `true` when `handle` is either, so the
    /// generic view path is skipped: these nodes have no view.
    func applyMenuProperty(_ property: PropertyRef, value: Value?, to handle: RenderHandle) -> Bool {
        guard let placement = handle.shellPlacement, placement.isMenu || placement.isMenuItem else {
            return false
        }
        guard let item = handle.menuItem, !item.isSeparatorItem || property == .visibility else {
            return true
        }
        switch property {
        case .label:
            let label = value?.asString
            handle.accessibilityMetadata.label = label
            item.title = label ?? ""
            handle.menu?.title = label ?? ""
        case .accessibleDescription:
            handle.accessibilityMetadata.description = value?.asString
            refreshMenuHelp(of: handle)
        case .enabled:
            handle.publishedEnabled = value?.asBool ?? true
            applyEnabledState(to: handle)
        case .visibility:
            let token = value?.asEnumToken
            handle.isSemanticallyHidden = token == .visibilityHidden || token == .visibilityCollapsed
            item.isHidden = handle.isSemanticallyHidden
            refreshContextMenuAttachment(of: handle)
        case .value:
            if handle.nodeType == .toggle {
                item.state = value?.asBool == true ? .on : .off
            }
        case .shortcut:
            applyShortcut(value, to: handle)
        default:
            // A menu item draws its title and mark only: `icon`, layout hints and the rest have
            // nothing to change here.
            break
        }
        return true
    }

    /// A menu item's help and tooltip: its node's description, with the reason when a stale
    /// session keeps it from acting (PX-073-G12).
    func refreshMenuHelp(of handle: RenderHandle) {
        guard let item = handle.menuItem, !item.isSeparatorItem else { return }
        let help = withStaleReason(handle.accessibilityMetadata.description, of: handle)
        item.toolTip = help
        item.setAccessibilityHelp(help)
    }

    /// A menu item's `shortcut` is its key equivalent (PX-016-G02). `binding` is `nil` when the
    /// node has no shortcut or the combination is reserved by the platform.
    func applyMenuKeyEquivalent(_ binding: AppKitShortcutBinding?, to handle: RenderHandle) {
        guard let item = handle.menuItem else { return }
        handle.menuKeyEquivalent = binding
        item.keyEquivalent = binding?.keyEquivalent ?? ""
        item.keyEquivalentModifierMask = binding?.modifierMask ?? []
        // The main menu fires a menu-bar item's key equivalent. A context-menu item is in no main
        // menu, so the router fires it; binding both would fire one key press twice.
        if case .menuItem(inMenuBar: true)? = handle.shellPlacement {
            handle.shortcutBinding = nil
        }
    }

    /// Makes `menuHandle`'s menu the context menu of the collection `host` renders.
    func attachContextMenu(_ menuHandle: RenderHandle, to host: RenderHandle) {
        guard let menu = menuHandle.menu,
              let table = (host.view as? NSScrollView)?.documentView as? NSTableView else {
            RendererDiagnostics.log(
                "menu node=\(menuHandle.nodeID) not attached: node=\(host.nodeID) has no native collection view"
            )
            return
        }
        let controller = ContextMenuController(menu: menu, hostView: table)
        controller.maySelectClickedRow = { [weak self] in self?.allowsUserSelectionChange ?? false }
        menuHandle.modelAdapter = controller
        refreshContextMenuAttachment(of: menuHandle)
    }

    /// A context Menu is its collection's menu while it is enabled and visible.
    func refreshContextMenuAttachment(of handle: RenderHandle) {
        guard let controller = handle.modelAdapter as? ContextMenuController else { return }
        controller.setAttached(handle.publishedEnabled && !handle.isSemanticallyHidden)
    }
}

extension LayoutRenderer {
    /// Registers each Surface window's menu-bar menus, in child order, with the `ServerMenuBar`,
    /// which shows them while that window is key. Called after every mount and, once the whole
    /// commit is applied, after every structural commit applied in place (PX-073-G11), which may
    /// have created, deleted or moved one; the main menu is touched only if the list of the
    /// window that owns it changed.
    func reconcileMenuBar() {
        for surface in registry.surfaceHandles {
            guard let window = surface.window else { continue }
            let items = surface.childIDs
                .compactMap { registry.handle(for: $0) }
                .filter { $0.shellPlacement == .menu(.menuBar) }
                .compactMap(\.menuItem)
            menuBar.setMenus(items, for: window)
        }
    }

    /// Mounts a Menu, a menu item, the Toolbar or a toolbar item where its placement says, never
    /// in its parent's layout. `true` when `child` or `parent` is such a node.
    func attachShellChild(_ child: RenderHandle, node: Node, to parent: RenderHandle) -> Bool {
        if case .menu(let placement)? = child.shellPlacement {
            switch placement {
            case .submenu?:
                if let item = child.menuItem {
                    parent.menu?.addItem(item)
                }
            case .context?:
                controlFactory.attachContextMenu(child, to: parent)
            case .menuBar?:
                // `reconcileMenuBar` registers it once the whole tree is mounted.
                break
            case nil:
                // The stores refuse a Menu no placement applies to (§4 inv. 13).
                RendererDiagnostics.log("menu node=\(child.nodeID) not shown: no placement applies")
            }
            return true
        }
        if child.shellPlacement == .toolbar {
            controlFactory.attachToolbar(child, to: parent)
            return true
        }
        if parent.shellPlacement?.isMenu == true {
            if let item = child.menuItem, child.shellPlacement?.isMenuItem == true {
                parent.menu?.addItem(item)
            } else {
                RendererDiagnostics.log("node=\(child.nodeID) is not a menu item; not shown in menu \(parent.nodeID)")
            }
            return true
        }
        if parent.shellPlacement == .toolbar {
            controlFactory.attachToolbarItem(child, to: parent)
            return true
        }
        return false
    }
}
