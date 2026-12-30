# Suite 10 — Renderer semantic tests (§32 item 10)

**Status:** `active`  
**Spec sections:** §22, §23, §24, §32.10

Run this suite alone:

```bash
scripts/run-conformance --suite 10
```

## Fixtures

Code-driven suite: no shared fixtures. This suite asserts behaviour against the registry tables `build.rs` and `generate_swift_registry.py` already generate, rather than introducing a second copy of the registry.

Shortcuts (PX-016-G01): `ShortcutRoutingTests` asserts the native binding of every mounted shortcut, SET and CLEAR as in-place updates (same `NSButton`, tooltip and accessibility help rewritten), a reserved combination left unbound with a `ShortcutDiagnostic`, a duplicate refused by the store before the renderer sees it, and the Surface window's Tab order after a remount.

Hierarchical Tree (PX-018-G01): `HierarchicalTreeTests` asserts native outline levels from cached `tree_depth` with one reused cell per visible row, local collapse/expand keyed by `ItemId`, placeholders and asynchronous flat-index range requests for uncached visible rows after a collapsed span, promotion reveal through collapsed ancestors only, collapsed-set preservation across model updates and remounts, a 255-deep tree at the default limit (256 refused by the store, previous rows kept), and Tree columns with a visible header.

Split (PX-070-G02): `SplitRenderingTests` mounts real `NSSplitView`s in a Surface window and asserts that a divider move or accessibility adjustment originates nothing (no interaction, range request or terminal traffic); a content commit keeps the divider in place without a remount; a remount with the same panes restores the proportions; inserting a pane keeps the first divider's proportion and removing one keeps the others'; a window resize scales the panes and keeps the user's proportions; a pane's `minimum_size` stops a divider; `preferred_size` and `grow` seed the first lengths only; a collapsed child collapses its pane (and comes back in place) while `hidden` keeps its space; changing `split_axis` is classified structure-affecting for that `Split` and pane hints as layout; and remembered proportions are dropped with their `Split`.

ChoiceGroup, Select, Tabs and Dialog (PX-016-G03): `ChoiceDialogTabsRenderingTests` mounts the real controls in a Surface window and asserts that choices, titles, the selection, the shown page and enabled state change in place (§23: no view is rebuilt, the window stays), that a page that is not shown keeps its table selection and scroll position (§22.5), that a Dialog is a sheet on its window while presented, that focus enters it and the window's first responder is unchanged when it ends, that removing it closes the sheet and a remount puts a presented one back, and the accessibility role, label and value of each control (§22.8).

Column units and sensitivity (PX-094-G01): `ColumnMetadataRenderingTests` mounts a real `NSTableView` and `NSOutlineView`, makes a local selection and a local pan, then commits setting, changing (`BATCH_PROPERTY_SET`) and clearing `column_units` and `column_sensitivities`: each commit is classified `metadataOnly`, never structure-affecting, and leaves the scroll view, table view and adapter identities, headings, column identifiers and widths, row count, cells, selection and scroll origin unchanged, with no interaction and no range request. A collection mounted with the lists renders exactly like one without them.

## Runners

**Swift**

```bash
swift test --package-path client-macos --filter AppKitRendererTests
swift test --package-path client-macos --filter ControlFactoryTests
swift test --package-path client-macos --filter ControlFactoryPropertyTests
swift test --package-path client-macos --filter CollectionAdaptersTests
swift test --package-path client-macos --filter NativeTextEditorAdapterTests
swift test --package-path client-macos --filter ShortcutRoutingTests
swift test --package-path client-macos --filter HierarchicalTreeTests
swift test --package-path client-macos --filter SplitRenderingTests
swift test --package-path client-macos --filter ChoiceDialogTabsRenderingTests
swift test --package-path client-macos --filter ColumnMetadataRenderingTests
```

**Rust** — `N/A`: Renderer semantics are AppKit-only; RendererAppKit cannot build on Linux.
