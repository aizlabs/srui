//
// ProcessExplorerExportTests.swift
// SRUITests
//
// PX-094, end to end: the unchanged generic client exports srtop's collections over real SSH
// through the local export command's in-process path (T35: no listener, no IPC), with the options
// form a user ticks and a scripted Save panel. srtop declares its process table's units and
// sensitivities from its catalogue; its alerts table declares none, so every alerts column is
// excluded unless ticked. Cancelling writes nothing; a reorder through the native chooser moves
// each unit with its heading; and only the chosen file is written.
//

import AppKit
import ConnectionManager
import Export
import Foundation
import RendererAppKit
import SemanticModel
import Session
import Testing
import TransportSSH

extension ProcessExplorerShellTests {
    fileprivate static let exportProcessTableID = NodeId(5)

    /// The units srtop's catalogue gives each process-table heading.
    fileprivate static let exportExpectedUnits: [String: String] = [
        "PID": "none", "Name": "none", "Resident": "bytes", "CPU (100% = 1 CPU)": "percent", "Tag": "none",
    ]

    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func exportWritesLabelledCollectionsAndCancelWritesNothing() async throws {
        let harness = try await Self.launch(arguments: [
            "--fake-source", "--refresh-interval-ms", "250",
            "--alert-rule", "scope=process,metric=memory,above=1MiB",
        ])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let renderer = AppKitRenderer()
        let applier = TransactionApplier()
        let controller = SessionController(transport: SSHTransport(configuration: harness.configuration),
                                           applier: applier, renderer: renderer)
        controller.attachRenderer(renderer)
        try await controller.start()
        let folder = try makeExportFolder()
        defer {
            try? FileManager.default.removeItem(at: folder)
            for handle in renderer.registry.surfaceHandles {
                handle.window?.orderOut(nil)
                handle.window?.close()
            }
        }
        func collection(_ label: String) -> ExportableCollection? {
            controller.exportableCollections().first { $0.label == label }
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "srtop's tables over SSH") {
            controller.isEventDispatchEnabled
                && (collection("Processes")?.cachedRowCount ?? 0) > 0
                && (collection("Alerts")?.cachedRowCount ?? 0) > 0
        }
        let offered = controller.exportableCollections()
        let snapshot = applier.currentSnapshot.store
        #expect(offered.allSatisfy { [.list, .table, .tree].contains(snapshot.getNode($0.nodeID)?.nodeType) })
        #expect(offered.contains { $0.nodeID == Self.exportProcessTableID })

        func run(
            _ destination: URL?, choose: @escaping ([ExportableCollection]) -> CollectionExportSelection?
        ) async -> (CollectionExportOutcome, ScriptedExportInteraction) {
            let interaction = ScriptedExportInteraction(destination: destination, choose: choose)
            let outcome = await CollectionExportCommand.run(
                controller: controller, endpoint: "px094@srtop-fixture", interaction: interaction
            )
            return (outcome, interaction)
        }
        /// The selection a user makes in the real options form: the named collection, in
        /// `format`, with `scope`, ticking nothing.
        func formSelection(
            _ label: String, format: Int, scope: Int
        ) -> ([ExportableCollection]) -> CollectionExportSelection? {
            { collections in
                let form = CollectionExportOptionsForm(
                    collections: collections, preferred: collections.first { $0.label == label }?.nodeID
                )
                form.formatPopUp.selectItem(at: format)
                form.scopePopUp.selectItem(at: scope)
                return form.selection
            }
        }

        // Cancelling the options or the Save panel writes nothing.
        let (cancelled, _) = await run(folder.appendingPathComponent("never.csv")) { _ in nil }
        let (unsaved, unsavedInteraction) = await run(nil, choose: formSelection("Processes", format: 0, scope: 0))
        #expect(cancelled == .cancelled && unsaved == .cancelled)
        #expect(unsavedInteraction.suggestedNames == ["Processes-export.csv"])
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)

        // CSV of the loaded process rows: every column declared, labelled with its unit.
        let csvURL = folder.appendingPathComponent("processes.csv")
        let (csvOutcome, _) = await run(csvURL, choose: formSelection("Processes", format: 0, scope: 0))
        guard case .exported(_, let csvRows, _, _) = csvOutcome else {
            Issue.record("CSV export failed: \(csvOutcome)")
            return
        }
        let csv = try String(contentsOf: csvURL, encoding: .utf8)
        let lines = csv.components(separatedBy: "\r\n")
        let columnRecords = lines.filter { $0.hasPrefix("\"#column\"") }
        #expect(columnRecords == [
            "\"#column\",\"0\",\"PID\",\"none\",\"public\",\"included\"",
            "\"#column\",\"1\",\"Name\",\"none\",\"public\",\"included\"",
            "\"#column\",\"2\",\"Resident\",\"bytes\",\"public\",\"included\"",
            "\"#column\",\"3\",\"CPU (100% = 1 CPU)\",\"percent\",\"public\",\"included\"",
            "\"#column\",\"4\",\"Tag\",\"none\",\"public\",\"included\"",
        ], "\(columnRecords)")
        #expect(lines.contains("\"index\",\"item_id\",\"PID\",\"Name\",\"Resident\",\"CPU (100% = 1 CPU)\",\"Tag\""))
        #expect(lines.contains { $0.contains("\"4101\"") }, "PID 4101's row")
        #expect(lines.contains("\"#source_endpoint\",\"px094@srtop-fixture\""))
        #expect(csvRows > 0)

        // JSON of all rows: srtop publishes its whole model, so nothing is requested or missing.
        let jsonURL = folder.appendingPathComponent("processes.json")
        let (jsonOutcome, _) = await run(jsonURL, choose: formSelection("Processes", format: 1, scope: 1))
        #expect({ if case .exported(_, _, true, 0) = jsonOutcome { return true }; return false }(), "\(jsonOutcome)")
        let document = try CollectionExportEncoding.decodeJSON(Data(contentsOf: jsonURL))
        #expect(document.scope.requested == .allRows && document.scope.complete)
        #expect(document.source.nodeID == Self.exportProcessTableID.value && document.source.nodeType == "table")
        #expect(document.source.sessionID == controller.sessionId && document.identityScope.sessionID == controller.sessionId)
        for column in document.columns {
            #expect(Self.exportExpectedUnits[column.heading ?? ""] == column.unit, "\(column)")
            #expect(column.sensitivity == "public" && column.disposition == .included, "\(column)")
        }

        // The alerts table declares nothing: by default every column is excluded, so none of its
        // cells (process names among them) reach the file.
        let alertsURL = folder.appendingPathComponent("alerts.csv")
        let (alertsOutcome, _) = await run(alertsURL, choose: formSelection("Alerts", format: 0, scope: 0))
        #expect({ if case .exported = alertsOutcome { return true }; return false }(), "\(alertsOutcome)")
        let alerts = try String(contentsOf: alertsURL, encoding: .utf8)
        #expect(alerts.contains("\"#excluded_columns\",\"Alert\",\"Rule\",\"Subject\",\"Instance\",\"State\",\"Observed\"\r\n"))
        #expect(alerts.contains("\"index\",\"item_id\"\r\n"))
        #expect(!alerts.contains("PID 4101") && !alerts.contains("worker"), "an undeclared cell was exported")

        // A reorder through the native chooser: each unit moves with its heading.
        let move = try #require(
            renderer.registry.allHandles.compactMap { $0.view as? NSButton }.first { $0.title == "Move CPU column left" }
        )
        NativeActivation.click(move)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "CPU moved left") {
            if case .list(let headings)? = applier.currentSnapshot.store.getNode(Self.exportProcessTableID)?
                .getProperty(.columns) {
                return headings[2] == .string("CPU (100% = 1 CPU)")
            }
            return false
        }
        let movedURL = folder.appendingPathComponent("moved.json")
        _ = await run(movedURL, choose: formSelection("Processes", format: 1, scope: 0))
        let moved = try CollectionExportEncoding.decodeJSON(Data(contentsOf: movedURL))
        #expect(moved.columns.map(\.heading) == ["PID", "Name", "CPU (100% = 1 CPU)", "Resident", "Tag"])
        #expect(moved.columns.map(\.unit) == ["none", "none", "percent", "bytes", "none"])
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).sorted()
            == ["alerts.csv", "moved.json", "processes.csv", "processes.json"])
        print("PX-094 export evidence: \(document.rows.count) process rows, columns \(document.columns.map { "\($0.heading ?? "-"):\($0.unit):\($0.sensitivity)" }), alerts excluded \(alerts.contains("#excluded_columns")), moved \(moved.columns.map(\.unit))")
        await controller.stop()
    }
}
