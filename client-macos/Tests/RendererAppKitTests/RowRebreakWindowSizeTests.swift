// RowRebreakWindowSizeTests.swift
// RendererAppKitTests
//
// PX-073-G15 (§12.2, §22.4, §23): a commit that makes a wrapping Row need fewer lines and shows
// other content in their place does not enlarge the window. AppKit solves a window's size from
// the constraints before it lays a view out; a Row that broke its lines again only in its layout
// pass still held the old number of lines then, and the window kept the size it was given.
import AppKit
import Testing
@testable import RendererAppKit
import SemanticModel

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct RowRebreakWindowSizeTests {
    typealias L = LayoutChangeContinuityTests
    typealias Op = SemanticModel.Operation

    static let row = NodeId(10), rates = NodeId(13), band = NodeId(20)
    static let long = "Disk 420.0 KiB/s read and 5.1 MiB/s written"

    static func box(_ id: NodeId, _ parent: NodeId, height: Double, _ extra: [(PropertyRef, Value)] = []) -> Op {
        L.node(id, .column, parent, [
            (.minimumSize, .size(Size(width: 100, height: height))), (.maximumSize, .size(Size(width: 4000, height: height))),
        ] + extra)
    }

    @Test
    func showingContentWhereARowNeedsOneLineLessKeepsTheWindowsSize() async throws {
        let collapsed: (PropertyRef, Value) = (.visibility, .enumToken(.visibilityCollapsed))
        let h = try L.Harness([
            L.node(1, .surface, nil, [L.fill]),
            L.node(2, .column, 1, [L.fill, (.grow, .float64(1))]),
            L.node(Self.row, .row, 2, []),
            L.text(11, Self.row, "CPU 25.8% of four processors"),
            L.text(12, Self.row, "Memory 2.9 GiB of 7.4 GiB"),
            L.text(Self.rates, Self.row, Self.long),
            Self.box(Self.band, 2, height: 16, [collapsed]),
            Self.box(30, 2, height: 200),
        ], size: NSSize(width: 420, height: 200), shown: true)
        defer { h.tearDown() }
        let window = h.window
        let row = try #require(try h.view(Self.row) as? WrappingRowView)
        // As small as the content allows with the Row on two lines.
        h.resize(to: NSSize(width: 420, height: 1))
        window.layoutIfNeeded()
        #expect(row.lines.count == 2)
        let size = window.frame.size

        for round in 0..<3 {
            // Showing the band takes the place of the second line: one transaction, then AppKit's
            // own pass of the window (not only of its content view).
            try h.commit([
                .setProperty(id: Self.band, property: .visibility, value: .enumToken(.visibilityVisible)),
                .setProperty(id: Self.rates, property: .text, value: .string("")),
            ])
            window.layoutIfNeeded()
            #expect(row.lines.count == 1, "round \(round)")
            #expect(window.frame.size == size, "round \(round): shown, \(window.frame.size) for \(size)")
            try h.commit([
                .setProperty(id: Self.band, property: .visibility, value: .enumToken(.visibilityCollapsed)),
                .setProperty(id: Self.rates, property: .text, value: .string(Self.long)),
            ])
            window.layoutIfNeeded()
            #expect(row.lines.count == 2, "round \(round)")
            #expect(window.frame.size == size, "round \(round): hidden, \(window.frame.size) for \(size)")
        }
    }
}
