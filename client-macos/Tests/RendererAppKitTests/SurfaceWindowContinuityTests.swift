//
// SurfaceWindowContinuityTests.swift
// RendererAppKitTests
//
// PX-073-G07: a remount that rebuilds a session's windows (a resume's or a replacement's snapshot,
// §18) keeps each Surface window's frame and each Split's divider, which are local presentation
// state (§7.6 "resize locally", §22.5). A store with no roots between two trees (a REPLACED reset,
// a fresh WELCOME) keeps both; the next tree without the node drops them; another renderer of the
// same saved connection can adopt them.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct SurfaceWindowContinuityTests {
    static let surfaceID = NodeId(1)
    static let splitID = NodeId(2)
    static let paneA = NodeId(10)
    static let paneB = NodeId(11)

    static func tree(surface: NodeId = surfaceID) throws -> SemanticStore {
        var store = SemanticStore()
        let operations: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface, properties: [(.label, .string("Process Explorer"))]),
            .createNode(id: splitID, nodeType: .split, parentID: surface, properties: [(.splitAxis, .enumToken(.splitAxisStacked))]),
            .createNode(id: paneA, nodeType: .text, parentID: splitID, properties: [(.text, .string("panels"))]),
            .createNode(id: paneB, nodeType: .text, parentID: splitID, properties: [(.text, .string("processes"))]),
        ]
        for operation in operations {
            try operation.apply(to: &store)
        }
        return store
    }

    static func window(_ renderer: LayoutRenderer, _ id: NodeId = surfaceID) throws -> NSWindow {
        try #require(renderer.registry.handle(for: id)?.window)
    }

    static func split(_ renderer: LayoutRenderer) throws -> SemanticSplitView {
        try #require(renderer.registry.view(for: splitID) as? SemanticSplitView)
    }

    static func layout(_ renderer: LayoutRenderer) throws {
        try window(renderer).contentView?.layoutSubtreeIfNeeded()
        try split(renderer).layoutSubtreeIfNeeded()
    }

    /// The user's geometry: a window moved and resized away from the default 440x320 centred one,
    /// and the divider dragged (as NSSplitView's own drag tracking lands it).
    static func placeByUser(_ renderer: LayoutRenderer) throws -> (frame: NSRect, divider: CGFloat) {
        let window = try window(renderer)
        window.setFrame(NSRect(x: 60, y: 50, width: 1_100, height: 760), display: false)
        try layout(renderer)
        let split = try split(renderer)
        let before = try #require(split.positionOfDivider(at: 0))
        split.setPosition(before + 210, ofDividerAt: 0)
        try layout(renderer)
        let divider = try #require(split.positionOfDivider(at: 0))
        #expect(abs(divider - (before + 210)) < 1, "the drag moved the divider: \(before) -> \(divider)")
        #expect(renderer.controlFactory.splitProportionMemory[splitID] != nil, "a user's move is remembered")
        return (window.frame, divider)
    }

    static func expectPlaced(_ renderer: LayoutRenderer, _ placed: (frame: NSRect, divider: CGFloat), _ step: String) throws {
        let window = try window(renderer)
        try layout(renderer)
        #expect(window.frame == placed.frame, "\(step): frame \(window.frame) != \(placed.frame)")
        let divider = try #require(try split(renderer).positionOfDivider(at: 0))
        #expect(abs(divider - placed.divider) < 1.5, "\(step): divider \(divider) != \(placed.divider)")
    }

    static func close(_ renderer: LayoutRenderer) {
        for handle in renderer.registry.surfaceHandles {
            handle.window?.close()
        }
    }

    @Test("a remount rebuilds the Surface window at its predecessor's frame and the Split at its divider")
    func remountKeepsFrameAndDivider() throws {
        let renderer = LayoutRenderer()
        defer { Self.close(renderer) }
        let store = try Self.tree()
        try renderer.mount(store: store)
        let fresh = try Self.window(renderer)
        #expect(fresh.contentRect(forFrameRect: fresh.frame).size == NSSize(width: 440, height: 320), "the default size")
        let placed = try Self.placeByUser(renderer)

        // A resume's snapshot (RESYNC_REQUIRED{SAME_SESSION}) remounts the whole tree.
        try renderer.mount(store: store)
        let rebuilt = try Self.window(renderer)
        #expect(rebuilt !== fresh, "the remount rebuilt the window")
        try Self.expectPlaced(renderer, placed, "after a remount")
        #expect(renderer.surfaceFrameMemory[Self.surfaceID] == placed.frame)
    }

    @Test("an empty store between two trees keeps the frame and divider; a tree without the node drops them")
    func emptyGapKeepsAndNextTreePrunes() throws {
        let renderer = LayoutRenderer()
        defer { Self.close(renderer) }
        let store = try Self.tree()
        try renderer.mount(store: store)
        let placed = try Self.placeByUser(renderer)

        // A REPLACED decision resets the replica and mounts the empty store: every window closes.
        let old = try Self.window(renderer)
        try renderer.mount(store: SemanticStore())
        #expect(renderer.registry.surfaceHandles.isEmpty && !old.isVisible)
        #expect(renderer.surfaceFrameMemory[Self.surfaceID] == placed.frame)
        #expect(renderer.controlFactory.splitProportionMemory[Self.splitID] != nil)

        // The replacement incarnation's snapshot rebuilds the same window where it was.
        try renderer.mount(store: store)
        try Self.expectPlaced(renderer, placed, "after a replacement")

        // A tree without that Surface and Split drops what was remembered for them.
        var other = SemanticStore()
        try SemanticModel.Operation.createNode(id: NodeId(7), nodeType: .surface).apply(to: &other)
        try renderer.mount(store: other)
        #expect(Set(renderer.surfaceFrameMemory.keys).isSubset(of: [NodeId(7)]))
        #expect(renderer.surfaceFrameMemory[Self.surfaceID] == nil)
        #expect(renderer.controlFactory.splitProportionMemory.isEmpty)
    }

    @Test("another renderer of the same connection adopts the frame and divider")
    func adoptedPresentationReachesANewRenderer() throws {
        let previous = LayoutRenderer()
        defer { Self.close(previous) }
        let store = try Self.tree()
        try previous.mount(store: store)
        let placed = try Self.placeByUser(previous)
        let presentation = previous.localWindowPresentation
        #expect(presentation.surfaceFrames[Self.surfaceID] == placed.frame, "an open window's frame is included")

        let next = LayoutRenderer()
        defer { Self.close(next) }
        next.adoptLocalWindowPresentation(presentation)
        try next.mount(store: store)
        try Self.expectPlaced(next, placed, "in the adopting renderer")

        // Without adoption the new renderer opens at the default.
        let unrelated = LayoutRenderer()
        defer { Self.close(unrelated) }
        try unrelated.mount(store: store)
        #expect(try Self.window(unrelated).frame != placed.frame)
    }
}
