//
// Shell.swift
// SemanticModel
//
// The standard shell command strips Menu and Toolbar, and the `icon` of an action control
// (§4 inv. 13, §7.1, §7.2, §7.3, §7.6, §22.4; PX-016-G02).
// Platform-neutral: NEVER import AppKit or Cocoa in this file.
//
// Neither container emits an event or carries a property of its own: a Menu's `label` is its
// title, and the items of both are ordinary nodes that emit as they do in content (ACTIVATE,
// VALUE_CHANGED, SELECTION_CHANGED, TEXT_EDIT). What this file adds is where each may stand and
// what each may hold, with the same rules, order, codes and messages as the Rust store
// (`server-rust/semantic-tree/src/shell.rs`):
//
// - A Menu's parent places it (`menuPlacement`). Under a Surface that has no parent it is one of
//   that window's menu-bar menus; under a Menu it is a submenu; under a List, Table or Tree it is
//   that collection's context menu, at most one per collection (`context_menu_already_attached`).
//   Any other parent, or none, is refused (`menu_placement_not_admitted`).
// - A Menu's items are Button, Toggle, Separator and Menu (`admitsMenuItem`); any other child is
//   refused (`menu_item_not_admitted`).
// - A Toolbar is a child of a Surface that has no parent, at most one per Surface
//   (`toolbar_placement_not_admitted`, `toolbar_already_present`).
// - A Toolbar's items are Button, Toggle, ChoiceGroup, Select, a TextInput whose `role` is
//   InputRole search, and Spacer, which is a flexible space (`admitsToolbarItem`); any other
//   child is refused (`toolbar_item_not_admitted`), and so is changing or clearing the `role` of a
//   TextInput that is a toolbar item.
// - `icon` (property 38, enum 15 `Icon`) is admitted only on Button and Toggle
//   (`icon_not_admitted`), and a value outside `Icon` is refused at decode and at apply
//   (`invalid_icon`).
//

import Foundation

/// Registry id of the `Icon` enum.
public let iconEnumID: UInt32 = StandardIcon.standardEnumID

/// Why an `icon` value is refused (§4 inv. 13).
public enum IconError: Error, Equatable, Sendable, CustomStringConvertible {
    /// The value is not an enum token at all.
    case notAnEnumValue
    /// The value is an enum token that is not a value of `Icon`.
    case unknownValue(enumID: UInt32, valueID: UInt32)

    /// Same text as the Rust `IconError`, byte for byte (the malformed vectors compare it).
    public var description: String {
        let expected = "icon must be a value of Icon (enum 15)"
        switch self {
        case .notAnEnumValue:
            return "\(expected), got a non-enum value"
        case .unknownValue(let enumID, let valueID):
            return "\(expected), got enum \(enumID) value \(valueID)"
        }
    }
}

/// Parses an `icon` value: only a value of `Icon` is accepted.
public func parseIcon(_ value: Value) -> Result<StandardIcon, IconError> {
    guard case .enumToken(let token) = value else {
        return .failure(.notAnEnumValue)
    }
    guard let icon = StandardIcon(enumToken: token) else {
        return .failure(.unknownValue(enumID: token.enumID, valueID: token.valueID))
    }
    return .success(icon)
}

/// Returns `true` for the node types that admit `icon`: Button and Toggle.
public func admitsIcon(_ nodeType: TypeRef) -> Bool {
    nodeType == .button || nodeType == .toggle
}

/// Returns `true` for the standard Menu node type.
public func isMenu(_ nodeType: TypeRef) -> Bool {
    nodeType == .menu
}

/// Returns `true` for the standard Toolbar node type.
public func isToolbar(_ nodeType: TypeRef) -> Bool {
    nodeType == .toolbar
}

/// Where a Menu stands, decided by its parent alone.
public enum MenuPlacement: Equatable, Sendable {
    /// A menu-bar menu of the window its parent Surface owns.
    case menuBar
    /// A submenu of its parent Menu.
    case submenu
    /// The context menu of its parent List, Table or Tree.
    case context
}

/// Returns `true` for the node types a context Menu may be attached to.
public func isContextMenuHost(_ nodeType: TypeRef) -> Bool {
    nodeType == .list || nodeType == .table || nodeType == .tree
}

/// The placement of a Menu under a parent of `parentType`, or `nil` when no placement applies.
/// `parentIsRoot` says whether that parent has no parent of its own: only a window-owning
/// Surface has a menu bar.
public func menuPlacement(parentType: TypeRef, parentIsRoot: Bool) -> MenuPlacement? {
    if parentType == .surface {
        return parentIsRoot ? .menuBar : nil
    }
    if isMenu(parentType) {
        return .submenu
    }
    if isContextMenuHost(parentType) {
        return .context
    }
    return nil
}

/// Returns `true` for the node types a Menu holds as items.
public func admitsMenuItem(_ nodeType: TypeRef) -> Bool {
    nodeType == .button || nodeType == .toggle || nodeType == .separator || isMenu(nodeType)
}

/// Whether a `role` value is InputRole search.
public func isSearchRole(_ role: Value?) -> Bool {
    role?.asEnumToken == .inputRoleSearch
}

/// Whether a Toolbar holds a node of `nodeType` whose `role` is `role` as an item.
public func admitsToolbarItem(_ nodeType: TypeRef, role: Value?) -> Bool {
    if nodeType == .textInput {
        return isSearchRole(role)
    }
    return nodeType == .button || nodeType == .toggle || nodeType == .choiceGroup
        || nodeType == .select || nodeType == .spacer
}
