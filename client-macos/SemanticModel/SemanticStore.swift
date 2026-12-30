//
// SemanticStore.swift
// SemanticModel
//
// Non-authoritative in-memory semantic graph replica store (§6.2, §6.3, §8, §13, §26).
// Platform-neutral: NEVER import AppKit or Cocoa in this file.
//
// A List/Table/Tree `value` is its server-promoted selection (§6.3, §7.6, §8): the store
// enforces only the cache-independent rules shared with the Rust store — the value is an ItemId,
// and it is held only while selection_mode is single or multiple.
//
// Standard property 31 `shortcut` (§4 inv. 13, §7.4, §7.7, §22.5, §26) is checked with the same
// rules, order and error codes as the Rust store: the canonical grammar (`Shortcut.swift`), the
// node type's admission, and uniqueness within one tree (the window-owning root Surface and
// everything under it, nested Surfaces included), including MOVE_NODE into another tree.
//
// A hierarchical model's shape (standard item properties 32 `tree_depth` and 33
// `descendant_count`, §8) and the §26 limit `maxModelTreeDepth` are checked by
// `validateModelTree(_:)` after the last operation of a transaction that touches the model, with
// the same rules, order and error codes as the Rust store (`Model.validateTreeShape`).
//
// The standard `keep_visible` property (§4 inv. 13, §6.3, §8, §22.7) is the server-hinted
// keep-in-view item: presentation guidance, never selection. Same rules, order and error code as
// the Rust store, on the resulting property set: an ItemId only, held only by a List, Table or
// Tree that has a model_ref (clearing model_ref while it is held is refused). Item presence is
// not checked, because this sparse replica may not cache the item.
//
// The standard Split container (§4 inv. 13, §7.3, §10, §26; `Split.swift`): its `split_axis` must
// be SplitAxis side_by_side or stacked and is admitted on no other node type (CREATE_NODE,
// SET_PROPERTY, BATCH_PROPERTY_SET), and a CREATE_NODE or MOVE_NODE that would give a Split more
// than `maxSplitPanes` children is refused. Same rules, order and codes as the Rust store.
//
// The choice controls and the Dialog container (§4 inv. 13, §7.2, §7.6, §22.4; `Choice.swift`,
// `Dialog.swift`; PX-016-G03): on a ChoiceGroup or Select, `items` must be a list of choices and
// `value` the ItemId of one of them; on a Tabs, `value` must be an ItemId (checked on the
// properties the node would hold after CREATE_NODE, SET_PROPERTY, CLEAR_PROPERTY and
// BATCH_PROPERTY_SET). At most one Dialog of a tree is presented, and the dialog keys `return` and
// `escape` are admitted only on a Button inside a Dialog and are unique within the nearest one
// (also checked on MOVE_NODE). Same rules, order and codes as the Rust store.
//
// The shell command strips and the `icon` of an action control (§4 inv. 13, §7.2, §22.4;
// `Shell.swift`; PX-016-G02): a Menu stands under a Surface that has no parent (a menu-bar menu),
// a Menu (a submenu) or a List, Table or Tree (its one context menu) and holds only Button,
// Toggle, Separator and Menu; a Toolbar stands under a Surface that has no parent, one per
// Surface, and holds only Button, Toggle, ChoiceGroup, Select, Spacer and a TextInput whose `role`
// is search (CREATE_NODE and MOVE_NODE, and every operation that changes such a TextInput's
// `role`). `icon` must be a value of `Icon` and is admitted only on Button and Toggle
// (CREATE_NODE, SET_PROPERTY, BATCH_PROPERTY_SET; value first, then type). Same rules, order and
// codes as the Rust store.
//
// Per-column metadata of a Table or Tree (§4 inv. 13, §8, §26; `ColumnMetadata.swift`):
// `column_units` and `column_sensitivities` must parse and are admitted on no other node type
// (CREATE_NODE, SET_PROPERTY, BATCH_PROPERTY_SET; value first, then type), and
// `validateColumnMetadataLengths(_:)` compares them with `columns` after the last operation of a
// transaction that touches any of the three. Same rules, order and codes as the Rust store.
//
// Architectural Invariants (§4):
// - Invariant 2: The client retains a non-authoritative replica of committed semantic UI state
//   plus local presentation state. The replica exists only to render, interact, inspect, cache,
//   and resume efficiently; it never becomes application truth.
// - Invariant 3: Presentation-only state (hover, pressed visuals, caret, IME composition,
//   scroll momentum, focus rings, local animation, window chrome) is local by default and
//   MUST NOT require server round trips.
// - Invariant 11: A client can render the first valid committed subtree before the complete
//   UI has arrived.
//

import Foundation

/// Returns `true` for the collection node types whose `value` is a promoted selection (§7.6, §8).
public func isSelectableCollection(_ nodeType: TypeRef) -> Bool {
    nodeType == .list || nodeType == .table || nodeType == .tree
}

// MARK: - Semantic Node (§6.2)

/// A node within the client-side semantic graph replica (§6.2, §6.3).
///
/// In accordance with §6.3, `Node` represents replicated semantic state and exposes
/// its structural and property state as read-only to external consumers.
public struct Node: Equatable, Sendable, CustomStringConvertible {
    /// Unique identifier for this node within the session (§6.2).
    public let id: NodeId

    /// Type reference of this node in the registry (§6.4, §7.2).
    public let nodeType: TypeRef

    /// Parent node ID in the hierarchy (`nil` for root nodes).
    public internal(set) var parentID: NodeId?

    /// Strictly ordered sequence of child node IDs (§6.2).
    public internal(set) var orderedChildren: [NodeId]

    /// Sparse map of defined property values (§7.4, §7.6).
    public internal(set) var properties: [PropertyRef: Value]

    /// Constructs a new node with the specified identity, type, parent, children, and properties dictionary.
    public init(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        orderedChildren: [NodeId] = [],
        properties: [PropertyRef: Value] = [:]
    ) {
        self.id = id
        self.nodeType = nodeType
        self.parentID = parentID
        self.orderedChildren = orderedChildren
        self.properties = properties
    }

    /// Constructs a new node with an array of property pairs.
    public init(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        orderedChildren: [NodeId] = [],
        properties: [(PropertyRef, Value)]
    ) {
        self.id = id
        self.nodeType = nodeType
        self.parentID = parentID
        self.orderedChildren = orderedChildren
        var propDict: [PropertyRef: Value] = [:]
        propDict.reserveCapacity(properties.count)
        for (k, v) in properties {
            propDict[k] = v
        }
        self.properties = propDict
    }

    /// Constructs a new node with an array of `Property` structs.
    public init(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        orderedChildren: [NodeId] = [],
        properties: [Property]
    ) {
        self.id = id
        self.nodeType = nodeType
        self.parentID = parentID
        self.orderedChildren = orderedChildren
        var propDict: [PropertyRef: Value] = [:]
        propDict.reserveCapacity(properties.count)
        for p in properties {
            propDict[p.property] = p.value
        }
        self.properties = propDict
    }

    /// Returns the property value if defined on this node.
    public func getProperty(_ prop: PropertyRef) -> Value? {
        properties[prop]
    }

    /// Returns `true` if the node has a defined value for the specified property.
    public func hasProperty(_ prop: PropertyRef) -> Bool {
        properties[prop] != nil
    }

    /// Returns an iterator over all defined properties on this node.
    public var propertyEntries: [(PropertyRef, Value)] {
        Array(properties)
    }

    /// Server-promoted selection of a `List`, `Table` or `Tree` (§6.3, §8).
    ///
    /// A collection's standard `value`, when present, is the `ItemId` the server explicitly
    /// promoted from local presentation state to semantic state. It names an item identity, never
    /// a row index. Other node types, and a collection without `value`, return `nil`.
    public var promotedSelection: ItemId? {
        guard isSelectableCollection(nodeType) else { return nil }
        return properties[.value]?.asItemID
    }

    /// Server-hinted keep-in-view item of a `List`, `Table` or `Tree` (§6.3, §8, §22.7).
    ///
    /// The standard `keep_visible` property, when present, names the `ItemId` the renderer keeps in
    /// view. It is presentation guidance and never selection state. Other node types, and a
    /// collection without it, return `nil`.
    public var keepVisible: ItemId? {
        guard isSelectableCollection(nodeType) else { return nil }
        return properties[.keepVisible]?.asItemID
    }

    /// Returns the referenced `ModelId` if this node has a `model_ref` property defined (§8).
    public var modelRef: ModelId? {
        guard let val = properties[PropertyRef.modelRef] ?? properties[PropertyRef.MODEL_REF] else {
            return nil
        }
        switch val {
        case .unsignedInt(let u):
            return ModelId(u)
        case .signedInt(let i) where i >= 0:
            return ModelId(UInt64(i))
        default:
            return nil
        }
    }

    public var description: String {
        "Node(id: \(id), type: \(nodeType), parent: \(String(describing: parentID)), children: \(orderedChildren.count), properties: \(properties.count))"
    }
}

// MARK: - Store Limits (§26)

/// Default maximum number of levels in a hierarchical collection model (§8, §26), matching the
/// Rust `DEFAULT_MAX_MODEL_TREE_DEPTH`: roots are depth 0 and the deepest item is depth 255.
public let defaultMaxModelTreeDepth = 256

/// Configurable mandatory runtime safety limits for `SemanticStore` (§26).
public struct StoreLimits: Equatable, Sendable {
    /// Maximum allowed depth of any node in the hierarchy (root is depth 1). Default: 64.
    public var maxTreeDepth: Int

    /// Maximum total active nodes allowed in the store. Default: 100,000.
    public var maxNodeCount: Int

    /// Maximum allowed length of a UTF-8 string property in bytes. Default: 1,048,576 (1 MiB).
    public var maxStringLength: Int

    /// Maximum allowed recursion depth for nested values (lists, records). Default: 16.
    public var maxValueDepth: Int

    /// Maximum allowed element count in a single `Value.list`. Default: 10,000.
    public var maxListElements: Int

    /// Maximum allowed property count in a single `SmallRecord`. Default: 1,000.
    public var maxRecordProperties: Int

    /// Maximum allowed mutation operations in a single transaction. Default: 10,000.
    public var maxTransactionOperations: Int

    /// Maximum allowed active models in the store (§26). Default: 1,000.
    public var maxModelCount: Int

    /// Maximum allowed cached items in a single collection model (§26). Default: 100,000.
    public var maxCachedItemsPerModel: Int

    /// Maximum allowed items in a single model mutation batch (§26). Default: 10,000.
    public var maxItemsPerModelOperation: Int

    /// Maximum number of levels in a hierarchical collection model (§8, §26): every cached
    /// item's `tree_depth` must be below it. Unlike `maxTreeDepth`, which bounds the semantic
    /// node tree, this bounds model data. Default: 256.
    public var maxModelTreeDepth: Int

    /// Constructs a `StoreLimits` instance with default values (§26).
    public init(
        maxTreeDepth: Int = 64,
        maxNodeCount: Int = 100_000,
        maxStringLength: Int = 1024 * 1024,
        maxValueDepth: Int = 16,
        maxListElements: Int = 10_000,
        maxRecordProperties: Int = 1_000,
        maxTransactionOperations: Int = 10_000,
        maxModelCount: Int = 1_000,
        maxCachedItemsPerModel: Int = 100_000,
        maxItemsPerModelOperation: Int = 10_000,
        maxModelTreeDepth: Int = defaultMaxModelTreeDepth
    ) {
        self.maxTreeDepth = maxTreeDepth
        self.maxNodeCount = maxNodeCount
        self.maxStringLength = maxStringLength
        self.maxValueDepth = maxValueDepth
        self.maxListElements = maxListElements
        self.maxRecordProperties = maxRecordProperties
        self.maxTransactionOperations = maxTransactionOperations
        self.maxModelCount = maxModelCount
        self.maxCachedItemsPerModel = maxCachedItemsPerModel
        self.maxItemsPerModelOperation = maxItemsPerModelOperation
        self.maxModelTreeDepth = maxModelTreeDepth
    }

    /// Convenience constructor with basic tree and string limits.
    public init(maxTreeDepth: Int, maxNodeCount: Int, maxStringLength: Int) {
        self.init(
            maxTreeDepth: maxTreeDepth,
            maxNodeCount: maxNodeCount,
            maxStringLength: maxStringLength,
            maxValueDepth: 16,
            maxListElements: 10_000,
            maxRecordProperties: 1_000
        )
    }

    /// Convenience constructor with basic tree and nested value limits.
    public init(
        maxTreeDepth: Int,
        maxNodeCount: Int,
        maxStringLength: Int,
        maxValueDepth: Int,
        maxListElements: Int,
        maxRecordProperties: Int
    ) {
        self.init(
            maxTreeDepth: maxTreeDepth,
            maxNodeCount: maxNodeCount,
            maxStringLength: maxStringLength,
            maxValueDepth: maxValueDepth,
            maxListElements: maxListElements,
            maxRecordProperties: maxRecordProperties,
            maxTransactionOperations: 10_000,
            maxModelCount: 1_000,
            maxCachedItemsPerModel: 100_000,
            maxItemsPerModelOperation: 10_000
        )
    }

    // MARK: - Fluent Limit Builders

    public func withMaxTreeDepth(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxTreeDepth = max
        return copy
    }

    public func withMaxNodeCount(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxNodeCount = max
        return copy
    }

    public func withMaxStringLength(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxStringLength = max
        return copy
    }

    public func withMaxValueDepth(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxValueDepth = max
        return copy
    }

    public func withMaxListElements(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxListElements = max
        return copy
    }

    public func withMaxRecordProperties(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxRecordProperties = max
        return copy
    }

    public func withMaxTransactionOperations(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxTransactionOperations = max
        return copy
    }

    public func withMaxModelCount(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxModelCount = max
        return copy
    }

    public func withMaxCachedItemsPerModel(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxCachedItemsPerModel = max
        return copy
    }

    public func withMaxItemsPerModelOperation(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxItemsPerModelOperation = max
        return copy
    }

    public func withMaxModelTreeDepth(_ max: Int) -> StoreLimits {
        var copy = self
        copy.maxModelTreeDepth = max
        return copy
    }

    /// Validates a `Value` against string length, nesting depth, and collection size limits.
    public func validate(value: Value) throws {
        try validateInner(value: value, depth: 1)
    }

    private func validateInner(value: Value, depth: Int) throws {
        if depth > maxValueDepth {
            throw StoreError.maxValueDepthExceeded(limit: maxValueDepth, actual: depth)
        }

        switch value {
        case .string(let s):
            if s.utf8.count > maxStringLength {
                throw StoreError.maxStringLengthExceeded(limit: maxStringLength, actual: s.utf8.count)
            }
        case .list(let items):
            if items.count > maxListElements {
                throw StoreError.maxListLengthExceeded(limit: maxListElements, actual: items.count)
            }
            for item in items {
                try validateInner(value: item, depth: depth + 1)
            }
        case .record(let rec):
            if rec.properties.count > maxRecordProperties {
                throw StoreError.maxRecordPropertiesExceeded(limit: maxRecordProperties, actual: rec.properties.count)
            }
            for prop in rec.properties {
                try validateInner(value: prop.value, depth: depth + 1)
            }
        default:
            break
        }
    }
}

// MARK: - Store Errors (§26, §32)

/// Errors returned by `SemanticStore` mutation operations (§26).
public enum StoreError: Error, Equatable, Sendable, CustomStringConvertible {
    /// Attempted to create a node using a `NodeId` that was already used in this session (§6.2).
    case nodeIdAlreadyUsed(NodeId)
    /// The specified node was not found in the store.
    case nodeNotFound(NodeId)
    /// The specified parent node was not found in the store.
    case parentNotFound(NodeId)
    /// Reordering children received an invalid list of child IDs (must be an exact permutation).
    case invalidChildrenReorder(parentID: NodeId, reason: String)
    /// Moving a node would create a parent-child cycle in the graph.
    case cycleDetected(nodeID: NodeId, targetParent: NodeId)
    /// Operation exceeds the configured maximum tree depth limit (§26).
    case maxTreeDepthExceeded(limit: Int, actual: Int)
    /// Operation exceeds the configured maximum node count limit (§26).
    case maxNodeCountExceeded(limit: Int, current: Int)
    /// Operation exceeds the configured maximum string length limit (§26).
    case maxStringLengthExceeded(limit: Int, actual: Int)
    /// Operation exceeds the configured maximum value nesting depth (§26).
    case maxValueDepthExceeded(limit: Int, actual: Int)
    /// Value list exceeds the configured maximum element count (§26).
    case maxListLengthExceeded(limit: Int, actual: Int)
    /// Small record exceeds the configured maximum properties count (§26).
    case maxRecordPropertiesExceeded(limit: Int, actual: Int)
    /// Operation exceeds the configured maximum model count limit (§26).
    case maxModelCountExceeded(limit: Int, current: Int)
    /// Collection model exceeds the configured maximum cached items limit (§26).
    case maxCachedItemsPerModelExceeded(limit: Int, current: Int, attempted: Int)
    /// Model mutation operation exceeds the configured maximum items limit (§26).
    case maxItemsPerModelOperationExceeded(limit: Int, actual: Int)
    /// Batch exceeds the configured maximum mutation operations limit (§26).
    case maxTransactionOperationsExceeded(limit: Int, actual: Int)
    /// Invalid model delete parameters (e.g. combined identity and range selectors, §8, §13).
    case invalidModelDelete(String)
    /// A standard property carried a value variant that disagrees with the canonical registry.
    case invalidPropertyValueType(
        property: PropertyRef,
        expected: StandardPropertyValueType,
        actual: String
    )
    /// The specified child insertion index is out of bounds for the parent's current children list.
    case childIndexOutOfBounds(index: Int, count: Int)
    /// Attempted to create a model using a `ModelId` that was already used in this session (§6.2, §8).
    case modelIdAlreadyUsed(ModelId)
    /// The specified model was not found in the store.
    case modelNotFound(ModelId)
    /// The specified item was not found in the collection model cache.
    case itemNotFound(ItemId)
    /// Operation index is out of bounds for the collection model.
    case modelIndexOutOfBounds(index: UInt64, count: UInt64)
    /// Attempted to insert a duplicate ItemId into the collection model.
    case duplicateItemId(modelID: ModelId, itemID: ItemId)
    /// A List/Table/Tree promoted selection (`value`) is not an `ItemId`, or is held while the
    /// node's `selection_mode` is absent or `none` (§6.3, §7.4, §8).
    case invalidCollectionSelection(nodeID: NodeId, reason: String)
    /// A `keep_visible` value is not an `ItemId`, or is held by a node that is not a model-backed
    /// `List`, `Table` or `Tree` (§6.3, §8).
    case invalidKeepVisible(nodeID: NodeId, reason: String)
    /// A `shortcut` value is not in the closed canonical grammar (§4 inv. 13, §26).
    case invalidShortcut(nodeID: NodeId, reason: String)
    /// A `shortcut` was set on a node type that does not admit one (§7.4).
    case shortcutNotAdmitted(nodeID: NodeId, nodeType: TypeRef)
    /// Another node in the same Surface already holds this `shortcut` (§7.4).
    case duplicateShortcut(nodeID: NodeId, existing: NodeId, shortcut: String)
    /// A `split_axis` value is not SplitAxis side_by_side or stacked (§4 inv. 13).
    case invalidSplitAxis(nodeID: NodeId, reason: String)
    /// A `split_axis` was set on a node type other than Split (§4 inv. 13, §7.3).
    case splitAxisNotAdmitted(nodeID: NodeId, nodeType: TypeRef)
    /// A Split already holds `maxSplitPanes` panes, so it cannot gain another (§26).
    case maxSplitPanesExceeded(splitID: NodeId, limit: Int)
    /// The `items` of a ChoiceGroup or Select are not a list of choices (§4 inv. 13, §7.4).
    case invalidChoiceItems(nodeID: NodeId, reason: String)
    /// The `value` of a ChoiceGroup, Select or Tabs is not a valid selection (§4 inv. 13).
    case invalidChoiceSelection(nodeID: NodeId, reason: String)
    /// A Dialog would be presented while another one of the same window is (§4 inv. 13).
    case dialogAlreadyPresented(nodeID: NodeId, existing: NodeId)
    /// A bare `return` or `escape` shortcut is not on a Button inside a Dialog (§7.4).
    case dialogShortcutOutsideDialog(nodeID: NodeId, shortcut: String)
    /// A `column_units` value is not a list of unit tokens from the closed set (§4 inv. 13, §8).
    case invalidColumnUnits(nodeID: NodeId, reason: String)
    /// A `column_sensitivities` value is not a list of ColumnSensitivity values (§4 inv. 13).
    case invalidColumnSensitivities(nodeID: NodeId, reason: String)
    /// `column_units` or `column_sensitivities` was set on a node type other than Table or Tree.
    case columnMetadataNotAdmitted(nodeID: NodeId, nodeType: TypeRef, property: String)
    /// At the end of a commit, `column_units` or `column_sensitivities` has a length other than
    /// that of `columns` (§4 inv. 13, §8, §12.1).
    case columnMetadataLengthMismatch(nodeID: NodeId, property: String, length: Int, columns: Int)
    /// A commit set or cleared `columns` but not `column_units` or `column_sensitivities`, which
    /// the node still holds (§4 inv. 13, §8, §12.1).
    case columnMetadataNotRestated(nodeID: NodeId, property: String)
    /// An `icon` value is not a value of `Icon` (§4 inv. 13; PX-016-G02).
    case invalidIcon(nodeID: NodeId, reason: String)
    /// An `icon` was set on a node type other than Button or Toggle (§4 inv. 13).
    case iconNotAdmitted(nodeID: NodeId, nodeType: TypeRef)
    /// A Menu would stand where no placement applies: its parent is not a Surface without a
    /// parent, a Menu, or a List, Table or Tree, or it has none (§4 inv. 13).
    case menuPlacementNotAdmitted(nodeID: NodeId, parent: NodeId?)
    /// A Menu would hold a child that is not a Button, Toggle, Separator or Menu.
    case menuItemNotAdmitted(nodeID: NodeId, nodeType: TypeRef, menu: NodeId)
    /// A List, Table or Tree that has a context Menu would gain a second one.
    case contextMenuAlreadyAttached(nodeID: NodeId, existing: NodeId, host: NodeId)
    /// A Toolbar would stand anywhere but directly under a Surface that has no parent.
    case toolbarPlacementNotAdmitted(nodeID: NodeId, parent: NodeId?)
    /// A Surface that has a Toolbar would gain a second one.
    case toolbarAlreadyPresent(nodeID: NodeId, existing: NodeId)
    /// A Toolbar would hold a child that is not a Button, Toggle, ChoiceGroup, Select, Spacer or a
    /// TextInput whose `role` is InputRole search.
    case toolbarItemNotAdmitted(nodeID: NodeId, nodeType: TypeRef, toolbar: NodeId)
    /// A model item's `tree_depth` reaches the configured `maxModelTreeDepth`, which counts
    /// levels, so `tree_depth` must stay below it (§8, §26).
    case maxModelTreeDepthExceeded(modelID: ModelId, index: UInt64, limit: Int, treeDepth: UInt64)
    /// A model's cached items break the preorder shape declared by `tree_depth` and
    /// `descendant_count` (§8, §12.1, §26).
    case invalidModelTree(modelID: ModelId, index: UInt64, violation: ModelTreeViolation)
    /// Generic operation error when applying an operation.
    case operationError(String)

    public var description: String {
        switch self {
        case .nodeIdAlreadyUsed(let id):
            return "NodeId \(id) has already been used in this session and cannot be reused (§6.2)"
        case .nodeNotFound(let id):
            return "node \(id) not found in store"
        case .parentNotFound(let id):
            return "parent node \(id) not found in store"
        case .invalidChildrenReorder(let parentID, let reason):
            return "invalid child permutation for parent \(parentID): \(reason)"
        case .cycleDetected(let nodeID, let targetParent):
            return "cycle detected: moving node \(nodeID) under \(targetParent) creates an ancestor loop"
        case .maxTreeDepthExceeded(let limit, let actual):
            return "tree depth limit exceeded: max allowed is \(limit), attempted depth is \(actual)"
        case .maxNodeCountExceeded(let limit, let current):
            return "node count limit exceeded: max allowed is \(limit), current count is \(current)"
        case .maxStringLengthExceeded(let limit, let actual):
            return "string length limit exceeded: max allowed is \(limit) bytes, actual length is \(actual)"
        case .maxValueDepthExceeded(let limit, let actual):
            return "value nesting depth limit exceeded: max allowed is \(limit), actual depth is \(actual)"
        case .maxListLengthExceeded(let limit, let actual):
            return "list length limit exceeded: max allowed is \(limit) elements, actual length is \(actual)"
        case .maxRecordPropertiesExceeded(let limit, let actual):
            return "record properties limit exceeded: max allowed is \(limit), actual count is \(actual)"
        case .maxModelCountExceeded(let limit, let current):
            return "model count limit exceeded: max allowed is \(limit), current count is \(current)"
        case .maxCachedItemsPerModelExceeded(let limit, let current, let attempted):
            return "cached items per model limit exceeded: max allowed is \(limit), current cached is \(current), attempted is \(attempted)"
        case .maxItemsPerModelOperationExceeded(let limit, let actual):
            return "items per model operation limit exceeded: max allowed is \(limit), actual count is \(actual)"
        case .maxTransactionOperationsExceeded(let limit, let actual):
            return "transaction operations limit exceeded: max allowed is \(limit), actual count is \(actual)"
        case .invalidModelDelete(let reason):
            return "invalid model delete: \(reason)"
        case .invalidPropertyValueType(let property, let expected, let actual):
            return "property \(property) requires \(expected.rawValue), got \(actual)"
        case .childIndexOutOfBounds(let index, let count):
            return "child index \(index) out of bounds (current child count: \(count))"
        case .modelIdAlreadyUsed(let id):
            return "ModelId \(id) has already been used in this session and cannot be reused (§6.2)"
        case .modelNotFound(let id):
            return "model \(id) not found in store"
        case .itemNotFound(let id):
            return "item \(id) not found in model"
        case .modelIndexOutOfBounds(let index, let count):
            return "model index \(index) out of bounds (item count: \(count))"
        case .duplicateItemId(let modelID, let itemID):
            return "duplicate item ID \(itemID) in model \(modelID)"
        case .invalidCollectionSelection(let nodeID, let reason):
            return "invalid promoted selection on collection node \(nodeID): \(reason)"
        case .invalidKeepVisible(let nodeID, let reason):
            return "invalid keep_visible on node \(nodeID): \(reason)"
        case .invalidShortcut(let nodeID, let reason):
            return "invalid shortcut on node \(nodeID): \(reason)"
        case .shortcutNotAdmitted(let nodeID, let nodeType):
            return "node \(nodeID) of type \(nodeType) does not admit a shortcut"
        case .duplicateShortcut(let nodeID, let existing, let shortcut):
            return "shortcut \"\(shortcut)\" on node \(nodeID) is already held by node \(existing) in the same Surface"
        case .invalidSplitAxis(let nodeID, let reason):
            return "invalid split_axis on node \(nodeID): \(reason)"
        case .splitAxisNotAdmitted(let nodeID, let nodeType):
            return "node \(nodeID) of type \(nodeType) does not admit split_axis; only a Split does"
        case .maxSplitPanesExceeded(let splitID, let limit):
            return "split \(splitID) already holds \(limit) panes, the most a Split admits (§26)"
        case .invalidChoiceItems(let nodeID, let reason):
            return "invalid items on node \(nodeID): \(reason)"
        case .invalidChoiceSelection(let nodeID, let reason):
            return "invalid selection on node \(nodeID): \(reason)"
        case .dialogAlreadyPresented(let nodeID, let existing):
            return "dialog \(nodeID) cannot be presented while dialog \(existing) is presented in the same window"
        case .dialogShortcutOutsideDialog(let nodeID, let shortcut):
            return "shortcut \"\(shortcut)\" on node \(nodeID) is admitted only on a Button inside a Dialog"
        case .invalidColumnUnits(let nodeID, let reason):
            return "invalid column_units on node \(nodeID): \(reason)"
        case .invalidColumnSensitivities(let nodeID, let reason):
            return "invalid column_sensitivities on node \(nodeID): \(reason)"
        case .columnMetadataNotAdmitted(let nodeID, let nodeType, let property):
            return "node \(nodeID) of type \(nodeType) does not admit \(property); only a Table or Tree does"
        case .columnMetadataLengthMismatch(let nodeID, let property, let length, let columns):
            return "\(property) on node \(nodeID) has \(length) entries but columns has \(columns)"
        case .columnMetadataNotRestated(let nodeID, let property):
            return "columns on node \(nodeID) changed but \(property) was not set or cleared in the same commit"
        case .invalidIcon(let nodeID, let reason):
            return "invalid icon on node \(nodeID): \(reason)"
        case .iconNotAdmitted(let nodeID, let nodeType):
            return "node \(nodeID) of type \(nodeType) does not admit icon; only a Button or Toggle does"
        case .menuPlacementNotAdmitted(let nodeID, let parent):
            let rule = "a Menu belongs under a Surface that has no parent, a Menu, or a List, Table or Tree"
            if let parent {
                return "menu \(nodeID) cannot stand under node \(parent): \(rule)"
            }
            return "menu \(nodeID) has no parent: \(rule)"
        case .menuItemNotAdmitted(let nodeID, let nodeType, let menu):
            return "node \(nodeID) of type \(nodeType) is not a menu item of menu \(menu); only a Button, Toggle, Separator or Menu is"
        case .contextMenuAlreadyAttached(let nodeID, let existing, let host):
            return "menu \(nodeID) cannot be the context menu of node \(host), which already has menu \(existing)"
        case .toolbarPlacementNotAdmitted(let nodeID, let parent):
            let rule = "a Toolbar belongs directly under a Surface that has no parent"
            if let parent {
                return "toolbar \(nodeID) cannot stand under node \(parent): \(rule)"
            }
            return "toolbar \(nodeID) has no parent: \(rule)"
        case .toolbarAlreadyPresent(let nodeID, let existing):
            return "toolbar \(nodeID) cannot join a Surface that already has toolbar \(existing)"
        case .toolbarItemNotAdmitted(let nodeID, let nodeType, let toolbar):
            return "node \(nodeID) of type \(nodeType) is not a toolbar item of toolbar \(toolbar); only a Button, Toggle, ChoiceGroup, Select, Spacer or a TextInput with the search role is"
        case .maxModelTreeDepthExceeded(let modelID, let index, let limit, let treeDepth):
            return "model tree depth limit exceeded: item at index \(index) of model \(modelID) has tree_depth \(treeDepth), but max_model_tree_depth is \(limit) levels"
        case .invalidModelTree(let modelID, let index, let violation):
            return "invalid model tree: item at index \(index) of model \(modelID): \(violation)"
        case .operationError(let msg):
            return "operation application error: \(msg)"
        }
    }

    /// Returns the canonical conformance error code for this store error (§32).
    public var conformanceCode: String {
        switch self {
        case .nodeIdAlreadyUsed: return "node_id_already_used"
        case .nodeNotFound: return "node_not_found"
        case .parentNotFound: return "parent_not_found"
        case .invalidChildrenReorder: return "invalid_children_reorder"
        case .cycleDetected: return "cycle_detected"
        case .maxTreeDepthExceeded: return "max_tree_depth_exceeded"
        case .maxNodeCountExceeded: return "max_node_count_exceeded"
        case .maxStringLengthExceeded: return "max_string_length_exceeded"
        case .maxValueDepthExceeded: return "max_value_depth_exceeded"
        case .maxListLengthExceeded: return "max_list_length_exceeded"
        case .maxRecordPropertiesExceeded: return "max_record_properties_exceeded"
        case .maxModelCountExceeded: return "max_model_count_exceeded"
        case .maxCachedItemsPerModelExceeded: return "max_cached_items_per_model_exceeded"
        case .maxItemsPerModelOperationExceeded: return "max_items_per_model_operation_exceeded"
        case .maxTransactionOperationsExceeded: return "max_operations_exceeded"
        case .invalidModelDelete: return "invalid_model_delete"
        case .invalidPropertyValueType: return "invalid_property_value_type"
        case .childIndexOutOfBounds: return "child_index_out_of_bounds"
        case .modelIdAlreadyUsed: return "model_id_already_used"
        case .modelNotFound: return "model_not_found"
        case .itemNotFound: return "item_not_found"
        case .modelIndexOutOfBounds: return "model_index_out_of_bounds"
        case .duplicateItemId: return "duplicate_item_id"
        case .invalidCollectionSelection: return "invalid_collection_selection"
        case .invalidKeepVisible: return "invalid_keep_visible"
        case .invalidShortcut: return "invalid_shortcut"
        case .shortcutNotAdmitted: return "shortcut_not_admitted"
        case .duplicateShortcut: return "duplicate_shortcut"
        case .invalidSplitAxis: return "invalid_split_axis"
        case .splitAxisNotAdmitted: return "split_axis_not_admitted"
        case .maxSplitPanesExceeded: return "max_split_panes_exceeded"
        case .invalidChoiceItems: return "invalid_choice_items"
        case .invalidChoiceSelection: return "invalid_choice_selection"
        case .dialogAlreadyPresented: return "dialog_already_presented"
        case .dialogShortcutOutsideDialog: return "dialog_shortcut_outside_dialog"
        case .invalidColumnUnits: return "invalid_column_units"
        case .invalidColumnSensitivities: return "invalid_column_sensitivities"
        case .columnMetadataNotAdmitted: return "column_metadata_not_admitted"
        case .columnMetadataLengthMismatch: return "column_metadata_length_mismatch"
        case .columnMetadataNotRestated: return "column_metadata_not_restated"
        case .invalidIcon: return "invalid_icon"
        case .iconNotAdmitted: return "icon_not_admitted"
        case .menuPlacementNotAdmitted: return "menu_placement_not_admitted"
        case .menuItemNotAdmitted: return "menu_item_not_admitted"
        case .contextMenuAlreadyAttached: return "context_menu_already_attached"
        case .toolbarPlacementNotAdmitted: return "toolbar_placement_not_admitted"
        case .toolbarAlreadyPresent: return "toolbar_already_present"
        case .toolbarItemNotAdmitted: return "toolbar_item_not_admitted"
        case .maxModelTreeDepthExceeded: return "max_model_tree_depth_exceeded"
        case .invalidModelTree(_, _, let violation): return violation.conformanceCode
        case .operationError: return "operation_error"
        }
    }
}

// MARK: - Store Mutation Operations (§13)

/// High-level semantic mutation operation wrapping store primitives (§13).
public enum StoreOperation: Equatable, Sendable {
    /// Creates a new node in the graph (§13 CREATE_NODE, §6.2, §26).
    case createNode(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        childIndex: Int? = nil,
        properties: [Property] = []
    )

    /// Deletes a node and all descendants recursively (§13 DELETE_NODE, §6.2).
    case deleteNode(id: NodeId)

    /// Sets or updates a property on a node (§13 SET_PROPERTY, §26).
    case setProperty(id: NodeId, property: PropertyRef, value: Value)

    /// Clears a property from a node (§13 CLEAR_PROPERTY).
    case clearProperty(id: NodeId, property: PropertyRef)

    /// Moves a node to a new parent or index (§13 MOVE_NODE, §26).
    case moveNode(id: NodeId, newParentID: NodeId?, newChildIndex: Int?)

    /// Reorders the children of a parent node (§13 REORDER_CHILDREN).
    case reorderChildren(parentID: NodeId, newOrder: [NodeId])

    /// Sets multiple properties on a node atomically (§13 BATCH_PROPERTY_SET, §26).
    case batchPropertySet(id: NodeId, properties: [Property])

    /// Creates a new collection model (§13 CREATE_MODEL, §8).
    case createModel(id: ModelId, modelType: TypeRef, itemCount: UInt64)

    /// Inserts items into a collection model at a specified index (§13 MODEL_INSERT, §8).
    case modelInsert(id: ModelId, index: UInt64, items: [ModelItem])

    /// Deletes items from a collection model by item identity or index range (§13 MODEL_DELETE, §8).
    case modelDelete(id: ModelId, index: UInt64?, count: UInt64?, itemIds: [ItemId])

    /// Updates existing items in a collection model (§13 MODEL_UPDATE, §8).
    case modelUpdate(id: ModelId, index: UInt64?, items: [ModelItem])

    /// Resets/replaces a range of cached items in a collection model (§13 MODEL_RESET_RANGE, §8).
    case modelResetRange(id: ModelId, startIndex: UInt64, items: [ModelItem], totalCount: UInt64?)

    /// Convenience factory for creating a `createNode` operation with property pairs.
    public static func create(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        childIndex: Int? = nil,
        properties: [(PropertyRef, Value)] = []
    ) -> StoreOperation {
        .createNode(
            id: id,
            nodeType: nodeType,
            parentID: parentID,
            childIndex: childIndex,
            properties: properties.map { Property(property: $0.0, value: $0.1) }
        )
    }

    /// Convenience factory for creating a `createNode` operation with property pairs.
    public static func createNode(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        childIndex: Int? = nil,
        properties: [(PropertyRef, Value)]
    ) -> StoreOperation {
        .createNode(
            id: id,
            nodeType: nodeType,
            parentID: parentID,
            childIndex: childIndex,
            properties: properties.map { Property(property: $0.0, value: $0.1) }
        )
    }

    /// Convenience factory for creating a `batchPropertySet` operation with property pairs.
    public static func batch(
        id: NodeId,
        properties: [(PropertyRef, Value)]
    ) -> StoreOperation {
        .batchPropertySet(
            id: id,
            properties: properties.map { Property(property: $0.0, value: $0.1) }
        )
    }

    /// Convenience factory for creating a `batchPropertySet` operation with property pairs.
    public static func batchPropertySet(
        id: NodeId,
        properties: [(PropertyRef, Value)]
    ) -> StoreOperation {
        .batchPropertySet(
            id: id,
            properties: properties.map { Property(property: $0.0, value: $0.1) }
        )
    }

    /// Convenience factory for creating a `modelDelete` operation by item IDs.
    public static func modelDeleteItems(id: ModelId, itemIds: [ItemId]) -> StoreOperation {
        .modelDelete(id: id, index: nil, count: nil, itemIds: itemIds)
    }

    /// Convenience factory for creating a `modelDelete` operation by index range.
    public static func modelDeleteRange(id: ModelId, index: UInt64, count: UInt64) -> StoreOperation {
        .modelDelete(id: id, index: index, count: count, itemIds: [])
    }

    /// Applies this operation to a mutable `SemanticStore` instance (§13).
    public func apply(to store: inout SemanticStore) throws {
        switch self {
        case .createNode(let id, let nodeType, let parentID, let childIndex, let properties):
            try store.createNode(id: id, nodeType: nodeType, parentID: parentID, childIndex: childIndex, properties: properties)
        case .deleteNode(let id):
            _ = try store.deleteNode(id)
        case .setProperty(let id, let property, let value):
            _ = try store.setProperty(nodeID: id, property: property, value: value)
        case .clearProperty(let id, let property):
            _ = try store.clearProperty(nodeID: id, property: property)
        case .moveNode(let id, let newParentID, let newChildIndex):
            try store.moveNode(nodeID: id, newParentID: newParentID, newChildIndex: newChildIndex)
        case .reorderChildren(let parentID, let newOrder):
            try store.reorderChildren(parentID: parentID, newOrder: newOrder)
        case .batchPropertySet(let id, let properties):
            try store.batchPropertySet(nodeID: id, properties: properties)
        case .createModel(let id, let modelType, let itemCount):
            try store.createModel(id: id, modelType: modelType, itemCount: itemCount)
        case .modelInsert(let id, let index, let items):
            try store.modelInsert(id: id, index: index, items: items)
        case .modelDelete(let id, let index, let count, let itemIds):
            try store.modelDelete(id: id, index: index, count: count, itemIds: itemIds)
        case .modelUpdate(let id, let index, let items):
            try store.modelUpdate(id: id, index: index, items: items)
        case .modelResetRange(let id, let startIndex, let items, let totalCount):
            try store.modelResetRange(id: id, startIndex: startIndex, items: items, totalCount: totalCount)
        }
    }

    /// The node whose `columns`, `column_units` or `column_sensitivities` this operation sets or
    /// clears, if any (§8): the lengths are compared after its last such operation.
    public var columnMetadataNodeID: NodeId? {
        columnMetadataTouch?.node
    }

    /// The node whose column properties this operation sets or clears, and which (§8). A
    /// CREATE_NODE that sets any of them counts as setting all three, as in the Rust store.
    public var columnMetadataTouch: (node: NodeId, touch: ColumnTouch)? {
        var touch = ColumnTouch()
        let node: NodeId
        switch self {
        case .createNode(let id, _, _, _, let properties):
            guard properties.contains(where: { affectsColumnMetadataLength($0.property) }) else {
                return nil
            }
            touch.created = true
            node = id
        case .batchPropertySet(let id, let properties):
            for property in properties { touch.note(property.property) }
            node = id
        case .setProperty(let id, let property, _), .clearProperty(let id, let property):
            touch.note(property)
            node = id
        default:
            return nil
        }
        return touch == ColumnTouch() ? nil : (node, touch)
    }

    /// The collection model this operation edits, if it is a model operation (§8, §13).
    public var modelID: ModelId? {
        switch self {
        case .createModel(let id, _, _),
             .modelInsert(let id, _, _),
             .modelDelete(let id, _, _, _),
             .modelUpdate(let id, _, _),
             .modelResetRange(let id, _, _, _):
            return id
        default:
            return nil
        }
    }

    /// Returns `true` if this operation is a scalar `setProperty` mutation (§7.6, §20.2).
    public var isScalarSetProperty: Bool {
        if case .setProperty(_, _, let value) = self {
            return value.isScalar
        }
        return false
    }
}

/// Convenience alias matching protocol terminology (§13).
public typealias Operation = StoreOperation

/// Maps the index of the last operation touching each collection model to that model, and lists
/// the nodes whose column lists the transaction touched by their last touching index (§8, §12.1).
///
/// A model's `tree_depth`/`descendant_count` shape can only be judged once the transaction has
/// finished editing it: inserting a child needs the `MODEL_INSERT` and the ancestors'
/// `MODEL_UPDATE` together. Checking after that model's last operation keeps a deterministic
/// operation index, identical to the Rust store's.
///
/// `columns`, `column_units` and `column_sensitivities` may be changed by separate operations of
/// one commit and the rule holds at the end of the commit (PX-094-G01), so they are compared once
/// after the last operation (`finish(_:)`), node by node in last-touch order; a refusal names the
/// last operation that touched the node's column lists, as the Rust store does.
public struct ModelTreeCheckpoints: Sendable {
    private let lastTouch: [Int: ModelId]
    private let columnTouches: [(index: Int, node: NodeId, touch: ColumnTouch)]

    public init(_ operations: [StoreOperation]) {
        var last: [ModelId: Int] = [:]
        var lastColumns: [NodeId: (index: Int, touch: ColumnTouch)] = [:]
        for (idx, op) in operations.enumerated() {
            if let id = op.modelID { last[id] = idx }
            if let (node, touch) = op.columnMetadataTouch {
                var entry = lastColumns[node] ?? (idx, ColumnTouch())
                entry.index = idx
                entry.touch.merge(touch)
                lastColumns[node] = entry
            }
        }
        var byIndex: [Int: ModelId] = [:]
        for (id, idx) in last { byIndex[idx] = id }
        lastTouch = byIndex
        columnTouches = lastColumns
            .map { (index: $0.value.index, node: $0.key, touch: $0.value.touch) }
            .sorted { $0.index < $1.index }
    }

    /// Validates the model whose last touch is operation `idx`, if any.
    public func check(_ staged: SemanticStore, afterOperation idx: Int) throws {
        if let id = lastTouch[idx] {
            try staged.validateModelTree(id)
        }
    }

    /// After the last operation: validates each touched node's column lists against its
    /// `columns`, in last-touch order (§8). Returns the first refusal with the index of the last
    /// operation that touched that node's column lists, or `nil`.
    public func finish(_ staged: SemanticStore) -> (opIndex: Int, error: StoreError)? {
        for touch in columnTouches {
            do {
                try staged.validateColumnMetadataCommit(touch.node, touch: touch.touch)
            } catch let error as StoreError {
                return (touch.index, error)
            } catch {
                return (touch.index, .operationError(error.localizedDescription))
            }
        }
        return nil
    }
}

// MARK: - SemanticStore (§6.2, §6.3, §13, §26)

/// Non-authoritative client replica of the semantic node graph (§6.2, §6.3, §12, §26).
///
/// # State Ownership & Replica Role (§6.3, Invariant 2)
///
/// Unlike the authoritative server-side store which computes application logic, the client-side
/// `SemanticStore` is an explicitly **non-authoritative replica**. It exists solely to:
/// 1. Maintain a local reflected graph of committed semantic UI state;
/// 2. Supply semantic hierarchy and property state to the local platform renderer (AppKit, §22);
/// 3. Provide an inspection and accessibility interface (§22.8, §22.9);
/// 4. Enforce strict structural invariants (ID uniqueness, parent existence, depth/count limits)
///    so that malformed or malicious wire streams cannot corrupt client state (§26).
///
/// Presentation-only state (hover, caret, scroll momentum, window positions) is intentionally
/// local and separate from this store (Invariant 3).
public struct SemanticStore: Equatable, Sendable {
    /// Active nodes mapped by `NodeId`.
    private var nodes: [NodeId: Node]

    /// Top-level root node IDs (`parent_id == nil`), in insertion order.
    private var roots: [NodeId]

    /// Set of all `NodeId`s that have ever been created in this session (§6.2 invariant).
    private var usedIDs: Set<NodeId>

    /// Active collection models mapped by `ModelId` (§8, §13).
    private var models: [ModelId: Model]

    /// Set of all `ModelId`s that have ever been created in this session (§6.2, §8 invariant).
    private var usedModelIDs: Set<ModelId>

    /// Mandatory runtime limits enforced by the store (§26).
    private let limitsValue: StoreLimits

    /// Authoritative committed revision counter (§12.1).
    private var revisionValue: Revision

    // MARK: - Initializers

    /// Constructs a new empty `SemanticStore` with default limits and baseline revision 0 (§12.1, §26).
    public init() {
        self.init(limits: StoreLimits(), revision: .initial)
    }

    /// Constructs a new empty `SemanticStore` with custom configured limits and baseline revision 0 (§12.1, §26).
    public init(limits: StoreLimits) {
        self.init(limits: limits, revision: .initial)
    }

    /// Constructs a new `SemanticStore` with configured limits and initial committed revision (§12.1, §18).
    public init(limits: StoreLimits, revision: Revision) {
        self.nodes = [:]
        self.roots = []
        self.usedIDs = []
        self.models = [:]
        self.usedModelIDs = []
        self.limitsValue = limits
        self.revisionValue = revision
    }

    /// Internal constructor for cloning/staging.
    internal init(
        nodes: [NodeId: Node],
        roots: [NodeId],
        usedIDs: Set<NodeId>,
        models: [ModelId: Model],
        usedModelIDs: Set<ModelId>,
        limits: StoreLimits,
        revision: Revision
    ) {
        self.nodes = nodes
        self.roots = roots
        self.usedIDs = usedIDs
        self.models = models
        self.usedModelIDs = usedModelIDs
        self.limitsValue = limits
        self.revisionValue = revision
    }

    // MARK: - Read-only Graph Inspection (§6.2, §6.3, §22.9)

    /// Returns the store's configured runtime safety limits (§26).
    public var limits: StoreLimits {
        limitsValue
    }

    /// Returns the store's current committed revision (§12.1).
    public var revision: Revision {
        revisionValue
    }

    /// Returns the number of active nodes currently in the store.
    public var nodeCount: Int {
        nodes.count
    }

    /// Returns `true` if the store contains no active nodes.
    public var isEmpty: Bool {
        nodes.isEmpty
    }

    /// Returns `true` if an active node exists with the given ID.
    public func containsNode(_ id: NodeId) -> Bool {
        nodes[id] != nil
    }

    /// Returns `true` if the given `NodeId` was ever used in this session (even if deleted, §6.2).
    public func isIDUsed(_ id: NodeId) -> Bool {
        usedIDs.contains(id)
    }

    /// Returns the node with the given ID, if active in the store.
    public func getNode(_ id: NodeId) -> Node? {
        nodes[id]
    }

    /// Returns the node with the given ID, if active in the store.
    public func node(for id: NodeId) -> Node? {
        nodes[id]
    }

    /// Collects every resource hash referenced by node properties or cached model items (§14).
    public func referencedResourceHashes() -> Set<ResourceHash> {
        var hashes = Set<ResourceHash>()
        for node in nodes.values {
            for (_, value) in node.properties {
                value.collectResourceHashes(into: &hashes)
            }
        }
        for model in models.values {
            for (_, item) in model.iterCachedItems() {
                item.value.collectResourceHashes(into: &hashes)
                for (_, value) in item.properties {
                    value.collectResourceHashes(into: &hashes)
                }
            }
        }
        return hashes
    }

    /// Returns a slice of the top-level root node IDs in insertion order.
    public var rootIDs: [NodeId] {
        roots
    }

    /// Returns the ordered child IDs for the given parent node, or `nil` if the parent does not exist.
    public func children(of parentID: NodeId) -> [NodeId]? {
        nodes[parentID]?.orderedChildren
    }

    /// Returns the parent ID of the given node, or `nil` if the node does not exist (nested `nil` for root nodes).
    public func parent(of id: NodeId) -> NodeId?? {
        nodes[id].map { $0.parentID }
    }

    /// Calculates the depth of a node in the hierarchy (root is depth 1).
    public func nodeDepth(_ id: NodeId) -> Int? {
        var currentID = id
        var depth = 0
        while true {
            guard let node = nodes[currentID] else { return nil }
            depth += 1
            if let parent = node.parentID {
                currentID = parent
            } else {
                break
            }
        }
        return depth
    }

    /// Calculates the maximum depth of any node within the subtree rooted at `id` (relative to `id`, root of subtree is 1).
    public func subtreeDepth(_ id: NodeId) -> Int {
        var maxChildDepth = 0
        if let node = nodes[id] {
            for childID in node.orderedChildren {
                let childDepth = subtreeDepth(childID)
                if childDepth > maxChildDepth {
                    maxChildDepth = childDepth
                }
            }
        }
        return 1 + maxChildDepth
    }

    /// Returns a stable pre-order walk of the subtree, or `nil` if its graph is incomplete.
    ///
    /// The store normally guarantees a proper tree. Returning `nil` on a missing or repeated
    /// node keeps consumers that validate extension fallbacks fail-closed (§11.1, §26).
    public func subtreeNodeIDs(rootedAt rootID: NodeId) -> [NodeId]? {
        guard nodes[rootID] != nil else { return nil }

        var ordered: [NodeId] = []
        var pending = [rootID]
        var seen = Set<NodeId>()
        while let nodeID = pending.popLast() {
            guard seen.insert(nodeID).inserted, let node = nodes[nodeID] else {
                return nil
            }
            ordered.append(nodeID)
            pending.append(contentsOf: node.orderedChildren.reversed())
        }
        return ordered
    }

    // MARK: - Staging & Atomic Batch Execution (§12.1, §13)

    /// Creates a private staging clone of the store for atomic batch application (§12.1).
    public func cloneStaging() -> SemanticStore {
        SemanticStore(
            nodes: self.nodes,
            roots: self.roots,
            usedIDs: self.usedIDs,
            models: self.models,
            usedModelIDs: self.usedModelIDs,
            limits: self.limitsValue,
            revision: self.revisionValue
        )
    }

    /// Commits the contents of a successful staging store into this store (§12.1).
    public mutating func commitStaging(_ staged: SemanticStore, newRevision: Revision? = nil) {
        self.nodes = staged.nodes
        self.roots = staged.roots
        self.usedIDs = staged.usedIDs
        self.models = staged.models
        self.usedModelIDs = staged.usedModelIDs
        if let rev = newRevision {
            self.revisionValue = rev
        }
    }

    /// Applies a single mutation operation directly to this store (§13).
    public mutating func apply(_ operation: StoreOperation) throws {
        try operation.apply(to: &self)
        // A lone operation is its own last touch of the model or columns it edits (§8).
        if let model = operation.modelID {
            try validateModelTree(model)
        }
        if let (node, touch) = operation.columnMetadataTouch {
            try validateColumnMetadataCommit(node, touch: touch)
        }
    }

    /// Applies a list of mutation operations atomically: if any operation fails,
    /// the store is guaranteed to remain completely unchanged in its pre-call state (§12.1).
    public mutating func apply(_ operations: [StoreOperation]) throws {
        if operations.count > limitsValue.maxTransactionOperations {
            throw StoreError.maxTransactionOperationsExceeded(
                limit: limitsValue.maxTransactionOperations,
                actual: operations.count
            )
        }
        let checkpoints = ModelTreeCheckpoints(operations)
        var staged = self.cloneStaging()
        for (idx, op) in operations.enumerated() {
            try op.apply(to: &staged)
            try checkpoints.check(staged, afterOperation: idx)
        }
        if let refusal = checkpoints.finish(staged) {
            throw refusal.error
        }
        self.commitStaging(staged)
    }

    /// Applies a sequence of mutation operations as an atomic transaction advancing from `baseRevision` to `baseRevision + 1` (§12.1).
    public mutating func applyTransaction(
        baseRevision: Revision,
        operations: [Operation]
    ) -> Result<Revision, TxnError> {
        let applier = TransactionApplier(store: self)
        let res = applier.apply(baseRevision: baseRevision, operations: operations)
        if case .success = res {
            self = applier.currentSnapshot.store
        }
        return res
    }

    /// Applies a structured `Transaction` record, validating base revision, target revision, and operational limits (§12.1).
    public mutating func applyTransactionRecord(_ record: Transaction) -> Result<Revision, TxnError> {
        let applier = TransactionApplier(store: self)
        let res = applier.apply(record: record)
        if case .success = res {
            self = applier.currentSnapshot.store
        }
        return res
    }

    // MARK: - Low-Level Mutation Primitives (§13, §26)

    /// Rejects standard-property values whose runtime variant disagrees with the canonical registry.
    ///
    /// Extension properties remain registry-defined and are validated by their negotiated handler.
    private func validatePropertyValueType(property: PropertyRef, value: Value) throws {
        // `shortcut`, `split_axis` and `icon` have their own validators, which also check the
        // value kind, so they report `invalid_shortcut` / `invalid_split_axis` / `invalid_icon`
        // exactly as the Rust store does (§4 inv. 13).
        guard property != .shortcut, property != .splitAxis, property != .icon,
              !isColumnMetadataProperty(property),
              let expected = standardPropertyValueType(property), expected != .any else {
            return
        }

        let matches = switch (expected, value) {
        case (.bool, .bool),
             (.enumToken, .enumToken),
             (.float64, .float64),
             (.list, .list),
             (.resourceHash, .resourceHash),
             (.size, .size),
             (.string, .string),
             (.unsignedInt, .unsignedInt):
            true
        default:
            false
        }
        guard matches else {
            throw StoreError.invalidPropertyValueType(
                property: property,
                expected: expected,
                actual: value.runtimeTypeName
            )
        }
    }

    /// Validates the promoted-selection invariant of one collection node's resulting properties.
    ///
    /// `value` and `selectionMode` are what the node would hold after the mutation. Both rules are
    /// cache-independent, so this replica reaches the same verdict as the Rust store (§12.1). An
    /// `ItemId` this sparse replica does not cache is not an error here (§8).
    private func validateCollectionSelection(
        nodeID: NodeId,
        nodeType: TypeRef,
        value: Value?,
        selectionMode: Value?
    ) throws {
        guard isSelectableCollection(nodeType), let value else { return }
        guard value.asItemID != nil else {
            throw StoreError.invalidCollectionSelection(
                nodeID: nodeID,
                reason: "a promoted selection must be an ItemId, never a row index or other value"
            )
        }
        let mode = selectionMode?.asEnumToken.flatMap(StandardSelectionMode.init(enumToken:))
        guard let mode, mode != .none else {
            throw StoreError.invalidCollectionSelection(
                nodeID: nodeID,
                reason: "selection_mode is none or absent, so no selection can be promoted"
            )
        }
    }

    /// Validates the `keep_visible` invariant of one node's resulting properties (§6.3, §8).
    ///
    /// `keepVisible` and `modelRef` are what the node would hold after the mutation. Same rules,
    /// order and messages as the Rust store, so both replicas reach the same verdict (§12.1).
    private func validateKeepVisible(
        nodeID: NodeId,
        nodeType: TypeRef,
        keepVisible: Value?,
        modelRef: Value?
    ) throws {
        guard let keepVisible else { return }
        let reason: String
        if !isSelectableCollection(nodeType) {
            reason = "keep_visible is admitted only on a model-backed List, Table or Tree"
        } else if keepVisible.asItemID == nil {
            reason = "keep_visible must be an ItemId, never a row index or other value"
        } else if modelRef == nil {
            reason = "keep_visible names a model item, but the node has no model_ref"
        } else {
            return
        }
        throw StoreError.invalidKeepVisible(nodeID: nodeID, reason: reason)
    }

    /// Validates one `split_axis` value, then the node type's admission (§4 inv. 13, §7.3).
    /// Same order as the `shortcut` check and as the Rust store: the value first, then the type.
    private func validateSplitAxisValue(nodeID: NodeId, nodeType: TypeRef, value: Value) throws {
        if case .failure(let error) = parseSplitAxis(value) {
            throw StoreError.invalidSplitAxis(nodeID: nodeID, reason: error.description)
        }
        guard isSplit(nodeType) else {
            throw StoreError.splitAxisNotAdmitted(nodeID: nodeID, nodeType: nodeType)
        }
    }

    /// Validates one `icon` value, then the node type's admission (§4 inv. 13; PX-016-G02). Same
    /// order as `split_axis` and as the Rust store. Any other property is accepted.
    private func validateIconValue(
        nodeID: NodeId,
        nodeType: TypeRef,
        property: PropertyRef,
        value: Value
    ) throws {
        guard property == .icon else { return }
        if case .failure(let error) = parseIcon(value) {
            throw StoreError.invalidIcon(nodeID: nodeID, reason: error.description)
        }
        guard admitsIcon(nodeType) else {
            throw StoreError.iconNotAdmitted(nodeID: nodeID, nodeType: nodeType)
        }
    }

    /// Shell placement of a node of `nodeType`, holding `role`, as a child of `parentID`
    /// (§4 inv. 13; `Shell.swift`): first where the node itself may stand (a Menu, a Toolbar),
    /// then what its parent may hold (a Menu's or a Toolbar's items). Used by CREATE_NODE and,
    /// with the node already in the store, by MOVE_NODE. Same order as the Rust store.
    private func checkShellPlacement(
        id: NodeId,
        nodeType: TypeRef,
        role: Value?,
        parentID: NodeId?
    ) throws {
        let parent = parentID.flatMap { nodes[$0] }
        // Another child of `parent`, other than `id`, of a type `matches` accepts.
        func sibling(_ parent: Node, _ matches: (TypeRef) -> Bool) -> NodeId? {
            parent.orderedChildren.first { child in
                child != id && (nodes[child].map { matches($0.nodeType) } ?? false)
            }
        }
        if isMenu(nodeType) {
            let placement = parent.flatMap {
                menuPlacement(parentType: $0.nodeType, parentIsRoot: $0.parentID == nil)
            }
            guard let placement else {
                throw StoreError.menuPlacementNotAdmitted(nodeID: id, parent: parentID)
            }
            if placement == .context, let parent, let existing = sibling(parent, isMenu) {
                throw StoreError.contextMenuAlreadyAttached(
                    nodeID: id, existing: existing, host: parent.id
                )
            }
        }
        if isToolbar(nodeType) {
            guard let parent, parent.nodeType == .surface, parent.parentID == nil else {
                throw StoreError.toolbarPlacementNotAdmitted(nodeID: id, parent: parentID)
            }
            if let existing = sibling(parent, isToolbar) {
                throw StoreError.toolbarAlreadyPresent(nodeID: id, existing: existing)
            }
        }
        if let parent {
            if isMenu(parent.nodeType), !admitsMenuItem(nodeType) {
                throw StoreError.menuItemNotAdmitted(nodeID: id, nodeType: nodeType, menu: parent.id)
            }
            if isToolbar(parent.nodeType), !admitsToolbarItem(nodeType, role: role) {
                throw StoreError.toolbarItemNotAdmitted(
                    nodeID: id, nodeType: nodeType, toolbar: parent.id
                )
            }
        }
    }

    /// Refuses a `role` the node `id` would hold when it is a Toolbar's item and the `role` would
    /// stop it being one: a toolbar TextInput keeps the search role.
    private func checkToolbarItemRole(id: NodeId, role: Value?) throws {
        guard let node = nodes[id], let toolbar = node.parentID,
              let parent = nodes[toolbar], isToolbar(parent.nodeType),
              !admitsToolbarItem(node.nodeType, role: role) else { return }
        throw StoreError.toolbarItemNotAdmitted(
            nodeID: id, nodeType: node.nodeType, toolbar: toolbar
        )
    }

    /// Shell checks for a MOVE_NODE that would re-parent `id` under `newParentID`: the moved
    /// node's own placement, and, for a Surface that gains a parent, that it carries no menu-bar
    /// Menu and no Toolbar, which only a Surface without a parent has.
    private func checkMoveKeepsShellPlacements(id: NodeId, newParentID: NodeId?) throws {
        guard let node = nodes[id] else { return }
        try checkShellPlacement(
            id: id, nodeType: node.nodeType, role: node.properties[.role], parentID: newParentID
        )
        guard node.nodeType == .surface, newParentID != nil else { return }
        for child in node.orderedChildren {
            guard let childType = nodes[child]?.nodeType else { continue }
            if isMenu(childType) {
                throw StoreError.menuPlacementNotAdmitted(nodeID: child, parent: id)
            }
            if isToolbar(childType) {
                throw StoreError.toolbarPlacementNotAdmitted(nodeID: child, parent: id)
            }
        }
    }

    /// Validates one `column_units` or `column_sensitivities` value, then the node type's
    /// admission (§4 inv. 13, §8). Same order as `split_axis` and as the Rust store. Any other
    /// property is accepted.
    private func validateColumnMetadataValue(
        nodeID: NodeId,
        nodeType: TypeRef,
        property: PropertyRef,
        value: Value
    ) throws {
        guard isColumnMetadataProperty(property) else { return }
        if let reason = columnMetadataRefusal(property, value) {
            throw property == .columnUnits
                ? StoreError.invalidColumnUnits(nodeID: nodeID, reason: reason)
                : StoreError.invalidColumnSensitivities(nodeID: nodeID, reason: reason)
        }
        guard admitsColumnMetadata(nodeType) else {
            throw StoreError.columnMetadataNotAdmitted(
                nodeID: nodeID,
                nodeType: nodeType,
                property: columnMetadataPropertyName(property)
            )
        }
    }

    /// Checks that a Table or Tree whose `columns` is present holds `column_units` and
    /// `column_sensitivities` of the same length, when present (§4 inv. 13, §8, §12.1).
    ///
    /// Transaction appliers call this after the last operation of a transaction that touches the
    /// node's `columns`, `column_units` or `column_sensitivities`, exactly as the Rust store does.
    /// A node that no longer exists, or holds no `columns` list, has nothing to compare.
    public func validateColumnMetadataLengths(_ id: NodeId) throws {
        guard let node = nodes[id], case .list(let columns)? = node.properties[.columns] else {
            return
        }
        for property in [PropertyRef.columnUnits, .columnSensitivities] {
            if case .list(let list)? = node.properties[property], list.count != columns.count {
                throw StoreError.columnMetadataLengthMismatch(
                    nodeID: id,
                    property: columnMetadataPropertyName(property),
                    length: list.count,
                    columns: columns.count
                )
            }
        }
    }

    /// The end-of-commit column rules for one node the commit touched (§4 inv. 13, §8, §12.1),
    /// as the Rust store: first the lengths, then, when the commit set or cleared `columns` without
    /// creating the node, that it also set or cleared each of `column_units` and
    /// `column_sensitivities` the node still holds (`column_metadata_not_restated`,
    /// `column_units` first; verification finding F1).
    public func validateColumnMetadataCommit(_ id: NodeId, touch: ColumnTouch) throws {
        try validateColumnMetadataLengths(id)
        guard let node = nodes[id], touch.columns, !touch.created else { return }
        for property in [PropertyRef.columnUnits, .columnSensitivities]
        where node.properties[property] != nil && !touch.restates(property) {
            throw StoreError.columnMetadataNotRestated(
                nodeID: id, property: columnMetadataPropertyName(property)
            )
        }
    }

    /// The node that scopes shortcut uniqueness for `id`: the root of its tree. In the standard
    /// profile that root is the window-owning Surface; a nested Surface is rendered inline in the
    /// enclosing window, so it shares the root's scope (same rule as the Rust store).
    private func shortcutScope(_ id: NodeId) -> NodeId {
        var current = id
        while let parent = nodes[current]?.parentID {
            current = parent
        }
        return current
    }

    /// A node in `scope`'s subtree, other than those in `exclude`, that already holds `shortcut`.
    ///
    /// lc-debt: O(nodes in the tree) per shortcut-setting operation; an index from
    /// (scope, shortcut) to NodeId would make it O(1) at the cost of maintaining it on every
    /// MOVE_NODE/DELETE_NODE.
    private func findShortcutHolder(
        scope: NodeId,
        shortcut: String,
        exclude: Set<NodeId>
    ) -> NodeId? {
        // A dialog key is scoped by its nearest Dialog: one in a nested Dialog is another scope.
        let dialogKey = isDialogKeyValue(.string(shortcut))
        var stack = [scope]
        while let id = stack.popLast() {
            guard let node = nodes[id] else { continue }
            if dialogKey, id != scope, isDialog(node.nodeType) { continue }
            if !exclude.contains(id), node.properties[.shortcut]?.asString == shortcut {
                return id
            }
            stack.append(contentsOf: node.orderedChildren)
        }
        return nil
    }

    private func checkShortcutUnique(nodeID: NodeId, scope: NodeId, value: Value) throws {
        guard let shortcut = value.asString else { return }
        if let existing = findShortcutHolder(scope: scope, shortcut: shortcut, exclude: [nodeID]) {
            throw StoreError.duplicateShortcut(nodeID: nodeID, existing: existing, shortcut: shortcut)
        }
    }

    /// Validates the `items` and `value` one ChoiceGroup, Select or Tabs would hold after a
    /// mutation (`Choice.swift`); every other node type is accepted.
    private func validateChoiceState(
        nodeID: NodeId,
        nodeType: TypeRef,
        items: Value?,
        value: Value?
    ) throws {
        switch checkChoiceState(nodeType: nodeType, items: items, value: value) {
        case nil: return
        case .items(let error):
            throw StoreError.invalidChoiceItems(nodeID: nodeID, reason: error.description)
        case .selection(let error):
            throw StoreError.invalidChoiceSelection(nodeID: nodeID, reason: error.description)
        }
    }

    /// The nearest Dialog at or above `id`, if any.
    private func nearestDialog(_ id: NodeId) -> NodeId? {
        var current: NodeId? = id
        while let nodeID = current, let node = nodes[nodeID] {
            if isDialog(node.nodeType) { return nodeID }
            current = node.parentID
        }
        return nil
    }

    /// The node a `shortcut` value on `nodeID` must be unique under: the tree's root, or for a
    /// dialog key the nearest Dialog at or above `anchor` (the node itself, or the parent of a
    /// node being created). `nil` when a node without a parent holds an ordinary shortcut.
    private func shortcutScope(
        nodeID: NodeId,
        nodeType: TypeRef,
        anchor: NodeId?,
        value: Value
    ) throws -> NodeId? {
        guard isDialogKeyValue(value) else { return anchor.map(shortcutScope) }
        guard nodeType == .button else {
            throw StoreError.shortcutNotAdmitted(nodeID: nodeID, nodeType: nodeType)
        }
        guard let dialog = anchor.flatMap(nearestDialog) else {
            throw StoreError.dialogShortcutOutsideDialog(
                nodeID: nodeID, shortcut: value.asString ?? ""
            )
        }
        return dialog
    }

    /// A presented Dialog in `scope`'s subtree other than those in `exclude` (§4 inv. 13).
    ///
    /// lc-debt: O(nodes in the tree) per operation that presents a Dialog; the tree holds at most
    /// one, so a per-root slot would make it O(1) at the cost of maintaining it on every
    /// MOVE_NODE/DELETE_NODE.
    private func findPresentedDialog(scope: NodeId, exclude: Set<NodeId>) -> NodeId? {
        var stack = [scope]
        while let id = stack.popLast() {
            guard let node = nodes[id] else { continue }
            if !exclude.contains(id), isDialog(node.nodeType),
               dialogIsPresented(visibility: node.properties[.visibility]) {
                return id
            }
            stack.append(contentsOf: node.orderedChildren)
        }
        return nil
    }

    /// Refuses presenting the Dialog `nodeID` while another one of `anchor`'s tree is.
    private func checkSinglePresentedDialog(nodeID: NodeId, anchor: NodeId) throws {
        if let existing = findPresentedDialog(scope: shortcutScope(anchor), exclude: [nodeID]) {
            throw StoreError.dialogAlreadyPresented(nodeID: nodeID, existing: existing)
        }
    }

    /// Dialog check for a MOVE_NODE that would re-parent `id` under `newParentID`: a presented
    /// Dialog the moved subtree carries must not join a tree that already presents one.
    private func checkMoveKeepsOneDialog(id: NodeId, newParentID: NodeId?) throws {
        guard let newParent = newParentID else { return }
        let destination = shortcutScope(newParent)
        guard destination != shortcutScope(id),
              let carried = findPresentedDialog(scope: id, exclude: []) else { return }
        if let existing = findPresentedDialog(scope: destination, exclude: []) {
            throw StoreError.dialogAlreadyPresented(nodeID: carried, existing: existing)
        }
    }

    /// Shortcut checks for a MOVE_NODE that would re-parent `id` under `newParentID`.
    ///
    /// A dialog key whose Dialog lies above the moved node needs a Dialog above its new place and
    /// must be unique in it; one whose Dialog moves with it keeps its scope. Every other shortcut
    /// the subtree carries joins the destination tree. Same order as the Rust store.
    private func checkMoveKeepsShortcutsUnique(id: NodeId, newParentID: NodeId?) throws {
        let oldParent = nodes[id]?.parentID
        var moved = Set<NodeId>()
        var carried: [(NodeId, String)] = []
        var carriedDialogKeys: [(NodeId, String)] = []
        var stack: [(NodeId, Bool)] = [(id, false)]
        while let (current, insideDialog) = stack.popLast() {
            guard let node = nodes[current] else { continue }
            moved.insert(current)
            if let shortcut = node.properties[.shortcut]?.asString {
                if !isDialogKeyValue(.string(shortcut)) {
                    carried.append((current, shortcut))
                } else if !insideDialog {
                    carriedDialogKeys.append((current, shortcut))
                }
            }
            let inside = insideDialog || isDialog(node.nodeType)
            stack.append(contentsOf: node.orderedChildren.map { ($0, inside) })
        }

        if !carriedDialogKeys.isEmpty {
            let oldDialog = oldParent.flatMap(nearestDialog)
            let newDialog = newParentID.flatMap(nearestDialog)
            for (holder, shortcut) in carriedDialogKeys {
                guard let dialog = newDialog else {
                    throw StoreError.dialogShortcutOutsideDialog(nodeID: holder, shortcut: shortcut)
                }
                if oldDialog == dialog { continue }
                if let existing = findShortcutHolder(scope: dialog, shortcut: shortcut, exclude: moved) {
                    throw StoreError.duplicateShortcut(nodeID: holder, existing: existing, shortcut: shortcut)
                }
            }
        }

        // A new root is its own scope; its subtree's shortcuts were already unique.
        guard let newParent = newParentID else { return }
        let destination = shortcutScope(newParent)
        guard destination != shortcutScope(id) else { return }
        // Every other shortcut the moved subtree carries joins the destination tree.
        for (holder, shortcut) in carried {
            if let existing = findShortcutHolder(scope: destination, shortcut: shortcut, exclude: moved) {
                throw StoreError.duplicateShortcut(nodeID: holder, existing: existing, shortcut: shortcut)
            }
        }
    }

    /// Validates referential integrity for semantic properties (e.g. model_ref references an existing model).
    private func validatePropertyReferences(property: PropertyRef, value: Value) throws {
        if property == .modelRef || property == .MODEL_REF {
            let modelID: ModelId
            switch value {
            case .unsignedInt(let u):
                modelID = ModelId(u)
            case .signedInt(let i) where i >= 0:
                modelID = ModelId(UInt64(i))
            default:
                throw StoreError.operationError("model_ref property must be a non-negative integer")
            }
            guard models[modelID] != nil else {
                throw StoreError.modelNotFound(modelID)
            }
        }
    }

    /// Creates a new node in the graph (§13 CREATE_NODE, §6.2, §26).
    public mutating func createNode(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        childIndex: Int? = nil,
        properties: [(PropertyRef, Value)] = []
    ) throws {
        // 1. §6.2 Invariant: NodeId never reused in session
        if usedIDs.contains(id) {
            throw StoreError.nodeIdAlreadyUsed(id)
        }

        // 2. §26 Limit: max_node_count
        if nodes.count >= limitsValue.maxNodeCount {
            throw StoreError.maxNodeCountExceeded(
                limit: limitsValue.maxNodeCount,
                current: nodes.count
            )
        }

        // 3. Check parent existence and calculate depth (§26 max_tree_depth)
        let depth: Int
        if let pid = parentID {
            guard let parentDepth = nodeDepth(pid) else {
                throw StoreError.parentNotFound(pid)
            }
            let targetDepth = parentDepth + 1
            if targetDepth > limitsValue.maxTreeDepth {
                throw StoreError.maxTreeDepthExceeded(
                    limit: limitsValue.maxTreeDepth,
                    actual: targetDepth
                )
            }
            depth = targetDepth
        } else {
            depth = 1
        }

        if depth > limitsValue.maxTreeDepth {
            throw StoreError.maxTreeDepthExceeded(
                limit: limitsValue.maxTreeDepth,
                actual: depth
            )
        }

        // 4. Validate all properties, limits, types, and referential integrity (§26)
        for (prop, val) in properties {
            try limitsValue.validate(value: val)
            try validatePropertyValueType(property: prop, value: val)
            try validatePropertyReferences(property: prop, value: val)
        }
        try validateCollectionSelection(
            nodeID: id,
            nodeType: nodeType,
            value: properties.last(where: { $0.0 == .value })?.1,
            selectionMode: properties.last(where: { $0.0 == .selectionMode })?.1
        )
        try validateKeepVisible(
            nodeID: id,
            nodeType: nodeType,
            keepVisible: properties.last(where: { $0.0 == .keepVisible })?.1,
            modelRef: properties.last(where: { $0.0 == .modelRef })?.1
        )
        try validateChoiceState(
            nodeID: id,
            nodeType: nodeType,
            items: properties.last(where: { $0.0 == .items })?.1,
            value: properties.last(where: { $0.0 == .value })?.1
        )
        for (prop, val) in properties {
            if prop == .splitAxis {
                try validateSplitAxisValue(nodeID: id, nodeType: nodeType, value: val)
            }
            try validateColumnMetadataValue(
                nodeID: id, nodeType: nodeType, property: prop, value: val
            )
            try validateIconValue(nodeID: id, nodeType: nodeType, property: prop, value: val)
        }
        for (prop, val) in properties where prop == .shortcut {
            try validateShortcutValue(nodeID: id, nodeType: nodeType, value: val)
        }
        if let shortcut = properties.last(where: { $0.0 == .shortcut })?.1,
           let scope = try shortcutScope(
               nodeID: id, nodeType: nodeType, anchor: parentID, value: shortcut
           ) {
            try checkShortcutUnique(nodeID: id, scope: scope, value: shortcut)
        }
        // §4 inv. 13: a window presents at most one Dialog.
        if let pid = parentID, isDialog(nodeType),
           dialogIsPresented(visibility: properties.last(where: { $0.0 == .visibility })?.1) {
            try checkSinglePresentedDialog(nodeID: id, anchor: pid)
        }
        // §4 inv. 13: a Menu and a Toolbar stand only where they are placed, and hold only items.
        try checkShellPlacement(
            id: id,
            nodeType: nodeType,
            role: properties.last(where: { $0.0 == .role })?.1,
            parentID: parentID
        )

        // 5. Validate insertion index bounds
        if let pid = parentID {
            guard let parentNode = nodes[pid] else {
                throw StoreError.parentNotFound(pid)
            }
            let childCount = parentNode.orderedChildren.count
            // §26: a Split holds at most maxSplitPanes panes.
            if isSplit(parentNode.nodeType), childCount >= maxSplitPanes {
                throw StoreError.maxSplitPanesExceeded(splitID: pid, limit: maxSplitPanes)
            }
            if let idx = childIndex, idx < 0 || idx > childCount {
                throw StoreError.childIndexOutOfBounds(index: idx, count: childCount)
            }
        } else {
            if let idx = childIndex, idx < 0 || idx > roots.count {
                throw StoreError.childIndexOutOfBounds(index: idx, count: roots.count)
            }
        }

        // 6. Insert into parent's orderedChildren or roots list
        if let pid = parentID {
            if let idx = childIndex {
                nodes[pid]?.orderedChildren.insert(id, at: idx)
            } else {
                nodes[pid]?.orderedChildren.append(id)
            }
        } else {
            if let idx = childIndex {
                roots.insert(id, at: idx)
            } else {
                roots.append(id)
            }
        }

        // 7. Insert node and record used ID
        let node = Node(
            id: id,
            nodeType: nodeType,
            parentID: parentID,
            orderedChildren: [],
            properties: properties
        )
        nodes[id] = node
        usedIDs.insert(id)
    }

    /// Overload for `createNode` taking an array of `Property` structs.
    public mutating func createNode(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        childIndex: Int? = nil,
        properties: [Property]
    ) throws {
        try createNode(
            id: id,
            nodeType: nodeType,
            parentID: parentID,
            childIndex: childIndex,
            properties: properties.map { ($0.property, $0.value) }
        )
    }

    /// Convenience overload for `createNode` taking a dictionary of properties.
    public mutating func createNode(
        id: NodeId,
        nodeType: TypeRef,
        parentID: NodeId? = nil,
        childIndex: Int? = nil,
        properties: [PropertyRef: Value]
    ) throws {
        try createNode(
            id: id,
            nodeType: nodeType,
            parentID: parentID,
            childIndex: childIndex,
            properties: Array(properties)
        )
    }

    /// Deletes a node and all of its descendants recursively, returning all deleted node IDs (§13 DELETE_NODE, §6.2).
    @discardableResult
    public mutating func deleteNode(_ id: NodeId) throws -> [NodeId] {
        guard let node = nodes[id] else {
            throw StoreError.nodeNotFound(id)
        }

        // 1. Remove from parent's orderedChildren or roots list
        if let pid = node.parentID {
            nodes[pid]?.orderedChildren.removeAll { $0 == id }
        } else {
            roots.removeAll { $0 == id }
        }

        // 2. Recursively delete node and all descendants
        var deleted: [NodeId] = []
        deleteSubtreeRecursive(id, deleted: &deleted)
        return deleted
    }

    private mutating func deleteSubtreeRecursive(_ id: NodeId, deleted: inout [NodeId]) {
        if let node = nodes.removeValue(forKey: id) {
            deleted.append(id)
            for childID in node.orderedChildren {
                deleteSubtreeRecursive(childID, deleted: &deleted)
            }
        }
    }

    /// Sets or updates a property on a node, returning the previous value if defined (§13 SET_PROPERTY, §26).
    @discardableResult
    public mutating func setProperty(
        nodeID: NodeId,
        property: PropertyRef,
        value: Value
    ) throws -> Value? {
        try limitsValue.validate(value: value)
        try validatePropertyValueType(property: property, value: value)
        try validatePropertyReferences(property: property, value: value)
        guard let node = nodes[nodeID] else {
            throw StoreError.nodeNotFound(nodeID)
        }
        if property == .shortcut {
            try validateShortcutValue(nodeID: nodeID, nodeType: node.nodeType, value: value)
            if let scope = try shortcutScope(
                nodeID: nodeID, nodeType: node.nodeType, anchor: nodeID, value: value
            ) {
                try checkShortcutUnique(nodeID: nodeID, scope: scope, value: value)
            }
        }
        if property == .items || property == .value {
            try validateChoiceState(
                nodeID: nodeID,
                nodeType: node.nodeType,
                items: property == .items ? value : node.properties[.items],
                value: property == .value ? value : node.properties[.value]
            )
        }
        if property == .visibility, isDialog(node.nodeType), dialogIsPresented(visibility: value) {
            try checkSinglePresentedDialog(nodeID: nodeID, anchor: nodeID)
        }
        if property == .splitAxis {
            try validateSplitAxisValue(nodeID: nodeID, nodeType: node.nodeType, value: value)
        }
        try validateColumnMetadataValue(
            nodeID: nodeID, nodeType: node.nodeType, property: property, value: value
        )
        try validateIconValue(
            nodeID: nodeID, nodeType: node.nodeType, property: property, value: value
        )
        if property == .role {
            try checkToolbarItemRole(id: nodeID, role: value)
        }
        if property == .value {
            try validateCollectionSelection(
                nodeID: nodeID,
                nodeType: node.nodeType,
                value: value,
                selectionMode: node.properties[.selectionMode]
            )
        } else if property == .selectionMode {
            try validateCollectionSelection(
                nodeID: nodeID,
                nodeType: node.nodeType,
                value: node.properties[.value],
                selectionMode: value
            )
        } else if property == .keepVisible {
            try validateKeepVisible(
                nodeID: nodeID,
                nodeType: node.nodeType,
                keepVisible: value,
                modelRef: node.properties[.modelRef]
            )
        }
        let previous = nodes[nodeID]?.properties[property]
        nodes[nodeID]?.properties[property] = value
        return previous
    }

    /// Clears a property from a node (§13 CLEAR_PROPERTY).
    @discardableResult
    public mutating func clearProperty(
        nodeID: NodeId,
        property: PropertyRef
    ) throws -> Value? {
        guard let node = nodes[nodeID] else {
            throw StoreError.nodeNotFound(nodeID)
        }
        if property == .items {
            try validateChoiceState(
                nodeID: nodeID, nodeType: node.nodeType, items: nil, value: node.properties[.value]
            )
        }
        // Clearing `visibility` presents a Dialog that was hidden or collapsed.
        if property == .visibility, isDialog(node.nodeType),
           !dialogIsPresented(visibility: node.properties[.visibility]) {
            try checkSinglePresentedDialog(nodeID: nodeID, anchor: nodeID)
        }
        // Clearing `role` takes the search role from a toolbar TextInput.
        if property == .role {
            try checkToolbarItemRole(id: nodeID, role: nil)
        }
        if property == .selectionMode {
            try validateCollectionSelection(
                nodeID: nodeID,
                nodeType: node.nodeType,
                value: node.properties[.value],
                selectionMode: nil
            )
        } else if property == .modelRef {
            try validateKeepVisible(
                nodeID: nodeID,
                nodeType: node.nodeType,
                keepVisible: node.properties[.keepVisible],
                modelRef: nil
            )
        }
        return nodes[nodeID]?.properties.removeValue(forKey: property)
    }

    /// Sets multiple properties on a node atomically (§13 BATCH_PROPERTY_SET, §26).
    public mutating func batchPropertySet(
        nodeID: NodeId,
        properties: [(PropertyRef, Value)]
    ) throws {
        for (prop, val) in properties {
            try limitsValue.validate(value: val)
            try validatePropertyValueType(property: prop, value: val)
            try validatePropertyReferences(property: prop, value: val)
        }
        guard let node = nodes[nodeID] else {
            throw StoreError.nodeNotFound(nodeID)
        }
        try validateCollectionSelection(
            nodeID: nodeID,
            nodeType: node.nodeType,
            value: properties.last(where: { $0.0 == .value })?.1 ?? node.properties[.value],
            selectionMode: properties.last(where: { $0.0 == .selectionMode })?.1
                ?? node.properties[.selectionMode]
        )
        try validateKeepVisible(
            nodeID: nodeID,
            nodeType: node.nodeType,
            keepVisible: properties.last(where: { $0.0 == .keepVisible })?.1
                ?? node.properties[.keepVisible],
            modelRef: properties.last(where: { $0.0 == .modelRef })?.1 ?? node.properties[.modelRef]
        )
        try validateChoiceState(
            nodeID: nodeID,
            nodeType: node.nodeType,
            items: properties.last(where: { $0.0 == .items })?.1 ?? node.properties[.items],
            value: properties.last(where: { $0.0 == .value })?.1 ?? node.properties[.value]
        )
        for (prop, val) in properties {
            if prop == .splitAxis {
                try validateSplitAxisValue(nodeID: nodeID, nodeType: node.nodeType, value: val)
            }
            try validateColumnMetadataValue(
                nodeID: nodeID, nodeType: node.nodeType, property: prop, value: val
            )
            try validateIconValue(
                nodeID: nodeID, nodeType: node.nodeType, property: prop, value: val
            )
        }
        for (prop, val) in properties where prop == .shortcut {
            try validateShortcutValue(nodeID: nodeID, nodeType: node.nodeType, value: val)
        }
        if let shortcut = properties.last(where: { $0.0 == .shortcut })?.1,
           let scope = try shortcutScope(
               nodeID: nodeID, nodeType: node.nodeType, anchor: nodeID, value: shortcut
           ) {
            try checkShortcutUnique(nodeID: nodeID, scope: scope, value: shortcut)
        }
        if let visibility = properties.last(where: { $0.0 == .visibility })?.1,
           isDialog(node.nodeType), dialogIsPresented(visibility: visibility) {
            try checkSinglePresentedDialog(nodeID: nodeID, anchor: nodeID)
        }
        if let role = properties.last(where: { $0.0 == .role })?.1 {
            try checkToolbarItemRole(id: nodeID, role: role)
        }
        for (prop, val) in properties {
            nodes[nodeID]?.properties[prop] = val
        }
    }

    /// Overload for `batchPropertySet` taking an array of `Property` structs.
    public mutating func batchPropertySet(
        nodeID: NodeId,
        properties: [Property]
    ) throws {
        try batchPropertySet(nodeID: nodeID, properties: properties.map { ($0.property, $0.value) })
    }

    /// Convenience overload for `batchPropertySet` taking a dictionary.
    public mutating func batchPropertySet(
        nodeID: NodeId,
        properties: [PropertyRef: Value]
    ) throws {
        try batchPropertySet(nodeID: nodeID, properties: Array(properties))
    }

    /// Moves a node to a new parent and/or child index (§13 MOVE_NODE, §26).
    public mutating func moveNode(
        nodeID: NodeId,
        newParentID: NodeId?,
        newChildIndex: Int?
    ) throws {
        guard nodes[nodeID] != nil else {
            throw StoreError.nodeNotFound(nodeID)
        }

        // 1. Cycle detection: newParentID cannot be nodeID or any descendant of nodeID
        if let targetParent = newParentID {
            if targetParent == nodeID {
                throw StoreError.cycleDetected(nodeID: nodeID, targetParent: targetParent)
            }
            var curr = targetParent
            while let parentNode = nodes[curr] {
                if let pid = parentNode.parentID {
                    if pid == nodeID {
                        throw StoreError.cycleDetected(nodeID: nodeID, targetParent: targetParent)
                    }
                    curr = pid
                } else {
                    break
                }
            }
        }

        // 2. Tree depth limit validation (§26)
        let subDepth = subtreeDepth(nodeID)
        let newParentDepth: Int
        if let pid = newParentID {
            guard let pDepth = nodeDepth(pid) else {
                throw StoreError.parentNotFound(pid)
            }
            newParentDepth = pDepth
        } else {
            newParentDepth = 0
        }

        let newTotalDepth = newParentDepth + subDepth
        if newTotalDepth > limitsValue.maxTreeDepth {
            throw StoreError.maxTreeDepthExceeded(
                limit: limitsValue.maxTreeDepth,
                actual: newTotalDepth
            )
        }

        let oldParentID = nodes[nodeID]?.parentID

        // 3. Validate newChildIndex bounds against current destination container length
        let currentDestLen: Int
        if let pid = newParentID {
            guard let pNode = nodes[pid] else {
                throw StoreError.parentNotFound(pid)
            }
            currentDestLen = pNode.orderedChildren.count
        } else {
            currentDestLen = roots.count
        }

        if let idx = newChildIndex, idx < 0 || idx > currentDestLen {
            throw StoreError.childIndexOutOfBounds(index: idx, count: currentDestLen)
        }

        // §26: a Split gains a pane only while it holds fewer than maxSplitPanes. Moving a pane
        // within its own Split adds none.
        if let pid = newParentID, let parentNode = nodes[pid], isSplit(parentNode.nodeType),
           oldParentID != pid, currentDestLen >= maxSplitPanes {
            throw StoreError.maxSplitPanesExceeded(splitID: pid, limit: maxSplitPanes)
        }

        // Shortcut uniqueness within the destination Surface, or Dialog for a dialog key (§7.4).
        try checkMoveKeepsShortcutsUnique(id: nodeID, newParentID: newParentID)
        // At most one presented Dialog in the destination tree.
        try checkMoveKeepsOneDialog(id: nodeID, newParentID: newParentID)
        // A Menu and a Toolbar keep an admitted placement, and their parents only items.
        try checkMoveKeepsShellPlacements(id: nodeID, newParentID: newParentID)

        // 4. Remove from old location
        if let oldPID = oldParentID {
            nodes[oldPID]?.orderedChildren.removeAll { $0 == nodeID }
        } else {
            roots.removeAll { $0 == nodeID }
        }

        // 5. Insert into new location
        if let pid = newParentID {
            if let idx = newChildIndex {
                let targetIdx = min(idx, nodes[pid]?.orderedChildren.count ?? 0)
                nodes[pid]?.orderedChildren.insert(nodeID, at: targetIdx)
            } else {
                nodes[pid]?.orderedChildren.append(nodeID)
            }
        } else {
            if let idx = newChildIndex {
                let targetIdx = min(idx, roots.count)
                roots.insert(nodeID, at: targetIdx)
            } else {
                roots.append(nodeID)
            }
        }

        // 6. Update node's parentID
        nodes[nodeID]?.parentID = newParentID
    }

    /// Reorders the children of a parent node to match a given sequence (§13 REORDER_CHILDREN).
    public mutating func reorderChildren(
        parentID: NodeId,
        newOrder: [NodeId]
    ) throws {
        guard let parentNode = nodes[parentID] else {
            throw StoreError.parentNotFound(parentID)
        }
        let currentChildren = parentNode.orderedChildren

        if newOrder.count != currentChildren.count {
            throw StoreError.invalidChildrenReorder(
                parentID: parentID,
                reason: "expected \(currentChildren.count) children, got \(newOrder.count)"
            )
        }

        let currentSet = Set(currentChildren)
        var newSet = Set<NodeId>()
        newSet.reserveCapacity(newOrder.count)

        for child in newOrder {
            if !currentSet.contains(child) {
                throw StoreError.invalidChildrenReorder(
                    parentID: parentID,
                    reason: "child \(child) is not a child of parent \(parentID)"
                )
            }
            if !newSet.insert(child).inserted {
                throw StoreError.invalidChildrenReorder(
                    parentID: parentID,
                    reason: "duplicate child \(child) in permutation list"
                )
            }
        }

        nodes[parentID]?.orderedChildren = newOrder
    }

    // MARK: - Collection Models (§8, §13)

    /// Returns the number of active models currently in the store (§8).
    public var modelCount: Int {
        models.count
    }

    /// Returns the IDs of all active models in the store (§8).
    public var modelIDs: [ModelId] {
        Array(models.keys)
    }

    /// Returns `true` if an active model exists with the given ID (§8).
    public func containsModel(_ id: ModelId) -> Bool {
        models[id] != nil
    }

    /// Returns `true` if the given `ModelId` was ever used in this session (even if deleted, §6.2, §8).
    public func isModelIDUsed(_ id: ModelId) -> Bool {
        usedModelIDs.contains(id)
    }

    /// Returns the model with the given ID, if active in the store.
    public func getModel(_ id: ModelId) -> Model? {
        models[id]
    }

    /// Returns the model referenced by the given node, if any (§8).
    public func getModelForNode(_ nodeID: NodeId) -> Model? {
        guard let node = nodes[nodeID], let mId = node.modelRef else {
            return nil
        }
        return models[mId]
    }

    /// Checks a model's hierarchical shape against its cached items and `maxModelTreeDepth`
    /// (§8, §26); see `Model.validateTreeShape`. A model that does not exist has no shape.
    ///
    /// Transaction appliers call this after the last operation of a transaction that touches the
    /// model, exactly as the Rust store does, so the failure carries that operation's index.
    public func validateModelTree(_ id: ModelId) throws {
        try models[id]?.validateTreeShape(maxModelTreeDepth: limitsValue.maxModelTreeDepth)
    }

    /// Creates a new collection model in the store (§13 CREATE_MODEL, §8).
    public mutating func createModel(
        id: ModelId,
        modelType: TypeRef,
        itemCount: UInt64
    ) throws {
        if usedModelIDs.contains(id) {
            throw StoreError.modelIdAlreadyUsed(id)
        }
        if models.count >= limitsValue.maxModelCount {
            throw StoreError.maxModelCountExceeded(
                limit: limitsValue.maxModelCount,
                current: models.count
            )
        }

        let model = Model(id: id, modelType: modelType, itemCount: itemCount)
        models[id] = model
        usedModelIDs.insert(id)
    }

    /// Deletes a model from the store, returning the deleted model if it existed.
    @discardableResult
    public mutating func deleteModel(_ id: ModelId) throws -> Model? {
        guard models[id] != nil else {
            throw StoreError.modelNotFound(id)
        }
        return models.removeValue(forKey: id)
    }

    /// Inserts items into a collection model at a specified index (§13 MODEL_INSERT).
    public mutating func modelInsert(
        id: ModelId,
        index: UInt64,
        items: [ModelItem]
    ) throws {
        if items.count > limitsValue.maxItemsPerModelOperation {
            throw StoreError.maxItemsPerModelOperationExceeded(
                limit: limitsValue.maxItemsPerModelOperation,
                actual: items.count
            )
        }

        for item in items {
            try limitsValue.validate(value: item.value)
            for (_, val) in item.properties {
                try limitsValue.validate(value: val)
            }
        }

        guard var model = models[id] else {
            throw StoreError.modelNotFound(id)
        }

        let projectedCached = model.cachedItemCount + items.count
        if projectedCached > limitsValue.maxCachedItemsPerModel {
            throw StoreError.maxCachedItemsPerModelExceeded(
                limit: limitsValue.maxCachedItemsPerModel,
                current: model.cachedItemCount,
                attempted: projectedCached
            )
        }

        try model.insertItems(index: index, items: items)
        models[id] = model
    }

    /// Deletes items from a collection model by item identity or index range (§13 MODEL_DELETE).
    public mutating func modelDelete(
        id: ModelId,
        index: UInt64?,
        count: UInt64?,
        itemIds: [ItemId]
    ) throws {
        if itemIds.count > limitsValue.maxItemsPerModelOperation {
            throw StoreError.maxItemsPerModelOperationExceeded(
                limit: limitsValue.maxItemsPerModelOperation,
                actual: itemIds.count
            )
        }

        guard var model = models[id] else {
            throw StoreError.modelNotFound(id)
        }

        try model.deleteItems(index: index, count: count, itemIds: itemIds)
        models[id] = model
    }

    /// Updates existing items in a collection model (§13 MODEL_UPDATE).
    public mutating func modelUpdate(
        id: ModelId,
        index: UInt64?,
        items: [ModelItem]
    ) throws {
        if items.count > limitsValue.maxItemsPerModelOperation {
            throw StoreError.maxItemsPerModelOperationExceeded(
                limit: limitsValue.maxItemsPerModelOperation,
                actual: items.count
            )
        }

        for item in items {
            try limitsValue.validate(value: item.value)
            for (_, val) in item.properties {
                try limitsValue.validate(value: val)
            }
        }

        guard var model = models[id] else {
            throw StoreError.modelNotFound(id)
        }

        try model.updateItems(index: index, items: items)
        models[id] = model
    }

    /// Resets/replaces a range of cached items in a collection model (§13 MODEL_RESET_RANGE).
    public mutating func modelResetRange(
        id: ModelId,
        startIndex: UInt64,
        items: [ModelItem],
        totalCount: UInt64?
    ) throws {
        if items.count > limitsValue.maxItemsPerModelOperation {
            throw StoreError.maxItemsPerModelOperationExceeded(
                limit: limitsValue.maxItemsPerModelOperation,
                actual: items.count
            )
        }

        for item in items {
            try limitsValue.validate(value: item.value)
            for (_, val) in item.properties {
                try limitsValue.validate(value: val)
            }
        }

        guard var model = models[id] else {
            throw StoreError.modelNotFound(id)
        }

        let endIndex = startIndex.addingReportingOverflow(UInt64(items.count)).partialValue
        func overlapCount(_ model: Model) -> Int {
            model.iterCachedItems().filter { $0.0 >= startIndex && $0.0 < endIndex }.count
        }
        func projected(_ model: Model) -> Int {
            model.cachedItemCount - overlapCount(model) + items.count
        }
        var projectedCached = projected(model)
        if projectedCached > limitsValue.maxCachedItemsPerModel {
            let need = projectedCached - limitsValue.maxCachedItemsPerModel
            model.evictFarthestOutside(keepStart: startIndex, keepEnd: endIndex, count: need)
            projectedCached = projected(model)
        }
        if projectedCached > limitsValue.maxCachedItemsPerModel {
            throw StoreError.maxCachedItemsPerModelExceeded(
                limit: limitsValue.maxCachedItemsPerModel,
                current: model.cachedItemCount,
                attempted: projectedCached
            )
        }

        try model.resetRange(startIndex: startIndex, items: items, totalCount: totalCount)
        models[id] = model
    }
}
