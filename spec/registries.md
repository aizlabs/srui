# SRUI Registries Specification

This specification defines the canonical, language-agnostic registry for **Namespace 0** (the standard registry) and outlines the ID-assignment rules, namespace architecture, and modification procedures for SRUI (Semantic Remote UI).

---

## 1. Overview and Purpose

The protocol registry ([`protocol/registry.yaml`](../protocol/registry.yaml)) serves as the single source of truth for standard semantic primitives in SRUI:
- **Node Types**: Standard layout containers, content controls, and collection views.
- **Common Properties**: Typed semantic properties covering identity, accessibility, common state, content, layout intent, and control-specific descriptors.
- **Standard Enums**: Type-safe enumerations communicating presentation intent, roles, alignment, and sizing without specifying raw pixel rendering.
- **Standard Events**: Semantic input events and scene coordinate pointer events reported from client to server.
- **Core Mutation Operations**: Atomic tree and model mutation operations executed within transactions.

Using compact, permanently assigned numeric identifiers on the wire ensures:
1. **Steady-state wire efficiency**: Scalar mutations and semantic events are encoded in tiny payloads without repeating long string identifiers.
2. **Deterministic session replay**: Identifiers remain stable across network reconnects and journal replays.
3. **Cross-language interoperability**: Server implementations (Rust, etc.) and client renderers (macOS Swift, GTK, Windows, etc.) share identical numeric semantics.

---

## 2. Namespace Model (§6.4)

SRUI partitions all type and property references into namespaces. Wire references are encoded as a pair:

$$\text{Reference} = (\text{namespace\_id}, \text{local\_id})$$

### 2.1 Namespace 0: The Standard Registry
- **Namespace `0`** is permanently reserved for the canonical SRUI standard registry defined in `protocol/registry.yaml`.
- All standard node types, common properties, enums, events, and core operations reside in Namespace 0.
- Standard semantics are universal across all compliant SRUI clients and servers.

### 2.2 Extension Namespaces
- Extensions use globally unique, canonical reverse-domain names, for example:
  - `org.srui.terminal/1`
  - `org.srui.vector-scene/1`
  - `org.example.coding/2`
- During capability negotiation in the connection handshake (§15), the client and server negotiate active extensions and map each extension to a compact session-local namespace integer ($\ge 1$).
- **Rule of Non-Interference**: An extension MUST NOT redefine, shadow, or alter the meaning of any standard node type or property in Namespace 0.

---

## 3. ID Assignment Rules & Invariants

To guarantee long-term protocol stability and backwards compatibility, the following rules are strictly enforced for Namespace 0:

1. **Monotonic Sequential Allocation**:
   - Numeric IDs within each category start at base ID `1` and increment contiguously ($1, 2, 3, \ldots, N$).
   - Every newly added entry must be assigned the next sequential integer:
     $$\text{ID}_{\text{new}} = \text{ID}_{\max} + 1$$

2. **Append-Only & Permanent Immutability**:
   - Once an ID is assigned in `registry.yaml`, it is **permanently immutable**.
   - IDs must **never be reused, shifted, or renumbered**, even if a node type, property, or enum value is deprecated or obsoleted in a future protocol version.

3. **No Accidental Gaps**:
   - Gaps in the sequential ID space indicate accidental deletions or indexing errors. The registry validation tool verifies that all ID sequences are strictly contiguous.

4. **Category-Scoped Numbering**:
   - Numeric IDs are scoped independently within each registry category:
     - `node_types`: IDs $1 \ldots N$
     - `properties`: IDs $1 \ldots M$
     - `enums`: Each enum **type** has a monotonic type id (`enums[].id`); value IDs are scoped per type ($1 \ldots K$)
     - `events`: IDs $1 \ldots E$
     - `operations`: IDs $1 \ldots O$
   - `EnumValue.enum_id` on the wire references `enums[].id`; `EnumValue.value_id` references `enums[].values[].id`.

---

## 4. Registry Categories

The authoritative symbol tables live in [`protocol/registry.yaml`](../protocol/registry.yaml). The summaries below are descriptive; when they differ from the registry file, the registry file wins. Automated validation is enforced by `protocol/validate_registry.py`.

### 4.1 Node Types (§7.2, §7.3)
The canonical registry defines 27 node types with `tier` metadata (`required`, `should`, `standard`, `deferred`) and `category` metadata (`container`, `layout`, `text`, `control`, `content`, `collection`, `shell`).

Design-doc tier groupings for reference:
- **Required Tier (§7.3)**: 18 node types including `Surface`, `Row`, `Column`, `Grid`, `Text`, `Button`, `List`, `Table`, and `Tree`.
- **SHOULD Tier (§7.3)**: 6 node types including `Select`, `ChoiceGroup`, `Slider`, `Tabs`, and `Split`.
- **Standard tier (§7.2, §7.3)**: `Dialog`, and the shell command strips `Menu` and `Toolbar`, which §7.3 allows to be deferred "until the application shell requires them" and which PX-016-G02 promoted from `deferred` when the Process Explorer shell did. No node type is `deferred` now.

> **Admission Rule for Standard Widgets (§7.2)**: A widget belongs in the Standard Profile only if its meaning and state machine are stable across multiple major desktop toolkit families (AppKit, WinUI, GTK, SWT), its behavior is specified without reference to a particular drawing API, and it supports accessibility mapping.

### 4.2 Common Properties (§7.4, §8)
The canonical registry defines 38 standard properties in five categories:
1. **Identity & Accessibility** (§7.4)
2. **Common State** (§7.4)
3. **Content** (§7.4)
4. **Layout Intent** (§7.4)
5. **Control-Specific & Semantic Metadata** (§7.7, §8): `presentation_hint`, `action_key`, `columns`, `selection_mode`, `shortcut`, `keep_visible`, `split_axis`, `column_units`, `column_sensitivities`, `icon`, and the model item properties `tree_depth`, `descendant_count`

Each property entry includes `value_type` metadata validated by the registry tool.

**Collection `value` — server-promoted selection (§6.3, §7.6, §8, §22.5).** On a `List`, `Table` or `Tree`, property 13 `value` is the selection the server has explicitly promoted from local presentation state to semantic state:

- **Value:** an `ItemId` (`Value.item_id_value`) only, never a row index. No `value` means no promotion. Every replica refuses any other value type with `invalid_collection_selection`.
- **Validity:** held only while `selection_mode` is `single` or `multiple`; setting `selection_mode` to `none`, or clearing it, while a promotion is held is refused. A replica does not check that the item is cached, because sparse caches may omit it. An authoritative session refuses a promotion naming an `ItemId` the collection's model does not hold (`item_not_found`), and clears in the same commit an earlier promotion whose item that commit removed.
- **"Absent" means absent from the authoritative model's cache.** A far `MODEL_RESET_RANGE` that evicts the promoted item past `max_cached_items_per_model` therefore clears the promotion. An application promoting an item it has not cached must send the item in the same transaction (for example as a `MODEL_RESET_RANGE`); otherwise the SDK returns `item_not_found`.
- **Pre-built commits:** a commit submitted through sessiond `commit_transaction` cannot gain the clearing operation, so one whose result would leave a dangling promotion is refused with `item_not_found` rather than cleared.
- **Rendering:** a committed operation setting `value` selects the item's row, replacing local selection, and reveals it once; other commits never move the selection or scroll. Withdrawing the promotion (clearing `value`) keeps any selection the user made after the promotion; only an untouched promoted row is deselected, without a `SELECTION_CHANGED`.
- **User deselection (PX-017-G02):** when a user action leaves the collection with nothing selected, the client sends one `SELECTION_CHANGED` with no `value` (§4.4), including right after a promotion: the user's empty selection is then local, so a later withdrawal leaves it alone and sends nothing. A deselection the server causes — this withdrawal, or a commit that removes the selected row — still sends nothing.
- **Fallback (§4 inv. 13 optional semantics):** a client without support ignores the collection `value` and keeps local-only selection, as §6.3 and §22.5 describe; `SELECTION_CHANGED` is still sent for user selections.

**`shortcut` — platform-neutral keyboard shortcut (property 31; §4 inv. 13, §7.4, §7.6, §7.7, §22.5, §22.8, §22.9, §26).** A shortcut is local input routing to an existing semantic outcome, never a new wire event:

- **Value:** a string in the closed canonical grammar `[primary+][shift+][alt+]<key>`, at most 32 bytes (`MAX_SHORTCUT_BYTES`). `<key>` is one lowercase ASCII letter `a`–`z` or digit `0`–`9`, or one of `return`, `escape`, `tab`, `space`, `delete`, `up`, `down`, `left`, `right`, `home`, `end`, `page_up`, `page_down`, `f1`–`f12`. Modifiers appear at most once and in that order, so each combination has exactly one spelling. `primary` is Command on macOS and Control elsewhere.
- **Bare keys:** every key except `f1`–`f12` requires `primary`, so a bare letter, digit or editing key never competes with a text editor, a collection or the key-view loop.
- **Dialog keys (PX-016-G03):** the one exception is `return` and `escape` with no modifier at all. They are in the grammar, so they pass every decode path, and the stores admit them only on a `Button` that has a `Dialog` ancestor: any other `Button` is refused with `dialog_shortcut_outside_dialog` and any other node type with `shortcut_not_admitted`, on `CREATE_NODE`, `SET_PROPERTY`, `BATCH_PROPERTY_SET` and a `MOVE_NODE` that takes the `Button` out of every `Dialog`. They are the dialog's default and cancel keys and send the same `ACTIVATE` as a click. `shift+return`, `alt+escape` and the like still require `primary`.
- **Parsing:** tokens are split on the `+` byte of the UTF-8 encoding and compared byte for byte (never by Unicode canonical equivalence). A rejected token is rendered in messages as printable ASCII, with `"` and `\` backslash-escaped and every other scalar as `\u{hex}`; `protocol/conformance-vectors/shortcut_grammar_cases.json` is the shared Rust/Swift parity table.
- **Failure (§4 inv. 13):** a non-string, empty, over-length, unknown-token (including upper case), duplicate-modifier, misordered-modifier, modifier-only or bare-key value is refused with `invalid_shortcut` on every decode path (node records, `SET_PROPERTY`, `BATCH_PROPERTY_SET`; vectors `malformed_shortcut_*.bin`) and again at apply.
- **Admission by node type:** `Button` — the client dispatches `ACTIVATE` through the same target/action path as a click; `Toggle` — it flips the value and sends the ordinary `VALUE_CHANGED`; `TextInput`, `TextArea`, `List`, `Table`, `Tree`, `RichText` — it moves local focus only and sends no event (§22.5). Any other node type is refused with `shortcut_not_admitted`.
- **Uniqueness:** within one window-owning `Surface` — the root of the node's tree, everything under it included — no two nodes hold the same shortcut. A nested `Surface` is rendered inline in the enclosing window, so it shares that scope; two root `Surface`s are separate scopes. `CREATE_NODE`, `SET_PROPERTY`, `BATCH_PROPERTY_SET` and a `MOVE_NODE` that changes scope are refused with `duplicate_shortcut`. Checks run per operation on every replica, so exchanging two shortcuts clears one first. A dialog key is unique within the nearest `Dialog` above its `Button` instead (a `Dialog` nested in it is a scope of its own), so every dialog of a window can have its own `return` and `escape` buttons; a `Dialog` moved with its buttons keeps them.
- **Client dispatch:** never while the first responder has marked text (IME), never for a disabled, hidden or collapsed node (or one under a hidden or collapsed ancestor), and never when the node's window is not key. The server still validates the resulting event like any other and refuses a forged event to a disabled node with `NodeDisabled`.
- **Reserved combinations:** a shortcut in the platform's reserved table is never bound and yields a renderer diagnostic. macOS: Cmd-Q, Cmd-W, Cmd-H, Opt-Cmd-H, Cmd-M, Cmd-Tab, Cmd-`, Cmd-comma, Cmd-C, Cmd-V, Cmd-X, Cmd-A, Cmd-Z, Shift-Cmd-Z, Cmd-Space, Ctrl-Cmd-F, Cmd-? (entries the grammar cannot express, such as Cmd-comma, are listed for completeness).
- **Discoverability (§22.8, §22.9):** the platform-formatted shortcut (macOS `⇧⌘R`) appears in the control's tooltip, its accessibility help and the semantic inspection snapshot.
- **Fallback (§4 inv. 13 optional semantics):** a client without support ignores the property; the node stays reachable by pointer, Tab and accessibility, and the application's behavior is unchanged.

**Hierarchical models — `tree_depth` and `descendant_count` (properties 32 and 33; §4 inv. 13, §6.3, §7.6, §8, §12.1, §22.5, §22.7, §26).** A `Tree` model's index space is the depth-first preorder of the whole forest. Both are **model item** properties (`uint64`; absent means 0):

- **Shape:** `tree_depth` is 0 for a root; `descendant_count` is the subtree size excluding the item, so item *i*'s descendants are exactly indices *i*+1 … *i*+`descendant_count`.
- **No new wire messages:** range requests, `MODEL_INSERT`/`MODEL_DELETE`/`MODEL_UPDATE`/`MODEL_RESET_RANGE`, selection promotion and server-pushed ranges keep flat index semantics. A subtree edit is an ordinary flat edit plus a `MODEL_UPDATE` of the affected ancestors' `descendant_count`; hierarchical models should delete by index range, because a sparse replica cannot shift its cached indices for an identity delete of an item it does not cache.
- **Validation (all-or-nothing, §12.1):** checked on every replica after the **last operation of a transaction that touches the model**, so the whole edit is judged at once and a failure is reported at that operation's index. The check is exact for sparse caches: a cache is accepted iff some valid forest of `item_count` items (roots at depth 0, every child one level below its parent, every depth below the limit) agrees with every cached item. Items are visited in index order and the first violation wins: (1) both values are non-negative integers (`invalid_model_tree_property`); (2) `tree_depth` < `max_model_tree_depth`, and an item with descendants has `tree_depth + 1 < max_model_tree_depth` (`max_model_tree_depth_exceeded`); (3) `index + descendant_count < item_count` (`model_tree_descendant_count_out_of_range`); (4) the depth is reachable through the preceding indices — index 0 is a root, depth grows by at most one level per index, and the position right after any cached item's span is no deeper than that item, uncached gaps included (`model_tree_depth_jump`); (5) a cached item directly after a cached item's span — a leaf's span is empty — is no deeper than that item, and an item inside the nearest enclosing cached span is deeper than its owner and ends inside it (`model_tree_outside_parent_span`). `protocol/conformance-vectors/model_tree_shape_cases.json` is the shared Rust/Swift/Python parity table, checked against a true-forest oracle; suite 1 vectors 70–88 replay the transaction semantics.
- **§26 limit `max_model_tree_depth`:** counts levels, default 256 (`DEFAULT_MAX_MODEL_TREE_DEPTH` / `defaultMaxModelTreeDepth`), so the deepest admitted `tree_depth` is 255. It bounds model data; `max_tree_depth` still bounds the semantic node tree. A model that never held either property is never shape-checked.
- **Local disclosure (§22.5):** items start expanded. Collapsing an item hides indices *i*+1 … *i*+`descendant_count`; the collapsed set is keyed by `ItemId`, only cached items can be collapsed, and entries whose items leave the cache are dropped. Uncached rows that remain visible show placeholders and are requested asynchronously by their flat indices (§22.7). A revealing promotion inside collapsed subtrees expands exactly the collapsed ancestors whose hidden intervals contain it, and reports each with `EXPANSION_CHANGED` (`value` = `true`), so the server learns the client's disclosure state.
- **`EXPANSION_CHANGED` (§7.6):** a user collapse or expand is reported without awaiting a reply, with `value` = the new state (`true` expanded) and `items` = a list of exactly one `ItemId` (never a row index). The server never drives disclosure; the SDK delivers it through `Tree::on_expansion_changed`, and `Event::expansion_change` reads it.
- **Columns:** `Tree` reads `columns` exactly as `Table` does, with the outline column first and a visible header.
- **SDK:** `TreeModel` flattens a server-side forest into preorder items, stamps both properties and refuses a forest deeper than the limit (`TreeModelError::DepthLimitExceeded`) before anything reaches a transaction. `MODEL_RESET_RANGE` rewrites only its own range and never removes cached items past it, so `TreeModel::replace_ops` replaces a populated model with a smaller forest by first deleting the old tail by index range and then resetting from index 0, in one transaction (an empty forest is the delete alone); `reset_op` alone is only a whole replacement for a model holding no more items than the forest.
- **Fallback (§4 inv. 13 optional semantics):** a client without support renders the preorder flat, with correct identity and selection.

**`keep_visible` — server-hinted keep-in-view item (§4 inv. 13, §6.3, §8, §12.1, §22.5, §22.7).** On a model-backed `List`, `Table` or `Tree`, `keep_visible` names one item the client keeps in view. It is presentation guidance from the server, never selection state:

- **Value:** an `ItemId` (`Value.item_id_value`) only, never a row index. Absent means no hint.
- **Validity (every replica, `invalid_keep_visible`):** held only by a `List`, `Table` or `Tree` that has a `model_ref`, evaluated on the resulting property set of `CREATE_NODE`, `SET_PROPERTY`, `CLEAR_PROPERTY` and `BATCH_PROPERTY_SET`; any other node type, any other value type, a collection without `model_ref`, and clearing `model_ref` while the hint is held are refused and the whole transaction is discarded. Item presence is not a replica rule, because sparse caches may omit the item. It is independent of `value` and `selection_mode`.
- **Authoritative settlement (same paths as the promoted selection):** a set naming an `ItemId` the collection's model does not hold is refused with `item_not_found`; a commit that removes the named item from the model (delete, range reset, positional update, `model_ref` change) clears the hint in the same commit; a pre-built sessiond `commit_transaction` that would leave it dangling is refused with `item_not_found`. Settling a hint never touches `value`, and settling a promotion never touches `keep_visible`.
- **Rendering:** setting, changing or clearing it never selects, deselects or replaces a local selection, posts no selection notification and emits no event. When a commit sets it (even to the same item) or changes the row index at which the item is shown, the client scrolls the minimum needed to make that row visible; a commit that leaves the row index unchanged never scrolls, so a local pan persists until the item moves. An uncached item (or one without a displayed row) is not scrolled to and nothing is requested for it; it is revealed when it arrives through range data. A newly mounted collection view has no local viewport to keep, so it starts with the hinted row revealed. On a hierarchical `Tree` the displayed row comes from the hidden-interval mapping: an item under a collapsed ancestor has no row, so nothing scrolls and nothing is expanded for it. A local expand or collapse never scrolls, even when it expands the hinted item's own ancestor or shifts its row; it only re-baselines the last revealed row to the item's new displayed row (or to not shown), and the next commit that sets the hint or moves the item relative to that baseline reveals it. Local selection, scrolling and keyboard navigation never clear or override the hint.
- **Fallback (§4 inv. 13 optional semantics):** a client without support ignores it and keeps its viewport where the user put it.

**`ChoiceGroup`, `Select`, `Tabs` and `Dialog` (node types 21, 20, 24 and 2; §4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4, §22.5; PX-016-G03).** These four add no node type, property, enum or event; they give existing properties a meaning on these types, checked at apply by every replica:

- **Choices (`ChoiceGroup`, `Select`):** `items` is the list of choices in display order. Each choice is a list of exactly two values, an `ItemId` (its identity, never an index) and a non-empty title string; no two choices of one node share an `ItemId`. Anything else is refused with `invalid_choice_items`. On every other node type `items` keeps its free-form meaning.
- **Selection (`ChoiceGroup`, `Select`):** `value` is the `ItemId` of one of the node's `items`; absent means nothing is selected. A value of another kind, or an `ItemId` no choice carries, is refused with `invalid_choice_selection`, and so is replacing or clearing `items` alone when that drops the selected choice: the choices and the selection change together in one `BATCH_PROPERTY_SET`.
- **Pages (`Tabs`):** each child is one page, in child order, titled by its own `label` (its 1-based position when it has none); a child whose `visibility` is `collapsed` has no tab. `value` is the selected page as an `ItemId` whose number is the page's `NodeId`, so `SELECTION_CHANGED` has one form for all three types; a value of another kind is refused with `invalid_choice_selection`. Absent, or naming no child that has a tab, means the first page: a replica does not check that the page exists (a page may be removed first), the SDK refuses a page that is not a child of the `Tabs` against the authoritative store.
- **Events:** a user's change is shown locally at once and reported with one `SELECTION_CHANGED` carrying that `ItemId` (§4.4). The server makes it authoritative by committing `value`; a commit of `value` is shown without an event. Choosing the selected choice or page again reports nothing.
- **Dialog:** a container presented over the window of the tree it belongs to while its `visibility` is absent or `visible`, and not presented while it is `hidden` or `collapsed`. Its `label` is its title and its children are its content. It emits no event and has no close control of its own: the server dismisses it by collapsing or removing it, usually on the `ACTIVATE` of one of its `Button`s, which may carry the dialog keys `return` and `escape` (see `shortcut`). Within one tree at most one `Dialog` is presented: a `CREATE_NODE`, `SET_PROPERTY`, `CLEAR_PROPERTY`, `BATCH_PROPERTY_SET` or `MOVE_NODE` that would present a second is refused with `dialog_already_presented`.
- **Rendering on macOS (§22.4):** `ChoiceGroup` is an `NSSegmentedControl` for at most 5 choices whose titles are all at most 20 characters and a column of radio buttons otherwise; `Select` is an `NSPopUpButton`; `Tabs` is a segmented tab strip above its pages, whose views stay mounted while hidden so a page keeps its table selection and scroll position; `Dialog` is a sheet on its window, focus enters it and the window keeps its first responder for when it ends. Creating or removing a `Dialog` node is structural like any node; presenting it through `visibility` rebuilds nothing.
- **Stale sessions:** a client whose session cannot carry a report shows `ChoiceGroup`, `Select` and the tab strip as not enabled, like `Button` and `Toggle` (PX-022-G03).
- **Compatibility:** no capability is negotiated per node type. A client built before this change refuses the four node types (unsupported node type) and a bare `return` or `escape` shortcut (`invalid_shortcut`), explicitly (§4 inv. 13).

**`Menu`, `Toolbar` and `icon` — the window's shell commands (node types 26 and 27, property 38, enum 15 `Icon`; §4 inv. 13, §7.1, §7.2, §7.3, §7.6, §7.7, §22.4, §22.5, §22.8, §23; PX-016-G02, under the person's delegation of 2026-12-30).** `Menu` and `Toolbar` are standard-tier containers with no property and no event of their own; their items are ordinary nodes that emit what they emit in content:

- **Menu placement, by its parent alone:** under a `Surface` that has no parent it is a menu-bar menu of that Surface's window, in child order; under a `Menu` it is a submenu; under a `List`, `Table` or `Tree` it is that collection's context menu, at most one per collection (`context_menu_already_attached`). Any other parent, a nested `Surface` included, or no parent, is refused with `menu_placement_not_admitted`. No property expresses placement.
- **Menu items:** `Button` is a command (`ACTIVATE`); `Toggle` is a check item, marked while its `value` is `true` (`VALUE_CHANGED`; the server enforces any one-of-many rule itself by committing the other items' values); `Separator` is a separator; `Menu` is a submenu. Any other child is refused with `menu_item_not_admitted`. The `Menu`'s `label` is its title. Each item and each `Menu` honours `label`, `enabled`, `visibility` and `accessible_description`; a command and a check item honour `shortcut`, shown as the item's key equivalent. A menu item draws no `icon`.
- **Toolbar:** a child of a `Surface` that has no parent, at most one per `Surface` (`toolbar_placement_not_admitted`, `toolbar_already_present`). Its children are its items, in order: `Button`, `Toggle`, `ChoiceGroup`, `Select`, a `TextInput` whose `role` is `InputRole` `search`, and `Spacer`, which is a flexible space. Any other child is refused with `toolbar_item_not_admitted`, and so is setting another `role` on, or clearing the `role` of, a `TextInput` that is a toolbar item. The user cannot customize the toolbar; overflow is the client's.
- **Where the rules are checked:** on `CREATE_NODE` and `MOVE_NODE`, the node's own placement first (a `Menu`, a `Toolbar`), then what its parent may hold; a `MOVE_NODE` that gives a `Surface` a parent is refused while that `Surface` holds a `Menu` or a `Toolbar` (it would own no window). On `SET_PROPERTY`, `CLEAR_PROPERTY` and `BATCH_PROPERTY_SET` for a toolbar `TextInput`'s `role`. Every refusal discards the whole transaction. Shortcut uniqueness is unchanged: one window, one holder, so a command offered both in a menu and in the toolbar carries its shortcut on one of the two nodes.
- **`icon`:** one value of the closed `Icon` enum (`pause`, `resume`, `refresh`, `tag`, `stop`, `top_pane`, `trailing_sidebar`, `info`, `filter`, `previous`, `next`, `disclosure_open`, `disclosure_closed`), naming a meaning, never an image or a platform symbol (§7.1). Admitted only on `Button` and `Toggle` (`icon_not_admitted`); a non-enum value, another enum's token or an undefined value id is refused with `invalid_icon` on every decode path (node records, `SET_PROPERTY`, `BATCH_PROPERTY_SET`; vector `malformed_icon_unknown_value.bin`) and again at apply, before admission is checked, as for `split_axis`. A control with an icon draws the icon in place of its title, in a `Toolbar` and in content; its `label` stays its accessible name, becomes its tooltip, and in a `Toolbar` is its title in the overflow menu.
- **Events (§7.6):** none is added. A click, a menu choice, an overflow-menu choice and a shortcut all produce the node's existing event, once.
- **Rendering on macOS (§22.4):** a menu-bar `Menu` is merged into the application's main menu right after the client's own Edit menu, only while its window, or a sheet on it, is the key window, and is taken out when the window resigns key, closes or is rebuilt. A context `Menu` is the `menu` of the collection's native view, opened by right-click, Control-click, the keyboard's context-menu key and VoiceOver's show-menu action; a right-click on a row outside the selection selects that row first, through the collection's ordinary selection path (one `SELECTION_CHANGED`). A menu-bar item's key equivalent is fired by the main menu and is not bound in the Surface's shortcut router; a context-menu item's is fired by the router while its window is key. A reserved combination (see `shortcut`) is never an item's key equivalent. The `Toolbar` is an `NSToolbar` in the unified title bar whose items host the node's ordinary control: a toolbar push button, a push-on/push-off button for a `Toggle` (also in content when it has an icon), a segmented control for a `ChoiceGroup` whatever its choices, a pop-up button for a `Select`, an `NSSearchToolbarItem` for the search `TextInput` (its `shortcut` focuses it, expanding it when collapsed), and AppKit's flexible space for a `Spacer`. An item whose `visibility` is `hidden` or `collapsed` is taken out of the toolbar and comes back at its place. The `Icon` values map to SF Symbols (`pause.fill`, `play.fill`, `arrow.clockwise`, `tag`, `xmark.octagon`, `rectangle.topthird.inset.filled`, `sidebar.trailing`, `info.circle`, `line.3.horizontal.decrease`, `chevron.backward`, `chevron.forward`, `chevron.down`, `chevron.forward`).
- **In place (§23):** a title, check mark, enabled state, visibility, shortcut, description, icon, value and choice list change the existing native item; adding, removing or moving a `Menu`, an item or the `Toolbar` is structural like any node.
- **Stale sessions:** while the client's session cannot carry a report (PX-022-G02), every server menu command and check item and every toolbar item shows as not enabled and sends nothing, the toolbar's search field included, although a `TextInput` in content stays editable.
- **Compatibility:** no capability is negotiated per node type. A client built before this change refuses `Menu` and `Toolbar` (unsupported node type) explicitly (§4 inv. 13) and stores the unknown `icon` property id, drawing the label as the title.

**`Split` and `split_axis` — user-resizable panes (node type 25, property 35, enum 13 `SplitAxis`; §4 inv. 13, §7.3, §7.6, §10, §22.4, §22.5, §26; PX-070-G02).** `Split` is a SHOULD-tier container whose children are its panes:

- **Panes:** each child is one pane, in child order. A `Split` holds at most 8 panes (`MAX_SPLIT_PANES`); a `CREATE_NODE` or `MOVE_NODE` that would give it a ninth is refused with `max_split_panes_exceeded` and the whole transaction is discarded. Moving or reordering a pane within its own `Split` adds none. Nested `Split`s count toward the existing `max_tree_depth` limit like any container.
- **Axis:** `split_axis` is a `SplitAxis` enum value, `side_by_side` (panes left to right, vertical dividers; the default when absent) or `stacked` (panes top to bottom, horizontal dividers). It is admitted only on a `Split`; any other node type is refused with `split_axis_not_admitted`. A value outside `SplitAxis` (another enum's token, an undefined value id, a non-enum) is refused with `invalid_split_axis` on every decode path (node records, `SET_PROPERTY`, `BATCH_PROPERTY_SET`; vector `malformed_split_axis_unknown_value.bin`) and again at apply, before admission is checked, as for `shortcut`. Changing it is structure-affecting for that `Split`. Row and Column keep expressing their axis by node type.
- **Sizing:** panes are sized from each child's existing layout hints (`minimum_size`, `maximum_size`, `preferred_size`, `grow`) as hints, never pixel mandates (§10). A child whose `visibility` is `collapsed` collapses its pane; `hidden` keeps the pane's space.
- **Divider positions are local interaction state (§7.6 "resize locally", §22.5):** no property carries one, the server never sets one, and the client sends no geometry and no event when the user drags a divider or adjusts it through accessibility. The optional `VALUE_CHANGED` the registry lists for `Split` is not originated by any client in this repository. A commit that keeps a `Split`'s panes keeps the user's divider positions; adding or removing a pane keeps the remaining panes' proportions; a remount restores the proportions when the pane set is unchanged.
- **Compatibility:** no capability is negotiated per node type. A client built before this change refuses a `Split` (unsupported node type) and an unknown `split_axis` property id, explicitly (§4 inv. 13).

**`column_units` and `column_sensitivities` — per-column units and sensitivity of a `Table` or `Tree` (properties 36 and 37, enum 14 `ColumnSensitivity`; §4 inv. 13, §6.3, §8, §12.1, §26; PX-094-G01, user decision 2026-12-18, option C).** Two optional lists parallel to `columns`, metadata that a local client command such as export reads; neither changes rendering:

- **Values:** `column_units` is a list of unit tokens from the closed set `none` (text and identifiers), `count`, `bytes`, `bytes_per_second`, `percent`, `seconds`, `milliseconds`, `hertz`, `watts`, `degrees_celsius` — the metrics profile's spellings where they overlap, matched byte for byte, no free-text unit. `column_sensitivities` is a list of `ColumnSensitivity` values, `public` or `sensitive`. Each list is independently optional. A declared unit describes a cell's typed numeric value; a non-numeric cell in a unit column (an unavailable, denied or stale marker) stays display text and is never read as zero.
- **Failure (§4 inv. 13):** a non-list value, a non-string unit entry or an unknown unit token is refused with `invalid_column_units`; a non-list value, a non-enum entry or a value outside `ColumnSensitivity` is refused with `invalid_column_sensitivities`, on every decode path (node records, `SET_PROPERTY`, `BATCH_PROPERTY_SET`; vectors `malformed_column_*.bin`) and again at apply, before admission is checked, as for `split_axis`. The reason names the first bad entry's index and never echoes the token. Both are admitted only on `Table` and `Tree`; any other node type is refused with `column_metadata_not_admitted`. Both are bounded by `max_list_elements`, as `columns` is (§26).
- **Length (refused at apply, never invalidated):** while `columns` and a list are both present at the end of a commit, their lengths are equal. Every replica and the SDK compare them once after the commit's last operation, for each node whose `columns`, `column_units` or `column_sensitivities` the commit set or cleared, in the order of each node's last such operation, and refuse a mismatch with `column_metadata_length_mismatch` at that operation's index, discarding the whole transaction (`column_units` is compared first). So the three may change in separate operations of one commit, a commit that changes `columns` alone to another length is refused, and a list is never silently dropped or truncated. A collection whose `columns` is absent, or that the commit deletes, has nothing to compare. This follows the hierarchical-model precedent (judged after the edit as a whole) and the `keep_visible` precedent (a change that would break the rule is refused, not repaired).
- **Restating (verification finding F1):** a reorder or rename keeps `columns`' length, so a list left as it was would describe the old positions and a sensitive column could read as public. A commit that sets or clears `columns` on a node that, after the commit, still holds `column_units` or `column_sensitivities` must also set or clear each list it holds in the same commit; otherwise it is refused with `column_metadata_not_restated` (`column_units` first), after the length check and at the same index. A `CREATE_NODE` of the node in the commit counts as setting everything; a node holding no list is unaffected. The SDK applies the same rule at settlement, so an application that reorders columns restates both lists in that transaction.
- **Client API:** a supporting client reports one entry per column (`columns`' length, or the longer list's without `columns`): the declared unit and sensitivity, each *undeclared* where the collection declares none (or where an index is past a list's end, which the rules above prevent at the end of every commit but which a consumer still treats as undeclared) — never `none`, never `public` (Rust `column_metadata`, Swift `columnMetadata(of:)`). The semantic inspection snapshot carries the same per column (`SemanticNodeSnapshot.columnMetadata`) and the raw lists in `properties`.
- **Rendering:** none. Setting, changing or clearing either is classified `metadataOnly`: no view is rebuilt and no cell, heading, column, selection or scroll position changes.
- **SDK:** `Table` and `Tree` builders `column_units(...)` and `column_sensitivities(...)`, handle `set_`/`clear_`/`op_set_`/`op_clear_` methods, typed as `ColumnUnit` and `ColumnSensitivity`; every commit path refuses a mismatched length at settlement.
- **Fallback (§4 inv. 13 optional semantics):** an older client stores an unknown standard property id without refusing it and renders the table unchanged, so it ignores both.

### 4.3 Standard Enums (§7.5, §7.2, §7.4, §8)
The canonical registry defines 15 standard enum types with monotonic type IDs ($1 \ldots 15$) and contiguous value IDs within each enum.
On the wire, enum values are represented by `EnumValue(enum_id, value_id)` where `enum_id` references the `StandardEnum` type ID (e.g. `ActionRole = 2`) and `value_id` references the value within that enum (e.g. `destructive = 3`).

Standard enum types:
1. `TextRole` (ID 1)
2. `ActionRole` (ID 2)
3. `InputRole` (ID 3)
4. `Importance` (ID 4)
5. `TogglePresentationHint` (ID 5)
6. `Visibility` (ID 6)
7. `SpacingRole` (ID 7)
8. `PaddingRole` (ID 8)
9. `HorizontalAlignment` (ID 9)
10. `VerticalAlignment` (ID 10)
11. `SelectionMode` (ID 11)
12. `ValidationState` (ID 12)
13. `SplitAxis` (ID 13)
14. `ColumnSensitivity` (ID 14)
15. `Icon` (ID 15)

### 4.4 Standard Events (§7.6, §7.7)
Semantic and coordinate pointer events are defined with `kind` metadata (`semantic` or `coordinate`) with monotonic IDs ($1 \ldots 11$).
`EXPANSION_CHANGED` (ID 4) carries `value` (bool, the new disclosure state) and `items` (a list of exactly one `ItemId`); see the hierarchical models entry in §4.2.

**`SELECTION_CHANGED` (ID 3) on a `ChoiceGroup`, `Select` or `Tabs` (§7.6; PX-016-G03).** `value` is the one `ItemId` the user chose: a choice's `ItemId`, or for a `Tabs` the `ItemId` whose number is the page's `NodeId`. There is no cleared form on these three types. Rust `Event::selection_change` reads it; the SDK maps a `Tabs` item back to the page node.

**`SELECTION_CHANGED` (ID 3) on a `List`, `Table` or `Tree` (§7.6, §8, §22.5; PX-017-G02).** It refines §7.6's `SELECTION_CHANGED(node_id, item_id, …)` with one argumentless form:

- **Item:** `value` is the one `ItemId` (`Value.item_id_value`) the user selected, never a row index. Single selection sends one event for the selected item. Multiple selection sends one event per selected item each time the selection changes and at least one item stays selected; which items were deselected is never reported, so a partial deselection in multiple mode has no event of its own.
- **Cleared:** when a user action leaves the collection with no selected item — a click in empty space, Command-click on the only selected row, or an assistive-technology deselect — the client sends exactly one `SELECTION_CHANGED` with no `value` argument. It means "nothing is selected now". Servers treat it as clearing that client's selection, never as malformed. A `value` that is present but is not an `ItemId` stays malformed; it is never read as a clear.
- **Server-caused deselection sends nothing:** withdrawing a promotion (§4.2), a commit that removes the selected row, a promotion waiting for an uncached item, and restoring a local selection on remount all change the selection without an event; the server already knows its own state. A collection whose `selection_mode` is `none` sends neither form.
- **A collapse is not a deselection:** a user collapse of a `Tree` item that hides the selected rows sends `EXPANSION_CHANGED` only, never `SELECTION_CHANGED`. The server learns of it from that event and can mirror the collapsed set to decide what the hidden selection means (PX-018 does).
- **Readers and constructors:** Rust `Event::selection_change` returns `SelectionChange::Item(ItemId)` or `SelectionChange::Cleared` (re-exported by the SDK), and `None` for a malformed value or another event type. `Event::selection_cleared` (Rust) and `Event.selectionCleared` (Swift) build the cleared form; the Swift client carries it as `SemanticInteraction.selectionCleared`, `SemanticAction.selectionCleared` and `EventOutbox.sendSelectionCleared`. In-process automation refuses `SemanticAction.selectionCleared` on `Select`, `ChoiceGroup` and `Tabs`, which emit `SELECTION_CHANGED` only with an item, with the same `unsupportedAction` refusal as `selection_mode` none.
- **Compatibility:** no registry, protobuf or framing change: the cleared form is an `Event` whose `arguments` list is empty, which every decoder already accepts. A server written before this rule handles the event exactly as it handled an argumentless `SELECTION_CHANGED` before, and that varies by server: at the base of this change, `examples/ui-gallery` rejected it, `examples/process-monitor` ignored it and kept the earlier selection, and srtop treated it as naming no row, which cleared its inspector and stopped follow. A client written before this rule never sends the cleared form, so a server that relies on it still sees a stale selection from such a client.

### 4.5 Core Mutation Operations (§13)
Required core, model, and optimization operations are defined with `category` metadata (`required`, `model`, `optimization`) with monotonic IDs ($1 \ldots 13$).
On the wire, `Operation` oneof field tags match the operation registry IDs $1 \ldots 13$ 1:1, including `CommitOp` (tag 5).

---

## 5. Safe Modification Procedure

When adding a new primitive to Namespace 0:

1. **Verify Admission Criteria**:
   - Ensure the candidate primitive satisfies the admission rules defined in §7.2.
   - If the primitive is specific to a single domain or experimental workflow, define it within an **Extension Profile** rather than Namespace 0.

2. **Assign Next Monotonic ID**:
   - Locate the target category in [`protocol/registry.yaml`](../protocol/registry.yaml).
   - Find the current maximum ID ($ID_{\max}$) in that category.
   - Assign $ID_{\text{new}} = ID_{\max} + 1$. Do NOT insert between existing IDs.

3. **Complete Metadata**:
   - Add a descriptive `name`, appropriate `tier` or `category`, `value_type` (for properties), and human-readable `description`.

4. **Validate**:
   - Install Python tooling once with `uv sync --extra dev`.
   - Run the automated registry validation script:
     ```bash
     uv run python protocol/validate_registry.py
     ```
   - For CI/automation, use machine-readable output:
     ```bash
     uv run python protocol/validate_registry.py --json
     ```
   - Run the validator test suite:
     ```bash
     uv run pytest protocol/tests
     ```
   - Verify that:
     - No duplicate IDs exist.
     - No sequential gaps exist.
     - All required-tier primitives remain present.
     - Metadata fields (`tier`, `category`, `value_type`, `kind`) are valid.
     - `protocol/validate/conformance.py` remains in sync with `protocol/registry.yaml` (enforced by tests).

5. **Update Code Generation & Specs**:
   - Update normative prose in `spec/` when behavior changes.
   - Do not duplicate symbol tables into `spec/registries.md`; link to `protocol/registry.yaml` instead.
   - Update downstream code generators in subsequent development tasks.
