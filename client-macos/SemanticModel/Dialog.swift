//
// Dialog.swift
// SemanticModel
//
// The standard Dialog container (§4 inv. 13, §7.2, §7.7, §22.4, §22.5; PX-016-G03).
// Platform-neutral: NEVER import AppKit or Cocoa in this file.
//
// A Dialog (registry node type 2) is a transient surface: a client presents it over the window of
// the tree it belongs to (a sheet on macOS) while the node exists and its `visibility` is absent
// or `visible`; `hidden` and `collapsed` both mean not presented. Its `label` is the dialog's
// title and its children are its content. It emits no event: the server dismisses it, usually on
// the ACTIVATE of one of its Buttons.
//
// Two rules, with the same order, codes and messages as the Rust store
// (`server-rust/semantic-tree/src/dialog.rs`):
//
// - One presented dialog per window. Within one tree (the window-owning root and everything under
//   it, the scope of shortcut uniqueness) at most one Dialog is presented; an operation that would
//   present a second one fails the whole transaction (`dialog_already_presented`).
// - Dialog keys. The `shortcut` values `return` and `escape` with no modifier
//   (`Shortcut.isDialogKey`) are admitted only on a Button that has a Dialog ancestor
//   (`dialog_shortcut_outside_dialog` otherwise) and are unique within the nearest such Dialog
//   rather than within the window.
//

import Foundation

/// Returns `true` for the standard Dialog node type.
public func isDialog(_ nodeType: TypeRef) -> Bool {
    nodeType == .dialog
}

/// Whether a Dialog holding this `visibility` is presented: absent or `visible` is, `hidden` and
/// `collapsed` are not. Any other value counts as presented, as an absent one does.
public func dialogIsPresented(visibility: Value?) -> Bool {
    guard let token = visibility?.asEnumToken else { return true }
    return token != .visibilityHidden && token != .visibilityCollapsed
}

/// Whether a `shortcut` value is one of the two dialog keys, `return` or `escape` alone.
/// `false` for every value outside the grammar; the grammar check reports those.
public func isDialogKeyValue(_ value: Value) -> Bool {
    (try? Shortcut(value: value))?.isDialogKey ?? false
}
