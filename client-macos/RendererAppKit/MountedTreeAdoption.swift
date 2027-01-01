// MountedTreeAdoption: a resumed session keeps the native tree it left.
// Implements §18 and §22.5 (a resumed session continues the tree it left, with every window, view,
// scroll position, selection and sheet the user was looking at) (PX-073-G18).
//
// RendererAppKit is the only AppKit-touching client layer; SemanticModel must never import AppKit.
import SemanticModel

/// What a mounted tree is a mount of.
struct MountedTree {
    /// The committed state it shows.
    var store: SemanticStore
    /// The extension types it was drawn with.
    let extensionKinds: [TypeRef: ExtensionControlKind]
    /// Whose it is, as the caller that mounted it says; `nil` belongs to nobody.
    let owner: AnyHashable?
}

extension LayoutRenderer {
    /// Keeps the mounted tree for a session that resumes at `store` (§18), and returns whether it
    /// could. A tree can stay only when it is `owner`'s, no window of it was closed, and it shows
    /// exactly `store`, drawn with the extension types registered now; any other must be mounted.
    /// Comparing the stores is cheap in that case: unchanged since, they share their storage.
    ///
    /// What a user changed in a control while no event could be sent is put back to the committed
    /// state, and a Terminal tells the new connection its size, as a mount would do. A view that
    /// has lost something else only a mount gives back is not kept (`lacksWhatAMountRestores`).
    func adoptMountedTree(for store: SemanticStore, owner: AnyHashable) throws -> Bool {
        guard let mountedTree, mountedTree.owner == owner, mountedTree.store == store,
              mountedTree.extensionKinds == controlFactory.extensionMountResolver.extensionKinds,
              !registry.allHandles.contains(where: { lacksWhatAMountRestores($0, store: store) }) else {
            return false
        }
        for handle in registry.allHandles {
            switch handle.nodeType {
            case .toggle, .choiceGroup, .select, .tabs:
                guard let node = store.getNode(handle.nodeID) else { continue }
                // As a mount sets them: no value first, then what the node holds, in that order.
                let written = ControlFactory.orderedPropertyEntries(of: node).map(\.0)
                for property in [.value] + written.filter({ $0 == .selected || $0 == .value }) {
                    try apply(property: property, nodeID: handle.nodeID, store: store)
                }
            default:
                (handle.view as? TerminalView)?.reportSizeAgain()
            }
        }
        if !surfacesShown { showWindows() }
        RendererDiagnostics.log("kept mounted tree revision=\(store.revision) handles=\(registry.count)")
        return true
    }

    /// The rare states that no commit repairs and a mount does.
    private func lacksWhatAMountRestores(_ handle: RenderHandle, store: SemanticStore) -> Bool {
        guard let node = store.getNode(handle.nodeID) else { return true }
        if let editor = handle.textAdapter {
            return !editor.showsTextAfterRemount(ControlFactory.displayedEditorText(for: node))
        }
        if let terminal = handle.view as? TerminalView {
            // A reorder that took the view out of its parent ended it.
            return terminal.snapshotSubscriptionTask == nil
        }
        if let dialog = controlFactory.dialogController(of: handle) {
            // A sheet is not presented while its window is hidden or minimized, nor when that ends.
            return !dialog.isPresented && hostWindow(of: handle)?.isVisible == true
                && dialogIsPresented(visibility: node.getProperty(.visibility))
        }
        return isSelectableCollection(handle.nodeType)
            && !controlFactory.showsRememberedSelection(in: handle, for: node)
    }
}
