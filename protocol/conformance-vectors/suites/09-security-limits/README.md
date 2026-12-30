# Suite 9 — Security limits (§32 item 9)

**Status:** `active`  
**Spec sections:** §26, §20.1, §27, §32.9

Run this suite alone:

```bash
scripts/run-conformance --suite 9
```

## Fixtures

Code-driven suite: no shared fixtures. This suite asserts behaviour against the registry tables `build.rs` and `generate_swift_registry.py` already generate, rather than introducing a second copy of the registry.

Malformed shortcuts (PX-016-G01): `malformed_shortcut_over_length.bin`, `malformed_shortcut_unknown_token.bin` and `malformed_shortcut_duplicate_modifier.bin` (listed in `expected.json`) are refused on decode by Rust (`shortcut_test`) and by both Swift decode paths (`DecoderTests`, `ShortcutStoreTests`), with the same reason; the 32-byte bound is checked before parsing. Both parsers split on the `+` byte and assert the shared table `shortcut_grammar_cases.json` row for row.

Hierarchical model limits (PX-018-G01): `max_model_tree_depth` (default 256 levels) and the shape rules for `tree_depth` / `descendant_count` are refused identically by the Rust store and the Swift replica. Negative vectors live with suite 1 and replay through both decode/apply paths: `76_model_tree_depth_over_limit_rejected.json` and `77_model_tree_depth_over_default_limit_rejected.json` (depth over the limit), `78_model_tree_descendant_count_past_item_count_rejected.json` (`descendant_count` past `item_count`), `79_model_tree_depth_jump_rejected.json` (a depth jump over one) `80_model_tree_child_outside_parent_span_rejected.json` (a child outside its parent's span), `85_model_tree_deeper_item_after_leaf_rejected.json` (a child under a leaf), `86_model_tree_unreachable_depth_across_gap_rejected.json` (a depth no forest reaches across an uncached gap) and `88_model_tree_descendants_below_the_deepest_level_rejected.json` (descendants below the deepest level). `model_tree_test` / `ModelTreeStoreTests` assert the limit at and past its bound and the shared table `model_tree_shape_cases.json` (323 rows) row for row, every verdict confirmed by the true-forest oracle in `protocol/tests/test_model_tree_shape_cases.py`; `conformance_security_limits_test` pins the boundary on its own.

Split (PX-070-G02): at most 8 panes per `Split` (`MAX_SPLIT_PANES`) and a closed `SplitAxis` value set. `malformed_split_axis_unknown_value.bin` (`SplitAxis` value 3) is refused on decode by Rust and by both Swift decode paths with the same reason (`invalid split_axis: …`). `malformed_split_ninth_pane.bin` creates a `Surface`, a `Split` and nine panes: it is protobuf-valid and decodes on every path, because a stateless decoder cannot know a parent's type, and applying it refuses operation 10 with `max_split_panes_exceeded`, committing nothing (`split_test`, `SplitStoreTests`). Nested `Split`s count toward `max_tree_depth`.

Column units and sensitivity (PX-094-G01): a closed unit set and a closed `ColumnSensitivity` value set, bounded by `max_list_elements` like `columns`. `malformed_column_units_unknown_token.bin` (`bits_per_second`), `malformed_column_units_non_string_entry.bin` (an unsigned integer entry), `malformed_column_sensitivities_unknown_value.bin` (`ColumnSensitivity` value 3) and `malformed_column_sensitivities_not_a_list.bin` (a bare token) are refused on decode by Rust and by both Swift decode paths with the same reason; the offending token is never echoed. `malformed_column_units_length_mismatch.bin` decodes on every path and applying it refuses operation 2, a `columns` change alone, with `column_metadata_length_mismatch`, committing nothing (`column_metadata_test`, `ColumnMetadataStoreTests`).

Menu, Toolbar and `icon` (PX-016-G02): a closed `Icon` value set and closed placement and item rules. `malformed_icon_unknown_value.bin` (`Icon` value 14) is refused on every decode path with the same reason in Rust and Swift; `malformed_menu_without_placement.bin` (a `Menu` under a `Row`) decodes, since a stateless decoder cannot know a parent's type, and is refused at apply with `menu_placement_not_admitted` at operation 2, committing nothing. `shell_test` and `ShellStoreTests` assert both, and that every other decode path (`BATCH_PROPERTY_SET`, `CREATE_NODE`, node records) refuses an `icon` outside `Icon`.

## Runners

**Rust**

```bash
cargo test --manifest-path server-rust/Cargo.toml -p srui-sessiond --test security_limits_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-protocol --test framing_decoder_matrix_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test conformance_security_limits_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test shortcut_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test model_tree_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-sdk --test tree_model_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test split_test
cargo test --manifest-path server-rust/Cargo.toml -p srui-semantic-tree --test column_metadata_test
```

**Swift**

```bash
swift test --package-path client-macos --filter FramingDecoderMatrixTests
swift test --package-path client-macos --filter DecoderTests
swift test --package-path client-macos --filter SSHTransportPostureTests
swift test --package-path client-macos --filter TransactionRateLimiterTests
swift test --package-path client-macos --filter SecurityLimitsConformanceTests
swift test --package-path client-macos --filter ShortcutStoreTests
swift test --package-path client-macos --filter ModelTreeStoreTests
swift test --package-path client-macos --filter SplitStoreTests
swift test --package-path client-macos --filter ColumnMetadataStoreTests
```
