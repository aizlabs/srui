//
// TextInputWidthHintTests.swift
// RendererAppKitTests
//
// PX-073-G15 (§10, §22.4): a TextInput's `maximum_size` narrower than a field's least width.
//
// A TextInput in content is at least 180 points wide. That least width was a required
// constraint, so a `maximum_size` hint below it (a field for a few digits) could not hold: the
// row placed the field at the hinted width and the field stayed 180 points wide, under the
// control after it. The least width now gives way to the hint.
//
//  - A hinted field in a Row is as wide as its hint and ends before the next child starts.
//  - A field without a hint keeps its least width.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct TextInputWidthHintTests {
    static let surface = SplitRenderingTests.surfaceID
    static let column = NodeId(2), row = NodeId(3)
    static let narrow = NodeId(4), button = NodeId(5), plain = NodeId(6), spacer = NodeId(7)

    @Test
    func aFieldNarrowerThanItsLeastWidthByHintDoesNotReachUnderItsNeighbour() throws {
        let (renderer, _, _) = try LayoutFitTests.mounted([
            .createNode(id: Self.surface, nodeType: .surface),
            LayoutFitTests.node(Self.column, .column, Self.surface, [LayoutFitTests.fill]),
            LayoutFitTests.node(Self.row, .row, Self.column),
            LayoutFitTests.node(Self.narrow, .textInput, Self.row, [
                (.placeholder, .string("PID")), (.maximumSize, .size(Size(width: 96, height: 65535))),
            ]),
            LayoutFitTests.button(Self.button, Self.row, "Go to PID"),
            LayoutFitTests.node(Self.plain, .textInput, Self.row, [(.placeholder, .string("Name"))]),
            LayoutFitTests.node(Self.spacer, .spacer, Self.row, [(.grow, .float64(1))]),
        ])
        defer { renderer.registry.handle(for: Self.surface)?.window?.close() }
        let frames = LayoutFitTests.frames(renderer)
        let narrow = try #require(frames[Self.narrow]), button = try #require(frames[Self.button])
        let plain = try #require(frames[Self.plain])
        #expect(narrow.width <= 96.5 && narrow.width > 40, "the hinted field is as wide as its hint: \(narrow)")
        #expect(narrow.maxX <= button.minX + 0.5, "it ends before the button starts: \(narrow) then \(button)")
        #expect(button.maxX <= plain.minX + 0.5, "\(button) then \(plain)")
        #expect(plain.width >= ControlFactory.textInputLeastWidth - 0.5, "a field without a hint keeps its least width: \(plain)")
    }
}
