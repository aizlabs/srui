//
// WindowFramePlacementTests.swift
// RendererAppKitTests
//
// PX-073-G15 R8 (§7.6, §10, §22.5): where a Surface window opens.
//
//  - A Surface's `preferred_size` is the content size its window opens with, capped to the
//    screen's visible frame. It is an initial size only: no constraint holds the window to it,
//    the user's resize wins and a later change of the hint leaves an open window alone.
//  - A window's frame is kept across launches per connection scope and Surface, written when
//    the user ends a move or a resize, restored when it still intersects a screen, and it wins
//    over the hint. The remount memory of the running session (PX-073-G07) wins over both.
//
// The screens are injected and every test has a `UserDefaults` suite of its own.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct WindowFramePlacementTests {
    static let surface = NodeId(1)
    static let screen = NSRect(x: 0, y: 0, width: 1600, height: 1000)

    static func tree(preferred: Size?, toolbar: Bool = false) -> [SemanticModel.Operation] {
        let hint: [(PropertyRef, Value)] = preferred.map { [(.preferredSize, .size($0))] } ?? []
        var operations: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface, properties: [(.label, .string("Window"))] + hint),
            .createNode(id: 2, nodeType: .text, parentID: surface, properties: [(.text, .string("content"))]),
        ]
        if toolbar {
            operations += [
                .createNode(id: 10, nodeType: .toolbar, parentID: surface),
                .createNode(id: 11, nodeType: .button, parentID: 10, properties: [(.label, .string("Refresh"))]),
            ]
        }
        return operations
    }

    /// One launch of the client: a renderer with the injected screens and, optionally, a store.
    @MainActor
    final class Launch {
        let renderer = LayoutRenderer()
        var store = SemanticStore()

        init(
            _ operations: [SemanticModel.Operation], screens: [NSRect] = [WindowFramePlacementTests.screen],
            frames: SurfaceFrameStore? = nil
        ) throws {
            for op in operations { try op.apply(to: &store) }
            renderer.screenVisibleFrames = { screens }
            renderer.surfaceFrameStore = frames
            try renderer.mount(store: store)
        }

        var window: NSWindow { renderer.registry.handle(for: WindowFramePlacementTests.surface)!.window! }
        var contentSize: NSSize { window.contentRect(forFrameRect: window.frame).size }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations), newStore: next
            )
            store = next
        }

        /// What AppKit does when the user drags the window or its edge: the frame changes and
        /// the live resize ends.
        func userSetsFrame(_ frame: NSRect) {
            window.setFrame(frame, display: false)
            NotificationCenter.default.post(name: NSWindow.didMoveNotification, object: window)
            NotificationCenter.default.post(name: NSWindow.didEndLiveResizeNotification, object: window)
        }

        func close() { window.close() }
    }

    /// A `UserDefaults` suite of this test's own, removed when the test ends.
    @MainActor
    final class Suite {
        let name = "srui.tests.window-frames.\(UUID().uuidString)"
        let defaults: UserDefaults

        init() throws {
            defaults = try #require(UserDefaults(suiteName: name))
        }

        func frames(scope: String) -> SurfaceFrameStore { SurfaceFrameStore(defaults: defaults, scope: scope) }

        func remove() { defaults.removePersistentDomain(forName: name) }
    }

    // MARK: - a: the preferred size

    @Test
    func aSurfaceOpensWithThePreferredContentSizeAndWithoutOneAsBefore() throws {
        let hinted = try Launch(Self.tree(preferred: Size(width: 900, height: 600)))
        defer { hinted.close() }
        #expect(hinted.contentSize == NSSize(width: 900, height: 600), "the content size: \(hinted.window.frame)")
        #expect(Self.screen.contains(hinted.window.frame), "on the screen")
        // No constraint holds the window to the hint.
        let handle = try #require(hinted.renderer.registry.handle(for: Self.surface))
        #expect(handle.propertyConstraints[.preferredSize, default: []].isEmpty)
        #expect(handle.layoutMetadata.preferredSize == Size(width: 900, height: 600))

        let plain = try Launch(Self.tree(preferred: nil))
        defer { plain.close() }
        let untouched = try ControlFactory().makeHandle(for: Node(id: 1, nodeType: .surface))
        #expect(plain.window.frame.size == untouched.window?.frame.size, "without the hint: as before")

        // With a Toolbar the content is still the preferred size; the frame holds the toolbar too.
        let withToolbar = try Launch(Self.tree(preferred: Size(width: 900, height: 600), toolbar: true))
        defer { withToolbar.close() }
        #expect(withToolbar.window.toolbar != nil)
        #expect(withToolbar.contentSize == NSSize(width: 900, height: 600))
    }

    @Test
    func thePreferredSizeIsCappedToTheVisibleFrame() throws {
        let small = NSRect(x: 100, y: 50, width: 800, height: 500)
        let launch = try Launch(Self.tree(preferred: Size(width: 1728, height: 1084)), screens: [small])
        defer { launch.close() }
        let frame = launch.window.frame
        #expect(frame.width <= small.width && frame.height <= small.height, "no larger than the screen: \(frame)")
        #expect(small.contains(frame), "and on it")
        #expect(frame.size == small.size, "as large as the screen allows")
        // A smaller hint is centred across the visible frame it fits in.
        let fitting = try Launch(Self.tree(preferred: Size(width: 400, height: 300)), screens: [small])
        defer { fitting.close() }
        #expect(fitting.contentSize == NSSize(width: 400, height: 300))
        #expect(abs(fitting.window.frame.midX - small.midX) <= 0.5 && small.contains(fitting.window.frame))
    }

    @Test
    func theHintIsAnInitialSizeTheUsersResizeWinsAndALaterHintLeavesTheWindowAlone() throws {
        let launch = try Launch(Self.tree(preferred: Size(width: 900, height: 600)))
        defer { launch.close() }
        let window = launch.window
        launch.userSetsFrame(NSRect(x: 40, y: 60, width: 520, height: 420))
        window.contentView?.layoutSubtreeIfNeeded()
        #expect(window.frame == NSRect(x: 40, y: 60, width: 520, height: 420), "the user's size holds after a layout")
        try launch.commit([.setProperty(id: Self.surface, property: .preferredSize, value: .size(Size(width: 1200, height: 800)))])
        window.contentView?.layoutSubtreeIfNeeded()
        #expect(launch.window === window, "the same window")
        #expect(window.frame == NSRect(x: 40, y: 60, width: 520, height: 420), "a later hint does not resize it")
        try launch.commit([.clearProperty(id: Self.surface, property: .preferredSize)])
        #expect(window.frame == NSRect(x: 40, y: 60, width: 520, height: 420))
    }

    // MARK: - b: the stored frame

    @Test
    func aWindowReopensWhereTheUserLeftItAndThatWinsOverTheHint() throws {
        let suite = try Suite()
        defer { suite.remove() }
        let operations = Self.tree(preferred: Size(width: 900, height: 600))
        let first = try Launch(operations, frames: suite.frames(scope: "connection-A"))
        #expect(suite.frames(scope: "connection-A").frame(for: Self.surface) == nil, "an opening frame is not the user's")
        let chosen = NSRect(x: 120, y: 140, width: 700, height: 480)
        first.userSetsFrame(chosen)
        #expect(suite.frames(scope: "connection-A").frame(for: Self.surface) == chosen, "written when the user is done")
        first.close()

        // The next launch: a new renderer, the same connection and Surface.
        let second = try Launch(operations, frames: suite.frames(scope: "connection-A"))
        defer { second.close() }
        #expect(second.window.frame == chosen, "restored, in place of the preferred size")
        // Another connection that serves the same node ids does not share it.
        let other = try Launch(operations, frames: suite.frames(scope: "connection-B"))
        defer { other.close() }
        #expect(other.contentSize == NSSize(width: 900, height: 600))
        // A frame that no longer intersects any screen is not used.
        let elsewhere = try Launch(
            operations, screens: [NSRect(x: 5000, y: 0, width: 1600, height: 1000)],
            frames: suite.frames(scope: "connection-A")
        )
        defer { elsewhere.close() }
        #expect(elsewhere.window.frame != chosen && elsewhere.contentSize == NSSize(width: 900, height: 600))

        // The key names the scope and nothing else; the value a node id and a rectangle.
        let key = SurfaceFrameStore.key(forScope: "connection-A")
        #expect(key == "srui.surface-frames.connection-A")
        #expect(suite.defaults.array(forKey: key) as? [[String]] == [["1", NSStringFromRect(chosen)]])
        #expect(UserDefaults.standard.object(forKey: key) == nil, "nothing reaches the standard defaults")
        // The scope's frames go when its connection does.
        SurfaceFrameStore.removeAll(scope: "connection-A", from: suite.defaults)
        #expect(suite.frames(scope: "connection-A").frame(for: Self.surface) == nil)
    }

    @Test
    func theRemountMemoryOfTheSessionStillWinsAndTheStoreIsBounded() throws {
        let suite = try Suite()
        defer { suite.remove() }
        let frames = suite.frames(scope: "connection-A")
        let launch = try Launch(Self.tree(preferred: Size(width: 900, height: 600)), frames: frames)
        defer { launch.close() }
        let chosen = NSRect(x: 200, y: 100, width: 640, height: 400)
        launch.userSetsFrame(chosen)
        // Something else is in the store by the time the session remounts (PX-073-G07 path).
        frames.save(NSRect(x: 10, y: 10, width: 300, height: 300), for: Self.surface)
        let before = launch.window
        try launch.renderer.mount(store: launch.store)
        #expect(launch.window !== before, "a remount rebuilds the window")
        #expect(launch.window.frame == chosen, "at the frame its predecessor had")
        #expect(launch.renderer.surfaceFrameMemory[Self.surface] == chosen)
        // A frame the renderer set itself is not written over the stored one.
        #expect(frames.frame(for: Self.surface) == NSRect(x: 10, y: 10, width: 300, height: 300))

        // One entry per scope, the least recently written frames dropped first.
        for id in 100..<(100 + UInt64(SurfaceFrameStore.maximumFramesPerScope) + 4) {
            frames.save(NSRect(x: 0, y: 0, width: 100 + CGFloat(id), height: 100), for: NodeId(id))
        }
        let stored = try #require(suite.defaults.array(forKey: SurfaceFrameStore.key(forScope: "connection-A")))
        #expect(stored.count == SurfaceFrameStore.maximumFramesPerScope)
        #expect(frames.frame(for: Self.surface) == nil && frames.frame(for: NodeId(100)) == nil, "the oldest are gone")
        #expect(frames.frame(for: NodeId(119)) != nil)
    }

    // MARK: - c: screens that are gone, and lifetimes

    /// A frame remembered in this session is used only while it is on a screen: after the
    /// screen was unplugged a remount, and a renderer that takes the session over, open the
    /// window where one without that memory would.
    @Test
    func aRememberedFrameThatIsOnNoScreenIsNotUsed() throws {
        let external = NSRect(x: 5000, y: 0, width: 1600, height: 1000)
        let onExternal = NSRect(x: 5200, y: 100, width: 700, height: 480)
        let operations = Self.tree(preferred: Size(width: 900, height: 600), toolbar: true)
        let launch = try Launch(operations, screens: [Self.screen, external])
        defer { launch.close() }
        launch.userSetsFrame(onExternal)
        try launch.renderer.mount(store: launch.store)
        #expect(launch.window.frame == onExternal, "its screen is still there")

        let presentation = launch.renderer.localWindowPresentation
        launch.renderer.screenVisibleFrames = { [Self.screen] }
        try launch.renderer.mount(store: launch.store)
        #expect(Self.screen.contains(launch.window.frame) && launch.contentSize == NSSize(width: 900, height: 600), "\(launch.window.frame)")

        // Adopted from the renderer of the connection's previous session.
        let successor = LayoutRenderer()
        successor.screenVisibleFrames = { [Self.screen] }
        successor.adoptLocalWindowPresentation(presentation)
        try successor.mount(store: launch.store)
        let window = try #require(successor.registry.handle(for: Self.surface)?.window)
        defer { window.close() }
        #expect(Self.screen.contains(window.frame), "\(window.frame)")
    }

    /// A renderer whose window is closed by its owner takes its observers with it.
    @Test
    func theFrameObserversEndWithTheirRenderer() async throws {
        weak var renderer: LayoutRenderer?
        weak var observer: SurfaceFrameObserver?
        let suite = try Suite()
        defer { suite.remove() }
        try autoreleasepool {
            let launch = try Launch(Self.tree(preferred: nil), frames: suite.frames(scope: "connection-A"))
            renderer = launch.renderer
            observer = launch.renderer.frameObservers.values.first
            try #require(observer != nil)
            launch.close()
        }
        // The mount's own task holds the renderer until it has run.
        for _ in 0..<200 where renderer != nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(renderer == nil)
        #expect(observer == nil, "nothing else keeps the registration")
    }
}
