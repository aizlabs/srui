//
// CollectionExportDocument.swift
// Export
//
// The labelled export document and its CSV and JSON encodings (PX-094; §6.3, §8, §26).
// Platform-neutral: NEVER import AppKit or Cocoa in this target.
//
// Every file states its schema and version, the scope asked for, its source (the client's own
// endpoint, the session, node and model), when it was captured and at which revisions, whether
// it is complete and which index ranges it misses, each exported column's unit and sensitivity,
// the redacted, ticked and excluded columns, and the scope of its item IDs.
//
// CSV: every field is quoted (RFC 4180, CRLF), and a field a spreadsheet could read as a formula
// is prefixed with `'` (`neutralizedCSVField`). JSON: `JSONEncoder` escapes every string, so no
// cell can end a string or add a key; the document decodes back with its units and identity
// scope intact (`decodeJSON`).
//

import Foundation
import SemanticModel

/// The labelled export document both formats are written from.
public struct CollectionExportDocument: Codable, Equatable, Sendable {
    /// The schema name every export carries.
    public static let schemaName = "org.srui.collection-export"
    /// The version of the schema this client writes and reads.
    public static let currentSchemaVersion = 1
    /// What a redacted cell reads as in CSV. In JSON a redacted cell is `null`.
    public static let redactedCSVCell = "[redacted]"

    public var schema: String
    public var schemaVersion: Int
    public var scope: Scope
    public var source: Source
    public var capture: Capture
    public var identityScope: IdentityScope
    /// Every declared column, in index order, with what the export did with it.
    public var columns: [Column]
    /// Indices of the sensitive columns whose cells were withheld.
    public var redactedColumns: [Int]
    /// Indices of the sensitive columns the user included for this export.
    public var includedSensitiveColumns: [Int]
    /// Indices of the undeclared columns the user included.
    public var includedUndeclaredColumns: [Int]
    /// Indices of the undeclared columns left out.
    public var excludedColumns: [Int]
    /// Rows in index order. Each row's `cells` follow `tableColumns` (every column but the
    /// excluded ones).
    public var rows: [Row]

    enum CodingKeys: String, CodingKey {
        case schema
        case schemaVersion = "schema_version"
        case scope, source, capture
        case identityScope = "identity_scope"
        case columns
        case redactedColumns = "redacted_columns"
        case includedSensitiveColumns = "included_sensitive_columns"
        case includedUndeclaredColumns = "included_undeclared_columns"
        case excludedColumns = "excluded_columns"
        case rows
    }

    public struct Scope: Codable, Equatable, Sendable {
        public var requested: CollectionExportScope
        public var rowLimit: Int
        /// `true` only when every row of the collection is in the file.
        public var complete: Bool
        public var itemCount: UInt64
        public var exportedRows: Int
        public var missingRanges: [CollectionExportMissingRange]
        /// How often the collection's structure was found changed between windows; every row is
        /// still placed by the last snapshot read, so `complete` stays exact.
        public var structuralChanges: Int

        enum CodingKeys: String, CodingKey {
            case requested
            case rowLimit = "row_limit"
            case complete
            case itemCount = "item_count"
            case exportedRows = "exported_rows"
            case missingRanges = "missing_ranges"
            case structuralChanges = "structural_changes"
        }
    }

    public struct Source: Codable, Equatable, Sendable {
        /// The endpoint the client itself connected to, if the command knows it.
        public var endpoint: String?
        /// The session the handshake attached to, if it is a well-formed ID.
        public var sessionID: String?
        public var nodeID: UInt64
        public var nodeType: String
        /// The collection's `label`: server text, written as data only.
        public var nodeLabel: String?
        public var modelID: UInt64

        enum CodingKeys: String, CodingKey {
            case endpoint
            case sessionID = "session_id"
            case nodeID = "node_id"
            case nodeType = "node_type"
            case nodeLabel = "node_label"
            case modelID = "model_id"
        }
    }

    public struct Capture: Codable, Equatable, Sendable {
        /// ISO 8601, UTC, from the client's clock.
        public var capturedAt: String
        public var firstRevision: UInt64
        public var lastRevision: UInt64
        /// `true` when every row was read at one revision.
        public var singleRevision: Bool

        enum CodingKeys: String, CodingKey {
            case capturedAt = "captured_at"
            case firstRevision = "first_revision"
            case lastRevision = "last_revision"
            case singleRevision = "single_revision"
        }
    }

    public struct IdentityScope: Codable, Equatable, Sendable {
        /// Always `srui_model_item`.
        public var kind: String
        public var sessionID: String?
        public var modelID: UInt64
        public var statement: String

        enum CodingKeys: String, CodingKey {
            case kind
            case sessionID = "session_id"
            case modelID = "model_id"
            case statement
        }
    }

    public struct Column: Codable, Equatable, Sendable {
        public var index: Int
        /// The published heading, or `nil` when none is published.
        public var heading: String?
        /// A `column_units` token, or `undeclared`.
        public var unit: String
        /// `public`, `sensitive` or `undeclared`.
        public var sensitivity: String
        public var disposition: CollectionExportColumnDisposition
    }

    public struct Row: Codable, Equatable, Sendable {
        public var index: UInt64
        /// The model item ID, as a decimal string so no JSON reader rounds it.
        public var itemID: String
        public var depth: UInt64?
        public var cells: [Cell]

        enum CodingKeys: String, CodingKey {
            case index
            case itemID = "item_id"
            case depth, cells
        }
    }

    /// One cell: the typed value a collection published, as a JSON scalar. A number is kept in
    /// the one form JSON reads back: `unsigned` for a whole number from 0 up, `integer` for a
    /// negative one, `number` for any other finite value.
    public enum Cell: Codable, Equatable, Sendable {
        case null
        case bool(Bool)
        case integer(Int64)
        case unsigned(UInt64)
        case number(Double)
        case text(String)

        /// The cell for a published value. Non-finite numbers and structured values become
        /// their text, never a number.
        public init(_ value: Value) {
            switch value {
            case .null: self = .null
            case .bool(let flag): self = .bool(flag)
            case .signedInt(let number):
                self = number >= 0 ? .unsigned(UInt64(number)) : .integer(number)
            case .unsignedInt(let number): self = .unsigned(number)
            case .float64(let number):
                if !number.isFinite {
                    self = .text("\(number)")
                } else if number == number.rounded(), number >= 0, number < 0x1p63 {
                    self = .unsigned(UInt64(number))
                } else if number == number.rounded(), number < 0, number >= -0x1p63 {
                    self = .integer(Int64(number))
                } else {
                    self = .number(number)
                }
            case .string(let text): self = .text(text)
            default: self = .text(value.description)
            }
        }

        /// The cell's CSV text, before neutralization.
        public var csvText: String {
            switch self {
            case .null: return ""
            case .bool(let flag): return flag ? "true" : "false"
            case .integer(let number): return String(number)
            case .unsigned(let number): return String(number)
            case .number(let number): return "\(number)"
            case .text(let text): return text
            }
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.singleValueContainer()
            if container.decodeNil() {
                self = .null
            } else if let flag = try? container.decode(Bool.self) {
                self = .bool(flag)
            } else if let number = try? container.decode(UInt64.self) {
                self = .unsigned(number)
            } else if let number = try? container.decode(Int64.self) {
                self = .integer(number)
            } else if let number = try? container.decode(Double.self) {
                self = .number(number)
            } else {
                self = .text(try container.decode(String.self))
            }
        }

        public func encode(to encoder: any Encoder) throws {
            var container = encoder.singleValueContainer()
            switch self {
            case .null: try container.encodeNil()
            case .bool(let flag): try container.encode(flag)
            case .integer(let number): try container.encode(number)
            case .unsigned(let number): try container.encode(number)
            case .number(let number): try container.encode(number)
            case .text(let text): try container.encode(text)
            }
        }
    }

    /// The columns that appear in the table, in index order: all but the excluded ones.
    public var tableColumns: [Column] {
        columns.filter { $0.disposition.appearsInTable }
    }

    /// Builds the document for `capture` under `selection`.
    ///
    /// Refuses a capture whose declared columns differ from those the user saw
    /// (`columnsChanged`). A column a row has cells for beyond the declared ones is undeclared
    /// and is never in the file. A redacted column's cells are `null`; an excluded column has none.
    ///
    /// Before any row's cells are built, refuses (`tooLarge`) an export whose rows and table
    /// columns alone would encode to more than `maxBytes` in either format
    /// (`minimumEncodedBytes`), so a compact replica of many rows and columns, padded nulls
    /// included, can never expand past the byte budget in memory (Codex review, PR #149).
    public static func make(
        capture: CollectionExportCapture,
        selection: CollectionExportSelection,
        source: CollectionExportSource,
        capturedAt: Date,
        maxBytes: Int = .max
    ) throws -> CollectionExportDocument {
        let collection = capture.collection
        guard selection.nodeID == collection.nodeID else {
            throw CollectionExportError.columnsChanged(collection.nodeID)
        }
        // The file's source and identity-scope model are the verified binding the user chose.
        guard selection.modelID == collection.modelID else {
            throw CollectionExportError.collectionRebound(collection.nodeID)
        }
        guard selection.columnsSeen == collection.columns else {
            throw CollectionExportError.columnsChanged(collection.nodeID)
        }
        let dispositions = collection.columns.map { selection.disposition(of: $0) }
        let columns = zip(collection.columns, dispositions).map { column, disposition in
            Column(
                index: column.index,
                heading: column.heading,
                unit: column.unitToken,
                sensitivity: column.sensitivityToken,
                disposition: disposition
            )
        }
        func indices(_ wanted: CollectionExportColumnDisposition) -> [Int] {
            columns.filter { $0.disposition == wanted }.map(\.index)
        }
        let inTable = columns.filter { $0.disposition.appearsInTable }
        if minimumEncodedBytes(rows: capture.rows.count, tableColumns: inTable.count) > UInt64(max(0, maxBytes)) {
            throw CollectionExportError.tooLarge(limit: maxBytes)
        }
        let isList = collection.nodeType == .list
        let rows = capture.rows.map { row -> Row in
            let values: [Value]
            if !isList, case .list(let cells) = row.value {
                values = cells
            } else {
                values = [row.value]
            }
            let cells = inTable.map { column -> Cell in
                guard column.disposition.writesCells, column.index < values.count else { return .null }
                return Cell(values[column.index])
            }
            return Row(index: row.index, itemID: String(row.itemID.value), depth: row.depth, cells: cells)
        }
        // The identity scope is the session the capture was pinned to, never one read afterwards
        // (PX-094 verification F2).
        let sessionID = capture.sessionID
        return CollectionExportDocument(
            schema: schemaName,
            schemaVersion: currentSchemaVersion,
            scope: Scope(
                requested: capture.scope,
                rowLimit: capture.rowLimit,
                complete: capture.isComplete,
                itemCount: capture.itemCount,
                exportedRows: rows.count,
                missingRanges: capture.missing,
                structuralChanges: capture.structuralChanges
            ),
            source: Source(
                endpoint: source.endpoint,
                sessionID: sessionID,
                nodeID: collection.nodeID.value,
                nodeType: collection.nodeTypeName,
                nodeLabel: collection.label,
                modelID: collection.modelID.value
            ),
            capture: Capture(
                capturedAt: timestamp(capturedAt),
                firstRevision: capture.firstRevision,
                lastRevision: capture.lastRevision,
                singleRevision: capture.firstRevision == capture.lastRevision
            ),
            identityScope: IdentityScope(
                kind: "srui_model_item",
                sessionID: sessionID,
                modelID: collection.modelID.value,
                statement: "item_id values identify rows only within model \(collection.modelID.value) of "
                    + (sessionID.map { "session \($0)" } ?? "this session")
                    + "; they are not process, file or operating-system identities and are not "
                    + "comparable across sessions or models"
            ),
            columns: columns,
            redactedColumns: indices(.redacted),
            includedSensitiveColumns: indices(.includedSensitive),
            includedUndeclaredColumns: indices(.includedUndeclared),
            excludedColumns: indices(.excluded),
            rows: rows
        )
    }

    /// The fewest bytes `rows` rows of `tableColumns` cells can encode to in either format, labels
    /// and headings not counted: per row 8 (CSV: the quoted index and item ID fields, their comma
    /// and CRLF) and per cell 3 (CSV: a comma and an empty quoted field; JSON writes at least
    /// `null`, a comma and a line break). Every padded or redacted cell counts. Saturates rather
    /// than overflows.
    public static func minimumEncodedBytes(rows: Int, tableColumns: Int) -> UInt64 {
        let perRow = UInt64(8).addingReportingOverflow(UInt64(max(0, tableColumns)).multipliedReportingOverflow(by: 3).partialValue)
        let total = UInt64(max(0, rows)).multipliedReportingOverflow(by: perRow.partialValue)
        return total.overflow || perRow.overflow ? .max : total.partialValue
    }

    static func timestamp(_ date: Date) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.string(from: date)
    }
}

/// Where an export came from, as the local client knows it (never a server property). The
/// session comes from the capture, which pinned it when it started (`CollectionExportCapture`).
public struct CollectionExportSource: Equatable, Sendable {
    /// The longest endpoint text written.
    public static let maxEndpointLength = 512
    /// The longest session ID written; a longer or malformed one is written as unknown.
    public static let maxSessionIDLength = 128

    public let endpoint: String?

    /// `endpoint` is the client's own connection (for example `user@host:22`), cut to
    /// `maxEndpointLength` characters.
    public init(endpoint: String?) {
        self.endpoint = endpoint.map { String($0.prefix(Self.maxEndpointLength)) }
    }

    /// `id` when it is 1 to `maxSessionIDLength` ASCII letters, digits, `-`, `_`, `.` or `:`,
    /// else `nil`.
    public static func wellFormedSessionID(_ id: String) -> String? {
        guard !id.isEmpty, id.utf8.count <= maxSessionIDLength else { return nil }
        let allowed = id.unicodeScalars.allSatisfy { scalar in
            scalar.isASCII && (CharacterSet.alphanumerics.contains(scalar) || "-_.:".unicodeScalars.contains(scalar))
        }
        return allowed ? id : nil
    }
}

/// CSV and JSON encodings of an export document, bounded by `maxBytes` (§26).
public enum CollectionExportEncoding {
    /// Characters that make a spreadsheet read a field as a formula when they lead it (OWASP
    /// CSV injection), with their full-width forms.
    static let formulaLeaders: Set<Unicode.Scalar> = ["=", "+", "-", "@", "\u{FF1D}", "\u{FF0B}", "\u{FF0D}", "\u{FF20}"]

    /// `text` made inert for a spreadsheet: prefixed with `'` when its first character, after
    /// any leading spaces, format or control characters, is `=`, `+`, `-`, `@` (or a full-width
    /// form), or when it starts with a tab, carriage return or line feed. A plain decimal number
    /// (`-12`, `+3.5`, `1e-3`) is not a formula and is kept as it is.
    public static func neutralizedCSVField(_ text: String) -> String {
        guard let first = text.unicodeScalars.first else { return text }
        if first == "\t" || first == "\r" || first == "\n" {
            return "'" + text
        }
        if isPlainNumber(text) {
            return text
        }
        for scalar in text.unicodeScalars {
            if formulaLeaders.contains(scalar) {
                return "'" + text
            }
            let category = scalar.properties.generalCategory
            if scalar.properties.isWhitespace || category == .format || category == .control {
                continue
            }
            break
        }
        return text
    }

    /// Whether `text` is exactly an optional sign, digits with at most one `.`, and an optional
    /// exponent: ASCII only, nothing else.
    static func isPlainNumber(_ text: String) -> Bool {
        var scalars = Array(text.utf8)[...]
        if let sign = scalars.first, sign == UInt8(ascii: "-") || sign == UInt8(ascii: "+") {
            scalars = scalars.dropFirst()
        }
        var digits = 0
        var dot = false
        while let byte = scalars.first {
            if byte >= UInt8(ascii: "0") && byte <= UInt8(ascii: "9") {
                digits += 1
            } else if byte == UInt8(ascii: ".") && !dot {
                dot = true
            } else {
                break
            }
            scalars = scalars.dropFirst()
        }
        guard digits > 0 else { return false }
        if let exponent = scalars.first, exponent == UInt8(ascii: "e") || exponent == UInt8(ascii: "E") {
            scalars = scalars.dropFirst()
            if let sign = scalars.first, sign == UInt8(ascii: "-") || sign == UInt8(ascii: "+") {
                scalars = scalars.dropFirst()
            }
            var exponentDigits = 0
            while let byte = scalars.first, byte >= UInt8(ascii: "0") && byte <= UInt8(ascii: "9") {
                exponentDigits += 1
                scalars = scalars.dropFirst()
            }
            guard exponentDigits > 0 else { return false }
        }
        return scalars.isEmpty
    }

    /// One quoted, neutralized CSV field.
    static func field(_ text: String) -> String {
        "\"" + neutralizedCSVField(text).replacingOccurrences(of: "\"", with: "\"\"") + "\""
    }

    /// Encodes `document` in `format`, refusing more than `maxBytes` bytes.
    public static func encode(
        _ document: CollectionExportDocument,
        as format: CollectionExportFormat,
        maxBytes: Int
    ) throws -> Data {
        switch format {
        case .csv: return try csv(document, maxBytes: maxBytes)
        case .json: return try json(document, maxBytes: maxBytes)
        }
    }

    /// The CSV encoding: `#`-keyed label records, the heading record, then one record per row.
    /// Stops as soon as the output passes `maxBytes`.
    public static func csv(_ document: CollectionExportDocument, maxBytes: Int) throws -> Data {
        var output = Data()
        func record(_ fields: [String]) throws {
            let line = fields.map(field).joined(separator: ",") + "\r\n"
            output.append(contentsOf: line.utf8)
            if output.count > maxBytes {
                throw CollectionExportError.tooLarge(limit: maxBytes)
            }
        }
        let scope = document.scope
        let source = document.source
        let capture = document.capture
        let table = document.tableColumns
        let headings = { (indices: [Int]) -> [String] in
            indices.map { index in
                document.columns.first { $0.index == index }.map(heading) ?? "column \(index + 1)"
            }
        }
        try record(["#schema", document.schema, String(document.schemaVersion)])
        try record(["#scope", scope.requested.rawValue, "row_limit", String(scope.rowLimit)])
        try record([
            "#complete", scope.complete ? "true" : "false",
            "item_count", String(scope.itemCount),
            "exported_rows", String(scope.exportedRows),
            "structural_changes", String(scope.structuralChanges),
        ])
        try record(["#missing_ranges"] + scope.missingRanges.map { "\($0.start)+\($0.count) \($0.reason.rawValue)" })
        try record(["#source_endpoint", source.endpoint ?? "unknown"])
        try record(["#source_session", source.sessionID ?? "unknown"])
        try record([
            "#source_node", String(source.nodeID), source.nodeType, source.nodeLabel ?? "",
            "model", String(source.modelID),
        ])
        try record([
            "#captured_at", capture.capturedAt,
            "first_revision", String(capture.firstRevision),
            "last_revision", String(capture.lastRevision),
            "single_revision", capture.singleRevision ? "true" : "false",
        ])
        try record(["#identity_scope", document.identityScope.kind, document.identityScope.statement])
        // One record per declared column: its index, heading, unit, sensitivity and disposition.
        for column in document.columns {
            try record([
                "#column", String(column.index), heading(column), column.unit, column.sensitivity,
                column.disposition.rawValue,
            ])
        }
        try record(["#redacted_columns"] + headings(document.redactedColumns))
        try record(["#included_sensitive_columns"] + headings(document.includedSensitiveColumns))
        try record(["#included_undeclared_columns"] + headings(document.includedUndeclaredColumns))
        try record(["#excluded_columns"] + headings(document.excludedColumns))
        let isTree = document.source.nodeType == "tree"
        try record(["index", "item_id"] + (isTree ? ["depth"] : []) + table.map(heading))
        for row in document.rows {
            var fields = [String(row.index), row.itemID]
            if isTree {
                fields.append(row.depth.map(String.init) ?? "")
            }
            for (column, cell) in zip(table, row.cells) {
                fields.append(column.disposition == .redacted ? CollectionExportDocument.redactedCSVCell : cell.csvText)
            }
            try record(fields)
        }
        return output
    }

    private static func heading(_ column: CollectionExportDocument.Column) -> String {
        column.heading ?? "column \(column.index + 1)"
    }

    /// The JSON encoding. Refused before encoding when the cell text alone passes `maxBytes`,
    /// so a refused export never builds an unbounded buffer, and after encoding when the
    /// output does.
    public static func json(_ document: CollectionExportDocument, maxBytes: Int) throws -> Data {
        var lowerBound = 0
        for row in document.rows {
            for cell in row.cells {
                if case .text(let text) = cell {
                    lowerBound += text.utf8.count
                }
            }
            if lowerBound > maxBytes {
                throw CollectionExportError.tooLarge(limit: maxBytes)
            }
        }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        let data = try encoder.encode(document)
        if data.count > maxBytes {
            throw CollectionExportError.tooLarge(limit: maxBytes)
        }
        return data
    }

    /// Reads a JSON export back. Refuses another schema or version, and a document whose
    /// column lists disagree with its columns.
    public static func decodeJSON(_ data: Data) throws -> CollectionExportDocument {
        let decoder = JSONDecoder()
        let document = try decoder.decode(CollectionExportDocument.self, from: data)
        guard document.schema == CollectionExportDocument.schemaName,
              document.schemaVersion == CollectionExportDocument.currentSchemaVersion else {
            throw DecodingError.dataCorrupted(.init(
                codingPath: [], debugDescription: "not an \(CollectionExportDocument.schemaName) version 1 document"
            ))
        }
        func indices(_ wanted: CollectionExportColumnDisposition) -> [Int] {
            document.columns.filter { $0.disposition == wanted }.map(\.index)
        }
        let tableWidth = document.tableColumns.count
        guard document.redactedColumns == indices(.redacted),
              document.includedSensitiveColumns == indices(.includedSensitive),
              document.includedUndeclaredColumns == indices(.includedUndeclared),
              document.excludedColumns == indices(.excluded),
              document.rows.allSatisfy({ $0.cells.count == tableWidth }) else {
            throw DecodingError.dataCorrupted(.init(
                codingPath: [], debugDescription: "the column lists or row widths disagree with the columns"
            ))
        }
        return document
    }
}
