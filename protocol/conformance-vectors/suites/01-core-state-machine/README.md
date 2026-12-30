# SRUI Core State-Machine Conformance Vectors

Cross-language conformance test vectors validating the **Protocol Core State Machine** (§32 item 1) and **Semantic-Not-Paint Architectural Invariants** (§32 item 3, §4).

---

## 1. Overview & Purpose

These fixtures encode the formal behavioral invariants of the SRUI distributed state store into declarative, human-readable JSON files. They are designed to be executed against any conforming SRUI client or server implementation (e.g. Rust Core in Task 8, Swift Core in Task 14) without language-specific scaffolding or re-deriving test scenarios.

### Scope of Coverage
- **Atomic Transactions & Revisions (§12.1, §12.2)**: All-or-nothing execution advancing monotonically from `base_revision` to `new_revision`. An *authoritative commit* — the default applier for these fixtures — advances exactly one revision (`new_revision = base_revision + 1`). A *coalesced scalar delta* delivered to a replica may span `new_revision > base_revision + 1` when every operation is a scalar `SET_PROPERTY`; fixtures exercise that form by setting `"applier": "delivered"` (§12.1 delivery forms, §20.4).
- **Stable Identity & Lifetime Scoping (§6.2)**: `NodeId` and `ModelId` must never be reused within the same session, even after deletion.
- **Referential Integrity (§6.2, §13)**: Parent-child hierarchy validation, orphan rejection, and late-binding model reference validation.
- **Rollback on Failure (§12.1)**: Speculative execution where any failing operation discards the entire transaction with zero side effects.
- **Safety Limits (§26)**: Enforcement of tree depth, node count, transaction operation count, string length, and collection model bounds.
- **Collection Models (§8, §13)**: Large-scale virtualized data mutation (`CREATE_MODEL`, `MODEL_INSERT`, `MODEL_UPDATE`, `MODEL_RESET_RANGE`, `MODEL_DELETE`).
- **Promoted Collection Selection (§6.3, §7.6, §8)**: A `List`/`Table`/`Tree` `value` holds a server-promoted selection only as an `ItemId`, and only while `selection_mode` is `single` or `multiple` (vectors 50–53). Item presence is not a store rule, because a sparse replica may not cache the item.
- **Keyboard Shortcuts (§4 inv. 13, §7.4, §7.7, §22.5, §26)**: the standard `shortcut` property is accepted on admitted types only (`shortcut_not_admitted`), refused outside the closed canonical grammar — bare printable key, unknown token, duplicate or misordered modifier, over 32 bytes, non-string (`invalid_shortcut`) — and unique within one window-owning Surface tree — a nested Surface shares it — including across `MOVE_NODE` (`duplicate_shortcut`); exchanging two shortcuts clears one first (vectors 54–69; 67–69 cover nested and sibling nested Surfaces in both directions).
- **Hierarchical Models (§4 inv. 13, §8, §12.1, §26)**: a `Tree` model's index space is the depth-first preorder of the forest, shaped by the item properties `tree_depth` and `descendant_count` and bounded by `max_model_tree_depth` (default 256 levels). The shape is judged after the last operation of the transaction that touches the model, so a subtree insert, delete or reset plus the ancestors' `descendant_count` update is accepted as one edit (vectors 70–75, including a sparse cache and depth 255 at the default limit), while depth over the limit, `descendant_count` past `item_count`, a depth jump over one, a child outside its parent's span, index 0 not a root, a negative depth and a stale ancestor are refused and rolled back (vectors 76–84; 81 reports the failure at the model's last operation, index 1). Round 1 of the independent verification added vectors 85–88: a deeper item directly after a cached leaf, a depth unreachable across an uncached gap, a flat model gaining shape through `MODEL_UPDATE`, and descendants below the deepest level. The check is exact: a cache is accepted iff some valid forest agrees with every cached item.
- **Keep-in-view hint (§4 inv. 13, §6.3, §8, §22.7)**: the standard `keep_visible` property is an `ItemId` held only by a `List`, `Table` or `Tree` with a `model_ref`; it is presentation guidance independent of `value` and `selection_mode`. A non-collection node, a row index, a collection without `model_ref`, and clearing `model_ref` while the hint is held are refused (`invalid_keep_visible`) with the whole transaction discarded (vectors 89–93); a `BATCH_PROPERTY_SET` that sets `label` and `keep_visible` but not `model_ref` is admitted on a node whose `model_ref` was set earlier (vector 94). Item presence is not a store rule; the authoritative SDK refuses an unknown item and clears a removed one.
- **Split container (§4 inv. 13, §7.3, §10, §12.1, §26)**: a `Split` holds 1 to 8 panes, accepted on either axis (vectors 95–96); a ninth pane by `CREATE_NODE` or `MOVE_NODE` is refused (`max_split_panes_exceeded`) with the whole transaction discarded, while moving a pane within its own full `Split` adds none (vectors 97–98); `split_axis` is admitted on a `Split` by `SET_PROPERTY` and `BATCH_PROPERTY_SET` (vector 99) and refused on every other node type (`split_axis_not_admitted`, vectors 100–101, every registry type covered by `split_test` and `SplitStoreTests`); a value outside `SplitAxis` — an undefined value id or another enum's token — is refused (`invalid_split_axis`, vectors 102–103).
- **Choice controls, pages and dialogs (§4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4; PX-016-G03)**: a `ChoiceGroup` and a `Select` hold choices in `items` as `[ItemId, title]` pairs and the selection in `value` (vector 116); items that are not choices, a repeated `ItemId` and an empty title are refused (`invalid_choice_items`, vectors 117–119); a selection that names no choice or is a row index, and replacing or clearing `items` under the selection, are refused (`invalid_choice_selection`, vectors 120–123). A `Tabs` selects a page by the `ItemId` whose number is the page's `NodeId` (vector 124) and refuses another value kind (vector 125). A window presents at most one `Dialog`: presenting and dismissing through `visibility` is accepted (vector 126) and a second presented one is refused on `SET_PROPERTY`, `CREATE_NODE`, `CLEAR_PROPERTY`, `BATCH_PROPERTY_SET` and `MOVE_NODE` (`dialog_already_presented`, vectors 127–131). The dialog keys `return` and `escape` are refused outside a `Dialog` (`dialog_shortcut_outside_dialog`, vector 132), on a `Toggle` (`shortcut_not_admitted`, vector 133) and twice in one `Dialog` (`duplicate_shortcut`, vector 134), also through `MOVE_NODE` (vectors 135–136), and move with their `Dialog` (vector 137). `choice_dialog_test` and `ChoiceDialogStoreTests` cover every setting path.
- **Menu, Toolbar and `icon` (§4 inv. 13, §7.1, §7.2, §7.3, §7.6, §22.4; PX-016-G02)**: a `Menu` under a `Surface` that has no parent is a menu-bar menu holding `Button`, `Toggle`, `Separator` and `Menu` items whose title, mark, enabled state and shortcut change by ordinary property operations (vector 138), and under a `List`, `Table` or `Tree` it is that collection's context menu (vector 139). A `Menu` under a layout container, with no parent, under a nested `Surface` or under a control is refused (`menu_placement_not_admitted`, vectors 140–143), also by `MOVE_NODE` (vector 147), while a move between admitted placements is accepted (vector 148). A child that is no menu item is refused on `CREATE_NODE` and `MOVE_NODE` (`menu_item_not_admitted`, vectors 144–145) and so is a second context menu (`context_menu_already_attached`, vector 146). A `Toolbar` under a root `Surface` holds `Button`, `Toggle`, `ChoiceGroup`, `Select`, a search-role `TextInput` and `Spacer` (vector 149); anywhere else it is refused (`toolbar_placement_not_admitted`, vectors 150–151), a second one is refused (`toolbar_already_present`, vector 152), and a child that is no toolbar item is refused (`toolbar_item_not_admitted`, vector 153; a `Menu` there by its own placement rule, vector 154), including a `TextInput` without the search role at creation, when its `role` is cleared or changed, and when it is moved in (vectors 155–157, 159); items move in and out (vector 158). A `Surface` holding a `Toolbar` or a menu-bar `Menu` cannot gain a parent (vectors 160–161). `icon` is set, changed and cleared on a `Button` and a `Toggle` (vector 162), refused on every other node type (`icon_not_admitted`, vectors 163–164), and a value outside `Icon` — an undefined value id, another enum's token or a non-enum value — is refused before the node type is looked at (`invalid_icon`, vectors 165–167). `shell_test` and `ShellStoreTests` cover every registry node type as parent and as child.
- **Column units and sensitivity (§4 inv. 13, §8, §12.1; PX-094-G01)**: `column_units` and `column_sensitivities` are accepted on a `Table` and a `Tree` (vector 104) and refused on every other node type (`column_metadata_not_admitted`, vector 106; every registry type covered by `column_metadata_test` and `ColumnMetadataStoreTests`); an unknown unit token and another enum's token are refused (`invalid_column_units`, `invalid_column_sensitivities`, vectors 107–108). While `columns` and a list are both present at the end of a commit their lengths are equal: the lists and `columns` may change in separate operations of one commit (vector 105), a list of another length is refused at the operation that last touched the node's column lists (`column_metadata_length_mismatch`, vectors 109 and 112), a commit that changes `columns` alone is refused (vector 110), and once both lists are cleared `columns` may change alone (vector 111). A commit that sets or clears `columns` must restate (set or clear) every list the node keeps, or it is refused with `column_metadata_not_restated`: a same-length reorder alone (vector 113) and a `columns` clear that clears only `column_units` (vector 115) are refused, and a reorder restating both lists is accepted (vector 114; verification finding F1).
- **Semantic-Not-Paint (§4.7, §4.16, §4.17, §32.3)**: Standard Widget Profile contains only semantic intent and state, strictly forbidding display frame cadence, paint instructions, and mandatory absolute pixel geometry.

---

## 2. Fixture Format Specification

Each test vector is a single JSON file structured as follows:

```json
{
  "name": "valid_multi_op_transaction",
  "description": "Human-readable summary of the test scenario",
  "spec_sections": ["§4.5", "§6.2", "§12.1", "§13"],
  "initial_limits": {
    "max_tree_depth": 64,
    "max_node_count": 100000,
    "max_transaction_operations": 1000,
    "max_string_length": 1048576,
    "max_value_depth": 16,
    "max_list_length": 10000,
    "max_record_properties": 256,
    "max_model_count": 10000,
    "max_cached_items_per_model": 100000,
    "max_items_per_model_operation": 5000
  },
  "initial_revision": 0,
  "setup_transactions": [
    {
      "base_revision": 0,
      "new_revision": 1,
      "operations": [ ... ]
    }
  ],
  "transaction": {
    "base_revision": 1,
    "new_revision": 2,
    "operations": [ ... ]
  },
  "expected_outcome": {
    "status": "success",
    "committed_revision": 2,
    "store_state": {
      "node_count": 3,
      "roots": [1],
      "nodes": {
        "1": {
          "node_id": 1,
          "node_type": "Surface",
          "parent_id": null,
          "ordered_children": [2],
          "properties": {
            "label": "Main Window"
          }
        }
      },
      "model_count": 0,
      "models": {}
    }
  }
}
```

For rejected transactions:

```json
{
  "expected_outcome": {
    "status": "rejected",
    "error_code": "node_id_already_used",
    "failed_op_index": 0,
    "expected_store_revision": 1,
    "rollback_verified": true
  }
}
```

---

## 3. Operations Reference

All operations conform to §13 standard operations in namespace 0:

| Op Type | Parameters | Description |
|---|---|---|
| `CREATE_NODE` | `node_id`, `node_type`, `parent_id`, `child_index`, `properties` | Creates a new identified node with properties and parent. |
| `DELETE_NODE` | `node_id` | Deletes a node and its entire subtree recursively. |
| `SET_PROPERTY` | `node_id`, `property`, `value` | Sets or updates a property on an active node. |
| `CLEAR_PROPERTY` | `node_id`, `property` | Removes a property from an active node. |
| `BATCH_PROPERTY_SET` | `node_id`, `properties` | Sets multiple properties atomically on a node. |
| `MOVE_NODE` | `node_id`, `new_parent_id`, `new_child_index` | Reparents or reindexes a node in the tree. |
| `REORDER_CHILDREN` | `parent_id`, `new_order` | Permutes the child list of a parent node. |
| `CREATE_MODEL` | `model_id`, `model_type`, `item_count` | Creates an authoritative collection model. |
| `MODEL_INSERT` | `model_id`, `index`, `items` | Inserts items at an index position, shifting existing items. |
| `MODEL_DELETE` | `model_id`, `index`, `count`, `item_ids` | Deletes items by item IDs or by contiguous index range. |
| `MODEL_UPDATE` | `model_id`, `index`, `items` | Updates item values/properties by identity or index. |
| `MODEL_RESET_RANGE` | `model_id`, `start_index`, `items`, `total_count` | Replaces a contiguous cached item range. |

---

## 4. Value Encodings

Properties are encoded as JSON primitives or typed objects:
- **Primitives**: `null`, `true`/`false`, integers (signed/unsigned), floats, strings.
- **Node/Item References**: `{ "node_id": 42 }`, `{ "item_id": 100 }`.
- **Enums**: `{ "enum": "ActionRole", "value": "destructive" }` or `{ "enum_id": 2, "value_id": 3 }`.
- **Semantic Geometry Hints**:
  - `Size`: `{ "width": 120.0, "height": 24.0 }`
  - `Point`: `{ "x": 10.0, "y": 20.0 }`
  - `Rect`: `{ "x": 0.0, "y": 0.0, "width": 100.0, "height": 50.0 }`
  - `Range`: `{ "start": 0, "length": 50 }`
  - `EdgeInsets`: `{ "top": 4.0, "leading": 8.0, "bottom": 4.0, "trailing": 8.0 }`
- **Lists**: Array of values `[ ... ]`.
- **Small Records**: `{ "record_type": "TypeName", "properties": { ... } }`.

---

## 5. Standard Error Codes for Rejections

| Error Code | Store / Txn Error | Specification |
|---|---|---|
| `stale_base_revision` | `TxnError::StaleBaseRevision` | §12.1 |
| `invalid_new_revision` | `TxnError::InvalidNewRevision` | §12.1 |
| `revision_exhausted` | `TxnError::RevisionExhausted` | §12.1 |
| `max_operations_exceeded` | `TxnError::MaxOperationsExceeded` | §26 |
| `node_id_already_used` | `StoreError::NodeIdAlreadyUsed` | §6.2 |
| `node_not_found` | `StoreError::NodeNotFound` | §13 |
| `parent_not_found` | `StoreError::ParentNotFound` | §13 |
| `max_node_count_exceeded` | `StoreError::MaxNodeCountExceeded` | §26 |
| `max_tree_depth_exceeded` | `StoreError::MaxTreeDepthExceeded` | §26 |
| `max_string_length_exceeded` | `StoreError::MaxStringLengthExceeded` | §26 |
| `max_model_count_exceeded` | `StoreError::MaxModelCountExceeded` | §26 |
| `max_cached_items_per_model_exceeded` | `StoreError::MaxCachedItemsPerModelExceeded` | §26 |
| `max_items_per_model_operation_exceeded` | `StoreError::MaxItemsPerModelOperationExceeded` | §26 |
| `model_id_already_used` | `StoreError::ModelIdAlreadyUsed` | §6.2, §8 |
| `model_not_found` | `StoreError::ModelNotFound` | §8, §13 |
| `item_not_found` | `StoreError::ItemNotFound` | §8, §13 |
| `model_index_out_of_bounds` | `StoreError::ModelIndexOutOfBounds` | §8, §13 |
| `duplicate_item_id` | `StoreError::DuplicateItemId` | §8, §13 |
| `invalid_collection_selection` | `StoreError::InvalidCollectionSelection` | §6.3, §7.6, §8 |
| `max_model_tree_depth_exceeded` | `StoreError::MaxModelTreeDepthExceeded` | §8, §26 |
| `invalid_model_tree_property` | `StoreError::InvalidModelTree` (`ModelTreeViolation::InvalidProperty`) | §4 inv. 13, §8 |
| `model_tree_descendant_count_out_of_range` | `StoreError::InvalidModelTree` (`ModelTreeViolation::DescendantCountOutOfRange`) | §8, §26 |
| `model_tree_depth_jump` | `StoreError::InvalidModelTree` (`ModelTreeViolation::DepthJump`) | §8 |
| `model_tree_outside_parent_span` | `StoreError::InvalidModelTree` (`ModelTreeViolation::OutsideParentSpan`) | §8 |
| `invalid_keep_visible` | `StoreError::InvalidKeepVisible` | §6.3, §8, §22.7 |
| `invalid_split_axis` | `StoreError::InvalidSplitAxis` | §4 inv. 13, §7.3 |
| `split_axis_not_admitted` | `StoreError::SplitAxisNotAdmitted` | §4 inv. 13, §7.3 |
| `max_split_panes_exceeded` | `StoreError::MaxSplitPanesExceeded` | §7.3, §26 |
| `invalid_column_units` | `StoreError::InvalidColumnUnits` | §4 inv. 13, §8 |
| `invalid_column_sensitivities` | `StoreError::InvalidColumnSensitivities` | §4 inv. 13, §8 |
| `column_metadata_not_admitted` | `StoreError::ColumnMetadataNotAdmitted` | §4 inv. 13, §8 |
| `column_metadata_length_mismatch` | `StoreError::ColumnMetadataLengthMismatch` | §8, §12.1 |
| `column_metadata_not_restated` | `StoreError::ColumnMetadataNotRestated` | §4 inv. 13, §8, §12.1 |
| `invalid_model_delete` | `StoreError::InvalidModelDelete` | §8, §13 |
| `cycle_detected` | `StoreError::CycleDetected` | §13 |
| `child_index_out_of_bounds` | `StoreError::ChildIndexOutOfBounds` | §13 |
| `invalid_children_reorder` | `StoreError::InvalidChildrenReorder` | §13 |

---

## 6. The "Semantic-Not-Paint" Invariant (§4.7, §4.16, §4.17, §32.3)

A core tenet of SRUI is that the Protocol Core and Standard Widget Profile synchronize **meaning and state**, never display paint commands or frame render cues:

1. **No Frame Cadence (§4.16, §12.2)**:
   - Wire transactions and store commits define *state-consistency boundaries*, not display frames.
   - The protocol contains no `START_FRAME`, `END_FRAME`, frame sequence numbers, or server-driven refresh cadences (60Hz, 120Hz). The local renderer independently drives display presentation.

2. **No Paint Commands (§4.7, §7.1)**:
   - Standard widgets describe role, content, and state (e.g. `Button` with `label="Delete"`, `role=destructive`, `enabled=true`).
   - The protocol strictly forbids remote rasterization commands (`draw_rect`, `fill_path`, `set_pixel`, `draw_text_at_coordinate`). Exact drawing is isolated exclusively to retained `VectorScene` extensions.

3. **No Mandatory Pixel Geometry (§4.17, §10)**:
   - Layout is computed locally from semantic relationships and intent (`Row`, `Column`, `Grid`, `horizontal_alignment`, `importance`, `spacing_role`).
   - Standard controls do not require server-specified absolute coordinates (`x_px`, `y_px`, `width_px`, `height_px`).

See fixture `11_semantic_not_paint_widget_properties.json` for a concrete realization of this invariant.
