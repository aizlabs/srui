//
// CollectionExportCommand.swift
// ConnectionManager
//
// The local "Export Collection…" command (PX-094; §6.3, §8, §22.9, §26).
//
// A trusted local command, started only by an explicit user action (the File menu item, or the
// in-process T35 path a test drives): the user picks a collection, the scope and format and any
// sensitive or undeclared columns to include, then a destination in the Save panel. Cancelling
// either step sends nothing and writes nothing. Only then are rows gathered
// (`SessionController.captureCollectionForExport`), labelled, encoded within the export's byte
// bound and written to that destination alone. Nothing the server sends can start the command or
// name the path: no incoming message reaches this file, and the only server text near a file name
// is a collection label, reduced to a suggestion the user sees and may change.
//
// The command is generic: it knows collections, columns and their PX-094-G01 declarations, never
// an application. There is no listener or IPC surface; the interaction is an in-process protocol.
//

import AppKit
import Export
import SemanticModel
import Session
import UniformTypeIdentifiers

/// The two choices only the user makes: what to export, and where.
@MainActor
public protocol CollectionExportInteraction: AnyObject {
    /// The user's selection among `collections`, or `nil` when they cancel.
    func chooseSelection(
        from collections: [ExportableCollection],
        preferred: NodeId?
    ) async -> CollectionExportSelection?

    /// The destination the user chose for a file suggested as `suggestedName`, or `nil` when
    /// they cancel.
    func chooseDestination(suggestedName: String, format: CollectionExportFormat) async -> URL?
}

/// What one run of the command did.
public enum CollectionExportOutcome: Equatable, Sendable {
    /// The session shows no collection; nothing was asked or written.
    case nothingToExport
    /// The user cancelled a step; nothing was requested or written.
    case cancelled
    /// The file was written to `destination`.
    case exported(destination: URL, rows: Int, complete: Bool, missingRanges: Int)
    /// Nothing was written.
    case failed(String)
}

@MainActor
public enum CollectionExportCommand {
    /// Runs the command for `controller`'s session. `endpoint` is the connection the client itself
    /// made, written as the file's source; `preferred` is the collection to offer first.
    public static func run(
        controller: SessionController,
        endpoint: String?,
        interaction: any CollectionExportInteraction,
        preferred: NodeId? = nil,
        limits: CollectionExportLimits = .standard,
        now: () -> Date = Date.init
    ) async -> CollectionExportOutcome {
        // Bind the whole command to the replica the shared applier holds now, before the user's
        // choices: a reconnect, replacement or stop while a choice is open refuses the export
        // (PX-094 verification F2r).
        let pin: CollectionExportSessionPin
        do {
            pin = try controller.pinForExport()
        } catch {
            return .failed(CollectionExportError.sessionInactive.description)
        }
        let collections = controller.exportableCollections()
        do {
            try controller.checkExportPin(pin)
        } catch {
            return .failed(String(describing: error))
        }
        guard !collections.isEmpty else { return .nothingToExport }
        guard let selection = await interaction.chooseSelection(from: collections, preferred: preferred) else {
            return .cancelled
        }
        let label = collections.first { $0.nodeID == selection.nodeID }?.label
        let suggested = CollectionExportFilename.suggested(
            label: label,
            nodeID: selection.nodeID.value,
            format: selection.format
        )
        guard let destination = await interaction.chooseDestination(
            suggestedName: suggested,
            format: selection.format
        ) else {
            return .cancelled
        }
        do {
            let capture = try await controller.captureCollectionForExport(selection, pin: pin, limits: limits)
            let document = try CollectionExportDocument.make(
                capture: capture,
                selection: selection,
                // The session is the capture's pinned one, never read again here (verification F2).
                source: CollectionExportSource(endpoint: endpoint),
                capturedAt: now(),
                maxBytes: limits.maxBytes
            )
            let data = try CollectionExportEncoding.encode(document, as: selection.format, maxBytes: limits.maxBytes)
            // Once more, immediately before the write: the replica is still the pinned session's.
            try controller.checkExportPin(pin)
            try CollectionExportFileWriter.write(data, to: destination)
            return .exported(
                destination: destination,
                rows: document.rows.count,
                complete: document.scope.complete,
                missingRanges: document.scope.missingRanges.count
            )
        } catch let error as CollectionExportError {
            return .failed(error.description)
        } catch {
            return .failed(String(describing: error))
        }
    }

    /// Tells the user what happened, except after a cancel.
    public static func present(_ outcome: CollectionExportOutcome) {
        let alert = NSAlert()
        switch outcome {
        case .cancelled:
            return
        case .nothingToExport:
            alert.messageText = "Nothing to export"
            alert.informativeText = "This window shows no list, table or tree."
        case .exported(let destination, let rows, let complete, let missing):
            alert.messageText = "Exported \(rows) row\(rows == 1 ? "" : "s")"
            alert.informativeText = complete
                ? "Saved to \(destination.lastPathComponent)."
                : "Saved to \(destination.lastPathComponent). The export is partial: \(missing) range\(missing == 1 ? " is" : "s are") missing, as the file states."
        case .failed(let reason):
            alert.alertStyle = .warning
            alert.messageText = "Export failed"
            alert.informativeText = reason
        }
        alert.runModal()
    }
}

/// The File menu action the command answers (sent to the first responder chain).
@MainActor @objc public protocol CollectionExportMenuAction {
    func exportCollection(_ sender: Any?)
}

/// The options the user sets before choosing a destination: collection, scope, format, and the
/// sensitive and undeclared columns to include. Every sensitive and undeclared column starts
/// unticked; a public column is always included.
@MainActor
public final class CollectionExportOptionsForm: NSObject {
    public let collections: [ExportableCollection]
    public let view: NSStackView
    public let collectionPopUp = NSPopUpButton()
    public let scopePopUp = NSPopUpButton()
    public let formatPopUp = NSPopUpButton()
    private let columnsStack = NSStackView()
    /// One checkbox per column of the chosen collection, in column order.
    public private(set) var columnCheckboxes: [NSButton] = []
    private let limits: CollectionExportLimits

    public init(
        collections: [ExportableCollection],
        preferred: NodeId?,
        limits: CollectionExportLimits = .standard
    ) {
        self.collections = collections
        self.limits = limits
        view = NSStackView()
        super.init()
        view.orientation = .vertical
        view.alignment = .leading
        view.spacing = 8
        // Items are added to the menu directly: `NSPopUpButton.addItem(withTitle:)` drops an
        // earlier item with the same title, so two collections sharing a label would collapse into
        // one entry and a choice would land on another collection (Codex review, PR #149). Each
        // item carries its collection's identity (node and model), never its position, and
        // repeated labels get an ordinal so the user can tell them apart.
        let baseTitles = collections.map(Self.baseTitle)
        var seen: [String: Int] = [:]
        for (collection, base) in zip(collections, baseTitles) {
            let total = baseTitles.filter { $0 == base }.count
            seen[base, default: 0] += 1
            let title = total > 1 ? "\(base) — \(seen[base]!) of \(total)" : base
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.representedObject = CollectionExportChoice(nodeID: collection.nodeID, modelID: collection.modelID)
            collectionPopUp.menu?.addItem(item)
        }
        if let preferred, let index = collections.firstIndex(where: { $0.nodeID == preferred }) {
            collectionPopUp.selectItem(at: index)
        }
        collectionPopUp.target = self
        collectionPopUp.action = #selector(collectionChanged(_:))
        for (title, scope) in [
            ("Rows already loaded", CollectionExportScope.loadedRows),
            ("All rows (requested from the server, up to \(limits.maxRows))", .allRows),
        ] {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.representedObject = scope.rawValue
            scopePopUp.menu?.addItem(item)
        }
        for (title, format) in [("CSV", CollectionExportFormat.csv), ("JSON", .json)] {
            let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
            item.representedObject = format.rawValue
            formatPopUp.menu?.addItem(item)
        }
        let columnsScroll = NSScrollView()
        columnsStack.orientation = .vertical
        columnsStack.alignment = .leading
        columnsScroll.documentView = columnsStack
        columnsScroll.hasVerticalScroller = true
        columnsScroll.drawsBackground = false
        columnsScroll.translatesAutoresizingMaskIntoConstraints = false
        columnsScroll.widthAnchor.constraint(equalToConstant: 420).isActive = true
        columnsScroll.heightAnchor.constraint(equalToConstant: 160).isActive = true
        view.addArrangedSubview(row("Collection:", collectionPopUp))
        view.addArrangedSubview(row("Rows:", scopePopUp))
        view.addArrangedSubview(row("Format:", formatPopUp))
        view.addArrangedSubview(NSTextField(labelWithString: "Columns (sensitive and undeclared columns are left out unless ticked):"))
        view.addArrangedSubview(columnsScroll)
        rebuildColumns()
    }

    private func row(_ title: String, _ control: NSView) -> NSView {
        let stack = NSStackView(views: [NSTextField(labelWithString: title), control])
        stack.orientation = .horizontal
        return stack
    }

    /// A collection's name in the chooser, before any ordinal for a repeated label.
    static func baseTitle(_ collection: ExportableCollection) -> String {
        collection.label.map { "\($0) (\(collection.nodeTypeName))" }
            ?? "\(collection.nodeTypeName.capitalized) \(collection.nodeID.value)"
    }

    /// The collection the selected item names, by its identity (node and model).
    public var chosenCollection: ExportableCollection? {
        guard let choice = collectionPopUp.selectedItem?.representedObject as? CollectionExportChoice else {
            return nil
        }
        return collections.first { $0.nodeID == choice.nodeID && $0.modelID == choice.modelID }
    }

    @objc private func collectionChanged(_ sender: Any?) {
        rebuildColumns()
    }

    /// Chooses the collection at `index` and rebuilds its column checkboxes, all sensitive and
    /// undeclared ones unticked.
    public func chooseCollection(at index: Int) {
        collectionPopUp.selectItem(at: index)
        rebuildColumns()
    }

    private func rebuildColumns() {
        for checkbox in columnCheckboxes {
            columnsStack.removeArrangedSubview(checkbox)
            checkbox.removeFromSuperview()
        }
        columnCheckboxes = (chosenCollection?.columns ?? []).map { column in
            let unit = column.unitToken == "undeclared" ? "" : ", \(column.unitToken)"
            let title: String
            switch column.sensitivity {
            case .public:
                title = "\(column.displayHeading)\(unit) — public, included"
            case .sensitive:
                title = "\(column.displayHeading)\(unit) — sensitive: include in this export only"
            case .undeclared:
                title = "\(column.displayHeading)\(unit) — sensitivity not declared: include"
            }
            let checkbox = NSButton(checkboxWithTitle: title, target: nil, action: nil)
            checkbox.tag = column.index
            checkbox.state = column.sensitivity == .public ? .on : .off
            checkbox.isEnabled = column.sensitivity != .public
            checkbox.lineBreakMode = .byTruncatingMiddle
            columnsStack.addArrangedSubview(checkbox)
            return checkbox
        }
    }

    /// The selection the form states now, or `nil` with no collection.
    public var selection: CollectionExportSelection? {
        guard let collection = chosenCollection else { return nil }
        var sensitive: Set<Int> = []
        var undeclared: Set<Int> = []
        // Each checkbox names its column by index (its tag), not by its position in the stack.
        for checkbox in columnCheckboxes where checkbox.state == .on {
            guard let column = collection.columns.first(where: { $0.index == checkbox.tag }) else { continue }
            switch column.sensitivity {
            case .sensitive: sensitive.insert(column.index)
            case .undeclared: undeclared.insert(column.index)
            case .public: break
            }
        }
        let scope = (scopePopUp.selectedItem?.representedObject as? String).flatMap(CollectionExportScope.init(rawValue:))
        let format = (formatPopUp.selectedItem?.representedObject as? String).flatMap(CollectionExportFormat.init(rawValue:))
        return CollectionExportSelection(
            collection: collection,
            scope: scope ?? .loadedRows,
            format: format ?? .csv,
            includeSensitive: sensitive,
            includeUndeclared: undeclared
        )
    }
}

/// One collection chooser item's identity: the node and the model it binds.
final class CollectionExportChoice: NSObject {
    let nodeID: NodeId
    let modelID: ModelId

    init(nodeID: NodeId, modelID: ModelId) {
        self.nodeID = nodeID
        self.modelID = modelID
    }
}

/// The Save panel an export is saved through.
@MainActor
public enum CollectionExportSavePanel {
    /// Sets up `panel` for `format`, suggesting `suggestedName`. The panel, and so the user, picks
    /// the folder; nothing from the server does.
    public static func configure(_ panel: NSSavePanel, suggestedName: String, format: CollectionExportFormat) {
        panel.title = "Export Collection"
        panel.nameFieldStringValue = suggestedName
        panel.allowedContentTypes = [format == .csv ? .commaSeparatedText : .json]
        panel.canCreateDirectories = true
        panel.isExtensionHidden = false
    }
}

/// The interaction a user drives: an options dialog, then the Save panel.
@MainActor
public final class AppKitCollectionExportInteraction: CollectionExportInteraction {
    public init() {}

    public func chooseSelection(
        from collections: [ExportableCollection],
        preferred: NodeId?
    ) async -> CollectionExportSelection? {
        let form = CollectionExportOptionsForm(collections: collections, preferred: preferred)
        let alert = NSAlert()
        alert.messageText = "Export Collection"
        alert.informativeText = "The file states its scope, source, capture time, missing rows, units and "
            + "which columns were redacted, included or left out."
        alert.accessoryView = form.view
        alert.addButton(withTitle: "Choose Destination…")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        return form.selection
    }

    public func chooseDestination(suggestedName: String, format: CollectionExportFormat) async -> URL? {
        let panel = NSSavePanel()
        CollectionExportSavePanel.configure(panel, suggestedName: suggestedName, format: format)
        guard panel.runModal() == .OK else { return nil }
        return panel.url
    }
}
