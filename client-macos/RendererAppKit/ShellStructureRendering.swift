// ShellStructureRendering.swift
// RendererAppKit
//
// Structural commits on a window's shell, applied in place (PX-016-G02 on PX-073-G11).
// Implements: §23 (structure-affecting changes touch only what they name), §22.4 (`NSMenu`,
// `NSToolbar`), §22.5 (keyboard focus, text being typed and an open window are local and survive
// a commit) and §12.2 (a commit is a state boundary, not a rebuild).
//
// A Menu, a menu item, the Toolbar and a toolbar item have no view in a layout
// (`MenuRendering.swift`, `ToolbarRendering.swift`), so `LayoutRenderer.applyStructure` treats
// them apart from content:
//
// - a Menu or Toolbar child has no place among its siblings' views: creating, deleting or
//   moving one never moves a content view (`LayoutRenderer.laidOutChildren`);
// - the children of a Menu or of the Toolbar are its native items. A created child is mounted
//   and its item inserted at its place, and children that change place are moved as the same
//   `NSMenuItem`s and `NSToolbarItem`s, as few of them as the new order allows
//   (`orderShellItems`, `StableOrder`);
// - a deleted node, or one moved to another parent, is taken out of where its placement put
//   it: its parent's `NSMenu`, its collection's `menu`, its window's `toolbar`, its toolbar's
//   items (`detachShell`). A node moved to another parent is mounted again there, like any node,
//   so it becomes what its new place makes it (a menu command, a toolbar item, a content control);
// - the menu-bar Menus of every window are registered again once a structural commit is applied
//   whole, properties included (`reconcileMenuBar`, at the end of `apply(transaction:newStore:)`,
//   as Dialogs are presented); the `ServerMenuBar` changes the main menu only when the list of
//   the window that owns it changed, and a window a commit closes takes its menus with it.
//
// RendererAppKit is the only AppKit-touching client layer.
import AppKit
import SemanticModel

/// Which elements of a sequence may stay where they are while the others are moved to give a new
/// order.
enum StableOrder {
    /// The positions in `ranks` of a longest strictly increasing run. `ranks[i]` is the place the
    /// element now at `i` is wanted at; the elements at the returned positions are already in
    /// that order among themselves, and no larger set is. O(n log n).
    static func longestIncreasingRun(_ ranks: [Int]) -> Set<Int> {
        // `tails[k]`: the position ending the run of length `k + 1` whose last rank is smallest.
        var tails: [Int] = []
        var previous = [Int](repeating: -1, count: ranks.count)
        for (position, rank) in ranks.enumerated() {
            var low = 0, high = tails.count
            while low < high {
                let middle = (low + high) / 2
                if ranks[tails[middle]] < rank {
                    low = middle + 1
                } else {
                    high = middle
                }
            }
            if low > 0 {
                previous[position] = tails[low - 1]
            }
            if low == tails.count {
                tails.append(position)
            } else {
                tails[low] = position
            }
        }
        var kept: Set<Int> = []
        var position = tails.last ?? -1
        while position >= 0 {
            kept.insert(position)
            position = previous[position]
        }
        return kept
    }
}

extension LayoutRenderer {
    /// Whether `handle`'s children are its native items (a Menu's, the Toolbar's) rather than
    /// views in a layout.
    func holdsShellItems(_ handle: RenderHandle) -> Bool {
        handle.shellPlacement?.isMenu == true || handle.shellPlacement == .toolbar
    }

    /// Takes a Menu, a menu item, the Toolbar or a toolbar item that is being torn down out of
    /// where its placement put it. Nothing for content.
    func detachShell(_ handle: RenderHandle, from parent: RenderHandle?) {
        switch handle.shellPlacement {
        case .menu?, .menuItem?:
            // Out of its parent's menu; a menu-bar Menu out of the main menu, if it is there
            // (`reconcileMenuBar` then registers the menus its window is left with).
            if let item = handle.menuItem {
                item.menu?.removeItem(item)
            }
            // A context Menu is its collection's menu no longer.
            (handle.modelAdapter as? ContextMenuController)?.setAttached(false)
        case .toolbar?:
            controlFactory.detachToolbar(handle, from: parent)
        case .toolbarItem?:
            controlFactory.detachToolbarItem(handle)
        case nil:
            break
        }
    }

    /// The mounted toolbar items that giving `parent` the child order `order` takes out of the
    /// toolbar and puts back; none for a Menu, whose items are no views.
    func displacedShellItems(of parent: RenderHandle, order: [NodeId]) -> [NodeId] {
        controlFactory.toolbarController(of: parent)?.displaced(by: order) ?? []
    }

    /// Puts the native items of a Menu or of the Toolbar in the order of `parent.childIDs`.
    /// `fresh` are the children this commit mounted, whose items stand after the others.
    func orderShellItems(of parent: RenderHandle, fresh: Set<NodeId>) {
        if let controller = controlFactory.toolbarController(of: parent) {
            controller.reorder(to: parent.childIDs, fresh: fresh)
        } else if let menu = parent.menu {
            orderItems(of: menu, as: parent.childIDs.compactMap { registry.handle(for: $0)?.menuItem })
        }
    }

    /// Makes `menu` hold `wanted`, in that order. The items already in that order among
    /// themselves stay in the menu; the others are taken out and put back, the same items.
    private func orderItems(of menu: NSMenu, as wanted: [NSMenuItem]) {
        var rank: [ObjectIdentifier: Int] = [:]
        for (index, item) in wanted.enumerated() {
            rank[ObjectIdentifier(item)] = index
        }
        let current = menu.items.filter { rank[ObjectIdentifier($0)] != nil }
        let kept = StableOrder.longestIncreasingRun(current.compactMap { rank[ObjectIdentifier($0)] })
        for (position, item) in current.enumerated() where !kept.contains(position) {
            menu.removeItem(item)
        }
        // Each goes in after the wanted items before it, which are all in the menu by then.
        for (index, item) in wanted.enumerated() where item.menu !== menu {
            menu.insertItem(item, at: index)
        }
    }
}
