# SRUI UI Gallery

One scrollable surface containing **every node type the AppKit renderer can build today**, a real
image delivered over the chunked resource path, a guided sequence of server-driven mutations, and
two live telemetry panels.

It is the visual counterpart to the protocol test suite: if a semantic feature works, it is
visible here. Where a feature does *not* work yet, the gallery says so on screen rather than
pretending (§4 inv. 13).

---

## Run it

Two terminals.

**Server** — from the repository root:

```bash
cargo run --manifest-path examples/ui-gallery/Cargo.toml -- \
  --socket /tmp/srui-$(id -u)/ui-gallery.sock
```

**Client** — from the repository root:

```bash
swift run --package-path client-macos RendererDemoApp \
  --socket /tmp/srui-$(id -u)/ui-gallery.sock
```

Server flags:

| Flag | Default | Meaning |
| --- | --- | --- |
| `--socket PATH` | `$XDG_RUNTIME_DIR/srui-ui-gallery.sock`, else `$TMPDIR/…` | Unix socket to bind |
| `--autoplay` | off | Start the scene tour after one full cadence interval |
| `--autoplay-interval SECONDS` | `4` | Autoplay cadence |

All diagnostics go to stderr, so the binary is safe to bridge over an SSH subsystem where stdout
is the protocol stream (§19.1, §20.1). The shared `srui-unix-security` boundary refuses UID 0,
creates a private 0700 parent, binds the socket at 0600, validates each peer's effective UID, and
retains an advisory lock across stale-socket cleanup and binding. Completed connection tasks are
reaped while the listener remains active. Orderly shutdown removes only the socket and lock inodes
this process owns.

### What you should see

- The Blue Marble photograph, decoded locally from bytes that arrived as 16 KiB resource chunks.
- A native window toolbar: Pause, Refresh, a Live/History mode control, Tag, Terminate…,
  a saved-view control, Graphs and Inspector toggles, and a Filter search field.
- Two menus in the menu bar while the window is key, `View` and `Process`, and a context menu
  on the "Subsystem limits" table (Control-click or right-click a row).
- A status line under the scene row that names the last toolbar, menu, context-menu or icon
  event the server committed. It stays in view while the sections scroll.
- Nine sections: hero, typography, controls, layout, collections, choices and dialogs, icons,
  protocol inspector, connection.
- `Next Scene` / `Previous Scene` / `Reset` / `Auto Play` driving mutations **in place** — the
  window is never remounted, the scroll position never jumps.
- Every button press, toggle, row selection, choice, and tab switch appearing in the protocol
  inspector within the same revision as the change it caused.
- `Open dialog…` presenting the "Save view" sheet; Return saves, Escape cancels, and the status
  line under the button reports what the server committed.

---

## Support matrix

### Rendered by the gallery (24 node types)

| Category | Node types | Where |
| --- | --- | --- |
| Layout | `Surface`, `Scroll`, `Column`, `Row`, `Grid`, `Spacer`, `Separator` | frame + layout section |
| Content | `Text`, `RichText`, `Image` | hero + typography sections |
| Controls | `Button`, `Toggle`, `TextInput`, `TextArea`, `Progress` | controls section |
| Collections | `List`, `Table`, `Tree` | collections + inspector sections |
| Choices and dialogs | `ChoiceGroup`, `Select`, `Tabs`, `Dialog` | choices and dialogs section |
| Window shell | `Toolbar`, `Menu` | window toolbar, menu bar, context menu of the collections table |

`tests/gallery_test.rs::initial_graph_contains_every_supported_node_type` asserts this list is
exactly what the initial graph instantiates — no more, no less.

### Deliberately absent

`Slider`, `NumberInput`.

These exist in `protocol/registry.yaml` but `ControlFactory` throws `unsupportedNodeType` for
them. `Split` is renderable since PX-070-G02 but this gallery does not show it yet. Creating any
listed type would put a node in the authoritative tree that no client can render — exactly the
silent degradation §4 inv. 13 forbids. `unsupported_node_types_are_not_advertised` fails the
build if one ever appears, and also if a registry node type is in none of the three groups
(shown, listed here, `Split`), so the list cannot go stale.

### Choices and dialogs (PX-016-G03)

| Node | What it shows | Server reaction |
| --- | --- | --- |
| `ChoiceGroup` "Mode" | two choices: Live, History | `SELECTION_CHANGED` → the item id becomes the node's `value` |
| `ChoiceGroup` "Refresh interval" | seven choices with longer titles | same |
| `Select` "Saved view" | Default, Busy processes, My processes | same |
| `Tabs` "Resources" | three pages (Processes, Disks, Network), each a `Column` titled by its `label`; the Processes page holds a single-selection `Table` | `SELECTION_CHANGED` → the page's `NodeId`, as an item id, becomes the `Tabs` `value` |
| `Dialog` "Save view" | a `Text`, a `TextInput`, and a `Row` with Cancel (`shortcut: "escape"`) and Save (`shortcut: "return"`, primary) | `Open dialog…` sets `visibility` to `visible`; Cancel and Save set it back to `collapsed` |

The choices live in each control's `items` as `[ItemId, title]` pairs and the selection in its
`value`. The server trusts only the id: one the control does not offer, or a node that is not a
page of the `Tabs`, is refused on the status line and the authoritative value is echoed back; a
report with no item id is rejected outright.

The `Dialog` is in the tree from the first transaction with `visibility: collapsed`. Presenting
and dismissing it are scalar commits (`visibility`), never `CREATE_NODE` or `DELETE_NODE`. The
client would apply those in place too (§23, PX-073-G11: a created `Dialog` is presented and a
deleted one ended without touching the window), but a kept node keeps what was typed in it. The
status line under the button reports the last choice, page,
row, or dialog action the server committed, so a screenshot proves the round trip.

### Window shell and icons (PX-016-G02)

The window's command strips are ordinary nodes. A `Toolbar` and the menu-bar `Menu`s are direct
children of the root `Surface`, beside the content column; a `Menu` under a `Table` is that
table's context menu. Their items are `Button`s (commands), `Toggle`s (check items and toolbar
toggles), `Separator`s, nested `Menu`s (submenus), choice controls, a search `TextInput` and a
`Spacer` (flexible space). Node ids 900–999; the Icons section is 1000–1099.

```text
Surface 1
├─ Column 2                      content: scene row 3, status line 960, scroll view 4
├─ Toolbar 900 "Gallery toolbar"
│  ├─ Button 901      "Pause"       icon pause    ("Resume" / resume while paused)
│  ├─ Button 902      "Refresh"     icon refresh  (disabled while paused)
│  ├─ ChoiceGroup 903 "Mode"        Live | History
│  ├─ Spacer 904                    flexible space
│  ├─ Button 905      "Tag"         icon tag
│  ├─ Button 906      "Terminate…"  icon stop
│  ├─ Select 907      "Saved view"  Default | Busy processes | My processes
│  ├─ Toggle 908      "Graphs"      icon top_pane
│  ├─ Toggle 909      "Inspector"   icon trailing_sidebar
│  └─ TextInput 910   "Filter"      role search, placeholder "Filter", shortcut primary+alt+f
├─ Menu 920 "View"
│  ├─ Button 921    "Pause Updates"   shortcut primary+alt+p  ("Resume Updates" while paused)
│  ├─ Button 922    "Refresh Now"     shortcut primary+r      (disabled while paused)
│  ├─ Separator 923
│  ├─ Toggle 924    "Live"            one of many with 925
│  ├─ Toggle 925    "History"
│  ├─ Separator 926
│  ├─ Toggle 927    "Show Graphs"     independent
│  ├─ Toggle 928    "Show Inspector"  independent
│  ├─ Separator 929
│  └─ Menu 930      "Update Interval"
│     ├─ Toggle 931 "1 second"        one of many
│     ├─ Toggle 932 "2 seconds"       (checked at baseline)
│     └─ Toggle 933 "5 seconds"
└─ Menu 940 "Process"
   ├─ Button 941    "Tag Selected"    shortcut primary+shift+t, disabled until a table row is selected
   └─ Button 942    "Terminate…"

Table 520 "Subsystem limits" (collections section)
└─ Menu 950 "Row actions"        context menu
   ├─ Button 951    "Tag"
   ├─ Button 952    "Show Info"
   ├─ Separator 953
   └─ Button 954    "Terminate…"
```

| Action | Server reaction, in one transaction |
| --- | --- |
| Pause (toolbar button or `View → Pause Updates`) | the button's `label` and `icon` swap to Resume / `resume`, the menu command's `label` to "Resume Updates", and both Refresh items get `enabled: false`; activating either again swaps everything back |
| `Live` / `History` check item | the chosen item's `value` becomes `true`, the other's `false`, and the toolbar `ChoiceGroup` selects the same mode, whatever value the client reported |
| Toolbar `ChoiceGroup` "Mode" | its `value` is committed and the two menu check items follow |
| `Update Interval` check item | exactly that item stays checked |
| Graphs / Inspector (toolbar toggle or `View` check item) | the reported `value` is committed to both nodes |
| Toolbar `Select` "Saved view" | the reported item id becomes its `value` |
| Toolbar "Filter" | `Session` commits the edit as the field's `value` |
| Tag, Show Info, Terminate… (toolbar, `Process` menu, context menu) | reported only; the line names the selected row of the table |
| Selecting a row of the "Subsystem limits" table | `Process → Tag Selected` gets `enabled: true`; clearing the selection disables it again |

A command offered twice shares one handler and one state, and that state is the graph itself:
`shell.rs` keeps nothing beside it. One-of-many among check items is the server's rule; a menu
item reports only its own `VALUE_CHANGED`. Every reaction is `SET_PROPERTY` on nodes that already
exist, so a title, an icon, a check mark or an enabled state changes without rebuilding a menu or
the toolbar (§23). The client would apply a created, deleted or moved `Menu`, `Toolbar` or item in
place too (§23, PX-073-G11: the same window, the same menus and toolbar items, the text typed in
the toolbar's field kept), but the gallery never needs one.

Shortcuts are unique within the window, so a command that stands in a menu and in the toolbar
carries its shortcut on the menu item only. None is a combination macOS reserves.

The status line (node 960) reads, for example, `Toolbar · Pause activated · updates paused ·
event 7` or `View menu · Mode → History · event 8`: where the item stands, the item, its new
value, and the client's event sequence, so two identical actions in a row still read as two and
one click reads as exactly one event.

The **Icons** section shows the `icon` of a `Button` or `Toggle` in content: one `Button` per
value of the registry's `Icon` enum, in registry order (`pause`, `resume`, `refresh`, `tag`,
`stop`, `top_pane`, `trailing_sidebar`, `info`, `filter`, `previous`, `next`, `disclosure_open`,
`disclosure_closed`), then one `Toggle` with the `filter` icon. An icon is drawn in place of the
title; the `label`, which here is the registry name, stays the tooltip and accessible name. Menu
items draw no icon.

### Honest limitations, labelled in the UI

| Path | Status | Why |
| --- | --- | --- |
| Text editing (`TextInput`, `TextArea`) | **authoritative** | Native editor commits emit `TEXT_EDIT`; `Session` validates and deduplicates the edit, then commits the accepted string to the node's `value`. |
| Tree interaction | **presentation-only** | The outline is built from a flat inline `items` list. There is no hierarchical model type and no `EXPANSION_CHANGED` event, so expanding a row changes nothing on the server. |
| Round-trip latency | **not measured** | The server never sees the client's clock, and `EVENT_ACK` is emitted below the `Session` API. The connection panel reports server-side handling time only. |

---

## Scenes

| # | Scene | Demonstrates |
| --- | --- | --- |
| 1 | Baseline | the gallery as first published |
| 2 | Content | `SET_PROPERTY` on text, labels, roles, progress value and description |
| 3 | State | `enabled`, `read_only`, `visibility`, `busy`, `validation_state` |
| 4 | Image resource | `CLEAR_PROPERTY` on `resource`, placeholder fallback; advancing restores it |
| 5 | Collection models | `MODEL_INSERT`, `MODEL_UPDATE`, `MODEL_DELETE` across the list and the table |
| 6 | Structure | `CREATE_NODE`, `MOVE_NODE`, `REORDER_CHILDREN`, `DELETE_NODE` |
| 7 | Layout | spacing, padding, alignment, and size hints |

**Every scene is reversible.** A scene declares `apply` and an exactly matching `revert`; a
transition is `revert(current)` then `apply(next)` inside one transaction. The graph after any
route through the tour depends only on the scene currently applied, never on how it was reached
(`reaching_a_scene_by_any_route_produces_the_same_graph`).

**Reset is a revert, not a rebuild.** Node ids, model ids, and item ids survive, so the client
keeps every view it already has (`a_full_scene_cycle_and_reset_restore_the_baseline`).

One exception, by design: the structure scene allocates a **fresh** node id each time it runs.
`DELETE_NODE` retires an id permanently for the session incarnation, and the store rejects a
`CREATE_NODE` that resurrects one (§6.2). Ids come from the transient block at 10 000 and upward,
far above every section's block, because that block has no upper bound.

### Image restoration costs no transfer

Scene 4 clears the `resource` property; advancing to scene 5 sets the same hash back. The client
already holds those bytes in its content-addressed cache, so the restore is a 32-byte hash
reference, not a re-send (§14, §19.2).

---

## Protocol inspector

A `Table` over a bounded model showing the semantic traffic in both directions:

- **S→C** — every gallery operation plus the exact authoritative value/validation operations from
  Session's built-in `TEXT_EDIT` transaction.
- **C→S** — every `Event` that reached a handler, with its `event_seq` and `observed_revision`.

### Why it does not loop

Appending a log row is itself a mutation, so an unrestricted transaction observer would log its
own log forever. Ordinary gallery mutations are self-describing inside their transaction. A
built-in `TEXT_EDIT` must commit inside Session first; its opt-in handler receives that exact wire
transaction and one follow-up transaction records its operations, event, metrics, and committed
revision. Instrumentation transactions are never observed recursively.

The inspector's own `MODEL_INSERT`/`MODEL_DELETE` and the telemetry `SET_PROPERTY` operations are
deliberately not traced — they are bookkeeping about the traffic, not the traffic itself
(`inspector_does_not_describe_its_own_bookkeeping`).

### What it cannot show

Framing, the handshake, `EVENT_ACK`, and `RESOURCE_*` chunk frames. Those are produced by
`handle_connection` below the `Session` API and are never visible to an application. They are
absent rather than faked.

---

## Connection panel

Everything measured above the `Session` API, which is the highest layer an application can see.

| Metric | How it is obtained | Exact? |
| --- | --- | --- |
| Throughput | each committed operation list is re-encoded into the same `SruiMessage{Transaction}` envelope and varint length-delimited frame `handle_connection` writes | yes, before SSH encryption (§26) |
| Size histogram | five buckets over that framed size, drawn as `Progress` bars | yes |
| Server-side latency | handler entry → operations staged; min / p50 / p95 / max over a bounded window | yes, server work only |
| Client revision lag | actual event transaction base revision minus `event.observed_revision` | yes |
| Session facts | non-revision counters captured before commit; base/committed revisions supplied atomically by Session | yes |
| Resource transfer | published bytes and `ceil(bytes / 16 KiB)` chunks | yes |

Throughput reports transactions committed strictly **before** the one being rendered: a
transaction's framed size is only knowable once its operation list is final, which is after the
panel has been written. Latency does include the event that caused the current transaction.

Non-revision Session accessors are read after the gallery state lock is acquired and before the
transaction opens. Base and committed revisions come from the exact Session commit critical
section, so concurrent built-in commits cannot make the inspector or connection panel report a
guessed or stale revision.

---

## Gallery image

`assets/gallery.png` is *The Earth seen from Apollo 17* ("The Blue Marble"), NASA AS17-148-22727,
public domain, downscaled to 383×384 PNG. Full provenance, licence, derivation commands, SHA-256,
and the reason the classic "Lenna" image is **not** used: [`assets/NOTICE.md`](assets/NOTICE.md).

The bytes are embedded with `include_bytes!` so the binary and the tests always agree, and a
working-directory change cannot silently turn the hero image into a placeholder.

---

## Adding a widget

The crate is structured so a new widget is three edits and a test:

1. **`src/ids.rs`** — take the next free id in the owning section's 100-wide block, or the next
   free block for a whole new section (1100 is the next one; the module header lists them).
2. **`src/ui.rs`** — extend the section's `build_*` function. Declare a `BASELINE_*` constant for
   any property a scene will mutate, and set that property explicitly at build time: a revert can
   only restore a value the baseline actually set.
3. **`src/scenes.rs`** — add a `Scene` variant plus its `name`, `summary`, `apply`, and `revert`
   arms. `apply` and `revert` must be exact inverses.
4. **`tests/gallery_test.rs`** — add the type to the coverage assertion if it is a new node type,
   and an operation-kind expectation if it is a new scene.

Nothing else changes. The inspector and the connection panel pick up new traffic automatically.

---

## Test and lint

```bash
# The repository has seen stale-mtime rebuild skips; touch first if results look impossible.
find . -name '*.rs' -not -path './server-rust/target/*' -exec touch {} +

cargo fmt --manifest-path examples/ui-gallery/Cargo.toml -- --check
cargo clippy --manifest-path examples/ui-gallery/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path examples/ui-gallery/Cargo.toml
```

### What the tests prove

| Test | Claim |
| --- | --- |
| `initial_graph_contains_every_supported_node_type` | all 24 renderer-supported node types appear, and only those |
| `unsupported_node_types_are_not_advertised` | no unrenderable registry type is ever created, and every registry type is classified |
| `every_section_and_collection_is_present` | all nine sections in order, the three content models, all eight text roles |
| `the_window_shell_is_published_under_the_root_surface_and_the_table` | one `Toolbar` and two menu-bar `Menu`s under the root `Surface`, a context `Menu` under the table, every item of an admitted kind in order; 34 shell nodes and 19 icon nodes |
| `gallery_shortcuts_are_unique_and_never_a_reserved_combination` | the six shortcuts of the window are distinct, canonical, and none is reserved by macOS |
| `the_icons_section_shows_every_icon_value_in_content` | one `Button` per value of the registry's `Icon` enum and one `Toggle` with an icon; a sample's activation is one status line |
| `activating_pause_swaps_label_and_icon_in_one_transaction` | the toolbar button and the menu command share one state; the swap is six `SET_PROPERTY` in one transaction; a disabled Refresh refuses `ACTIVATE` |
| `one_of_many_check_items_are_enforced_by_the_server` | choosing a check item of a group checks it and unchecks the rest, also when the client reports `false` |
| `the_toolbar_and_the_view_menu_stay_in_step` | mode and panes changed in either place are committed to both; a choice the control does not offer is refused |
| `the_toolbar_filter_commits_its_text_and_reports_it` | the search field is an authoritative editor and keeps the search role |
| `row_commands_report_one_status_line_and_tag_selected_follows_the_table_selection` | every toolbar, menu and context-menu command names itself and the selected row; Tag Selected is enabled exactly while a table row is selected |
| `choices_section_shows_all_four_types_in_their_baseline_state` | the two `ChoiceGroup`s, the `Select`, the three-page `Tabs` and the collapsed `Dialog` with its `escape` and `return` buttons |
| `a_choice_selection_becomes_the_authoritative_value_in_one_transaction` | one `SELECTION_CHANGED` → one transaction that commits `value` and the status line |
| `a_choice_the_control_does_not_offer_is_refused_and_its_value_is_kept` | a foreign item id never becomes the value; a report without an item id is rejected |
| `a_tabs_page_selection_commits_the_page_and_refuses_a_node_that_is_not_one` | the page must be a child of the `Tabs` in authoritative state |
| `a_row_selected_on_a_tabs_page_is_resolved_against_authoritative_state` | a collection inside a page reports selection; nothing is promoted |
| `the_dialog_is_presented_and_dismissed_in_place` | open, cancel, and save change `visibility` only; no node is created, deleted, moved or reordered |
| `gallery_image_is_published_and_referenced_by_the_image_node` | the asset bytes are published and the node holds the resulting `ResourceHash` |
| `button_activation_commits_exactly_one_status_transaction` | one accepted event → exactly one transaction |
| `toggle_value_changed_echoes_the_authoritative_value` | the server echoes state rather than trusting the client's view |
| `collection_selection_is_resolved_against_authoritative_state` | an item the server does not hold never becomes a selection |
| `each_scene_exercises_its_intended_operation_kinds` | every scene emits the scalar / model / structural operations it claims |
| `image_scene_clears_and_restores_the_cached_resource` | restore re-references the same hash; the resource stays retained |
| `model_scene_mutates_and_restores_both_collections` | exact item-id order after insert/update/delete and after revert |
| `structure_scene_creates_moves_and_deletes_one_transient_node` | create → move → reorder → delete |
| `transient_node_ids_are_never_reused` | `DELETE_NODE` retires an id permanently |
| `a_full_scene_cycle_and_reset_restore_the_baseline` | reset restores node identity, toggles, autoplay, selections, choices, the `Tabs` page, the dismissed dialog, the toolbar and menu state, and every writable editor value |
| `reaching_a_scene_by_any_route_produces_the_same_graph` | revert-then-apply makes the tour path-independent |
| `inspector_records_both_directions_and_stays_bounded` | C→S and S→C rows, committed with the change, bounded at 40 rows |
| `inspector_does_not_describe_its_own_bookkeeping` | no self-referential logging |
| `connection_statistics_are_published_as_semantic_state` | real framed bytes, exact chunk count, and cached latency percentiles |
| `text_edit_commit_is_instrumented_without_faking_or_double_counting_transactions` | built-in edit operations, trace, metrics, lag, and revisions remain aligned |
