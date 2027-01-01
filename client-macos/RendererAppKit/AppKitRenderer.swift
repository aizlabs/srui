import AppKit
import SemanticModel
import Resources
import Text
import Terminal
import Metrics
@_exported import Collections

/// Public main-actor entry point for mounting committed semantic state and applying render deltas.
@MainActor
public final class AppKitRenderer {
    public let registry: RenderRegistry
    public let controlFactory: ControlFactory
    public let layoutRenderer: LayoutRenderer

    /// Decoded resource images retained by content hash for in-place NSImageView updates (§14).
    private var imagesByHash: [ResourceHash: NSImage] = [:]

    public var onInteraction: (@MainActor (SemanticInteraction) -> Void)? {
        get { controlFactory.onInteraction }
        set { controlFactory.onInteraction = newValue }
    }

    public var onCollectionRangeRequest: (@MainActor (CollectionRangeRequest) -> Void)? {
        get { controlFactory.onCollectionRangeRequest }
        set { controlFactory.onCollectionRangeRequest = newValue }
    }

    public var textEditingSession: TextEditingSession {
        controlFactory.textEditingSession
    }

    public var terminalSession: TerminalSession {
        controlFactory.terminalSession
    }

    public var onTerminalInput: (@MainActor (NodeId, Data) -> Void)? {
        get { controlFactory.onTerminalInput }
        set { controlFactory.onTerminalInput = newValue }
    }

    public var onTerminalResize: (@MainActor (NodeId, UInt32, UInt32, UInt32, UInt32) -> Void)? {
        get { controlFactory.onTerminalResize }
        set { controlFactory.onTerminalResize = newValue }
    }

    public init() {
        let registry = RenderRegistry()
        let session = TextEditingSession()
        let terminals = TerminalSession()
        let controlFactory = ControlFactory(textEditingSession: session, terminalSession: terminals)
        self.registry = registry
        self.controlFactory = controlFactory
        self.layoutRenderer = LayoutRenderer(
            registry: registry,
            controlFactory: controlFactory
        )
        // Synchronous main-actor resolver so ControlFactory can paint a cached hash immediately (§14).
        self.controlFactory.resolveResourceImage = { [weak self] hash in
            self?.imagesByHash[hash]
        }
    }

    public func registerTerminalType(_ typeRef: TypeRef) throws {
        try controlFactory.registerExtension(typeRef: typeRef, kind: .terminal)
    }

    /// Registers `io.github.aizlabs.srui.metrics/1`'s `Gauge` and `SeriesGraph` as native kinds in
    /// the session-assigned namespace (PX-073; spec 3.2 N2). Call only while the profile is
    /// negotiated and mapped; otherwise the renderer mounts their Standard Widget fallbacks.
    public func registerMetricsTypes(namespace: MetricsNamespace) throws {
        try controlFactory.registerExtension(typeRef: namespace.gauge, kind: .metricsGauge)
        try controlFactory.registerExtension(typeRef: namespace.seriesGraph, kind: .metricsSeriesGraph)
    }

    public func resetExtensionRegistry() {
        controlFactory.resetExtensionRegistry()
    }

    public func validateExtensionMounts(in store: SemanticStore) throws {
        try layoutRenderer.validateExtensionMounts(in: store)
    }

    /// Mounts `store`. `owner` says whose tree it is, for `adoptMountedTree(for:owner:)`.
    public func attach(store: SemanticStore, owner: AnyHashable? = nil) throws {
        try layoutRenderer.mount(store: store, owner: owner)
    }

    /// Keeps the mounted tree for a session resumed at `store`, if it is `owner`'s and shows
    /// exactly that state; `false` when `store` must be mounted instead (§18).
    public func adoptMountedTree(for store: SemanticStore, owner: AnyHashable) throws -> Bool {
        guard try layoutRenderer.adoptMountedTree(for: store, owner: owner) else { return false }
        // What the adapters asked for while no connection could send it is in flight nowhere: the
        // resumed session asks again for what is still missing (§8, §22.7).
        clearCollectionRangeTrackers()
        return true
    }

    @discardableResult
    public func apply(
        transaction: Transaction,
        newStore: SemanticStore
    ) throws -> [DirtyClassification] {
        try layoutRenderer.apply(transaction: transaction, newStore: newStore)
    }

    public func showWindows() {
        layoutRenderer.showWindows()
    }

    /// Brings this session's windows to the front, for a user who asked for them.
    public func bringWindowsToFront() {
        layoutRenderer.bringWindowsToFront()
    }

    /// The client-owned status line shown on every Surface window of this session, or `nil`
    /// (PX-022-G01; see `LayoutRenderer.sessionWindowStatus`).
    public var sessionWindowStatus: String? {
        layoutRenderer.sessionWindowStatus
    }

    /// Sets or clears the client-owned status line on every Surface window of this session, now
    /// and for every window mounted later. Only the client's own connection state may drive it,
    /// never a server property (§17, §18; PX-022-G01).
    public func setSessionWindowStatus(_ status: String?) {
        layoutRenderer.setSessionWindowStatus(status)
    }

    /// The client-owned identity line (host, account, incarnation) on every Surface window of this
    /// session, or `nil` (PX-095; see `LayoutRenderer.sessionWindowIdentity`).
    public var sessionWindowIdentity: SessionWindowIdentity? {
        layoutRenderer.sessionWindowIdentity
    }

    /// Sets or removes the identity line on every Surface window of this session, now and for every
    /// window mounted later. Only the client's connection manager may drive it (PX-095).
    public func setSessionWindowIdentity(_ identity: SessionWindowIdentity?) {
        layoutRenderer.setSessionWindowIdentity(identity)
    }

    /// Drops in-flight coverage without emitting. Used by `stop()` so a torn-down
    /// pump cannot record phantom pending windows (§8, §22.7).
    public func clearCollectionRangeTrackers() {
        forEachCollectionAdapter { $0.resetRangeTracker() } outline: { $0.resetRangeTracker() }
    }

    /// Re-emits each adapter's last known viewport. Call after the range-request
    /// pump is running *and* the data plane is open (handshake `.active`).
    public func reissueCollectionRangeRequests() {
        forEachCollectionAdapter { $0.reissueVisibleRangeRequests() } outline: { $0.reissueVisibleRangeRequests() }
    }

    /// Forget one dropped in-flight window so a later viewport update re-emits it.
    public func noteDroppedCollectionRange(_ request: CollectionRangeRequest) {
        for handle in registry.allHandles {
            if let adapter = handle.modelAdapter as? TableCollectionAdapter,
               adapter.nodeID == request.nodeID {
                adapter.noteDropped(start: request.startIndex, count: request.count)
                return
            }
            if let adapter = handle.modelAdapter as? OutlineCollectionAdapter,
               adapter.nodeID == request.nodeID {
                adapter.noteDropped(start: request.startIndex, count: request.count)
                return
            }
        }
    }

    /// Reset then reissue. Prefer `clearCollectionRangeTrackers` /
    /// `reissueCollectionRangeRequests` / `noteDroppedCollectionRange` for
    /// session lifecycle so a failed send cannot storm every collection.
    public func resetCollectionRangeTrackers() {
        clearCollectionRangeTrackers()
        reissueCollectionRangeRequests()
    }

    private func forEachCollectionAdapter(
        _ table: (TableCollectionAdapter) -> Void,
        outline: (OutlineCollectionAdapter) -> Void
    ) {
        for handle in registry.allHandles {
            if let adapter = handle.modelAdapter as? TableCollectionAdapter {
                table(adapter)
            } else if let adapter = handle.modelAdapter as? OutlineCollectionAdapter {
                outline(adapter)
            }
        }
    }

    /// Looks up a previously committed resource image on the main actor (§14).
    public func resolveResourceImage(_ hash: ResourceHash) -> NSImage? {
        imagesByHash[hash]
    }

    /// Commits a validated decoded image into the renderer's hash → NSImage table and refreshes
    /// every Image handle whose `pendingResourceHash` matches, preserving the existing
    /// `NSImageView` identity (§14, §22.3).
    public func commitResourceImage(_ image: ValidatedDecodedImage) {
        let size = NSSize(width: image.pixelWidth, height: image.pixelHeight)
        let nsImage = NSImage(cgImage: image.cgImage, size: size)
        imagesByHash[image.hash] = nsImage
        refreshImageHandles(matching: image.hash, with: nsImage)
    }

    /// Hashes currently referenced by mounted Image handles (`pendingResourceHash`) (§14, §26).
    public func liveResourceHashes() -> Set<ResourceHash> {
        var hashes = Set<ResourceHash>()
        for handle in registry.allHandles {
            if let pending = handle.pendingResourceHash {
                hashes.insert(pending)
            }
        }
        return hashes
    }

    /// Drops retained images for hashes evicted from the client resource CAS and restores
    /// placeholders on any Image handles still pointing at those hashes (§14, §26).
    public func evictResourceImages(_ hashes: [ResourceHash]) {
        guard !hashes.isEmpty else { return }
        let evicted = Set(hashes)
        for hash in hashes {
            imagesByHash.removeValue(forKey: hash)
        }
        for handle in registry.allHandles {
            guard let pending = handle.pendingResourceHash, evicted.contains(pending) else {
                continue
            }
            guard handle.nodeType == .image,
                  let imageView = handle.view as? NSImageView else {
                continue
            }
            imageView.image = NSImage(systemSymbolName: "photo", accessibilityDescription: nil)
        }
    }

    /// Convenience overload accepting a raw `CGImage` already verified by the resource cache (§14).
    public func commitResourceImage(hash: ResourceHash, cgImage: CGImage, pixelWidth: Int, pixelHeight: Int) {
        let size = NSSize(width: pixelWidth, height: pixelHeight)
        let nsImage = NSImage(cgImage: cgImage, size: size)
        imagesByHash[hash] = nsImage
        refreshImageHandles(matching: hash, with: nsImage)
    }

    private func refreshImageHandles(matching hash: ResourceHash, with nsImage: NSImage) {
        for handle in registry.allHandles where handle.pendingResourceHash == hash {
            guard handle.nodeType == .image,
                  let imageView = handle.view as? NSImageView else {
                continue
            }
            imageView.image = nsImage
        }
    }
}
