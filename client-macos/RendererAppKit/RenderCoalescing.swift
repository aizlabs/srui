// RenderCoalescing — the operations one render needs for several commits, and a tree kept across
// a resume.
// Implements §12.2 (a commit is a state boundary, not a render frame: a fast sequence of committed
// revisions may be coalesced for painting), §18 and §22.5 (a resumed session continues the tree it
// left) and §23 (in-place mutation of the mounted views) (PX-073-G18).
//
// RendererAppKit is the only AppKit-touching client layer; SemanticModel must never import AppKit.
import SemanticModel

enum RenderCoalescing {
    /// The operations of `transactions` that decide what one render of the last one's state
    /// touches. `LayoutRenderer` reads every value from that committed state, never from an
    /// operation, so of several writes of one property, or several changes of one model's rows,
    /// the last stands for all. Operations on the tree are kept, and the order of what is left.
    static func merged(_ transactions: [Transaction]) -> Transaction? {
        guard let first = transactions.first, let last = transactions.last else { return nil }
        guard transactions.count > 1 else { return first }
        var properties: [NodeId: Set<PropertyRef>] = [:]
        var models: Set<ModelId> = []
        var kept: [Operation] = []
        for operation in transactions.lazy.flatMap(\.operations).reversed() {
            switch operation {
            case .setProperty(let nodeID, let property, _), .clearProperty(let nodeID, let property):
                if properties[nodeID, default: []].insert(property).inserted { kept.append(operation) }
            case .batchPropertySet(let nodeID, let writes):
                var written = properties[nodeID, default: []]
                let latest = writes.filter { written.insert($0.property).inserted }
                properties[nodeID] = written
                if !latest.isEmpty { kept.append(.batchPropertySet(id: nodeID, properties: latest)) }
            case .modelInsert(let modelID, _, _), .modelDelete(let modelID, _, _, _),
                 .modelUpdate(let modelID, _, _), .modelResetRange(let modelID, _, _, _):
                if models.insert(modelID).inserted { kept.append(operation) }
            case .createNode, .deleteNode, .moveNode, .reorderChildren, .createModel:
                kept.append(operation)
            }
        }
        return Transaction(
            baseRevision: first.baseRevision,
            newRevision: last.newRevision,
            operations: kept.reversed(),
            priority: last.priority
        )
    }
}

extension LayoutRenderer {
    /// Keeps the mounted tree for a session that resumes at `store` (§18), and returns whether it
    /// could. A tree can stay only when it shows exactly `store`, drawn with the extension types
    /// registered now; any other must be mounted. Kept, every window, view, scroll position,
    /// selection and sheet is the one the user was looking at (§22.5).
    ///
    /// What a user changed in a control while no event could be sent is put back to the
    /// committed state, and a Terminal tells the new connection its size, as a mount would do.
    func adoptMountedTree(for store: SemanticStore) throws -> Bool {
        guard isPresenting(store) else { return false }
        for handle in registry.allHandles {
            switch handle.nodeType {
            case .toggle, .choiceGroup, .select, .tabs:
                try apply(property: .value, nodeID: handle.nodeID, store: store)
            default:
                (handle.view as? TerminalView)?.reportSizeAgain()
            }
        }
        presentHiddenSurfaces()
        RendererDiagnostics.log("kept mounted tree revision=\(store.revision) handles=\(registry.count)")
        return true
    }
}
