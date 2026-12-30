# Suite 2 — Widget semantic tests (§32 item 2)

**Status:** `active`  
**Spec sections:** §7.2, §7.3, §7.6, §32.2

Run this suite alone:

```bash
scripts/run-conformance --suite 2
```

## Fixtures

Code-driven suite: no shared fixtures. This suite asserts behaviour against the registry tables `build.rs` and `generate_swift_registry.py` already generate, rather than introducing a second copy of the registry.

Shortcut admission (PX-016-G01): `shortcut_test` and `ShortcutStoreTests` accept the standard `shortcut` property on exactly Button, Toggle, TextInput, TextArea, List, Table, Tree and RichText and refuse it on every other registry node type (`shortcut_not_admitted`); `widgets_test` covers the SDK builder/set/clear on each admitted widget; suite 1 vectors 54–56 replay the same rules in both languages.

Tree disclosure (PX-018-G01): `Tree` now originates `EXPANSION_CHANGED` (§7.6) through `SemanticInteraction.expansionChanged`. `HierarchicalTreeTests` collapses and expands locally — with no range request and exactly one event each, sent without awaiting a reply — and `WidgetSemanticsConformanceTests` carries the new case; `tree_model_test` covers `Tree::on_expansion_changed`, which delivers `(item, expanded)` and never a malformed report. The remaining open gap is Surface `VIEWPORT_CHANGED` only.

Split (PX-070-G02): `split_test` and `SplitStoreTests` accept a `Split` with 1 to 8 panes on either axis, refuse a ninth pane with the transaction rolled back, accept `split_axis` on `Split` and refuse it on every other registry node type, and refuse an unknown `SplitAxis` value; `widgets_test` covers the SDK `Split` builder with its axis and panes. §7.6 gives `Split` an optional `VALUE_CHANGED`; it is deliberately not originated, because divider positions are local (§22.5): `WidgetSemanticsConformanceTests.splitDividerMovesOriginateNoInteraction` and `SplitRenderingTests` assert that neither a divider move nor an accessibility adjustment originates any interaction. `Split` is the one SHOULD-tier type the renderer constructs; the others stay refused.

ChoiceGroup, Select, Tabs and Dialog (PX-016-G03): `choice_dialog_test` and `ChoiceDialogStoreTests` accept choices as `[ItemId, title]` pairs in `items` and the selection in `value`, refuse a malformed choice list, a selection that names no choice and a `Tabs` selection that is not an `ItemId`, admit one presented `Dialog` per window on every presenting path, and admit the dialog keys `return` and `escape` only on a `Button` inside a `Dialog`, unique within it. `widgets_test` covers the SDK builders and their refusals. `ChoiceDialogTabsRenderingTests` drives the native controls: a user's change sends exactly one `SELECTION_CHANGED` with the choice's or page's `ItemId` and a server-set `value` none, a disabled or stale control sends nothing, and Escape and Return in a presented dialog activate the Buttons that carry those shortcuts.

Menu, Toolbar and `icon` (PX-016-G02): `shell_test` (semantic-tree) and `ShellStoreTests` place a `Menu` by its parent (menu bar under a root `Surface`, submenu under a `Menu`, context menu under a `List`, `Table` or `Tree`), admit only `Button`, `Toggle`, `Separator` and `Menu` as its items, admit one `Toolbar` per root `Surface` with `Button`, `Toggle`, `ChoiceGroup`, `Select`, a search-role `TextInput` and `Spacer` as its items, and admit `icon` only on `Button` and `Toggle` with a value of `Icon`; every registry node type is tried as parent and as child, on `CREATE_NODE` and `MOVE_NODE`. `shell_test` (SDK) covers the builders and their refusals. `MenuToolbarRenderingTests` drives the native menus and toolbar: a command sends exactly one `ACTIVATE`, a check item and a toolbar Toggle exactly one `VALUE_CHANGED`, a toolbar ChoiceGroup and Select exactly one `SELECTION_CHANGED` and the search field the existing `TEXT_EDIT`, by click, by menu choice, by the overflow menu's entry and by shortcut; no new event exists.

Column units and sensitivity (PX-094-G01): `column_metadata_test` (Rust) and `ColumnMetadataStoreTests` (Swift) accept `column_units` and `column_sensitivities` on `Table` and `Tree` and refuse them on every other registry node type (`column_metadata_not_admitted`) on `CREATE_NODE`, `SET_PROPERTY` and `BATCH_PROPERTY_SET`; refuse a list of another length than `columns` at the end of the commit, including a commit that changes `columns` alone, on every apply entry point; refuse a commit that sets or clears `columns` without restating every list the node keeps (`column_metadata_not_restated`, verification finding F1), also through the SDK and sessiond; and report a collection without them as undeclared for every column, never public. The SDK `column_metadata_test` covers the `Table`/`Tree` builders, set and clear, and refuses an SDK transaction that changes `columns` alone. `ColumnMetadataRenderingTests` asserts the renderer draws nothing from them.

## Runners

**Rust**

```bash
cargo test --manifest-path server-rust/Cargo.toml -p srui-sdk --test widgets_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test shortcut_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-sdk --test tree_model_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test split_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test choice_dialog_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test column_metadata_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-sdk --test column_metadata_test
```

**Swift**

```bash
swift test --package-path client-macos --filter WidgetSemanticsConformanceTests
swift test --package-path client-macos --filter ControlFactoryTests
swift test --package-path client-macos --filter ControlFactoryPropertyTests
swift test --package-path client-macos --filter ShortcutStoreTests
swift test --package-path client-macos --filter ShortcutRoutingTests
swift test --package-path client-macos --filter HierarchicalTreeTests
swift test --package-path client-macos --filter SplitStoreTests
swift test --package-path client-macos --filter SplitRenderingTests
swift test --package-path client-macos --filter ChoiceDialogStoreTests
swift test --package-path client-macos --filter ChoiceDialogTabsRenderingTests
swift test --package-path client-macos --filter ColumnMetadataStoreTests
swift test --package-path client-macos --filter ColumnMetadataRenderingTests
```

## Open gaps

This suite reports `GAP`, not `PASS`, while any of these is open. The runner exits non-zero if a probe shows one has been closed without the manifest being updated.

### Tree EXPANSION_CHANGED and Surface VIEWPORT_CHANGED are declared in §7.6 but the renderer has no interaction path that can originate them.

- **Why:** RendererAppKit/SemanticInteraction.swift models only activate, valueChanged, selectionChanged and textEdit. A required-tier widget can therefore never emit the disclosure or viewport events the registry declares for it.
- **Owner:** unowned — needs a SemanticInteraction case plus the AppKit outline/window wiring
- **Closure probe:** `client-macos/RendererAppKit/SemanticInteraction.swift` matching `case +(expansionChanged|viewportChanged)`
