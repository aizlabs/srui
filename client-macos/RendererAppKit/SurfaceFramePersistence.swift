//
// SurfaceFramePersistence.swift
// RendererAppKit
//
// Where a Surface window was when the user last moved or resized it, kept across launches
// (PX-073-G15; §7.6 "resize locally", §22.5). Local presentation only: nothing here is sent,
// and the server neither sees nor sets a window's frame.
//
// A store is scoped to one saved connection by a key its owner supplies (the connection
// manager's own identifier of the saved entry: stable across launches, never a host name, an
// account, a session id or any other secret), and within it a window is named by its Surface's
// node id. So "the same connection's same Surface" reopens where it was, and two connections
// never share a frame.
//
// Lifecycle of the stored state: one `UserDefaults` entry per scope, holding at most
// `maximumFramesPerScope` frames (the least recently written is dropped first). `LayoutRenderer`
// writes a frame when the user ends a move or a resize, and reads it when it opens the window;
// `removeAll(scope:from:)` deletes a scope's entry, which the connection manager calls when its
// saved entry is removed.
//
// The in-memory remount memory (`LayoutRenderer.surfaceFrameMemory`, PX-073-G07) is separate
// and wins within a session: it is the frame of the window a remount just closed.
//

import AppKit
import SemanticModel

/// The persisted frames of one connection's Surface windows.
@MainActor
public final class SurfaceFrameStore {
    public let defaults: UserDefaults
    /// The owner's stable, non-secret name for the connection.
    public let scope: String

    /// The most frames one scope keeps.
    public static let maximumFramesPerScope = 16
    static let keyPrefix = "srui.surface-frames."

    public init(defaults: UserDefaults, scope: String) {
        self.defaults = defaults
        self.scope = scope
    }

    /// The `UserDefaults` key of a scope's frames.
    public static func key(forScope scope: String) -> String {
        keyPrefix + scope
    }

    /// Entries as stored: `["<node id>", "<NSStringFromRect>"]`, least recently written first.
    private func entries() -> [[String]] {
        (defaults.array(forKey: Self.key(forScope: scope)) as? [[String]] ?? []).filter { $0.count == 2 }
    }

    /// The frame last written for the Surface `nodeID`, or `nil`.
    public func frame(for nodeID: NodeId) -> NSRect? {
        guard let entry = entries().last(where: { $0[0] == String(nodeID.value) }) else { return nil }
        let frame = NSRectFromString(entry[1])
        return frame.width > 0 && frame.height > 0 ? frame : nil
    }

    /// Writes the frame of the Surface `nodeID`. Nothing is written when it is already stored.
    public func save(_ frame: NSRect, for nodeID: NodeId) {
        guard frame.width > 0, frame.height > 0, self.frame(for: nodeID) != frame else { return }
        let name = String(nodeID.value)
        var kept = entries().filter { $0[0] != name }
        kept.append([name, NSStringFromRect(frame)])
        if kept.count > Self.maximumFramesPerScope {
            kept.removeFirst(kept.count - Self.maximumFramesPerScope)
        }
        defaults.set(kept, forKey: Self.key(forScope: scope))
    }

    /// Deletes every frame of `scope`: its connection is gone.
    public static func removeAll(scope: String, from defaults: UserDefaults) {
        defaults.removeObject(forKey: key(forScope: scope))
    }
}

/// Reports where a window is each time the user ends a move or a resize, and that it was closed
/// (hiding or minimizing it is neither). Registered by
/// selector, so the registration ends with this object: its owner needs no matching call, and
/// nothing outlives a renderer whose window was closed by someone else.
@MainActor
final class SurfaceFrameObserver: NSObject {
    private let onUserFrame: @MainActor (NSRect) -> Void
    private let onClose: @MainActor () -> Void

    init(
        window: NSWindow,
        onUserFrame: @escaping @MainActor (NSRect) -> Void,
        onClose: @escaping @MainActor () -> Void = {}
    ) {
        self.onUserFrame = onUserFrame
        self.onClose = onClose
        super.init()
        NotificationCenter.default.addObserver(
            self, selector: #selector(windowClosed(_:)), name: NSWindow.willCloseNotification, object: window
        )
        for name in [NSWindow.didEndLiveResizeNotification, NSWindow.didMoveNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(userSetFrame(_:)), name: name, object: window)
        }
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    @objc private func userSetFrame(_ notification: Notification) {
        guard let window = notification.object as? NSWindow else { return }
        onUserFrame(window.frame)
    }

    @objc private func windowClosed(_ notification: Notification) { onClose() }
}
