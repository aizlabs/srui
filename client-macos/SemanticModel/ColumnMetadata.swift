//
// ColumnMetadata.swift
// SemanticModel
//
// Per-column metadata of a Table or Tree: units and sensitivity (§4 inv. 13, §6.3, §8, §26).
// Platform-neutral: NEVER import AppKit or Cocoa in this file.
//
// Two optional standard properties, each a list parallel to `columns` (property 29), admitted only
// on Table and Tree (PX-094-G01, user decision 2026-12-18, option C):
//
// - property 36 `column_units`: one unit token per column from the closed set `ColumnUnit`;
// - property 37 `column_sensitivities`: one `ColumnSensitivity` (enum 14) value per column.
//
// A non-list value, a wrong entry kind, an unknown unit token or a value outside
// ColumnSensitivity is refused at decode and at apply, with the same rules, order, codes and
// decode messages as the Rust store (`server-rust/semantic-tree/src/columns.rs`). While `columns`
// and either list are both present at the end of a commit their lengths are equal: checked after
// the last operation of a transaction that touches any of the three, so a commit that changes
// `columns` alone to another length is refused.
//
// The replica keeps both so a local client command (export) can read them through
// `columnMetadata(of:)`. A renderer draws nothing from a column's sensitivity; a column's unit
// tells it the column holds numbers, which it may align and set in tabular figures without
// changing any cell's text (PX-073-G15). A column without a unit (`none`, or no `column_units`
// at all) may still be numeric to a renderer: one whose held cells are figure strings (`2`,
// `18.4%`, `12.0/s`, `460.0 KiB/s`, a lone dash or nothing, with at least one figure among them)
// is aligned and set the same way, from the cells alone; a unit only says so before any row
// arrives. A collection without them is undeclared for every column, never public.
//

import Foundation

/// Registry id of the `ColumnSensitivity` enum.
public let columnSensitivityEnumID: UInt32 = StandardColumnSensitivity.standardEnumID

/// The closed unit set of `column_units`, in registry order (§8).
public enum ColumnUnit: String, CaseIterable, Sendable {
    case none
    case count
    case bytes
    case bytesPerSecond = "bytes_per_second"
    case percent
    case seconds
    case milliseconds
    case hertz
    case watts
    case degreesCelsius = "degrees_celsius"

    /// The wire token.
    public var token: String { rawValue }

    /// Parses an exact wire token; anything else (case, spacing, free text) is `nil`.
    public init?(token: String) {
        self.init(rawValue: token)
    }
}

/// Why a `column_units` value is refused (§4 inv. 13).
public enum ColumnUnitsError: Error, Equatable, Sendable, CustomStringConvertible {
    /// The value is not a list.
    case notAList
    /// Entry `index` is not a string.
    case notAString(index: Int)
    /// Entry `index` is a string outside the closed unit set.
    case unknownToken(index: Int)

    /// Same text as the Rust `ColumnUnitsError`, byte for byte (the malformed vectors compare it).
    /// The offending token is never echoed: it may be up to the §26 string limit long.
    public var description: String {
        switch self {
        case .notAList:
            return "column_units must be a list of unit tokens, got a non-list value"
        case .notAString(let index):
            return "column_units entry \(index) must be a unit token string"
        case .unknownToken(let index):
            return "column_units entry \(index) is not a unit token (none, count, bytes, "
                + "bytes_per_second, percent, seconds, milliseconds, hertz, watts, degrees_celsius)"
        }
    }
}

/// Why a `column_sensitivities` value is refused (§4 inv. 13).
public enum ColumnSensitivitiesError: Error, Equatable, Sendable, CustomStringConvertible {
    /// The value is not a list.
    case notAList
    /// Entry `index` is not an enum token.
    case notAnEnumValue(index: Int)
    /// Entry `index` is an enum token outside `ColumnSensitivity`.
    case unknownValue(index: Int, enumID: UInt32, valueID: UInt32)

    /// Same text as the Rust `ColumnSensitivitiesError`, byte for byte.
    public var description: String {
        let expected = "must be ColumnSensitivity public (14:1) or sensitive (14:2)"
        switch self {
        case .notAList:
            return "column_sensitivities must be a list of ColumnSensitivity values, got a non-list value"
        case .notAnEnumValue(let index):
            return "column_sensitivities entry \(index) \(expected), got a non-enum value"
        case .unknownValue(let index, let enumID, let valueID):
            return "column_sensitivities entry \(index) \(expected), got enum \(enumID) value \(valueID)"
        }
    }
}

/// Returns `true` for the node types that admit `column_units` and `column_sensitivities`.
public func admitsColumnMetadata(_ nodeType: TypeRef) -> Bool {
    nodeType == .table || nodeType == .tree
}

/// Returns `true` for `column_units` and `column_sensitivities`.
public func isColumnMetadataProperty(_ property: PropertyRef) -> Bool {
    property == .columnUnits || property == .columnSensitivities
}

/// Returns `true` for `columns`, `column_units` and `column_sensitivities`: the properties whose
/// lengths are compared at the end of a commit.
public func affectsColumnMetadataLength(_ property: PropertyRef) -> Bool {
    property == .columns || isColumnMetadataProperty(property)
}

/// Which of a node's column properties one commit set or cleared (§8, §12.1), as the Rust
/// `ColumnTouch`. `created` means the commit created the node, which counts as setting every
/// property. A commit that sets or clears `columns` on a node that keeps `column_units` or
/// `column_sensitivities` must also set or clear each list it keeps, or a reorder or rename would
/// leave the lists describing the old positions (verification finding F1).
public struct ColumnTouch: Equatable, Sendable {
    public var created = false
    public var columns = false
    public var units = false
    public var sensitivities = false

    public init() {}

    /// Records that `property` was set or cleared; other properties are ignored.
    public mutating func note(_ property: PropertyRef) {
        if property == .columns {
            columns = true
        } else if property == .columnUnits {
            units = true
        } else if property == .columnSensitivities {
            sensitivities = true
        }
    }

    /// Combines the touches of two operations on the same node.
    public mutating func merge(_ other: ColumnTouch) {
        created = created || other.created
        columns = columns || other.columns
        units = units || other.units
        sensitivities = sensitivities || other.sensitivities
    }

    /// Whether the commit restated `property` (set it, cleared it, or created the node).
    public func restates(_ property: PropertyRef) -> Bool {
        created || (property == .columnUnits && units) || (property == .columnSensitivities && sensitivities)
    }
}

/// The registry name of a column metadata property, for error messages.
public func columnMetadataPropertyName(_ property: PropertyRef) -> String {
    property == .columnUnits ? "column_units" : "column_sensitivities"
}

/// Parses a `column_units` value: a list of tokens from the closed unit set.
public func parseColumnUnits(_ value: Value) -> Result<[ColumnUnit], ColumnUnitsError> {
    guard case .list(let entries) = value else { return .failure(.notAList) }
    var units: [ColumnUnit] = []
    units.reserveCapacity(entries.count)
    for (index, entry) in entries.enumerated() {
        guard case .string(let token) = entry else { return .failure(.notAString(index: index)) }
        guard let unit = ColumnUnit(token: token) else {
            return .failure(.unknownToken(index: index))
        }
        units.append(unit)
    }
    return .success(units)
}

/// Parses a `column_sensitivities` value: a list of `ColumnSensitivity` tokens.
public func parseColumnSensitivities(
    _ value: Value
) -> Result<[StandardColumnSensitivity], ColumnSensitivitiesError> {
    guard case .list(let entries) = value else { return .failure(.notAList) }
    var sensitivities: [StandardColumnSensitivity] = []
    sensitivities.reserveCapacity(entries.count)
    for (index, entry) in entries.enumerated() {
        guard case .enumToken(let token) = entry else {
            return .failure(.notAnEnumValue(index: index))
        }
        guard let sensitivity = StandardColumnSensitivity(enumToken: token) else {
            return .failure(
                .unknownValue(index: index, enumID: token.enumID, valueID: token.valueID)
            )
        }
        sensitivities.append(sensitivity)
    }
    return .success(sensitivities)
}

/// Parses either column metadata property, returning the refusal text, or `nil` when accepted
/// (§4 inv. 13). Any other property is accepted.
public func columnMetadataRefusal(_ property: PropertyRef, _ value: Value) -> String? {
    if property == .columnUnits, case .failure(let error) = parseColumnUnits(value) {
        return error.description
    }
    if property == .columnSensitivities, case .failure(let error) = parseColumnSensitivities(value) {
        return error.description
    }
    return nil
}

/// What a collection declares about one column's unit.
public enum ColumnUnitDeclaration: Equatable, Sendable {
    /// The collection declares no unit for this column (never the same as `none`).
    case undeclared
    /// The declared unit.
    case declared(ColumnUnit)
}

/// What a collection declares about one column's sensitivity.
public enum ColumnSensitivityDeclaration: Equatable, Sendable {
    /// The collection declares nothing for this column: a consumer must not treat it as public.
    case undeclared
    /// The column holds no sensitive content.
    case `public`
    /// The column may hold sensitive content.
    case sensitive
}

/// One column's declared unit and sensitivity.
public struct ColumnMetadata: Equatable, Sendable {
    public let unit: ColumnUnitDeclaration
    public let sensitivity: ColumnSensitivityDeclaration

    public init(unit: ColumnUnitDeclaration, sensitivity: ColumnSensitivityDeclaration) {
        self.unit = unit
        self.sensitivity = sensitivity
    }
}

/// One `ColumnMetadata` per column of a Table or Tree, as the Rust `column_metadata` returns.
///
/// The column count is the length of `columns`, or, without `columns`, of the longer metadata
/// list. A list that is absent (or that a store would refuse) leaves every column undeclared for
/// that field. Any other node type has no columns.
public func columnMetadata(of node: Node) -> [ColumnMetadata] {
    guard admitsColumnMetadata(node.nodeType) else { return [] }
    let units = node.properties[.columnUnits].flatMap { try? parseColumnUnits($0).get() }
    let sensitivities = node.properties[.columnSensitivities].flatMap {
        try? parseColumnSensitivities($0).get()
    }
    let count: Int
    if case .list(let columns)? = node.properties[.columns] {
        count = columns.count
    } else {
        count = max(units?.count ?? 0, sensitivities?.count ?? 0)
    }
    return (0..<count).map { column in
        let unit: ColumnUnitDeclaration
        if let units, column < units.count {
            unit = .declared(units[column])
        } else {
            unit = .undeclared
        }
        let sensitivity: ColumnSensitivityDeclaration
        if let sensitivities, column < sensitivities.count {
            sensitivity = sensitivities[column] == .sensitive ? .sensitive : .public
        } else {
            sensitivity = .undeclared
        }
        return ColumnMetadata(unit: unit, sensitivity: sensitivity)
    }
}
