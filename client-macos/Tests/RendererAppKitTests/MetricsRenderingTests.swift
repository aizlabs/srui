//
// MetricsRenderingTests.swift
// RendererAppKitTests
//
// Native evidence for the `io.github.aizlabs.srui.metrics/1` renderer (PX-073; `metrics-profile.md`
// sections 3.2 N2, 5, 8, 9, 13; D1 §11.1, §12.2, §22.8). Every PX-071 fixture runs through the real
// generic apply and the real `ExtensionMountResolver` as a base client and as a capable one; the
// rest mounts fixture replicas in real Surface windows and checks the native views: fallback
// suppression, gaps drawn as gaps (never zero, never bridged), layout at several window sizes and
// display cadences with nothing sent, reduced motion, in-place updates, the crosshair, and the A2
// accessibility tree (units, current values, series names, unavailable state).
//

import AppKit
import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing
@testable import RendererAppKit

private let ns = MetricsFixtures.namespace

extension MetricsReadoutPanel {
    /// A panel of a test's own, over seen windows of the active application, and no pointer: the
    /// test process is never the active application, and the real pointer is the person's.
    static func pinned() -> MetricsReadoutPanel {
        let panel = MetricsReadoutPanel()
        panel.surroundings.pointer = { nil }
        panel.surroundings.applicationIsActive = { true }
        panel.surroundings.windowIsSeen = { _ in true }
        panel.surroundings.windowIsUnderPointer = { _, _ in true }
        let everywhere = NSRect(x: -100_000, y: -100_000, width: 200_000, height: 200_000)
        panel.surroundings.screens = { [(everywhere, everywhere)] }
        return panel
    }
}

extension MetricsGraphView {
    /// Puts the pinned pointer on `point` of the graph, whose window is in front there, without an
    /// event.
    func point(at point: NSPoint?) {
        let screen = point.flatMap { window?.convertPoint(toScreen: convert($0, to: nil)) }
        panel.surroundings.pointer = { screen }
        panel.surroundings.windowIsUnderPointer = { [weak window] over, _ in over === window }
    }

    /// Moves the pointer to `x` of the plot, or to just inside its nearest edge.
    func movePointer(toViewX x: CGFloat) {
        let place = NSPoint(x: min(max(x, plotRect.minX), plotRect.maxX - 0.01), y: plotRect.midY)
        point(at: place)
        mouseMoved(with: NSEvent.mouseEvent(
            with: .mouseMoved, location: convert(place, to: nil), modifierFlags: [], timestamp: 0, windowNumber: 0,
            context: nil, eventNumber: 0, clickCount: 0, pressure: 0
        )!)
    }
}

@MainActor
final class MetricsHarness {
    let renderer = AppKitRenderer()
    let panel = MetricsReadoutPanel.pinned()
    var store: SemanticStore
    var interactions: [SemanticInteraction] = []
    var rangeRequests: [CollectionRangeRequest] = []
    var terminalTraffic = 0

    init(store: SemanticStore, capable: Bool) throws {
        self.store = store
        renderer.controlFactory.metricsUTCOffsetSeconds = 0
        renderer.controlFactory.metricsReadoutPanel = panel
        if capable {
            try renderer.registerMetricsTypes(namespace: ns)
        }
        renderer.onInteraction = { [weak self] in self?.interactions.append($0) }
        renderer.onCollectionRangeRequest = { [weak self] in self?.rangeRequests.append($0) }
        renderer.onTerminalInput = { [weak self] _, _ in self?.terminalTraffic += 1 }
        renderer.onTerminalResize = { [weak self] _, _, _, _, _ in self?.terminalTraffic += 1 }
        try renderer.attach(store: store)
        place(NSSize(width: 720, height: 520))
    }

    convenience init(fixture: String, capable: Bool) throws {
        try self.init(store: try MetricsFixtures.capableSetupState(fixture).0, capable: capable)
    }

    /// Everything the renderer could send toward the server.
    var sent: Int { interactions.count + rangeRequests.count + terminalTraffic }
    var window: NSWindow { renderer.registry.handle(for: NodeId(1))!.window! }

    func view(_ id: UInt64) -> NSView? { renderer.registry.handle(for: NodeId(id))?.view }
    func graph(_ id: UInt64 = 10) -> MetricsGraphView? { view(id) as? MetricsGraphView }
    func gauge(_ id: UInt64 = 40) -> MetricsGaugeView? { view(id) as? MetricsGaugeView }

    func place(_ size: NSSize) {
        window.setContentSize(size)
        window.setFrameOrigin(.zero)
        window.contentView?.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
    }

    func commit(_ operations: [StoreOperation]) throws -> [DirtyClassification] {
        let applier = TransactionApplier(store: store)
        guard case .success = applier.apply(baseRevision: store.revision, operations: operations) else {
            throw MetricsFixtureError.malformed("commit refused")
        }
        let next = applier.store
        let classifications = try renderer.apply(
            transaction: Transaction(baseRevision: store.revision, operations: operations),
            newStore: next
        )
        store = next
        return classifications
    }
}

/// The operations a server emits for one more read of fixture 01's CPU series (append the sample,
/// mirror it in the fallback; the window is 15 minutes, so nothing is evicted).
private func appendCPU(offset: UInt64, value: Double, row: UInt64, time: String) -> [StoreOperation] {
    [
        .modelInsert(id: ModelId(101), index: 5, items: [ModelItem(itemID: ItemId(offset), value: .float64(value))]),
        .modelInsert(id: ModelId(119), index: 5, items: [ModelItem(
            itemID: ItemId(row),
            value: .list([.string("CPU busy"), .string(time), .string(MetricsFormat.value(value, unit: .percent))])
        )]),
    ]
}

@MainActor
private func descendants(of view: NSView) -> [NSView] {
    view.subviews + view.subviews.flatMap(descendants(of:))
}

/// Walks the accessibility tree from a window's content view the way an assistive client does:
/// through `accessibilityChildren()` only.
@MainActor
private func accessibilityTree(from root: Any) -> [Any] {
    var out: [Any] = []
    var pending: [Any] = [root]
    while let element = pending.popLast() {
        out.append(element)
        if let view = element as? NSView, let children = view.accessibilityChildren() {
            pending.append(contentsOf: children)
        } else if let node = element as? NSAccessibilityElement, let children = node.accessibilityChildren() {
            pending.append(contentsOf: children)
        }
    }
    return out
}

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct MetricsRenderingTests {
    @Test("Every fixture: a base client mounts the fallback through the real resolver; a capable one mounts natively")
    func baseAndCapableMountOutcomesOnEveryFixture() throws {
        var baseOutcomes: [String: Int] = [:]
        for name in try MetricsFixtures.names() {
            let fixture = try MetricsFixtures.load(name)
            let base = ExtensionMountResolver()
            let capable = ExtensionMountResolver()
            try capable.register(typeRef: ns.gauge, kind: .metricsGauge)
            try capable.register(typeRef: ns.seriesGraph, kind: .metricsSeriesGraph)
            var baseStore = SemanticStore()
            for (index, ops) in try MetricsFixtures.setupTransactions(fixture).enumerated() {
                let applier = TransactionApplier(store: baseStore)
                guard case .success = applier.apply(baseRevision: baseStore.revision, operations: ops) else {
                    Issue.record("\(name): setup \(index) applies generically")
                    return
                }
                baseStore = applier.store
                try base.validateMountableExtensions(in: baseStore)
            }
            let capableStore = try MetricsFixtures.capableSetupState(name).0
            var comparable = SemanticStore(limits: capableStore.limits, revision: baseStore.revision)
            comparable.commitStaging(capableStore, newRevision: baseStore.revision)
            #expect(comparable == baseStore, "\(name): both clients hold the same replica after setup")
            try capable.validateMountableExtensions(in: capableStore)
            for node in [10, 20, 40].compactMap({ capableStore.getNode(NodeId(UInt64($0))) }) {
                if case .native = capable.decision(for: node, in: capableStore) {} else {
                    Issue.record("\(name): capable decision for \(node.id) is native")
                }
                if case .fallback(let roots) = base.decision(for: node, in: baseStore) {
                    #expect(roots == node.orderedChildren, "\(name): base fallback roots are the standard child")
                } else {
                    Issue.record("\(name): base decision for \(node.id) is .fallback(roots:)")
                }
            }

            for testCase in (fixture["cases"] as? [[String: Any]]) ?? [] {
                let caseName = testCase["name"] as! String
                let want = (testCase["expect"] as! [String: Any])["base"] as! String
                let ops = try MetricsFixtures.operations(testCase["ops"])
                let applier = TransactionApplier(store: baseStore)
                let got: String
                switch applier.apply(baseRevision: baseStore.revision, operations: ops) {
                case .failure(let error):
                    got = "generic:\(error.conformanceCode ?? "\(error)")"
                case .success:
                    do {
                        try base.validateMountableExtensions(in: applier.store)
                        got = "accept"
                    } catch ExtensionMountError.unsupportedExtensionWithoutFallback {
                        got = "generic:unsupported_extension_without_fallback"
                    } catch {
                        got = "generic:\(error)"
                    }
                    for state in (testCase["base_state"] as? [[String: Any]]) ?? [] {
                        let model = try #require(applier.store.getModel(ModelId((state["model"] as! NSNumber).uint64Value)))
                        #expect(model.itemCount == (state["item_count"] as! NSNumber).uint64Value, "\(name) \(caseName): base item_count")
                        #expect(UInt64(model.cachedItemCount) == (state["cached"] as! NSNumber).uint64Value, "\(name) \(caseName): base cached")
                    }
                }
                #expect(got == want, "\(name) case \(caseName) (base)")
                baseOutcomes[got, default: 0] += 1
            }
        }
        #expect(baseOutcomes == ["accept": 73, "generic:unsupported_extension_without_fallback": 1])
    }

    @Test("A capable renderer mounts native views and suppresses the fallback; a base one mounts it")
    func nativeSuppressesFallbackAndBaseMountsIt() throws {
        let capable = try MetricsHarness(fixture: "07-unsupported-client-fallback.json", capable: true)
        #expect(capable.graph() != nil)
        #expect(capable.gauge() != nil)
        #expect(capable.view(11) == nil, "the fallback Table is suppressed")
        #expect(capable.view(41) == nil, "the gauge's fallback Text is suppressed")
        #expect(capable.graph()?.snapshot?.series.map(\.label) == ["Receive", "br-4f1c2d3e5a6b rx"])

        let base = try MetricsHarness(fixture: "07-unsupported-client-fallback.json", capable: false)
        #expect(base.graph() == nil && base.gauge() == nil)
        let table = try #require(base.view(11))
        let tableView = try #require(([table] + descendants(of: table)).compactMap { $0 as? NSTableView }.first)
        #expect(tableView.numberOfRows == 2, "the fallback Table shows the published rows")
        let text = try #require(base.view(41) as? NSTextField)
        #expect(text.stringValue == "CPU: 37.4% busy of 8 logical CPUs, every 1 s")
        #expect(capable.sent == 0 && base.sent == 0)
    }

    @Test("Gaps are drawn as gaps: never zero, never bridged; a real zero is a point at zero")
    func gapsAreGapsNeverZero() throws {
        // Fixture 04: warming_up, 1.2 MiB/s, paused, warming_up, 85 KiB/s, collector_error.
        let network = try MetricsHarness(fixture: "04-gaps-and-staleness.json", capable: true)
        let layout = try #require(network.graph()?.currentLayout())
        let series = try #require(layout.series.first)
        #expect(series.segments.map(\.count) == [1, 1], "two separated one-point segments, no line across 2000-6000")
        #expect(series.gaps.map(\.reason) == [.warmingUp, .paused, .warmingUp, .collectorError])
        let paused = series.gaps[1]
        let pointXs = series.segments.flatMap { $0 }.map(\.x)
        #expect(!pointXs.contains { $0 > paused.startX && $0 < series.gaps[2].endX }, "nothing is drawn inside the outage")
        #expect(series.gaps.last?.endX == layout.width, "the ongoing error lasts to the right edge, the newest offset")
        #expect(layout.rightOffset == 7000)
        // The gauge is warming up: no figure, so no level and no zero.
        let gauge = try #require(network.gauge())
        #expect(gauge.snapshot?.value == nil)
        #expect(gauge.snapshot?.displayText == "warming up")
        network.place(NSSize(width: 720, height: 521))
        gauge.display()
        #expect(gauge.lastFilledSegments == nil)

        // Fixture 01: warming_up at 0, then 12.5, 37.4, 100.0 and a real 0.0.
        let cpu = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let cpuLayout = try #require(cpu.graph()?.currentLayout())
        let line = try #require(cpuLayout.series.first)
        // Interval samples are steps: 12.5 at its own offset (after the gap), then 37.4, 100.0
        // and 0.0 each held over the interval that ends at its offset (spec 5.2).
        #expect(line.segments.count == 1 && line.segments[0].count == 7)
        #expect(line.segments[0].last?.y == 0, "the measured 0.0% is drawn at zero")
        #expect(line.segments[0].first?.y == 0.125 * cpuLayout.height)
        #expect(line.gaps.count == 1 && line.gaps[0].startX < line.segments[0][0].x, "the warming-up start is a gap, not a point")
    }

    @Test("The same series lays out independently at every window size; resizing sends nothing")
    func sizesAreLocalAndSendNothing() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        var normalized: [[[Double]]] = []
        for size in [NSSize(width: 900, height: 600), NSSize(width: 480, height: 360), NSSize(width: 1400, height: 900)] {
            let draws = graph.drawCount
            harness.place(size)
            graph.display()
            #expect(graph.drawCount > draws, "a resize redraws locally")
            let layout = try #require(graph.lastLayout)
            #expect(abs(layout.width - Double(graph.plotRect.width)) < 0.001)
            normalized.append(layout.series[0].segments[0].map { [$0.x / layout.width, $0.y / layout.height] })
        }
        for shape in normalized.dropFirst() {
            for (a, b) in zip(shape, normalized[0]) {
                #expect(abs(a[0] - b[0]) < 1e-9 && abs(a[1] - b[1]) < 1e-9, "the same series at every size")
            }
        }
        // A narrow window switches to compact numeric mode locally.
        harness.place(NSSize(width: 150, height: 300))
        graph.display()
        #expect(graph.isCompact)
        #expect(graph.lastLayout == nil)
        #expect(harness.sent == 0, "local resizing sends nothing")
    }

    @Test("A new sample updates the view in place; motion follows the local cadence or reduced motion")
    func cadenceAndReducedMotionAreLocal() throws {
        var finals: [UInt64?] = []
        var frames: [Int] = []
        for (cadence, reduceMotion) in [(30.0, false), (120.0, false), (60.0, true)] {
            let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
            let graph = try #require(harness.graph())
            var now: TimeInterval = 100
            graph.clock = { now }
            graph.displayCadenceHz = cadence
            graph.reduceMotionProvider = { reduceMotion }
            graph.leastScrollDistance = 0
            let classifications = try harness.commit(appendCPU(offset: 5000, value: 42.0, row: 6, time: "08:00:05"))
            let structural = classifications.contains { $0.isStructureAffecting }
            #expect(!structural)
            #expect(harness.graph() === graph, "a new sample updates the same native view")
            #expect(graph.snapshot?.newestOffset == 5000)
            if reduceMotion {
                #expect(!graph.isAnimating, "reduced motion jumps")
                #expect(graph.displayedRightOffset == 5000)
            } else {
                #expect(graph.isAnimating)
                #expect(graph.displayedRightOffset == 4000)
                var count = 0
                while graph.isAnimating {
                    now += 1 / cadence
                    graph.animationTick()
                    count += 1
                    #expect((graph.displayedRightOffset ?? 0) <= 5000, "never right of the newest sample")
                }
                frames.append(count)
            }
            finals.append(graph.displayedRightOffset)
            #expect(harness.sent == 0)
        }
        #expect(finals == [5000, 5000, 5000])
        #expect(frames.count == 2 && frames[1] > frames[0], "a faster local cadence draws more frames of the same data")
    }

    @Test("Accessibility exposes series names, units, current values and unavailable state")
    func accessibilityTreeCarriesTheMeaning() throws {
        let cpu = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let tree = accessibilityTree(from: try #require(cpu.window.contentView))
        let graph = try #require(tree.compactMap { $0 as? MetricsGraphView }.first)
        #expect(graph.isAccessibilityElement())
        #expect(graph.accessibilityRole() == .group)
        #expect(graph.accessibilityLabel() == "CPU history")
        #expect(graph.accessibilityValue() as? String == "CPU busy: 0.0% of 8 logical CPUs, sampled 08:00:04, every 1 s; last 15 minutes")
        let elements = tree.compactMap { $0 as? MetricsAccessibilityElement }
        let byLabel = Dictionary(uniqueKeysWithValues: elements.map { ($0.accessibilityLabel() ?? "", $0.accessibilityValue() as? String ?? "") })
        #expect(byLabel["Primary axis"] == "percent, 0.0% to 100.0%")
        #expect(byLabel["CPU busy"] == "0.0% of 8 logical CPUs, sampled 08:00:04")
        #expect(elements.allSatisfy { ($0.accessibilityParent() as? NSView) === graph })

        // Keyboard reachable: the graph takes focus and the arrow keys read the samples.
        #expect(cpu.window.makeFirstResponder(graph))
        graph.moveCrosshair(by: -1)
        graph.moveCrosshair(by: -1)
        #expect(graph.crosshairDescription == "08:00:03\nCPU busy: 100.0% of 8 logical CPUs, sampled 08:00:03")
        for _ in 0..<5 { graph.moveCrosshair(by: -1) }
        #expect(graph.crosshairDescription == "08:00:00\nCPU busy: warming up 1s, since 08:00:00", "a gap is announced, never read as zero")
        graph.movePointer(toViewX: graph.plotRect.maxX)
        #expect(graph.readout?.rows.map(\.value) == ["0.0% of 8 logical CPUs"])

        // Unavailable state: fixture 04's gauge warms up and its series ends in a collector error.
        let network = try MetricsHarness(fixture: "04-gaps-and-staleness.json", capable: true)
        let networkTree = accessibilityTree(from: try #require(network.window.contentView))
        let gauge = try #require(networkTree.compactMap { $0 as? MetricsGaugeView }.first)
        #expect(gauge.accessibilityLabel() == "CPU")
        #expect(gauge.accessibilityValue() as? String == "CPU: warming up, every 1 s")
        let receive = try #require(networkTree.compactMap { $0 as? MetricsAccessibilityElement }.first { $0.accessibilityLabel() == "Receive, non-loopback interfaces" })
        #expect(receive.accessibilityValue() as? String == "error, since 08:00:07")
        let axis = try #require(networkTree.compactMap { $0 as? MetricsAccessibilityElement }.first { $0.accessibilityLabel() == "Primary axis" })
        #expect(axis.accessibilityValue() as? String == "bytes per second, from zero")
        #expect(cpu.sent == 0 && network.sent == 0)
    }

    @Test("A graph whose epoch is near 2^64 draws, reads and tracks the crosshair without trapping")
    func maximalEpochNeverTraps() throws {
        for epoch in [UInt64.max, UInt64.max - 2500] {
            let store = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json", graphEpoch: epoch)
            let harness = try MetricsHarness(store: store, capable: true)
            let graph = try #require(harness.graph())
            graph.display()
            #expect(graph.lastLayout?.rightOffset == 4000, "axes, the right-edge time label and the lines drew")
            let series = try #require(graph.accessibilityElements.first { $0.accessibilityLabel() == "CPU busy" })
            #expect(series.accessibilityValue() as? String == "0.0% of 8 logical CPUs, sample time unknown")
            graph.movePointer(toViewX: graph.plotRect.maxX)
            #expect(graph.crosshairDescription?.hasPrefix(MetricsFormat.unknownClock) == true)
            #expect(graph.readout?.title == "sample time unknown")
            for _ in 0..<6 { graph.moveCrosshair(by: -1) }
            let first = try #require(graph.crosshairDescription)
            #expect(!first.contains("unknown") && first.contains("warming up 1s, since "), "epoch + 0 is representable: \(first)")
            graph.moveCrosshair(by: 1)
            let second = try #require(graph.crosshairDescription)
            if epoch == .max {
                #expect(second == "\(MetricsFormat.unknownClock)\nCPU busy: 12.5% of 8 logical CPUs, sample time unknown")
            } else {
                #expect(!second.contains("unknown"), "offset 1000 is representable at max - 2500: \(second)")
            }
            graph.movePointer(toViewX: graph.plotRect.minX - 20)
            harness.place(NSSize(width: 150, height: 300))
            graph.display()
            #expect(graph.isCompact)
            #expect(harness.sent == 0)
        }
    }

    // MARK: Secondary axis and legend (PR #132 review, round 2)

    /// Fixture 01 with `count` series in its graph (labels `Series 2`...; one sample each). Built with
    /// the generic store: these tests are about drawing, not validation.
    static func seriesStore(count: Int) throws -> SemanticStore {
        var store = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json").0
        guard count > 1 else { return store }
        let p = { (local: UInt32) in ns.property(local) }
        var ops: [StoreOperation] = []
        for i in 2...count {
            let slot = UInt64(100 + i)
            ops.append(.modelInsert(id: ModelId(100), index: UInt64(i - 1), items: [ModelItem(itemID: ItemId(UInt64(i)), value: .null, properties: [
                (p(17), .string("host/x\(i)")), (p(18), .string("Series \(i)")), (p(19), .string("primary")),
                (p(20), .unsignedInt(slot)), (p(21), .string("interval")), (p(9), .unsignedInt(1000)),
                (p(10), .string("host")), (p(11), .string("host")), (p(1), .string("percent")),
            ])]))
            ops.append(.modelInsert(id: ModelId(slot), index: 0, items: [ModelItem(itemID: ItemId(4000), value: .float64(Double(i)))]))
        }
        try store.apply(ops)
        return store
    }

    private func expectLegendInsideAndAbovePlot(_ graph: MetricsGraphView, _ legend: MetricsLegendLayout, _ what: String) {
        let plot = graph.plotRect
        let rects = legend.entries.map(\.rect) + (legend.moreRect.map { [$0] } ?? [])
        for (index, rect) in rects.enumerated() {
            #expect(graph.bounds.contains(rect), "\(what): legend item \(index) \(rect) inside \(graph.bounds)")
            #expect(rect.minY >= plot.maxY, "\(what): legend item \(index) \(rect) above the plot \(plot)")
            for other in rects[(index + 1)...] {
                #expect(!rect.intersects(other), "\(what): legend items \(rect) and \(other) overlap")
            }
        }
        #expect(plot.height > 0, "\(what): the plot keeps a height")
    }

    @Test("A secondary axis draws its own ticks and unit from its own range; its series are marked")
    func secondaryAxisHasItsOwnTicks() throws {
        let fixture = try MetricsFixtures.load("02-units-and-axes.json")
        var store = try MetricsFixtures.capableSetupState("02-units-and-axes.json").0
        try store.apply(try MetricsFixtures.operations(try MetricsFixtures.caseNamed(fixture, "secondary-axis-with-its-own-unit")["ops"]))
        try store.apply([.modelInsert(id: ModelId(103), index: 0, items: [ModelItem(itemID: ItemId(1000), value: .float64(36))])])
        let harness = try MetricsHarness(store: store, capable: true)
        let graph = try #require(harness.graph())
        graph.display()
        let layout = try #require(graph.lastLayout)
        let secondary = try #require(layout.secondaryRange)
        #expect(secondary.lower == 0 && secondary.upper == 100, "the share axis's own range")
        let labels = graph.lastTickLabels
        #expect(labels.secondary.count == labels.primary.count && !labels.secondary.isEmpty)
        let ticks = labels.secondary.count - 1
        let expected = (0...ticks).map { MetricsFormat.value(Double($0) / Double(ticks) * 100, unit: .percent) }
        #expect(labels.secondary == expected, "computed from the secondary range in its unit")
        #expect(labels.primary.allSatisfy { $0.hasSuffix("B") }, "the primary axis keeps bytes: \(labels.primary)")
        #expect(labels.primary != labels.secondary)
        #expect(abs(graph.plotRect.maxX - (graph.bounds.width - MetricsGraphView.secondaryAxisMargin)) < 0.001, "room for the right-hand ticks")
        let legend = try #require(graph.lastLegend)
        #expect(legend.entries.map(\.axis) == [.primary, .primary, .secondary])
        #expect(legend.entries.map(\.shownLabel) == ["Memory used", "Swap used", "Memory share (right)"])
        #expect(harness.sent == 0)
    }

    @Test("The legend names every series with its trace style for 1, 3 and 18 series")
    func legendMatchesTraceStyles() throws {
        for count in [1, 3, 18] {
            let harness = try MetricsHarness(store: try Self.seriesStore(count: count), capable: true)
            harness.place(NSSize(width: 1000, height: 700))
            let graph = try #require(harness.graph())
            graph.display()
            let legend = try #require(graph.lastLegend)
            let styles = (0..<count).map { MetricsSeriesStyle.forSeries(at: $0) }
            #expect(legend.hiddenCount == 0 && legend.moreRect == nil, "\(count) series fit at \(graph.bounds.size)")
            #expect(legend.entries.map(\.style) == styles, "legend swatches")
            #expect(graph.lastTraceStyles == styles, "trace styles equal the legend's")
            let labels = ["CPU busy"] + (count > 1 ? (2...count).map { "Series \($0)" } : [])
            #expect(legend.entries.map(\.fullLabel) == labels)
            #expect(legend.entries.map(\.shownLabel) == labels, "no axis mark without a secondary axis")
            #expect(Set(styles.map { "\($0.colorIndex) \($0.dashed)" }).count == count, "every series' style differs")
            if count == 18 {
                #expect(styles[11].dashed == false && styles[12].dashed && styles[17].dashed)
            }
            expectLegendInsideAndAbovePlot(graph, legend, "\(count) series")
            #expect(harness.sent == 0)
        }
    }

    @Test("At small sizes the legend stays above the plot and collapses to a +N more item")
    func legendCollapsesAtSmallSizes() throws {
        let harness = try MetricsHarness(store: try Self.seriesStore(count: 18), capable: true)
        let graph = try #require(harness.graph())
        var sawOverflow = false
        for size in [NSSize(width: 420, height: 260), NSSize(width: 330, height: 200), NSSize(width: 260, height: 170)] {
            harness.place(size)
            graph.display()
            guard !graph.isCompact else { continue }
            let legend = try #require(graph.lastLegend)
            #expect(legend.entries.count + legend.hiddenCount == 18, "\(graph.bounds.size): every series is shown or counted")
            #expect(legend.height <= graph.bounds.height / 3 + MetricsGraphView.legendRowHeight + 2)
            if legend.hiddenCount > 0 {
                sawOverflow = true
                #expect(legend.moreRect != nil, "\(graph.bounds.size): the overflow is named")
                #expect(legend.entries.map(\.seriesIndex) == Array(0..<legend.entries.count), "the first series stay listed")
            }
            expectLegendInsideAndAbovePlot(graph, legend, "\(graph.bounds.size)")
        }
        #expect(sawOverflow, "some small size overflowed the legend")
        harness.place(NSSize(width: 150, height: 300))
        graph.display()
        #expect(graph.isCompact && graph.legendLayout().entries.isEmpty, "compact mode lists the series as text instead")
        #expect(harness.sent == 0)
    }

    @Test("The crosshair's readout carries each series' trace style")
    func readoutSwatchesMatchTraces() throws {
        for count in [3, 18] {
            let harness = try MetricsHarness(store: try Self.seriesStore(count: count), capable: true)
            harness.place(NSSize(width: 1000, height: 700))
            let graph = try #require(harness.graph())
            graph.movePointer(toViewX: graph.plotRect.maxX)
            graph.display()
            let styles = (0..<count).map { MetricsSeriesStyle.forSeries(at: $0) }
            // Each label is measured for the legend, and for no move of the pointer.
            let measured = graph.legendLayoutCount
            for x in stride(from: graph.plotRect.minX, through: graph.plotRect.maxX, by: 50) { graph.movePointer(toViewX: x) }
            graph.movePointer(toViewX: graph.plotRect.maxX)
            #expect(graph.legendLayoutCount == measured)
            let rows = try #require(graph.readout).rows
            #expect(rows.map(\.style) == styles)
            #expect(rows.map(\.style) == graph.lastTraceStyles)
            #expect(rows.map(\.name) == ["CPU busy"] + (2...count).map { "Series \($0)" })
            #expect(harness.sent == 0)
        }
    }

    // MARK: Interval steps and gauge details (PR #132 review, round 3)

    @Test("The crosshair inside an interval reads the value that interval ends with")
    func crosshairReadsTheCoveringInterval() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        // 37.4% is the mean over (1000, 2000]: at 1500 the reading is 37.4%, not 12.5%.
        #expect(graph.description(at: 1500)?.components(separatedBy: "\n").last == "CPU busy: 37.4% of 8 logical CPUs, sampled 08:00:02")
        #expect(graph.description(at: 2000)?.components(separatedBy: "\n").last == "CPU busy: 37.4% of 8 logical CPUs, sampled 08:00:02")
        // Inside the warming-up gap the reading is the gap, never the value after it.
        #expect(graph.description(at: 500)?.components(separatedBy: "\n").last == "CPU busy: warming up 1s, since 08:00:00")
        #expect(harness.sent == 0)
    }

    @Test("A gauge shows its denominator and its (last good) sample time on screen and in its tooltip")
    func gaugeShowsDenominatorAndSampleTime() throws {
        let ok = try MetricsHarness(fixture: "07-unsupported-client-fallback.json", capable: true)
        let gauge = try #require(ok.gauge())
        gauge.display()
        let okDetail = try #require(gauge.lastDetailText)
        #expect(okDetail.hasPrefix("of 8 logical CPUs, sampled "), "\(okDetail)")
        #expect(gauge.fullReading == "CPU 37.4%\n\(okDetail)")
        #expect(gauge.view(gauge, stringForToolTip: 0, point: .zero, userData: nil) == gauge.fullReading)
        #expect(gauge.toolTip == nil, "asked for when it is shown, not set again with every sample")

        let fixture = try MetricsFixtures.load("04-gaps-and-staleness.json")
        var store = try MetricsFixtures.capableSetupState("04-gaps-and-staleness.json").0
        try store.apply(try MetricsFixtures.operations(try MetricsFixtures.caseNamed(fixture, "gauge-stale-keeps-last-good-value")["ops"]))
        let stale = try MetricsHarness(store: store, capable: true)
        let staleGauge = try #require(stale.gauge())
        staleGauge.display()
        #expect(staleGauge.snapshot?.displayText == "12.5% (stale)")
        #expect(staleGauge.lastDetailText == "of 8 logical CPUs, last good value sampled 08:00:04")
        #expect(staleGauge.fullReading == "CPU 12.5% (stale)\nof 8 logical CPUs, last good value sampled 08:00:04")
        #expect(staleGauge.accessibilityValue() as? String == staleGauge.snapshot?.summary, "the A2 value stays the server's summary")
        #expect(ok.sent == 0 && stale.sent == 0)
    }

    /// PX-073-G19: a figure is never shown without its unit, whatever room its name leaves it.
    @Test("A narrow gauge and a compact graph shorten a name, never the figure")
    func aNarrowFigureLineShortensTheNameNeverTheFigure() throws {
        let harness = try MetricsHarness(fixture: "07-unsupported-client-fallback.json", capable: true)
        let gauge = MetricsGaugeView(frame: NSRect(x: 0, y: 0, width: 200, height: 48))
        gauge.update(snapshot: try #require(harness.gauge()).snapshot)
        let attributes: [NSAttributedString.Key: Any] = [.font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular)]
        func width(_ text: String) -> CGFloat { (text as NSString).size(withAttributes: attributes).width }
        for room in stride(from: CGFloat(200), through: 4, by: -2) {
            gauge.setFrameSize(NSSize(width: room, height: 48))
            try PlainGraphRenderingTests.draw(gauge)
            let line = try #require(gauge.lastFigureLine)
            #expect(line.width <= room || line.text == "\u{2026}", "\(room) pt: \(line.text)")
            #expect(line.text.hasSuffix("37.4%") || (line.text == "\u{2026}" && room < width("37.4%") * 0.66), "\(room) pt: \(line.text)")
            if room >= width("37.4%") { #expect(line.width == width(line.text), "in its own type: \(room) pt") }
            for figure in ["1.2 MiB/s", "12.5% (stale)"] {
                let long = MetricsFigureLine(name: "Receive, non-loopback interfaces", figure: figure, width: room, attributes: attributes)
                #expect(long.width <= room || long.text == "\u{2026}", "\(room) pt: \(long.text)")
                #expect(long.text.hasSuffix(figure) || (long.text == "\u{2026}" && room < width(figure) * 0.66), "its unit and qualifier, or nothing: \(room) pt: \(long.text)")
                if room >= width(figure) { #expect(long.width == width(long.text)) }
            }
        }
    }

    @Test("During the scroll animation the new interval value is drawn up to the moving right edge")
    func animatedRightEdgeShowsTheNewInterval() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        graph.scrollAnimationDuration = 0.25
        _ = try harness.commit(appendCPU(offset: 5000, value: 42.0, row: 6, time: "08:00:05"))
        #expect(graph.isAnimating && graph.displayedRightOffset == 4000)
        now += 0.125
        graph.animationTick()
        graph.display()
        let layout = try #require(graph.lastLayout)
        #expect(layout.rightOffset == 4500, "halfway through the animation")
        let last = try #require(layout.series.first?.segments.last?.last)
        #expect(abs(last.x - layout.width) < 0.001, "the trace reaches the animated right edge")
        #expect(abs(last.y - 0.42 * layout.height) < 0.001, "at the new 42.0% value, which covers (4000, 5000]")
        graph.movePointer(toViewX: graph.plotRect.maxX)
        #expect(graph.crosshairDescription?.components(separatedBy: "\n").last == "CPU busy: 42.0% of 8 logical CPUs, sampled 08:00:05", "the crosshair agrees with the trace")
        now += 0.2
        graph.animationTick()
        #expect(!graph.isAnimating && graph.displayedRightOffset == 5000)
        #expect(harness.sent == 0)
    }

    @Test("A property commit on a graph refreshes it in place and its A2 value follows")
    func propertyCommitsRefreshInPlace() throws {
        let harness = try MetricsHarness(fixture: "01-negotiated-cpu-graph.json", capable: true)
        let graph = try #require(harness.graph())
        _ = try harness.commit([.setProperty(id: NodeId(10), property: .valueDescription, value: .string("CPU busy 42.0%"))])
        #expect(harness.graph() === graph)
        #expect(graph.accessibilityValue() as? String == "CPU busy 42.0%")
        _ = try harness.commit(appendCPU(offset: 5000, value: 42.0, row: 6, time: "08:00:05"))
        let series = try #require(graph.accessibilityElements.first { $0.accessibilityLabel() == "CPU busy" })
        #expect(series.accessibilityValue() as? String == "42.0% of 8 logical CPUs, sampled 08:00:05")
    }

    // MARK: One clip at both edges (PR #132 review, round 5)

    @Test("An instant line from a retained sample left of the window is drawn from the left edge; the crosshair there reads that sample")
    func instantLineStartsAtTheLeftEdge() throws {
        // Fixture 02 with a 1,000 ms window: "Memory used" holds 0 B at 3500 and 4 KiB at 4500,
        // while "Swap used" advances the graph to 5000. The window is [4000, 5000].
        var store = try MetricsFixtures.capableSetupState("02-units-and-axes.json").0
        try store.apply([
            .setProperty(id: NodeId(10), property: ns.property(MetricsPropertyID.windowMs), value: .unsignedInt(1000)),
            .modelDelete(id: ModelId(101), index: 0, count: 2, itemIds: []),
            .modelDelete(id: ModelId(102), index: 0, count: 2, itemIds: []),
            .modelInsert(id: ModelId(101), index: 0, items: [
                ModelItem(itemID: ItemId(3500), value: .float64(0)),
                ModelItem(itemID: ItemId(4500), value: .float64(4096)),
            ]),
            .modelInsert(id: ModelId(102), index: 0, items: [ModelItem(itemID: ItemId(5000), value: .float64(1024))]),
        ])
        let harness = try MetricsHarness(store: store, capable: true)
        let graph = try #require(harness.graph())
        graph.display()
        let layout = try #require(graph.lastLayout)
        #expect(layout.leftOffset == 4000 && layout.rightOffset == 5000)
        #expect(layout.primaryRange.upper == 4096)
        let memory = try #require(layout.series.first?.segments.first)
        #expect(layout.series.first?.segments.count == 1 && memory.count == 2)
        #expect(memory[0].x == 0 && abs(memory[0].y - 0.5 * layout.height) < 0.001, "from the left edge at the interpolated 2 KiB")
        #expect(abs(memory[1].x - 0.5 * layout.width) < 0.001 && abs(memory[1].y - layout.height) < 0.001)

        // A quarter into the window, between the left edge and 4500, the reading is the retained
        // 3500 sample (an instant series reads at or before), never the interpolated height.
        graph.movePointer(toViewX: graph.plotRect.minX + graph.plotRect.width * 0.25)
        #expect(graph.crosshairOffset == 4250)
        let snapshot = try #require(graph.snapshot)
        let reading = MetricsAccessibility.itemText(snapshot.series[0], at: 0, epochUnixMs: snapshot.epochUnixMs, utcOffsetSeconds: 0)
        #expect(graph.crosshairDescription?.components(separatedBy: "\n")[1] == "Memory used: \(reading)")
        #expect(reading.hasPrefix(MetricsFormat.value(0, unit: .bytes)), "\(reading)")
        #expect(harness.sent == 0)
    }
}
