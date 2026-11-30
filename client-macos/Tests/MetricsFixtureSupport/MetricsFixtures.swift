//
// MetricsFixtures.swift
// MetricsFixtureSupport
//
// Test-only reader of the PX-071 golden fixtures (`metrics-profile.md` section 12 notation) into
// real SemanticModel operations, shared by the Metrics, RendererAppKit and SRUI test targets. The
// JSON is the same file the Rust SDK tests read (`server-rust/sdk/tests/metrics_profile_test.rs`).
// AppKit-free.
//

import Foundation
import Metrics
import SemanticModel

public enum MetricsFixtureError: Error, CustomStringConvertible {
    case malformed(String)
    public var description: String {
        if case .malformed(let what) = self { return "malformed fixture: \(what)" }
        return "malformed fixture"
    }
}

public enum MetricsFixtures {
    /// The fixtures use session namespace 2 except where fixture 06 shows otherwise (spec 12).
    public static let namespaceID: UInt32 = 2
    public static var namespace: MetricsNamespace { MetricsNamespace(namespaceID)! }

    static let typeNames = ["Gauge", "SeriesGraph", "SeriesSet", "SampleSeries", "AxisSpec"]
    static let propertyNames = [
        "unit", "metric_state", "metric_value", "axis_intent", "range_min", "range_max", "denominator",
        "sample_unix_ms", "interval_ms", "subject_key", "subject_label", "epoch_unix_ms", "window_ms",
        "primary_axis", "secondary_axis", "sample_models", "series_key", "series_label", "series_axis",
        "samples_model", "sample_kind",
    ]
    static let gapNames = [
        "warming_up", "unavailable", "denied", "not_provided", "none_configured", "collector_error",
        "stale", "paused",
    ]

    public static var directory: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // MetricsFixtureSupport
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // client-macos
            .deletingLastPathComponent() // repository root
            .appendingPathComponent(
                "apps/srtop/srui-process-explorer-plan/docs/process-explorer/design/metrics-profile-fixtures"
            )
    }

    public static func names() throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: directory.path)
            .filter { $0.hasSuffix(".json") }
            .sorted()
    }

    public static func load(_ name: String) throws -> [String: Any] {
        let data = try Data(contentsOf: directory.appendingPathComponent(name))
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw MetricsFixtureError.malformed(name)
        }
        return object
    }

    public static func typeRef(_ name: String) throws -> TypeRef {
        if name.hasPrefix("m:") {
            guard let index = typeNames.firstIndex(of: String(name.dropFirst(2))) else {
                throw MetricsFixtureError.malformed("type \(name)")
            }
            return namespace.type(UInt32(index + 1))
        }
        guard name.hasPrefix("std:"), case .success(let type) = TypeRef.resolveStandard(String(name.dropFirst(4))) else {
            throw MetricsFixtureError.malformed("type \(name)")
        }
        return type
    }

    public static func propertyRef(_ name: String) throws -> PropertyRef {
        if name.hasPrefix("m:") {
            guard let index = propertyNames.firstIndex(of: String(name.dropFirst(2))) else {
                throw MetricsFixtureError.malformed("property \(name)")
            }
            return namespace.property(UInt32(index + 1))
        }
        guard name.hasPrefix("std:"),
              case .success(let property) = PropertyRef.resolveStandard(String(name.dropFirst(4))) else {
            throw MetricsFixtureError.malformed("property \(name)")
        }
        return property
    }

    static func uint(_ any: Any?) throws -> UInt64 {
        guard let number = any as? NSNumber else { throw MetricsFixtureError.malformed("uint \(String(describing: any))") }
        return number.uint64Value
    }

    public static func value(_ any: Any?) throws -> Value {
        guard let object = any as? [String: Any], object.count == 1, let (kind, x) = object.first else {
            throw MetricsFixtureError.malformed("value \(String(describing: any))")
        }
        switch kind {
        case "null":
            return .null
        case "uint":
            return .unsignedInt(try uint(x))
        case "string":
            guard let s = x as? String else { throw MetricsFixtureError.malformed("string") }
            return .string(s)
        case "float":
            if let spelled = x as? String {
                switch spelled {
                case "NaN": return .float64(.nan)
                case "Infinity": return .float64(.infinity)
                case "-Infinity": return .float64(-.infinity)
                case "-0.0": return .float64(-0.0)
                default: throw MetricsFixtureError.malformed("float \(spelled)")
                }
            }
            guard let number = x as? NSNumber else { throw MetricsFixtureError.malformed("float") }
            return .float64(number.doubleValue)
        case "gap":
            guard let token = x as? String, let index = gapNames.firstIndex(of: token) else {
                throw MetricsFixtureError.malformed("gap")
            }
            return .unsignedInt(UInt64(index + 1))
        case "uint_range":
            guard let bounds = x as? [Any], bounds.count == 2 else { throw MetricsFixtureError.malformed("uint_range") }
            let a = try uint(bounds[0])
            let b = try uint(bounds[1])
            return .list((a...b).map { .unsignedInt($0) })
        case "list":
            guard let values = x as? [Any] else { throw MetricsFixtureError.malformed("list") }
            return .list(try values.map(value))
        case "record":
            guard let record = x as? [String: Any], let type = record["type"] as? String else {
                throw MetricsFixtureError.malformed("record")
            }
            return .record(SmallRecord(
                typeRef: try typeRef(type),
                properties: try properties(record["props"]).map { Property(property: $0.0, value: $0.1) }
            ))
        case "enum":
            guard let spelled = x as? String else { throw MetricsFixtureError.malformed("enum") }
            let parts = spelled.split(separator: ".", maxSplits: 1).map(String.init)
            guard parts.count == 2,
                  let token = resolveStandardEnumValue(enumName: parts[0], valueName: parts[1]) else {
                throw MetricsFixtureError.malformed("enum \(spelled)")
            }
            return .enumToken(token)
        default:
            throw MetricsFixtureError.malformed("value kind \(kind)")
        }
    }

    public static func properties(_ any: Any?) throws -> [(PropertyRef, Value)] {
        guard let object = any as? [String: Any] else { return [] }
        return try object.keys.sorted().map { (try propertyRef($0), try value(object[$0])) }
    }

    public static func items(_ any: Any?) throws -> [ModelItem] {
        if let object = any as? [String: Any], let repeated = object["repeat"] as? [String: Any] {
            let count = try uint(repeated["count"])
            let first = try uint(repeated["first_id"])
            let step = try uint(repeated["id_step"])
            let v = try value(repeated["value"])
            return (0..<count).map { ModelItem(itemID: ItemId(first + $0 * step), value: v) }
        }
        guard let array = any as? [Any] else { throw MetricsFixtureError.malformed("items") }
        var out: [ModelItem] = []
        for element in array {
            guard let item = element as? [String: Any] else { throw MetricsFixtureError.malformed("item") }
            if item["repeat"] != nil {
                out.append(contentsOf: try items(item))
                continue
            }
            out.append(ModelItem(
                itemID: ItemId(try uint(item["id"])),
                value: item["value"] == nil ? .null : try value(item["value"]),
                properties: try properties(item["props"])
            ))
        }
        return out
    }

    static func optionalUInt(_ op: [String: Any], _ key: String) throws -> UInt64? {
        (op[key] == nil || op[key] is NSNull) ? nil : try uint(op[key])
    }

    public static func operations(_ any: Any?) throws -> [StoreOperation] {
        guard let ops = any as? [[String: Any]] else { throw MetricsFixtureError.malformed("ops") }
        var out: [StoreOperation] = []
        for op in ops {
            let model = { ModelId(try uint(op["model"])) }
            switch op["op"] as? String {
            case "create_node":
                let props: [Property] = try properties(op["props"]).map { Property(property: $0.0, value: $0.1) }
                let parent: NodeId? = try optionalUInt(op, "parent").map { NodeId($0) }
                out.append(StoreOperation.createNode(
                    id: NodeId(try uint(op["id"])),
                    nodeType: try typeRef(op["type"] as? String ?? ""),
                    parentID: parent,
                    childIndex: nil,
                    properties: props
                ))
            case "set_property":
                out.append(.setProperty(
                    id: NodeId(try uint(op["node"])),
                    property: try propertyRef(op["prop"] as? String ?? ""),
                    value: try value(op["value"])
                ))
            case "clear_property":
                out.append(.clearProperty(
                    id: NodeId(try uint(op["node"])),
                    property: try propertyRef(op["prop"] as? String ?? "")
                ))
            case "create_model":
                let type = try typeRef(op["type"] as? String ?? "")
                let count = try optionalUInt(op, "item_count") ?? 0
                let ids: ClosedRange<UInt64>
                if let range = op["model_range"] as? [Any], range.count == 2 {
                    ids = try uint(range[0])...uint(range[1])
                } else {
                    let id = try uint(op["model"])
                    ids = id...id
                }
                for id in ids {
                    out.append(.createModel(id: ModelId(id), modelType: type, itemCount: count))
                }
            case "model_insert":
                out.append(.modelInsert(
                    id: try model(),
                    index: try uint(op["index"]),
                    items: try items(op["items"])
                ))
            case "model_delete":
                out.append(.modelDelete(
                    id: try model(),
                    index: try optionalUInt(op, "index"),
                    count: try optionalUInt(op, "count"),
                    itemIds: try ((op["item_ids"] as? [Any]) ?? []).map { ItemId(try uint($0)) }
                ))
            case "model_update":
                out.append(.modelUpdate(
                    id: try model(),
                    index: try optionalUInt(op, "index"),
                    items: try items(op["items"])
                ))
            case "model_reset_range":
                out.append(.modelResetRange(
                    id: try model(),
                    startIndex: try optionalUInt(op, "start_index") ?? 0,
                    items: try items(op["items"]),
                    totalCount: try optionalUInt(op, "total_count")
                ))
            default:
                throw MetricsFixtureError.malformed("op \(String(describing: op["op"]))")
            }
        }
        return out
    }

    /// Every setup transaction of a fixture, in order (each accepted by both clients).
    public static func setupTransactions(_ fixture: [String: Any]) throws -> [[StoreOperation]] {
        try ((fixture["setup"] as? [[String: Any]]) ?? []).map { try operations($0["ops"]) }
    }

    /// A fixture case by name.
    public static func caseNamed(_ fixture: [String: Any], _ name: String) throws -> [String: Any] {
        guard let found = ((fixture["cases"] as? [[String: Any]]) ?? []).first(where: { $0["name"] as? String == name }) else {
            throw MetricsFixtureError.malformed("case \(name)")
        }
        return found
    }

    /// `operations` with every `SeriesGraph` created with `epoch_unix_ms = epoch` (presentation
    /// overflow tests: the profile bounds the epoch only below, G1).
    public static func withGraphEpoch(_ operations: [StoreOperation], _ epoch: UInt64) -> [StoreOperation] {
        let epochProperty = namespace.property(MetricsPropertyID.epochUnixMs)
        return operations.map { op in
            guard case .createNode(let id, let type, let parent, let index, let properties) = op,
                  type == namespace.seriesGraph else { return op }
            let replaced = properties.map { $0.property == epochProperty ? Property(property: epochProperty, value: .unsignedInt(epoch)) : $0 }
            return .createNode(id: id, nodeType: type, parentID: parent, childIndex: index, properties: replaced)
        }
    }

    /// The capable-client replica after `fixture`'s setup with every graph's epoch set to `epoch`.
    public static func capableSetupState(_ name: String, graphEpoch epoch: UInt64) throws -> SemanticStore {
        var store = SemanticStore()
        var ledger = MetricsLedger()
        for ops in try setupTransactions(try load(name)) {
            var staged = store.cloneStaging()
            switch MetricsTransactionCheck.applyAll(
                store: &staged, namespace: namespace, ledger: ledger, operations: withGraphEpoch(ops, epoch)
            ) {
            case .success(let next):
                store = staged
                ledger = next
            case .failure(let error):
                throw MetricsFixtureError.malformed("\(name) setup with epoch \(epoch) refused: \(error)")
            }
        }
        return store
    }

    /// The capable-client replica and ledger after a fixture's setup.
    public static func capableSetupState(_ name: String) throws -> (SemanticStore, MetricsLedger) {
        let fixture = try load(name)
        var store = SemanticStore()
        var ledger = MetricsLedger()
        for ops in try setupTransactions(fixture) {
            var staged = store.cloneStaging()
            switch MetricsTransactionCheck.applyAll(store: &staged, namespace: namespace, ledger: ledger, operations: ops) {
            case .success(let next):
                store = staged
                ledger = next
            case .failure(let error):
                throw MetricsFixtureError.malformed("\(name) setup refused: \(error)")
            }
        }
        return (store, ledger)
    }
}
