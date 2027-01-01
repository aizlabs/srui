import AppKit
import SemanticModel

public enum RenderRegistryError: Error, Equatable, Sendable {
    case duplicateNodeID(NodeId)
}

/// Main-actor registry from semantic node identity to retained native representation.
@MainActor
public final class RenderRegistry {
    private var handles: [NodeId: RenderHandle] = [:] {
        didSet { handlesInOrder = nil }
    }
    /// `allHandles`, until a handle is added or removed: every commit walks them several times.
    private var handlesInOrder: [RenderHandle]?
    /// The Surface nodes among `handles`, so reading the windows does not scan every handle.
    private var surfaceIDs: Set<NodeId> = []

    public init() {}

    public var count: Int {
        handles.count
    }

    public var isEmpty: Bool {
        handles.isEmpty
    }

    public var allHandles: [RenderHandle] {
        if let handlesInOrder { return handlesInOrder }
        let sorted = handles.values.sorted { $0.nodeID < $1.nodeID }
        handlesInOrder = sorted
        return sorted
    }

    /// The nodes that have a handle.
    public var nodeIDs: Set<NodeId> {
        Set(handles.keys)
    }

    public var surfaceHandles: [RenderHandle] {
        surfaceIDs.sorted().compactMap { handles[$0] }
    }

    public func register(_ handle: RenderHandle) throws {
        guard handles[handle.nodeID] == nil else {
            throw RenderRegistryError.duplicateNodeID(handle.nodeID)
        }
        handles[handle.nodeID] = handle
        if handle.nodeType == .surface {
            surfaceIDs.insert(handle.nodeID)
        }
    }

    public func handle(for nodeID: NodeId) -> RenderHandle? {
        handles[nodeID]
    }

    public func view(for nodeID: NodeId) -> NSView? {
        handles[nodeID]?.view
    }

    @discardableResult
    public func remove(_ nodeID: NodeId) -> RenderHandle? {
        surfaceIDs.remove(nodeID)
        return handles.removeValue(forKey: nodeID)
    }

    /// Removes a retained subtree using the child identity metadata already held by render handles.
    @discardableResult
    public func removeSubtree(rootID: NodeId) -> [RenderHandle] {
        guard handles[rootID] != nil else { return [] }

        var pending = [rootID]
        var visited: Set<NodeId> = []
        var orderedIDs: [NodeId] = []
        while let nodeID = pending.popLast() {
            // Child metadata is not guaranteed acyclic, so visited tracking bounds the walk.
            guard let handle = handles[nodeID], visited.insert(nodeID).inserted else { continue }
            orderedIDs.append(nodeID)
            // Only the children that are mounted under this node. `childIDs` can name a node that
            // is mounted elsewhere by now: a native extension lists the fallback children it
            // never mounts, and one of them moved into an ordinary container is mounted there
            // (PX-073-G11). Removing the extension must leave that handle alone.
            pending.append(contentsOf: handle.childIDs.filter { handles[$0]?.parentID == nodeID })
        }

        var removed: [RenderHandle] = []
        for nodeID in orderedIDs.reversed() {
            if let handle = handles.removeValue(forKey: nodeID) {
                surfaceIDs.remove(nodeID)
                removed.append(handle)
            }
        }
        return removed
    }

    @discardableResult
    public func removeAll() -> [RenderHandle] {
        let removed = allHandles
        handles.removeAll(keepingCapacity: true)
        surfaceIDs.removeAll()
        return removed
    }
}
