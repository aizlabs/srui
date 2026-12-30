"""Validity of the §32 conformance suite manifest and its generated fixtures.

These run in the cheap Linux `registry` CI job rather than only inside the macOS conformance
runner, so a malformed manifest or a stale generated fixture fails in seconds.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

import pytest

PROTOCOL_DIR = Path(__file__).resolve().parent.parent
REPO_ROOT = PROTOCOL_DIR.parent
VECTORS_DIR = PROTOCOL_DIR / "conformance-vectors"
SUITES_DIR = VECTORS_DIR / "suites"
MANIFEST_PATH = SUITES_DIR / "manifest.json"

EXPECTED_SUITE_COUNT = 12


@pytest.fixture
def manifest() -> dict:
    return json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))


# ---------------------------------------------------------------------------
# Manifest shape (§32)
# ---------------------------------------------------------------------------


def test_manifest_declares_exactly_twelve_suites(manifest: dict) -> None:
    assert len(manifest["suites"]) == EXPECTED_SUITE_COUNT


def test_suite_ids_are_exactly_one_through_twelve(manifest: dict) -> None:
    ids = sorted(suite["id"] for suite in manifest["suites"])
    assert ids == list(range(1, EXPECTED_SUITE_COUNT + 1))


def test_suite_slugs_and_names_are_unique(manifest: dict) -> None:
    slugs = [suite["slug"] for suite in manifest["suites"]]
    names = [suite["name"] for suite in manifest["suites"]]
    assert len(set(slugs)) == len(slugs)
    assert len(set(names)) == len(names)


def test_every_suite_cites_spec_sections(manifest: dict) -> None:
    for suite in manifest["suites"]:
        sections = suite["spec_sections"]
        assert sections, f"suite {suite['id']} cites no spec sections"
        assert all(s.startswith("§") for s in sections), (
            f"suite {suite['id']} has a malformed spec section reference: {sections}"
        )


def test_every_suite_has_a_valid_status(manifest: dict) -> None:
    for suite in manifest["suites"]:
        assert suite["status"] in {"active", "known_gap"}


def test_every_gap_documents_a_reason_and_owning_task(manifest: dict) -> None:
    for suite in manifest["suites"]:
        for gap in suite.get("gaps", []):
            assert gap.get("scenario"), f"suite {suite['id']} gap has no scenario"
            assert gap.get("reason"), f"suite {suite['id']} gap has no reason"
            assert gap.get("future_task"), f"suite {suite['id']} gap has no future_task"


def test_every_gap_carries_a_closure_probe(manifest: dict) -> None:
    """A gap with no probe can be silently fixed while the runner still prints GAP."""
    for suite in manifest["suites"]:
        for gap in suite.get("gaps", []):
            probe = gap.get("gap_probe")
            assert probe, (
                f"suite {suite['id']} gap '{gap['scenario'][:60]}...' has no gap_probe"
            )
            assert probe.get("file") and probe.get("absent_pattern")
            target = REPO_ROOT / probe["file"]
            assert target.is_file(), (
                f"suite {suite['id']} gap_probe targets {probe['file']}, which does not exist; "
                "a probe that can never match cannot detect closure"
            )
            # The probe must not already match, or the gap is stale.
            assert not re.search(probe["absent_pattern"], target.read_text(encoding="utf-8")), (
                f"suite {suite['id']} gap_probe already matches {probe['file']}: the gap looks "
                "closed and the manifest needs updating"
            )


def test_every_suite_accounts_for_both_implementations(manifest: dict) -> None:
    """A suite must declare a runner per language, or record why that language is not applicable.

    Without this, one language silently covers for the other's absence in a `both` run.
    """
    for suite in manifest["suites"]:
        not_applicable = suite.get("not_applicable", {})
        for language in ("rust", "swift"):
            has_runner = bool(suite.get(language))
            excused = language in not_applicable
            assert has_runner or excused, (
                f"suite {suite['id']} declares no {language} runner and does not record "
                f"{language} as not applicable"
            )
            assert not (has_runner and excused), (
                f"suite {suite['id']} both declares a {language} runner and calls it not applicable"
            )
            if excused:
                assert not_applicable[language].strip(), (
                    f"suite {suite['id']} must explain why {language} is not applicable"
                )


def test_known_gap_suites_document_their_gap(manifest: dict) -> None:
    for suite in manifest["suites"]:
        if suite["status"] == "known_gap":
            assert suite.get("gaps"), (
                f"suite {suite['id']} is known_gap but documents no gap; a suite must never be "
                "silently absent (§32)"
            )


def test_every_suite_has_at_least_one_runner_or_is_a_known_gap(manifest: dict) -> None:
    for suite in manifest["suites"]:
        runners = suite.get("rust", []) + suite.get("swift", [])
        if suite["status"] == "active":
            assert runners, f"active suite {suite['id']} declares no runner"


def test_runner_commands_are_argument_arrays(manifest: dict) -> None:
    """Commands must be argv arrays so the runner never shell-evaluates manifest content."""
    for suite in manifest["suites"]:
        for language in ("rust", "swift"):
            for command in suite.get(language, []):
                assert isinstance(command, list) and command, (
                    f"suite {suite['id']} {language} command must be a non-empty array"
                )
                assert all(isinstance(arg, str) for arg in command)


# ---------------------------------------------------------------------------
# Declared paths must exist
# ---------------------------------------------------------------------------


def test_declared_vector_directories_exist(manifest: dict) -> None:
    for suite in manifest["suites"]:
        vectors = suite.get("vectors")
        if not vectors:
            continue
        directory = VECTORS_DIR / vectors["dir"]
        assert directory.is_dir(), (
            f"suite {suite['id']} declares vector dir {vectors['dir']} which does not exist"
        )


def test_declared_vector_counts_match_the_tree(manifest: dict) -> None:
    """The exact-count contract the Rust and Swift loaders also enforce.

    Checked in both directions: a missing file means coverage was lost in a move, an extra file
    means a fixture no runner accounts for.
    """
    for suite in manifest["suites"]:
        vectors = suite.get("vectors")
        if not vectors or vectors.get("count") is None:
            continue
        directory = VECTORS_DIR / vectors["dir"]
        found = sorted(p.name for p in directory.glob("*.json"))
        assert len(found) == vectors["count"], (
            f"suite {suite['id']} declares {vectors['count']} vectors but {vectors['dir']} "
            f"contains {len(found)}: {found}"
        )


def test_generated_fixtures_exist(manifest: dict) -> None:
    for suite in manifest["suites"]:
        vectors = suite.get("vectors")
        if not vectors:
            continue
        for generated in vectors.get("generated", []):
            path = VECTORS_DIR / vectors["dir"] / generated
            assert path.is_file(), (
                f"suite {suite['id']} declares generated fixture {generated} which does not "
                "exist; run ./protocol/generate_proto.sh"
            )


def test_every_suite_has_a_readme(manifest: dict) -> None:
    """No suite may be silently absent from the tree, including code-driven ones."""
    readmes = {p.parent.name for p in SUITES_DIR.glob("*/README.md")}
    assert len(readmes) == EXPECTED_SUITE_COUNT, (
        f"expected a README per suite directory, found {sorted(readmes)}"
    )


# Suite 1 vectors added after the pre-split corpus, each named so it cannot hide a lost original.
STATE_MACHINE_VECTORS_ADDED_AFTER_SPLIT = (
    # PX-011-G01: server-promoted collection selection (§6.3, §7.6, §8).
    "50_collection_selection_promotion_success.json",
    "51_collection_selection_mode_none_rejected.json",
    "52_collection_selection_row_index_rejected.json",
    "53_collection_selection_disable_while_promoted_rejected.json",
    # PX-016-G01: platform-neutral semantic keyboard shortcuts (§4 inv. 13, §7.4, §22.5, §26).
    "54_shortcut_admitted_widgets_success.json",
    "55_shortcut_refused_on_unadmitted_type_rejected.json",
    "56_shortcut_refused_on_surface_create_rejected.json",
    "57_shortcut_bare_printable_key_rejected.json",
    "58_shortcut_unknown_token_rejected.json",
    "59_shortcut_duplicate_modifier_rejected.json",
    "60_shortcut_misordered_modifier_rejected.json",
    "61_shortcut_over_length_rejected.json",
    "62_shortcut_non_string_rejected.json",
    "63_shortcut_duplicate_in_surface_rejected.json",
    "64_shortcut_same_value_in_two_surfaces_success.json",
    "65_shortcut_move_into_conflicting_surface_rejected.json",
    "66_shortcut_swap_through_clear_success.json",
    # PX-016-G01 round 1: a nested Surface shares the window-owning Surface's scope.
    "67_shortcut_duplicate_across_nested_surface_rejected.json",
    # PX-016-G01 round 2: a nested holder refuses an outer duplicate; sibling nested Surfaces.
    "68_shortcut_outer_duplicate_of_nested_holder_rejected.json",
    "69_shortcut_sibling_nested_surfaces_duplicate_rejected.json",
    # PX-018-G01: hierarchical models in preorder with tree_depth/descendant_count (§8, §26).
    "70_model_tree_nested_preorder_success.json",
    "71_model_tree_insert_inside_subtree_success.json",
    "72_model_tree_delete_inside_subtree_success.json",
    "73_model_tree_reset_inside_subtree_success.json",
    "74_model_tree_sparse_cache_success.json",
    "75_model_tree_depth_at_default_limit_success.json",
    "76_model_tree_depth_over_limit_rejected.json",
    "77_model_tree_depth_over_default_limit_rejected.json",
    "78_model_tree_descendant_count_past_item_count_rejected.json",
    "79_model_tree_depth_jump_rejected.json",
    "80_model_tree_child_outside_parent_span_rejected.json",
    "81_model_tree_stale_ancestor_after_insert_rejected.json",
    "82_model_tree_index_zero_not_root_rejected.json",
    "83_model_tree_negative_depth_rejected.json",
    "84_model_tree_delete_without_ancestor_update_rejected.json",
    # PX-018-G01 round 1: a deeper item after a cached leaf, sparse reachability, shape gained
    # through MODEL_UPDATE, and descendants below the deepest level.
    "85_model_tree_deeper_item_after_leaf_rejected.json",
    "86_model_tree_unreachable_depth_across_gap_rejected.json",
    "87_model_tree_shape_gained_through_update_rejected.json",
    "88_model_tree_descendants_below_the_deepest_level_rejected.json",
    # PX-017-G01: server-hinted keep-in-view item, standard `keep_visible` property (§6.3, §8, §22.7).
    "89_keep_visible_success.json",
    "90_keep_visible_non_collection_rejected.json",
    "91_keep_visible_row_index_rejected.json",
    "92_keep_visible_model_less_collection_rejected.json",
    "93_keep_visible_clear_model_ref_while_held_rejected.json",
    # PX-017-G01 verification O3: BATCH_PROPERTY_SET relies on the node's existing model_ref.
    "94_keep_visible_batch_uses_existing_model_ref_success.json",
    # PX-070-G02: the standard Split container, `split_axis` and the 8-pane limit (§7.3, §10, §26).
    "95_split_one_pane_default_axis_success.json",
    "96_split_eight_panes_stacked_success.json",
    "97_split_ninth_pane_rejected.json",
    "98_split_move_ninth_pane_rejected.json",
    "99_split_axis_on_split_success.json",
    "100_split_axis_on_row_rejected.json",
    "101_split_axis_on_table_set_rejected.json",
    "102_split_axis_unknown_value_rejected.json",
    "103_split_axis_wrong_enum_rejected.json",
    # PX-094-G01: per-column units and sensitivity of a Table or Tree (§4 inv. 13, §8, §12.1).
    "104_column_metadata_table_and_tree_success.json",
    "105_column_metadata_separate_operations_success.json",
    "106_column_metadata_on_list_rejected.json",
    "107_column_units_unknown_token_rejected.json",
    "108_column_sensitivities_wrong_enum_rejected.json",
    "109_column_metadata_length_mismatch_on_create_rejected.json",
    "110_columns_change_alone_rejected.json",
    "111_column_metadata_cleared_then_columns_change_success.json",
    "112_column_metadata_batch_length_mismatch_rejected.json",
    # PX-094-G01 verification F1: a columns change must restate every list the node keeps.
    "113_columns_reorder_not_restated_rejected.json",
    "114_columns_reorder_restating_lists_success.json",
    "115_columns_clear_restating_one_list_rejected.json",
    # PX-016-G03: ChoiceGroup and Select choices and selection, Tabs page selection, one presented
    # Dialog per window and the dialog keys `return` and `escape` (§7.2, §7.4, §7.6, §22.4).
    "116_choice_group_and_select_items_selection_success.json",
    "117_choice_items_not_choices_rejected.json",
    "118_choice_items_duplicate_item_id_rejected.json",
    "119_choice_items_empty_title_rejected.json",
    "120_choice_selection_not_among_items_rejected.json",
    "121_choice_selection_row_index_rejected.json",
    "122_choice_items_replaced_under_selection_rejected.json",
    "123_choice_items_cleared_under_selection_rejected.json",
    "124_tabs_page_selection_success.json",
    "125_tabs_selection_not_an_item_id_rejected.json",
    "126_dialog_presented_then_dismissed_success.json",
    "127_dialog_second_presented_rejected.json",
    "128_dialog_created_while_one_is_presented_rejected.json",
    "129_dialog_clear_visibility_presents_second_rejected.json",
    "130_dialog_batch_presents_second_rejected.json",
    "131_dialog_move_into_window_with_presented_rejected.json",
    "132_dialog_key_outside_dialog_rejected.json",
    "133_dialog_key_on_toggle_rejected.json",
    "134_dialog_key_duplicate_in_dialog_rejected.json",
    "135_dialog_key_moved_out_of_dialog_rejected.json",
    "136_dialog_key_moved_into_dialog_duplicate_rejected.json",
    "137_dialog_keys_move_with_their_dialog_success.json",
    # PX-016-G02: where a Menu and a Toolbar may stand and what each holds, and the `icon` of a
    # Button or Toggle (§4 inv. 13, §7.2, §7.3, §22.4).
    "138_menu_bar_menu_with_items_and_submenu_success.json",
    "139_context_menu_on_each_collection_success.json",
    "140_menu_under_row_rejected.json",
    "141_menu_without_parent_rejected.json",
    "142_menu_under_nested_surface_rejected.json",
    "143_menu_under_button_rejected.json",
    "144_menu_item_text_rejected.json",
    "145_menu_item_moved_in_rejected.json",
    "146_second_context_menu_rejected.json",
    "147_menu_moved_under_row_rejected.json",
    "148_menu_moved_between_placements_success.json",
    "149_toolbar_with_every_item_kind_success.json",
    "150_toolbar_under_column_rejected.json",
    "151_toolbar_under_nested_surface_rejected.json",
    "152_second_toolbar_rejected.json",
    "153_toolbar_item_text_rejected.json",
    "154_toolbar_menu_rejected_by_its_own_placement.json",
    "155_toolbar_text_input_without_search_role_rejected.json",
    "156_toolbar_text_input_role_cleared_rejected.json",
    "157_toolbar_text_input_role_changed_rejected.json",
    "158_toolbar_item_moved_in_and_out_success.json",
    "159_toolbar_item_moved_in_rejected.json",
    "160_surface_with_toolbar_moved_under_a_node_rejected.json",
    "161_surface_with_menu_moved_under_a_node_rejected.json",
    "162_icon_on_button_and_toggle_success.json",
    "163_icon_on_text_rejected.json",
    "164_icon_on_select_created_rejected.json",
    "165_icon_unknown_value_rejected.json",
    "166_icon_wrong_enum_rejected.json",
    "167_icon_not_an_enum_rejected.json",
)

# Suite 3 vectors added after the split; the original suite 3 vector is one of the 49.
SEMANTIC_NOT_PAINT_VECTORS_ADDED_AFTER_SPLIT = (
    # PX-070-G02: a Split dashboard expressed with layout hints only, no divider position.
    "12_split_panes_without_geometry.json",
)


def test_the_49_original_state_machine_vectors_are_all_still_present(manifest: dict) -> None:
    """Suites 1 and 3 together must still hold every vector from the pre-split layout."""
    suite_one = next(s for s in manifest["suites"] if s["id"] == 1)
    suite_three = next(s for s in manifest["suites"] if s["id"] == 3)
    suite_one_dir = VECTORS_DIR / suite_one["vectors"]["dir"]
    for name in STATE_MACHINE_VECTORS_ADDED_AFTER_SPLIT:
        assert (suite_one_dir / name).is_file(), f"declared post-split vector {name} is missing"
    suite_three_dir = VECTORS_DIR / suite_three["vectors"]["dir"]
    for name in SEMANTIC_NOT_PAINT_VECTORS_ADDED_AFTER_SPLIT:
        assert (suite_three_dir / name).is_file(), f"declared post-split vector {name} is missing"
    total = (
        suite_one["vectors"]["count"]
        + suite_three["vectors"]["count"]
        - len(STATE_MACHINE_VECTORS_ADDED_AFTER_SPLIT)
        - len(SEMANTIC_NOT_PAINT_VECTORS_ADDED_AFTER_SPLIT)
    )
    assert total == 49, f"the core state-machine corpus is 49 vectors, manifest accounts for {total}"


# ---------------------------------------------------------------------------
# Registry-derived event matrix (§7.6)
# ---------------------------------------------------------------------------


def test_emits_matches_the_section_7_6_table(canonical_registry: dict) -> None:
    """`emits` transcribes §7.6 exactly; nothing may be added without amending the design doc.

    This is the one place the §7.6 table is restated, and it is restated against the registry
    rather than against a generated fixture. Suites 2 and 5 assert behaviour, not this table.
    """
    expected = {
        "Surface": ["VIEWPORT_CHANGED"],
        "Button": ["ACTIVATE"],
        "Toggle": ["VALUE_CHANGED"],
        "TextInput": ["TEXT_EDIT"],
        "TextArea": ["TEXT_EDIT"],
        "List": ["SELECTION_CHANGED"],
        "Table": ["SELECTION_CHANGED"],
        "Tree": ["SELECTION_CHANGED", "EXPANSION_CHANGED"],
        "Select": ["SELECTION_CHANGED"],
        "ChoiceGroup": ["SELECTION_CHANGED"],
        "Slider": ["VALUE_CHANGED"],
        "NumberInput": ["VALUE_CHANGED"],
        "Tabs": ["SELECTION_CHANGED"],
        "Split": ["VALUE_CHANGED"],
    }

    for entry in canonical_registry["node_types"]:
        declared = list(entry.get("emits", []))
        assert declared == expected.get(entry["name"], []), (
            f"node type '{entry['name']}' declares emits={declared}, which disagrees with the "
            "§7.6 Standard events table"
        )


def test_coordinate_events_are_never_emitted_by_a_node_type(canonical_registry: dict) -> None:
    coordinate = {
        event["name"]
        for event in canonical_registry["events"]
        if event.get("kind") == "coordinate"
    }
    assert coordinate, "§7.7 declares a coordinate event family"

    for entry in canonical_registry["node_types"]:
        overlap = set(entry.get("emits", [])) & coordinate
        assert not overlap, (
            f"node type '{entry['name']}' emits coordinate events {sorted(overlap)}; coordinates "
            "are reserved for subscribed custom scenes (§7.7, §32.5)"
        )


def test_the_coordinate_family_matches_the_suite_constants(canonical_registry: dict) -> None:
    """Cross-checks the constant both language suites hard-code against the registry."""
    coordinate = sorted(
        event["name"]
        for event in canonical_registry["events"]
        if event.get("kind") == "coordinate"
    )
    assert coordinate == [
        "POINTER_CANCEL",
        "POINTER_DOWN",
        "POINTER_MOVE",
        "POINTER_SCROLL",
        "POINTER_UP",
    ]
