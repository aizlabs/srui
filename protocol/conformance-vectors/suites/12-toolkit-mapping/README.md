# Suite 12 — Toolkit mapping tests (§32 item 12)

**Status:** `active`  
**Spec sections:** §22.4, §32.12

Run this suite alone:

```bash
scripts/run-conformance --suite 12
```

## Fixtures

Code-driven suite: no shared fixtures. This suite asserts behaviour against the registry tables `build.rs` and `generate_swift_registry.py` already generate, rather than introducing a second copy of the registry.

Shortcuts (PX-016-G01): `ShortcutRoutingTests` maps every grammar class to `keyEquivalent`, modifier mask, key code and macOS display text (`⌥⇧⌘R`, `⌘↩`, `F6`), and checks every expressible macOS reserved combination stays unbound.

Hierarchical Tree (PX-018-G01): a model-backed `Tree` maps to `NSOutlineView` with a flat data source over the preorder; `tree_depth` becomes the indentation level of the outline column cell, a cached item with descendants gets a disclosure button, and `columns` maps to `NSTableColumn`s exactly as for `Table`, with the first declared column as the outline column and a visible header. The informative positive model fixtures are suite 1 vectors 70–75 (nested tree; insert, delete and reset inside a subtree).

Split (PX-070-G02): `Split` maps to `NSSplitView` (`SemanticSplitView`): `side_by_side` (and an absent axis) to a vertical-divider split view, `stacked` to a horizontal-divider one (`ControlFactoryTests`, `SplitRenderingTests`). The accessibility tree exposes an `AXSplitGroup` labelled from the `Split`'s `label` whose splitters (`AXSplitter`) carry the divider position as their value and support increment and decrement; AppKit's own splitters, which expose a value but no working increment, are replaced rather than duplicated.

ChoiceGroup, Select, Tabs and Dialog (PX-016-G03): `ChoiceGroup` maps to an `NSSegmentedControl` for at most 5 choices whose titles are all at most 20 characters and to a column of radio buttons otherwise (`SemanticChoiceGroupView`, the rule tested at and past both bounds); `Select` to an `NSPopUpButton` (`SemanticSelectButton`); `Tabs` to a segmented tab strip above its pages (`SemanticTabsView`); `Dialog` to a sheet on its window (`DialogSheetController`), with the dialog keys as the native cancel and default key equivalents of their Buttons.

Menu, Toolbar and `icon` (PX-016-G02): `Menu` maps to an `NSMenu` whose items are `NSMenuItem`s (a `Button` a command, a `Toggle` a check item, a `Separator` a separator, a `Menu` a submenu), placed in the main menu (`ServerMenuBar`), as a submenu, or as the `menu` of a collection's `NSTableView`/`NSOutlineView` (`ContextMenuController`). `Toolbar` maps to an `NSToolbar` in the unified title bar (`ToolbarController`) whose items host the node's ordinary control: a toolbar-bezel `NSButton`, a push-on/push-off `NSButton` for a `Toggle`, `SemanticChoiceGroupView` (always segmented), `SemanticSelectButton`, an `NSSearchToolbarItem` for the search-role `TextInput`, and AppKit's flexible space for a `Spacer`. Each `Icon` value maps to one SF Symbol (`AppKitIcon`); the test asserts all 13 exist on this system.

Column sensitivity (PX-094-G01) has no toolkit mapping. A column unit other than `none` (PX-073-G15) maps to a numeric column: right-aligned `NSTableColumn` heading and cells in tabular figures, with no change to the columns' identifiers, order or cell texts (`ColumnMetadataRenderingTests`, `TableColumnPresentationTests`). A column of figure strings (`12.0/s`, `18.4%`, `460.0 KiB/s`; dashes and empty cells aside) maps to a numeric column without a unit, from the cells the collection holds.

## Runners

**Swift**

```bash
swift test --package-path client-macos --filter ControlFactoryTests
swift test --package-path client-macos --filter ShortcutRoutingTests
swift test --package-path client-macos --filter HierarchicalTreeTests
swift test --package-path client-macos --filter SplitRenderingTests
swift test --package-path client-macos --filter ChoiceDialogTabsRenderingTests
swift test --package-path client-macos --filter ColumnMetadataRenderingTests
```

**Rust** — `N/A`: Native toolkit mapping is renderer-side and informative (§22.4); the server has no half.
