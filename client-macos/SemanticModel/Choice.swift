//
// Choice.swift
// SemanticModel
//
// The standard choice controls ChoiceGroup and Select, and the page container Tabs
// (§4 inv. 13, §7.2, §7.4, §7.6, §22.4; PX-016-G03).
// Platform-neutral: NEVER import AppKit or Cocoa in this file.
//
// A ChoiceGroup (registry node type 21) and a Select (20) offer mutually exclusive choices and add
// no property: the choices are the standard `items` property and the selection is the standard
// `value` property.
//
// - `items` is a list of choices in display order. Each choice is a list of exactly two values,
//   an ItemId (its identity, never an index) and a non-empty title string. No two choices of one
//   node share an ItemId.
// - `value` is the ItemId of the selected choice and must name one of the node's `items`. Absent
//   means nothing is selected.
//
// A Tabs (24) shows one of its children, each of which is one page titled by its own `label`. Its
// `value` is an ItemId whose number is the NodeId of the selected page (`tabsPageItemID`), so
// SELECTION_CHANGED carries the same `item_id` form for all three types (§7.6). Absent, or naming
// no current child, means the first page: a replica does not check that the page exists.
//
// Same rules, order, error codes and reason text as the Rust store
// (`server-rust/semantic-tree/src/choice.rs`).
//

import Foundation

/// One choice of a ChoiceGroup or Select.
public struct Choice: Hashable, Sendable {
    /// Stable identity of the choice; what `value` and SELECTION_CHANGED carry.
    public let itemID: ItemId
    /// User-visible title.
    public let title: String

    public init(itemID: ItemId, title: String) {
        self.itemID = itemID
        self.title = title
    }

    /// The choice's `items` entry: `[ItemId, title]`.
    public var value: Value { .list([.itemID(itemID), .string(title)]) }
}

/// Why an `items` value is not a list of choices (§4 inv. 13).
public enum ChoiceItemsError: Error, Equatable, Sendable, CustomStringConvertible {
    case notAList
    case notAChoice(index: Int)
    case emptyTitle(index: Int)
    case duplicateItemID(index: Int, first: Int, itemID: ItemId)

    /// Same text as the Rust `ChoiceItemsError`, byte for byte.
    public var description: String {
        switch self {
        case .notAList: return "items must be a list of choices"
        case .notAChoice(let index):
            return "choice \(index) must be a list of an ItemId and a title string"
        case .emptyTitle(let index): return "choice \(index) has an empty title"
        case .duplicateItemID(let index, let first, let itemID):
            return "choice \(index) repeats ItemId \(itemID.value) of choice \(first)"
        }
    }
}

/// Why a `value` is not a valid selection of a ChoiceGroup, Select or Tabs (§4 inv. 13).
public enum ChoiceSelectionError: Error, Equatable, Sendable, CustomStringConvertible {
    case notAnItemID
    case notAmongItems(itemID: ItemId)

    /// Same text as the Rust `ChoiceSelectionError`, byte for byte.
    public var description: String {
        switch self {
        case .notAnItemID: return "the selection must be an ItemId"
        case .notAmongItems(let itemID):
            return "the selection names ItemId \(itemID.value), which is not among the node's items"
        }
    }
}

/// A violated choice rule: the `items` list or the selection.
public enum ChoiceStateError: Error, Equatable, Sendable {
    case items(ChoiceItemsError)
    case selection(ChoiceSelectionError)
}

/// Returns `true` for ChoiceGroup and Select, whose `items` are choices.
public func isChoiceControl(_ nodeType: TypeRef) -> Bool {
    nodeType == .choiceGroup || nodeType == .select
}

/// Returns `true` for the standard Tabs node type.
public func isTabs(_ nodeType: TypeRef) -> Bool {
    nodeType == .tabs
}

/// The `value` that selects `page` on its Tabs: an ItemId with the page's node number.
public func tabsPageItemID(_ page: NodeId) -> ItemId {
    ItemId(page.value)
}

/// The page a Tabs selection names. Whether it is a child of the Tabs is the caller's check.
public func tabsPageNodeID(_ itemID: ItemId) -> NodeId {
    NodeId(itemID.value)
}

/// Parses an `items` value of a ChoiceGroup or Select.
///
/// lc-debt: the duplicate check is O(n²) in the number of choices, which the §26 list-length limit
/// bounds; a set of seen ids would make it linear if choice lists ever grow large.
public func parseChoices(_ value: Value) -> Result<[Choice], ChoiceItemsError> {
    guard case .list(let entries) = value else { return .failure(.notAList) }
    var choices: [Choice] = []
    choices.reserveCapacity(entries.count)
    for (index, entry) in entries.enumerated() {
        guard case .list(let pair) = entry, pair.count == 2,
              case .itemID(let itemID) = pair[0], case .string(let title) = pair[1] else {
            return .failure(.notAChoice(index: index))
        }
        if title.isEmpty { return .failure(.emptyTitle(index: index)) }
        if let first = choices.firstIndex(where: { $0.itemID == itemID }) {
            return .failure(.duplicateItemID(index: index, first: first, itemID: itemID))
        }
        choices.append(Choice(itemID: itemID, title: title))
    }
    return .success(choices)
}

/// Checks the `items` and `value` a node of `nodeType` would hold after a mutation.
///
/// ChoiceGroup and Select: `items`, when present, must parse, and `value`, when present, must be
/// the ItemId of one of them. Tabs: `value`, when present, must be an ItemId. Every other node
/// type is accepted unchanged. The `items` list is checked first, as the Rust store does.
public func checkChoiceState(nodeType: TypeRef, items: Value?, value: Value?) -> ChoiceStateError? {
    if isTabs(nodeType) {
        guard let value else { return nil }
        return value.asItemID == nil ? .selection(.notAnItemID) : nil
    }
    guard isChoiceControl(nodeType) else { return nil }
    var choices: [Choice] = []
    if let items {
        switch parseChoices(items) {
        case .success(let parsed): choices = parsed
        case .failure(let error): return .items(error)
        }
    }
    guard let value else { return nil }
    guard let itemID = value.asItemID else { return .selection(.notAnItemID) }
    return choices.contains { $0.itemID == itemID } ? nil : .selection(.notAmongItems(itemID: itemID))
}
