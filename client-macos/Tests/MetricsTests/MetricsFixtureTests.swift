//
// MetricsFixtureTests.swift
// MetricsTests
//
// The PX-071 golden fixtures of `io.github.aizlabs.srui.metrics/1` run through the Swift capable-
// client validator (`metrics-profile.md` sections 10.2-10.3, 12, 13 PX-073): every setup
// transaction is accepted, every case reaches the expected outcome with the same
// `metrics_profile_violation:<rule>` the Rust SDK reports, every asserted model state holds, every
// accepted state's fallback rows equal the rows the Swift formatter recomputes (F2-F4), and the
// formatting, duration and Series-cell parity tables hold. AppKit-free (spec 10.4); the base-client
// column runs with the real mount resolver in RendererAppKitTests.
//

import Foundation
import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing

struct MetricsFixtureStats {
    var transactions = 0
    var cases = 0
    var parityRows = 0
    var fallbackRows = 0
    var byExpect: [String: Int] = [:]
}

private func capableOutcome(
    _ store: SemanticStore,
    _ ledger: MetricsLedger,
    _ ops: [StoreOperation]
) -> (SemanticStore?, MetricsLedger?, String) {
    var staged = store.cloneStaging()
    switch MetricsTransactionCheck.applyAll(
        store: &staged,
        namespace: MetricsFixtures.namespace,
        ledger: ledger,
        operations: ops
    ) {
    case .success(let next):
        return (staged, next, "accept")
    case .failure(.profile(let violation, _)):
        return (nil, nil, "refuse:\(violation.rule.rawValue)")
    case .failure(.generic(let error, _)):
        return (nil, nil, "generic:\(error.conformanceCode)")
    }
}

func assertModelStates(_ store: SemanticStore, _ states: Any?, _ what: String) throws {
    for state in (states as? [[String: Any]]) ?? [] {
        let id = ModelId((state["model"] as! NSNumber).uint64Value)
        let model = try #require(store.getModel(id), "\(what): model \(id) exists")
        #expect(model.itemCount == (state["item_count"] as! NSNumber).uint64Value, "\(what): model \(id) item_count")
        #expect(UInt64(model.cachedItemCount) == (state["cached"] as! NSNumber).uint64Value, "\(what): model \(id) cached")
    }
}

/// Recomputes every graph's fallback rows (F2-F4) from its series with the Swift formatter and
/// compares them with the rows the fixture published. Returns the number of rows checked.
func checkFallbackRows(_ store: SemanticStore, _ what: String) throws -> Int {
    let ns = MetricsFixtures.namespace
    typealias P = MetricsPropertyID
    var checked = 0
    let graphs = MetricsFixtureNodes.all(store).filter { $0.nodeType == ns.seriesGraph }
    for graph in graphs {
        let table = try #require(store.getNode(graph.orderedChildren[0]))
        #expect(table.getProperty(.columns) == .list(["Series", "Time", "Value"]), "\(what): F1 columns")
        let epoch = graph.getProperty(ns.property(P.epochUnixMs))!.asUnsignedInt!
        var want: [[String]] = []
        let set = store.getModel(graph.modelRef!)!
        for (_, descriptor) in set.iterCachedItems() {
            let unit = MetricsUnit(rawValue: descriptor.getProperty(ns.property(P.unit))!.asString!)!
            let label = MetricsFormat.seriesCell(descriptor.getProperty(ns.property(P.seriesLabel))!.asString!)
            let slot = ModelId(descriptor.getProperty(ns.property(P.samplesModel))!.asUnsignedInt!)
            let samples = store.getModel(slot)!.iterCachedItems().map(\.1)
            for index in Swift.max(0, samples.count - 60)..<samples.count {
                let item = samples[index]
                let cell: String
                switch item.value {
                case .float64(let v):
                    cell = MetricsFormat.value(v, unit: unit)
                case .unsignedInt(let code):
                    let reason = GapReason(rawValue: code)!
                    let next = index + 1 < samples.count ? samples[index + 1] : nil
                    cell = MetricsFormat.gap(reason, durationMilliseconds: next.map { $0.itemID.value - item.itemID.value })
                default:
                    Issue.record("\(what): sample \(item.value)")
                    cell = ""
                }
                want.append([label, MetricsFormat.clock(unixMilliseconds: epoch + item.itemID.value), cell])
            }
        }
        let rows = store.getModel(table.modelRef!)!.iterCachedItems().map(\.1)
        let got = rows.map { row -> [String] in
            (row.value.asList ?? []).map { $0.asString ?? "<not a string>" }
        }
        #expect(got == want, "\(what): graph \(graph.id) fallback rows (F2-F4)")
        for cells in got where cells.count == 3 {
            #expect(cells[0].utf8.count <= MetricsProfile.maxSeriesCellBytes, "\(what): \(cells)")
            #expect(cells[1].utf8.count == 8, "\(what): \(cells)")
            #expect(cells[2].utf8.count <= MetricsProfile.maxValueCellBytes, "\(what): \(cells)")
        }
        checked += got.count
    }
    return checked
}

enum MetricsFixtureNodes {
    static func all(_ store: SemanticStore) -> [Node] {
        var out: [Node] = []
        var pending = store.rootIDs
        while let id = pending.popLast() {
            guard let node = store.getNode(id) else { continue }
            out.append(node)
            pending.append(contentsOf: node.orderedChildren)
        }
        return out.sorted { $0.id < $1.id }
    }
}

func runCapableFixture(_ name: String, _ stats: inout MetricsFixtureStats) throws {
    let fixture = try MetricsFixtures.load(name)
    #expect(fixture["profile"] as? String == MetricsProfile.uri, "\(name): profile")

    for row in (fixture["formatting"] as? [[String: Any]]) ?? [] {
        let unit = try #require(MetricsUnit(rawValue: row["unit"] as! String))
        guard case .float64(let v) = try MetricsFixtures.value(row["value"]) else {
            Issue.record("\(name): formatting value")
            continue
        }
        let text = MetricsFormat.value(v, unit: unit)
        #expect(text == row["text"] as? String, "\(name): format \(row)")
        #expect(text.utf8.count <= MetricsProfile.maxValueCellBytes, "\(name): \(text) exceeds 17 bytes")
        stats.parityRows += 1
    }
    for row in (fixture["durations"] as? [[String: Any]]) ?? [] {
        let ms = (row["ms"] as! NSNumber).uint64Value
        #expect(MetricsFormat.duration(milliseconds: ms) == row["text"] as? String, "\(name): duration \(row)")
        stats.parityRows += 1
    }
    for row in (fixture["series_cells"] as? [[String: Any]]) ?? [] {
        let cell = MetricsFormat.seriesCell(row["label"] as! String)
        #expect(cell == row["cell"] as? String, "\(name): series cell \(row)")
        #expect(cell.utf8.count <= MetricsProfile.maxSeriesCellBytes)
        stats.parityRows += 1
    }

    var store = SemanticStore()
    var ledger = MetricsLedger()
    for (index, ops) in try MetricsFixtures.setupTransactions(fixture).enumerated() {
        let (next, nextLedger, outcome) = capableOutcome(store, ledger, ops)
        #expect(outcome == "accept", "\(name): setup \(index)")
        store = try #require(next)
        ledger = try #require(nextLedger)
        stats.transactions += 1
    }
    if fixture["setup"] != nil {
        stats.fallbackRows += try checkFallbackRows(store, "\(name) setup")
    }

    for testCase in (fixture["cases"] as? [[String: Any]]) ?? [] {
        let caseName = testCase["name"] as! String
        let what = "\(name) case \(caseName)"
        let ops = try MetricsFixtures.operations(testCase["ops"])
        let want = (testCase["expect"] as! [String: Any])["capable"] as! String
        let (next, _, got) = capableOutcome(store, ledger, ops)
        #expect(got == want, "\(what) (capable)")
        if let next {
            try assertModelStates(next, testCase["capable_state"], what)
            stats.fallbackRows += try checkFallbackRows(next, what)
        }
        stats.byExpect[want, default: 0] += 1
        stats.cases += 1
    }
}

@Suite("Metrics profile golden fixtures (capable client, PX-073)")
struct MetricsFixtureTests {
    @Test("Every PX-071 fixture case reaches the Rust rule ID on the Swift capable client")
    func everyGoldenFixtureHoldsForTheCapableClient() throws {
        let names = try MetricsFixtures.names()
        #expect(names.count == 8, "the eight PX-071 fixtures: \(names)")
        var stats = MetricsFixtureStats()
        for name in names {
            try runCapableFixture(name, &stats)
        }
        // The counts the Rust SDK test and PX-071's reference checker report.
        #expect(stats.transactions == 16)
        #expect(stats.cases == 74)
        #expect(stats.parityRows == 42)
        #expect(stats.fallbackRows > 0)
        // PX-072-G01's tally of the 74 capable outcomes.
        let expected: [String: Int] = [
            "accept": 19, "refuse:D1": 4, "refuse:D2": 3, "refuse:D4": 2, "refuse:G1": 2, "refuse:G2": 4,
            "refuse:S1": 5, "refuse:S2": 2, "refuse:S3": 2, "refuse:S4": 1, "refuse:T1": 2, "refuse:T2": 7,
            "refuse:T3": 3, "refuse:T4": 1, "refuse:T5": 8, "refuse:T6": 4, "refuse:T7": 1, "refuse:U1": 3,
            "refuse:U2": 1,
        ]
        #expect(stats.byExpect == expected)
        print("metrics fixtures (swift capable): transactions=\(stats.transactions) cases=\(stats.cases) "
            + "parity=\(stats.parityRows) fallbackRows=\(stats.fallbackRows) byExpect=\(stats.byExpect.sorted { $0.key < $1.key })")
    }
}
