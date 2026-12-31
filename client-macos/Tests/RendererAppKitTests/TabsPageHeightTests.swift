//
// TabsPageHeightTests.swift
// RendererAppKitTests
//
// PX-073-G15 R13 (§10, §22.4): a Tabs page keeps its lines' height.
//
// Every page of a Tabs is as tall as the page area. In a Scroll nothing else gives that area a
// height, and a page's content used to be pinned to the page's bottom by a required equality:
// a short page's Text (hugging 750) then held the area to its own height and the tall page's
// lines were crushed to nothing. A page's content must end inside its page and fills it only
// when it can stretch.
//
//  - Two pages of unequal height in a Scroll: every line of both pages keeps its natural
//    height, whichever page is shown.
//  - A page whose content can stretch (a Table; a Split of a Table and a Scroll) still fills the
//    Tabs when the Tabs is given more height than the content needs.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct TabsPageHeightTests {
    static let surface = SplitRenderingTests.surfaceID
    static let tabs = NodeId(5)
    static let shortPage = NodeId(50)
    static let tallPage = NodeId(51)
    static let tallLines = 60

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    @Test
    func everyLineOfAShortAndATallPageKeepsItsHeightInAScroll() throws {
        let scroll = NodeId(4)
        var operations: [SemanticModel.Operation] = [
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(scroll, .scroll, Self.surface, [(.grow, .float64(1))]),
            Self.node(Self.tabs, .tabs, scroll, [(.label, .string("Pages"))]),
            Self.node(Self.shortPage, .column, Self.tabs, [(.label, .string("Short"))]),
            Self.node(NodeId(500), .text, Self.shortPage, [(.text, .string("One line"))]),
            Self.node(Self.tallPage, .column, Self.tabs, [(.label, .string("Tall"))]),
        ]
        let lines = (0..<Self.tallLines).map { NodeId(1000 + UInt64($0)) }
        for (index, id) in lines.enumerated() {
            operations.append(Self.node(id, .text, Self.tallPage, [(.text, .string("Line \(index)"))]))
        }
        let (renderer, _, layout) = try LayoutFitTests.mounted(operations)
        defer { renderer.registry.handle(for: Self.surface)?.window?.close() }
        let tabsView = try #require(renderer.registry.view(for: Self.tabs) as? SemanticTabsView)
        func expectEveryLineWhole(_ what: String) throws {
            for id in [NodeId(500)] + lines {
                let field = try #require(renderer.registry.view(for: id) as? NSTextField)
                let natural = field.intrinsicContentSize.height
                let height = field.alignmentRect(forFrame: field.frame).height
                #expect(natural > 0 && height >= natural - 0.5, "\(what): line \(id) is \(height) of \(natural)")
                if height < natural - 0.5 { return }
            }
            // The tall page is as tall as its lines together, so the Scroll scrolls it.
            let tall = try #require(renderer.registry.view(for: Self.tallPage))
            let line = try #require(renderer.registry.view(for: lines[0]) as? NSTextField).intrinsicContentSize.height
            #expect(tall.frame.height >= CGFloat(Self.tallLines) * line - 0.5, "\(what): the tall page is \(tall.frame.height)")
        }
        #expect(tabsView.shownPageID == Self.shortPage)
        try expectEveryLineWhole("the short page shown")
        tabsView.setSelectedPage(Self.tallPage)
        layout()
        #expect(tabsView.shownPageID == Self.tallPage)
        try expectEveryLineWhole("the tall page shown")
        tabsView.setSelectedPage(Self.shortPage)
        layout()
        try expectEveryLineWhole("the short page shown again")
        // The short page's content stays at the top of its page at its own height.
        let short = try #require(renderer.registry.view(for: Self.shortPage))
        let page = try #require(short.superview as? TabsPageView)
        #expect(abs(short.frame.maxY - page.bounds.maxY) < 0.5 || abs(short.frame.minY - page.bounds.minY) < 0.5)
        #expect(short.frame.height < page.bounds.height - 1, "it is not stretched to the tall page's height")
        #expect(LayoutFitTests.brokenRequiredConstraints(under: tabsView).isEmpty)
    }

    /// A page whose content can stretch fills a Tabs that is given more height than it needs.
    @Test(arguments: [false, true])
    func aPageThatCanStretchStillFillsTheTabs(split: Bool) throws {
        let (page, table, pane) = (NodeId(50), NodeId(500), NodeId(60))
        let rows = Value.list((0..<5).map { .string("process \($0)") })
        var operations: [SemanticModel.Operation] = [
            .createNode(id: Self.surface, nodeType: .surface),
            Self.node(NodeId(4), .column, Self.surface, [LayoutFitTests.fill, (.grow, .float64(1))]),
            Self.node(Self.tabs, .tabs, NodeId(4), [(.label, .string("Pages")), (.grow, .float64(1))]),
        ]
        if split {
            // The page is a Split of a Table and a Scroll.
            operations += [
                Self.node(page, .split, Self.tabs, [(.label, .string("Processes"))]),
                Self.node(table, .table, page, [(.items, rows), (.grow, .float64(1))]),
                Self.node(pane, .scroll, page),
                Self.node(NodeId(61), .text, pane, [(.text, .string("Details"))]),
            ]
        } else {
            operations += [
                Self.node(page, .column, Self.tabs, [(.label, .string("Processes")), LayoutFitTests.fill]),
                Self.node(table, .table, page, [(.items, rows), (.grow, .float64(1))]),
            ]
        }
        let (renderer, _, _) = try LayoutFitTests.mounted(operations)
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)
        defer { window.close() }
        window.setContentSize(NSSize(width: 760, height: 900))
        window.contentView?.layoutSubtreeIfNeeded()
        window.contentView?.layoutSubtreeIfNeeded()
        let content = try #require(renderer.registry.view(for: page))
        let pageView = try #require(content.superview as? TabsPageView)
        let tableView = try #require(renderer.registry.view(for: table))
        #expect(pageView.bounds.height > 500, "the Tabs took the window's height: \(pageView.bounds)")
        #expect(abs(content.frame.height - pageView.bounds.height) < 0.5, "the page's content fills the page: \(content.frame)")
        // The Table took the height its five rows do not need.
        #expect(tableView.frame.height > pageView.bounds.height - 60, "the table stretched: \(tableView.frame)")
        #expect(LayoutFitTests.brokenRequiredConstraints(under: pageView).isEmpty)
    }
}
