//! Construction of the complete initial semantic tree (§7.2, §7.3, §7.4, §7.5, §8, §12.1, §14).
//!
//! # Architecture & Design Invariants
//!
//! - **Renderer support set**: every node type built here is one the AppKit renderer actually
//!   renders: the required-tier node types, the standard ChoiceGroup, Select, Tabs and Dialog
//!   (PX-016-G03; §7.2, §7.4, §7.6, §22.4), and the standard Menu and Toolbar with the `icon` of
//!   a Button or Toggle (PX-016-G02; §7.2, §7.3, §22.4). The remaining optional and deferred
//!   registry types, Slider and NumberInput, stay absent because advertising an unrenderable
//!   node would be exactly the silent degradation §4 inv. 13 forbids.
//! - **Window shell**: the Toolbar and the two menu-bar Menus are direct children of the root
//!   Surface, beside the content column; the context Menu is a child of the collections Table.
//!   Their items are ordinary Buttons, Toggles, choice controls and a search TextInput.
//! - **Section builders**: each build function owns one 100-wide id block from crate::ids
//!   and appends one column to the gallery. Adding a widget means extending one builder, adding
//!   one scene entry in crate::scenes, and one test.
//!   and appends one column to the gallery. Adding a widget means extending one builder, adding
//!   one scene entry in [`crate::scenes`], and one test.
//! - **Baseline constants**: every string, role, and value a scene later mutates is declared here
//!   as a `BASELINE_*` constant, so a scene's revert restores the exact original state rather than
//!   a re-typed approximation.

use srui_sdk::*;
use srui_semantic_tree::ModelItem;
use srui_sessiond::{Session, SessionError};

use crate::ids;
use crate::trace::TRACE_COLUMNS;

// =============================================================================
// Baseline content shared with `scenes.rs`
// =============================================================================

pub const BASELINE_HERO_TITLE: &str = "SRUI Semantic UI Gallery";
pub const BASELINE_HERO_BLURB: &str = concat!(
    "Every node type the AppKit renderer supports, driven entirely by semantic state. ",
    "The server owns the tree; the client owns the pixels. Nothing here is a bitmap of a ",
    "remote window \u{2014} the image below arrived as content-addressed bytes and was decoded ",
    "locally."
);
pub const BASELINE_HERO_CAPTION: &str =
    "Blue Marble \u{b7} NASA AS17-148-22727 \u{b7} public domain \u{b7} see assets/NOTICE.md";
pub const BASELINE_HERO_STATUS: &str =
    "Session live \u{b7} resource published \u{b7} awaiting interaction";
pub const BASELINE_IMAGE_PLACEHOLDER: &str =
    "Image resource cleared \u{2014} the client falls back to its placeholder";
pub const BASELINE_TYPO_BODY: &str =
    "Body \u{b7} the default reading role for paragraphs of prose.";
pub const BASELINE_PROGRESS_VALUE: f64 = 0.35;
pub const BASELINE_PROGRESS_DESCRIPTION: &str = "35% \u{b7} determinate";
pub const BASELINE_PRIMARY_LABEL: &str = "Primary";
pub const BASELINE_AUTOPLAY: bool = false;
pub const BASELINE_TOGGLE_CHECKBOX: bool = true;
pub const BASELINE_TOGGLE_SWITCH: bool = false;
pub const BASELINE_TOGGLE_AUTOMATIC: bool = false;
pub const BASELINE_INPUT_PLAIN: &str = "plain text";
pub const BASELINE_INPUT_SEARCH: &str = "";
pub const BASELINE_INPUT_SECURE: &str = "";
pub const BASELINE_INPUT_COMMAND: &str = "cargo clippy --all-targets";
pub const BASELINE_INPUT_INVALID: &str = "looks fine";
pub const BASELINE_TEXT_AREA: &str = concat!(
    "TextArea content is authoritative server state.\n",
    "Typing here emits validated TEXT_EDIT commits."
);
pub const BASELINE_CTRL_STATUS: &str = "No control has been activated yet";
pub const BASELINE_COLL_SELECTION: &str = "Nothing selected";

pub const BASELINE_SIZE_PREFERRED: Size = Size::new(200.0, 24.0);
pub const BASELINE_SIZE_MINIMUM: Size = Size::new(120.0, 24.0);
pub const BASELINE_SIZE_MAXIMUM: Size = Size::new(260.0, 24.0);

/// Baseline list rows: `(item id, value)`.
pub const BASELINE_LIST_ROWS: [(u64, &str); 5] = [
    (1, "Semantic tree \u{b7} authoritative on the server"),
    (2, "Transactions \u{b7} atomic, revision-ordered"),
    (3, "Models \u{b7} windowed, stable item identity"),
    (4, "Resources \u{b7} content-addressed, chunked"),
    (5, "Events \u{b7} deduplicated, revision-stamped"),
];

/// Baseline table rows: `(item id, [subsystem, spec section, status])`.
pub const BASELINE_TABLE_ROWS: [(u64, [&str; 3]); 4] = [
    (101, ["Framing", "\u{a7}26", "16 MiB max frame"]),
    (102, ["Journal", "\u{a7}18.1", "1024 transactions"]),
    (103, ["Dedupe", "\u{a7}18.2", "bounded per client"]),
    (104, ["Resources", "\u{a7}14", "16 KiB chunks"]),
];

pub const TABLE_COLUMNS: [&str; 3] = ["Subsystem", "Spec", "Status"];

/// The tree is presentation-only today: the renderer builds an `NSOutlineView` from a flat inline
/// `items` list, and no `EXPANSION_CHANGED` event is emitted back. Labelled honestly in the UI.
pub const BASELINE_TREE_ITEMS: [&str; 6] = [
    "protocol/",
    "    srui.proto",
    "    registry.yaml",
    "server-rust/",
    "    semantic-tree/",
    "    sessiond/",
];

/// Choices of the two-choice `ChoiceGroup`: `(item id, title)`.
pub const MODE_CHOICES: [(u64, &str); 2] = [(1, "Live"), (2, "History")];
/// Choices of the long `ChoiceGroup`: `(item id, title)`. The item id is the interval in
/// milliseconds; it is an identity, never a position.
pub const REFRESH_CHOICES: [(u64, &str); 7] = [
    (250, "250 milliseconds"),
    (500, "500 milliseconds"),
    (1_000, "1 second"),
    (2_000, "2 seconds"),
    (5_000, "5 seconds"),
    (10_000, "10 seconds"),
    (30_000, "30 seconds"),
];
/// Choices of the `Select`: `(item id, title)`.
pub const VIEW_CHOICES: [(u64, &str); 3] =
    [(1, "Default"), (2, "Busy processes"), (3, "My processes")];

pub const BASELINE_MODE: ItemId = ItemId::new(1);
pub const BASELINE_REFRESH: ItemId = ItemId::new(1_000);
pub const BASELINE_VIEW: ItemId = ItemId::new(1);
pub const BASELINE_TABS_PAGE: NodeId = ids::TABS_PAGE_PROCESSES;
pub const BASELINE_DIALOG_INPUT: &str = "My view";
pub const BASELINE_CHOICE_STATUS: &str = "No choice, page or dialog action yet";

/// Titles of the three [`ids::TABS_PAGES`], in tab order.
pub const TABS_PAGE_TITLES: [&str; 3] = ["Processes", "Disks", "Network"];

pub const PROCESS_COLUMNS: [&str; 3] = ["Process", "PID", "CPU"];
/// Sample rows of the table on the Processes page: `(item id, [process, pid, cpu])`.
pub const BASELINE_PROCESS_ROWS: [(u64, [&str; 3]); 4] = [
    (201, ["srui-sessiond", "412", "1.8%"]),
    (202, ["ui-gallery", "977", "0.6%"]),
    (203, ["sshd", "1203", "0.1%"]),
    (204, ["RendererDemoApp", "1518", "3.2%"]),
];

/// Titles of the toolbar's Pause button and the View menu's Pause command, live and paused. The
/// command swaps them in place, with the button's icon.
pub const TOOL_PAUSE_LABEL: &str = "Pause";
pub const TOOL_RESUME_LABEL: &str = "Resume";
pub const MENU_PAUSE_LABEL: &str = "Pause Updates";
pub const MENU_RESUME_LABEL: &str = "Resume Updates";

/// Shortcuts of the window shell. Each is unique within the window, so a command offered by
/// both a menu and the toolbar carries its shortcut on the menu item only (§7.7). None is a
/// combination macOS reserves.
pub const SHORTCUT_PAUSE: &str = "primary+alt+p";
pub const SHORTCUT_REFRESH: &str = "primary+r";
pub const SHORTCUT_TAG: &str = "primary+shift+t";
pub const SHORTCUT_FILTER: &str = "primary+alt+f";

/// Titles of the three one-of-many check items of the Update Interval submenu, in menu order,
/// parallel to [`ids::MENU_INTERVAL_ITEMS`].
pub const INTERVAL_TITLES: [&str; 3] = ["1 second", "2 seconds", "5 seconds"];
/// Index into [`INTERVAL_TITLES`] of the interval checked at baseline.
pub const BASELINE_INTERVAL: usize = 1;

/// The toolbar's mode `ChoiceGroup` offers [`MODE_CHOICES`] and its `Select` offers
/// [`VIEW_CHOICES`]; the View menu's Live and History check items stand for the same two modes.
pub const BASELINE_TOOL_MODE: ItemId = ItemId::new(1);
pub const BASELINE_TOOL_VIEW: ItemId = ItemId::new(1);
pub const BASELINE_SHOW_GRAPHS: bool = true;
pub const BASELINE_SHOW_INSPECTOR: bool = false;
pub const BASELINE_TOOL_FILTER: &str = "";
pub const BASELINE_ICON_TOGGLE: bool = false;
pub const BASELINE_SHELL_STATUS: &str = "No toolbar, menu or icon action yet";

/// One sample per value of the registry's `Icon` enum, in registry order, with the registry
/// name that labels its button. `tests/gallery_test.rs` checks it against the registry tables,
/// so a value added to the enum without a sample here fails the build.
pub const ICON_SAMPLES: [(Icon, &str); 13] = [
    (Icon::Pause, "pause"),
    (Icon::Resume, "resume"),
    (Icon::Refresh, "refresh"),
    (Icon::Tag, "tag"),
    (Icon::Stop, "stop"),
    (Icon::TopPane, "top_pane"),
    (Icon::TrailingSidebar, "trailing_sidebar"),
    (Icon::Info, "info"),
    (Icon::Filter, "filter"),
    (Icon::Previous, "previous"),
    (Icon::Next, "next"),
    (Icon::DisclosureOpen, "disclosure_open"),
    (Icon::DisclosureClosed, "disclosure_closed"),
];
/// Icon and label of the one `Toggle` the Icons section shows.
pub const ICON_TOGGLE_ICON: Icon = Icon::Filter;
pub const ICON_TOGGLE_LABEL: &str = "filter toggle";

/// Every node type this gallery instantiates: the AppKit `ControlFactory` support set, except the
/// SHOULD-tier `Split` (PX-070-G02), which the renderer builds but this gallery does not show.
pub fn supported_node_types() -> Vec<TypeRef> {
    vec![
        Surface::NODE_TYPE,
        Scroll::NODE_TYPE,
        Column::NODE_TYPE,
        Row::NODE_TYPE,
        Grid::NODE_TYPE,
        Spacer::NODE_TYPE,
        Separator::NODE_TYPE,
        Text::NODE_TYPE,
        RichText::NODE_TYPE,
        Image::NODE_TYPE,
        Button::NODE_TYPE,
        Toggle::NODE_TYPE,
        TextInput::NODE_TYPE,
        TextArea::NODE_TYPE,
        Progress::NODE_TYPE,
        List::NODE_TYPE,
        Table::NODE_TYPE,
        Tree::NODE_TYPE,
        ChoiceGroup::NODE_TYPE,
        Select::NODE_TYPE,
        Tabs::NODE_TYPE,
        Dialog::NODE_TYPE,
        Menu::NODE_TYPE,
        Toolbar::NODE_TYPE,
    ]
}

/// Registry node types the AppKit renderer cannot build yet, which the gallery must never create.
pub fn unsupported_node_type_names() -> Vec<&'static str> {
    vec!["Slider", "NumberInput"]
}
// =============================================================================

/// Creates every model, seeds its items, and builds the whole node tree in one transaction (§12.1).
///
/// Returns the operations the transaction committed so the caller can seed the protocol inspector
/// and the traffic statistics with the real initial graph rather than an estimate.
pub fn build_initial_ui(
    session: &Session,
    image: Option<ResourceHash>,
    scene_label: String,
) -> Result<Vec<Operation>, SessionError> {
    session.transaction(move |ui| {
        build_models(ui)?;
        build_frame(ui, &scene_label)?;
        build_hero(ui, image)?;
        build_typography(ui)?;
        build_controls(ui)?;
        build_layout(ui)?;
        build_collections(ui)?;
        build_choices(ui)?;
        build_shell(ui)?;
        build_icons(ui)?;
        build_inspector(ui, &scene_label)?;
        build_connection(ui)?;
        Ok(ui.operations().to_vec())
    })
}

// =============================================================================
// Models (§8)
// =============================================================================

fn build_models(ui: &mut UiTransaction) -> Result<(), StoreError> {
    ui.apply_op(&Operation::create_model(
        ids::LIST_MODEL,
        List::NODE_TYPE,
        0,
    ))?;
    ui.apply_op(&Operation::model_insert(
        ids::LIST_MODEL,
        0,
        BASELINE_LIST_ROWS
            .iter()
            .map(|(id, text)| {
                ModelItem::new(ItemId::new(*id), Value::String((*text).to_string()), [])
            })
            .collect::<Vec<_>>(),
    ))?;

    ui.apply_op(&Operation::create_model(
        ids::TABLE_MODEL,
        Table::NODE_TYPE,
        0,
    ))?;
    ui.apply_op(&Operation::model_insert(
        ids::TABLE_MODEL,
        0,
        BASELINE_TABLE_ROWS
            .iter()
            .map(|(id, cells)| ModelItem::new(ItemId::new(*id), table_row(cells), []))
            .collect::<Vec<_>>(),
    ))?;

    ui.apply_op(&Operation::create_model(
        ids::TRACE_MODEL,
        Table::NODE_TYPE,
        0,
    ))?;

    ui.apply_op(&Operation::create_model(
        ids::TABS_PROCESS_MODEL,
        Table::NODE_TYPE,
        0,
    ))?;
    ui.apply_op(&Operation::model_insert(
        ids::TABS_PROCESS_MODEL,
        0,
        BASELINE_PROCESS_ROWS
            .iter()
            .map(|(id, cells)| ModelItem::new(ItemId::new(*id), table_row(cells), []))
            .collect::<Vec<_>>(),
    ))?;
    Ok(())
}

/// Builds one table row value. A multi-column row is a `Value::List` of cell strings (§8).
pub fn table_row(cells: &[&str; 3]) -> Value {
    Value::List(
        cells
            .iter()
            .map(|cell| Value::String((*cell).to_string()))
            .collect(),
    )
}

// =============================================================================
// Frame and scene toolbar
// =============================================================================

fn build_frame(ui: &mut UiTransaction, scene_label: &str) -> Result<(), StoreError> {
    Surface::builder(ids::SURFACE)
        .label("SRUI UI Gallery")
        .accessible_description("Showcase of every semantic node type the renderer supports")
        .create(ui)?;

    Column::builder(ids::ROOT_COLUMN)
        .parent(ids::SURFACE)
        .spacing_role(SpacingRole::Normal)
        .padding_role(PaddingRole::Normal)
        .grow(1.0)
        .create(ui)?;

    Row::builder(ids::TOOLBAR)
        .parent(ids::ROOT_COLUMN)
        .spacing_role(SpacingRole::Tight)
        .accessible_description("Scene navigation")
        .create(ui)?;

    Button::builder(ids::BTN_PREV)
        .parent(ids::TOOLBAR)
        .label("\u{2039} Previous Scene")
        .role(ActionRole::Normal)
        .action_key(ids::ACTION_PREV_SCENE)
        .create(ui)?;

    Button::builder(ids::BTN_NEXT)
        .parent(ids::TOOLBAR)
        .label("Next Scene \u{203a}")
        .role(ActionRole::Primary)
        .action_key(ids::ACTION_NEXT_SCENE)
        .create(ui)?;

    Button::builder(ids::BTN_RESET)
        .parent(ids::TOOLBAR)
        .label("Reset")
        .role(ActionRole::Quiet)
        .action_key(ids::ACTION_RESET)
        .create(ui)?;

    Toggle::switch(ids::TOGGLE_AUTOPLAY)
        .parent(ids::TOOLBAR)
        .label("Auto Play")
        .value(BASELINE_AUTOPLAY)
        .action_key(ids::ACTION_AUTOPLAY)
        .accessible_description("Advance to the next scene every few seconds")
        .create(ui)?;

    Spacer::builder(ids::TOOLBAR_SPACER)
        .parent(ids::TOOLBAR)
        .grow(1.0)
        .create(ui)?;

    Text::builder(ids::SCENE_LABEL)
        .parent(ids::TOOLBAR)
        .text(scene_label)
        .role(TextRole::Status)
        .create(ui)?;

    // The renderer opens its window at a fixed default and then grows it to fit intrinsic
    // content. Without a size hint, the widest caption in the gallery would stretch the window
    // into a single very wide strip. `preferred_size` is advisory (§7.4): the client applies it
    // at `defaultHigh` priority and the user can still resize freely.
    Scroll::builder(ids::ROOT_SCROLL)
        .parent(ids::ROOT_COLUMN)
        .grow(1.0)
        .preferred_size(Size::new(940.0, 680.0))
        .accessible_description("Gallery sections")
        .create(ui)?;

    Column::builder(ids::GALLERY_COLUMN)
        .parent(ids::ROOT_SCROLL)
        .spacing_role(SpacingRole::Relaxed)
        .padding_role(PaddingRole::Normal)
        .grow(1.0)
        .maximum_size(Size::new(900.0, 20_000.0))
        .create(ui)?;

    Ok(())
}

/// Opens a gallery section: a column with a heading and a rule under it.
fn open_section(
    ui: &mut UiTransaction,
    column: NodeId,
    heading: NodeId,
    separator: NodeId,
    title: &str,
) -> Result<(), StoreError> {
    Column::builder(column)
        .parent(ids::GALLERY_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .padding_role(PaddingRole::Normal)
        .create(ui)?;
    Text::builder(heading)
        .parent(column)
        .text(title)
        .role(TextRole::Heading)
        .create(ui)?;
    Separator::builder(separator).parent(column).create(ui)?;
    Ok(())
}

// =============================================================================
// Hero — image resource, title, rich description, status (§14)
// =============================================================================

fn build_hero(ui: &mut UiTransaction, image: Option<ResourceHash>) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::HERO_COLUMN,
        ids::HERO_HEADING,
        ids::HERO_SEPARATOR,
        "Hero \u{b7} Image resource",
    )?;

    Row::builder(ids::HERO_ROW)
        .parent(ids::HERO_COLUMN)
        .spacing_role(SpacingRole::Relaxed)
        .vertical_alignment(VerticalAlignment::Top)
        .create(ui)?;

    let mut builder = Image::builder(ids::HERO_IMAGE)
        .parent(ids::HERO_ROW)
        .label("Blue Marble")
        .accessible_description(
            "Photograph of Earth taken by the Apollo 17 crew, delivered as a chunked SRUI resource",
        )
        // Set explicitly, not left to the client default: the image scene toggles this property,
        // so the baseline must declare the value its revert restores.
        .visibility(Visibility::Visible)
        .preferred_size(Size::new(240.0, 240.0));
    if let Some(hash) = image {
        builder = builder.resource(hash);
    }
    builder.create(ui)?;

    // Collapsed until the image scene clears the resource; kept in the graph so the fallback is a
    // scalar visibility flip rather than a structural rebuild (§23).
    Text::builder(ids::HERO_IMAGE_PLACEHOLDER)
        .parent(ids::HERO_ROW)
        .text(BASELINE_IMAGE_PLACEHOLDER)
        .role(TextRole::Warning)
        .visibility(Visibility::Collapsed)
        .create(ui)?;

    Column::builder(ids::HERO_TEXT_COLUMN)
        .parent(ids::HERO_ROW)
        .spacing_role(SpacingRole::Tight)
        .grow(1.0)
        .create(ui)?;

    Text::builder(ids::HERO_TITLE)
        .parent(ids::HERO_TEXT_COLUMN)
        .text(BASELINE_HERO_TITLE)
        .role(TextRole::Title)
        .create(ui)?;

    RichText::builder(ids::HERO_BLURB)
        .parent(ids::HERO_TEXT_COLUMN)
        .text(BASELINE_HERO_BLURB)
        .role(TextRole::Body)
        .read_only(true)
        .create(ui)?;

    Text::builder(ids::HERO_CAPTION)
        .parent(ids::HERO_TEXT_COLUMN)
        .text(BASELINE_HERO_CAPTION)
        .role(TextRole::Caption)
        .create(ui)?;

    Text::builder(ids::HERO_STATUS)
        .parent(ids::HERO_TEXT_COLUMN)
        .text(BASELINE_HERO_STATUS)
        .role(TextRole::Status)
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Typography — all eight standard text roles (§7.5)
// =============================================================================

fn build_typography(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::TYPO_COLUMN,
        ids::TYPO_HEADING,
        ids::TYPO_SEPARATOR,
        "Typography \u{b7} Standard text roles",
    )?;

    let samples: [(NodeId, TextRole, &str); 8] = [
        (
            ids::TYPO_TITLE,
            TextRole::Title,
            "Title \u{b7} the largest role",
        ),
        (
            ids::TYPO_SUBHEADING,
            TextRole::Heading,
            "Heading \u{b7} section headers",
        ),
        (ids::TYPO_BODY, TextRole::Body, BASELINE_TYPO_BODY),
        (
            ids::TYPO_CAPTION,
            TextRole::Caption,
            "Caption \u{b7} secondary annotation",
        ),
        (
            ids::TYPO_CODE,
            TextRole::Code,
            "Code \u{b7} cargo test --manifest-path examples/ui-gallery/Cargo.toml",
        ),
        (
            ids::TYPO_STATUS,
            TextRole::Status,
            "Status \u{b7} ambient state, not an alert",
        ),
        (
            ids::TYPO_WARNING,
            TextRole::Warning,
            "Warning \u{b7} recoverable, needs attention",
        ),
        (
            ids::TYPO_ERROR,
            TextRole::Error,
            "Error \u{b7} the operation did not happen",
        ),
    ];

    for (node, role, text) in samples {
        // Every role node declares `visibility` explicitly: the state scene collapses one of them,
        // and a revert can only restore a value the baseline actually set.
        Text::builder(node)
            .parent(ids::TYPO_COLUMN)
            .text(text)
            .role(role)
            .visibility(Visibility::Visible)
            .create(ui)?;
    }

    RichText::builder(ids::TYPO_RICH)
        .parent(ids::TYPO_COLUMN)
        .text(concat!(
            "RichText is a selectable, structured text surface (\u{a7}9). It is distinct from Text: ",
            "Text is a label the client may lay out freely, RichText carries selectable content."
        ))
        .role(TextRole::Body)
        .read_only(true)
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Controls — buttons, toggles, inputs, progress (§7.2, §7.4, §7.5)
// =============================================================================

fn build_controls(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::CTRL_COLUMN,
        ids::CTRL_HEADING,
        ids::CTRL_SEPARATOR,
        "Controls · Buttons, toggles, inputs, progress",
    )?;

    Row::builder(ids::CTRL_BUTTON_ROW)
        .parent(ids::CTRL_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .accessible_description("One button per standard action role")
        .create(ui)?;

    let buttons: [(NodeId, ActionRole, &str, &str); 4] = [
        (
            ids::BTN_NORMAL,
            ActionRole::Normal,
            "Normal",
            ids::ACTION_BUTTON_NORMAL,
        ),
        (
            ids::BTN_PRIMARY,
            ActionRole::Primary,
            BASELINE_PRIMARY_LABEL,
            ids::ACTION_BUTTON_PRIMARY,
        ),
        (
            ids::BTN_DESTRUCTIVE,
            ActionRole::Destructive,
            "Destructive",
            ids::ACTION_BUTTON_DESTRUCTIVE,
        ),
        (
            ids::BTN_QUIET,
            ActionRole::Quiet,
            "Quiet",
            ids::ACTION_BUTTON_QUIET,
        ),
    ];
    for (node, role, label, action_key) in buttons {
        Button::builder(node)
            .parent(ids::CTRL_BUTTON_ROW)
            .label(label)
            .role(role)
            .action_key(action_key)
            .enabled(true)
            .create(ui)?;
    }

    Row::builder(ids::CTRL_TOGGLE_ROW)
        .parent(ids::CTRL_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .accessible_description("One Toggle per presentation hint")
        .create(ui)?;

    Toggle::checkbox(ids::TOGGLE_CHECKBOX)
        .parent(ids::CTRL_TOGGLE_ROW)
        .label("Checkbox hint")
        .value(BASELINE_TOGGLE_CHECKBOX)
        .action_key(ids::ACTION_TOGGLE_CHECKBOX)
        .create(ui)?;
    Toggle::switch(ids::TOGGLE_SWITCH)
        .parent(ids::CTRL_TOGGLE_ROW)
        .label("Switch hint")
        .value(BASELINE_TOGGLE_SWITCH)
        .action_key(ids::ACTION_TOGGLE_SWITCH)
        .visibility(Visibility::Visible)
        .create(ui)?;
    Toggle::automatic(ids::TOGGLE_AUTOMATIC)
        .parent(ids::CTRL_TOGGLE_ROW)
        .label("Automatic hint")
        .value(BASELINE_TOGGLE_AUTOMATIC)
        .action_key(ids::ACTION_TOGGLE_AUTOMATIC)
        .create(ui)?;

    Grid::builder(ids::CTRL_INPUT_GRID)
        .parent(ids::CTRL_COLUMN)
        .columns([Value::String("Input".into()), Value::String("Input".into())])
        .spacing_role(SpacingRole::Normal)
        .accessible_description("Text inputs across roles, states, and validation")
        .create(ui)?;

    let inputs: [(NodeId, InputRole, &str, &str); 4] = [
        (
            ids::INPUT_PLAIN,
            InputRole::Plain,
            BASELINE_INPUT_PLAIN,
            "Plain",
        ),
        (
            ids::INPUT_SEARCH,
            InputRole::Search,
            BASELINE_INPUT_SEARCH,
            "Search",
        ),
        (
            ids::INPUT_SECURE,
            InputRole::Secure,
            BASELINE_INPUT_SECURE,
            "Secure",
        ),
        (
            ids::INPUT_COMMAND,
            InputRole::Command,
            BASELINE_INPUT_COMMAND,
            "Command",
        ),
    ];
    for (node, role, value, label) in inputs {
        TextInput::builder(node)
            .parent(ids::CTRL_INPUT_GRID)
            .label(label)
            .role(role)
            .value(value)
            .placeholder(format!("{label} input"))
            .read_only(false)
            .validation_state(ValidationState::Valid)
            .create(ui)?;
    }

    TextInput::builder(ids::INPUT_READ_ONLY)
        .parent(ids::CTRL_INPUT_GRID)
        .label("Read-only")
        .role(InputRole::Plain)
        .value("server-owned value")
        .read_only(true)
        .validation_state(ValidationState::Valid)
        .create(ui)?;
    TextInput::builder(ids::INPUT_INVALID)
        .parent(ids::CTRL_INPUT_GRID)
        .label("Validated")
        .role(InputRole::Plain)
        .value(BASELINE_INPUT_INVALID)
        .read_only(false)
        .validation_state(ValidationState::Valid)
        .value_description("Validation state is server-authoritative")
        .create(ui)?;

    TextArea::builder(ids::TEXT_AREA)
        .parent(ids::CTRL_COLUMN)
        .label("Notes")
        .value(BASELINE_TEXT_AREA)
        .placeholder("Multi-line notes")
        .read_only(false)
        .validation_state(ValidationState::Valid)
        .create(ui)?;

    Text::builder(ids::TEXT_AREA_NOTE)
        .parent(ids::CTRL_COLUMN)
        .text(concat!(
            "Text edits are authoritative: native editor commits emit TEXT_EDIT, Session validates ",
            "and deduplicates them, and the accepted string is committed to this node's value."
        ))
        .role(TextRole::Caption)
        .create(ui)?;

    Row::builder(ids::CTRL_PROGRESS_ROW)
        .parent(ids::CTRL_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .create(ui)?;

    Progress::builder(ids::PROGRESS_DETERMINATE)
        .parent(ids::CTRL_PROGRESS_ROW)
        .label("Determinate")
        .value(BASELINE_PROGRESS_VALUE)
        .value_description(BASELINE_PROGRESS_DESCRIPTION)
        .grow(1.0)
        .create(ui)?;

    Progress::builder(ids::PROGRESS_BUSY)
        .parent(ids::CTRL_PROGRESS_ROW)
        .label("Busy flag")
        .value(0.0)
        .value_description("idle")
        .busy(false)
        .grow(1.0)
        .create(ui)?;

    Text::builder(ids::CTRL_STATUS)
        .parent(ids::CTRL_COLUMN)
        .text(BASELINE_CTRL_STATUS)
        .role(TextRole::Status)
        .accessible_description("Outcome of the last control activation")
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Layout — rows, columns, grids, spacing, padding, alignment, sizing (§7.4)
// =============================================================================

fn build_layout(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::LAYOUT_COLUMN,
        ids::LAYOUT_HEADING,
        ids::LAYOUT_SEPARATOR,
        "Layout \u{b7} Spacing, padding, alignment, sizing",
    )?;

    Row::builder(ids::LAYOUT_ROW)
        .parent(ids::LAYOUT_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .accessible_description("Row with a growing spacer between the second and third item")
        .create(ui)?;
    Text::builder(ids::LAYOUT_ROW_A)
        .parent(ids::LAYOUT_ROW)
        .text("leading")
        .role(TextRole::Body)
        .create(ui)?;
    Text::builder(ids::LAYOUT_ROW_B)
        .parent(ids::LAYOUT_ROW)
        .text("next")
        .role(TextRole::Body)
        .create(ui)?;
    Spacer::builder(ids::LAYOUT_SPACER)
        .parent(ids::LAYOUT_ROW)
        .grow(1.0)
        .create(ui)?;
    Text::builder(ids::LAYOUT_ROW_C)
        .parent(ids::LAYOUT_ROW)
        .text("trailing")
        .role(TextRole::Body)
        .create(ui)?;

    Grid::builder(ids::LAYOUT_GRID)
        .parent(ids::LAYOUT_COLUMN)
        .columns([
            Value::String("A".into()),
            Value::String("B".into()),
            Value::String("C".into()),
        ])
        .spacing_role(SpacingRole::Tight)
        .accessible_description("Three-column grid of six cells")
        .create(ui)?;
    for (index, cell) in ids::LAYOUT_GRID_CELLS.iter().enumerate() {
        Text::builder(*cell)
            .parent(ids::LAYOUT_GRID)
            .text(format!("cell {}", index + 1))
            .role(TextRole::Caption)
            .create(ui)?;
    }

    Row::builder(ids::LAYOUT_NESTED_ROW)
        .parent(ids::LAYOUT_COLUMN)
        .spacing_role(SpacingRole::Relaxed)
        .accessible_description("Two nested columns divided by a separator")
        .create(ui)?;
    Column::builder(ids::LAYOUT_NESTED_LEFT)
        .parent(ids::LAYOUT_NESTED_ROW)
        .spacing_role(SpacingRole::Tight)
        .grow(1.0)
        .create(ui)?;
    Text::builder(ids::LAYOUT_NESTED_LEFT_A)
        .parent(ids::LAYOUT_NESTED_LEFT)
        .text("nested column \u{b7} first")
        .role(TextRole::Body)
        .create(ui)?;
    Text::builder(ids::LAYOUT_NESTED_LEFT_B)
        .parent(ids::LAYOUT_NESTED_LEFT)
        .text("nested column \u{b7} second")
        .role(TextRole::Body)
        .create(ui)?;
    Separator::builder(ids::LAYOUT_NESTED_SEPARATOR)
        .parent(ids::LAYOUT_NESTED_ROW)
        .create(ui)?;
    Column::builder(ids::LAYOUT_NESTED_RIGHT)
        .parent(ids::LAYOUT_NESTED_ROW)
        .spacing_role(SpacingRole::Tight)
        .grow(1.0)
        .create(ui)?;
    Text::builder(ids::LAYOUT_NESTED_RIGHT_A)
        .parent(ids::LAYOUT_NESTED_RIGHT)
        .text("sibling column \u{b7} first")
        .role(TextRole::Body)
        .create(ui)?;
    Text::builder(ids::LAYOUT_NESTED_RIGHT_B)
        .parent(ids::LAYOUT_NESTED_RIGHT)
        .text("sibling column \u{b7} second")
        .role(TextRole::Body)
        .create(ui)?;

    Row::builder(ids::LAYOUT_SIZE_ROW)
        .parent(ids::LAYOUT_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .accessible_description("Preferred, minimum, and maximum size hints")
        .create(ui)?;
    Text::builder(ids::LAYOUT_SIZE_PREFERRED)
        .parent(ids::LAYOUT_SIZE_ROW)
        .text("preferred_size")
        .role(TextRole::Caption)
        .preferred_size(BASELINE_SIZE_PREFERRED)
        .create(ui)?;
    Text::builder(ids::LAYOUT_SIZE_MINIMUM)
        .parent(ids::LAYOUT_SIZE_ROW)
        .text("minimum_size")
        .role(TextRole::Caption)
        .minimum_size(BASELINE_SIZE_MINIMUM)
        .create(ui)?;
    Text::builder(ids::LAYOUT_SIZE_MAXIMUM)
        .parent(ids::LAYOUT_SIZE_ROW)
        .text("maximum_size")
        .role(TextRole::Caption)
        .maximum_size(BASELINE_SIZE_MAXIMUM)
        .create(ui)?;

    Row::builder(ids::LAYOUT_ALIGN_ROW)
        .parent(ids::LAYOUT_COLUMN)
        .spacing_role(SpacingRole::Normal)
        .accessible_description("Horizontal alignment values")
        .create(ui)?;
    Text::builder(ids::LAYOUT_ALIGN_LEADING)
        .parent(ids::LAYOUT_ALIGN_ROW)
        .text("leading")
        .role(TextRole::Caption)
        .horizontal_alignment(HorizontalAlignment::Leading)
        .create(ui)?;
    Text::builder(ids::LAYOUT_ALIGN_CENTER)
        .parent(ids::LAYOUT_ALIGN_ROW)
        .text("center")
        .role(TextRole::Caption)
        .horizontal_alignment(HorizontalAlignment::Center)
        .create(ui)?;
    Text::builder(ids::LAYOUT_ALIGN_TRAILING)
        .parent(ids::LAYOUT_ALIGN_ROW)
        .text("trailing")
        .role(TextRole::Caption)
        .horizontal_alignment(HorizontalAlignment::Trailing)
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Collections — model-backed list and table, presentation-only tree (§8)
// =============================================================================

fn build_collections(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::COLL_COLUMN,
        ids::COLL_HEADING,
        ids::COLL_SEPARATOR,
        "Collections \u{b7} List, Table, Tree",
    )?;

    List::builder(ids::LIST)
        .parent(ids::COLL_COLUMN)
        .model_ref(ids::LIST_MODEL)
        .selection_mode(SelectionMode::Single)
        .label("Protocol concepts")
        .accessible_description("Model-backed list with stable item identity")
        .create(ui)?;
    Text::builder(ids::LIST_CAPTION)
        .parent(ids::COLL_COLUMN)
        .text("List \u{b7} model-backed, single selection, SELECTION_CHANGED reaches the server")
        .role(TextRole::Caption)
        .create(ui)?;

    Table::builder(ids::TABLE)
        .parent(ids::COLL_COLUMN)
        .model_ref(ids::TABLE_MODEL)
        .columns(
            TABLE_COLUMNS
                .iter()
                .map(|title| Value::String((*title).to_string())),
        )
        .selection_mode(SelectionMode::Single)
        .label("Subsystem limits")
        .accessible_description("Model-backed table; each row value is a list of cell strings")
        .create(ui)?;
    Text::builder(ids::TABLE_CAPTION)
        .parent(ids::COLL_COLUMN)
        .text("Table \u{b7} model-backed, three columns, single selection")
        .role(TextRole::Caption)
        .create(ui)?;

    // The renderer builds the outline from an inline `items` list of strings, not from a model:
    // there is no hierarchical model type yet. Set through the generic property escape hatch
    // because `TreeBuilder` intentionally exposes only `model_ref`.
    Tree::builder(ids::TREE)
        .parent(ids::COLL_COLUMN)
        .label("Repository layout")
        .accessible_description("Presentation-only outline built from a flat item list")
        .property(
            ITEMS,
            Value::List(
                BASELINE_TREE_ITEMS
                    .iter()
                    .map(|item| Value::String((*item).to_string()))
                    .collect(),
            ),
        )
        .create(ui)?;
    Text::builder(ids::TREE_NOTE)
        .parent(ids::COLL_COLUMN)
        .text(concat!(
            "Honest limitation: the tree is presentation-only. Hierarchical model data and ",
            "EXPANSION_CHANGED are not wired yet, so expanding a row changes nothing on the ",
            "server and no selection is reported."
        ))
        .role(TextRole::Caption)
        .create(ui)?;

    Text::builder(ids::COLL_SELECTION)
        .parent(ids::COLL_COLUMN)
        .text(BASELINE_COLL_SELECTION)
        .role(TextRole::Status)
        .accessible_description(
            "Most recent SELECTION_CHANGED resolved against authoritative state",
        )
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Choices and dialogs — ChoiceGroup, Select, Tabs, Dialog (§7.2, §7.4, §7.6, §22.4; PX-016-G03)
// =============================================================================

/// Builds a choice list from `(item id, title)` pairs.
pub fn choices(entries: &[(u64, &str)]) -> Vec<Choice> {
    entries
        .iter()
        .map(|(id, title)| Choice::new(ItemId::new(*id), *title))
        .collect()
}

fn build_choices(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::CHOICE_COLUMN,
        ids::CHOICE_HEADING,
        ids::CHOICE_SEPARATOR,
        "Choices and dialogs \u{b7} ChoiceGroup, Select, Tabs, Dialog",
    )?;

    // Each selection is set explicitly: it is authoritative state the user changes and Reset
    // restores.
    ChoiceGroup::builder(ids::CHOICE_MODE)
        .parent(ids::CHOICE_COLUMN)
        .label("Mode")
        .accessible_description("Two mutually exclusive choices")
        .choices(choices(&MODE_CHOICES))
        .selected(BASELINE_MODE)
        .create(ui)?;
    ChoiceGroup::builder(ids::CHOICE_REFRESH)
        .parent(ids::CHOICE_COLUMN)
        .label("Refresh interval")
        .accessible_description("Seven mutually exclusive choices with longer titles")
        .choices(choices(&REFRESH_CHOICES))
        .selected(BASELINE_REFRESH)
        .create(ui)?;
    Select::builder(ids::SELECT_VIEW)
        .parent(ids::CHOICE_COLUMN)
        .label("Saved view")
        .accessible_description("One choice from a pop-up set")
        .choices(choices(&VIEW_CHOICES))
        .selected(BASELINE_VIEW)
        .create(ui)?;

    Tabs::builder(ids::TABS)
        .parent(ids::CHOICE_COLUMN)
        .label("Resources")
        .accessible_description("Three pages; each child is one page, titled by its own label")
        .create(ui)?;
    for (page, title) in ids::TABS_PAGES.into_iter().zip(TABS_PAGE_TITLES) {
        // `ColumnBuilder` has no typed `label`: a Column is titled only as a Tabs page.
        Column::builder(page)
            .parent(ids::TABS)
            .property(LABEL, title)
            .spacing_role(SpacingRole::Tight)
            .padding_role(PaddingRole::Normal)
            .create(ui)?;
    }
    // The pages exist now, so the selection can name one of them.
    Tabs::new(ids::TABS).select_page(ui, BASELINE_TABS_PAGE)?;

    Table::builder(ids::TABS_PROCESS_TABLE)
        .parent(ids::TABS_PAGE_PROCESSES)
        .model_ref(ids::TABS_PROCESS_MODEL)
        .columns(
            PROCESS_COLUMNS
                .iter()
                .map(|title| Value::String((*title).to_string())),
        )
        .selection_mode(SelectionMode::Single)
        .label("Sample processes")
        .accessible_description("Model-backed table inside a Tabs page, single selection")
        .create(ui)?;
    Text::builder(ids::TABS_PROCESS_CAPTION)
        .parent(ids::TABS_PAGE_PROCESSES)
        .text("Sample rows \u{b7} selecting one reports SELECTION_CHANGED to the server")
        .role(TextRole::Caption)
        .create(ui)?;

    Text::builder(ids::TABS_DISKS_TEXT)
        .parent(ids::TABS_PAGE_DISKS)
        .text("Disks page \u{b7} its own subtree under the Tabs")
        .role(TextRole::Body)
        .create(ui)?;
    Text::builder(ids::TABS_DISKS_CAPTION)
        .parent(ids::TABS_PAGE_DISKS)
        .text("Switching pages commits the Tabs value; no node is created or deleted")
        .role(TextRole::Caption)
        .create(ui)?;

    Text::builder(ids::TABS_NETWORK_TEXT)
        .parent(ids::TABS_PAGE_NETWORK)
        .text("Network page \u{b7} the selection names this page by its NodeId")
        .role(TextRole::Body)
        .create(ui)?;
    Text::builder(ids::TABS_NETWORK_CAPTION)
        .parent(ids::TABS_PAGE_NETWORK)
        .text("SELECTION_CHANGED carries that id in the same ItemId form the choice controls use")
        .role(TextRole::Caption)
        .create(ui)?;

    Button::builder(ids::BTN_OPEN_DIALOG)
        .parent(ids::CHOICE_COLUMN)
        .label("Open dialog\u{2026}")
        .role(ActionRole::Normal)
        .action_key(ids::ACTION_DIALOG_OPEN)
        .create(ui)?;

    Text::builder(ids::CHOICE_STATUS)
        .parent(ids::CHOICE_COLUMN)
        .text(BASELINE_CHOICE_STATUS)
        .role(TextRole::Status)
        .accessible_description("Most recent choice, page or dialog action the server committed")
        .create(ui)?;

    // In the tree from the start and collapsed: presenting and dismissing it are scalar
    // visibility commits, never a CREATE_NODE or DELETE_NODE that would remount the window (§23).
    Dialog::builder(ids::DIALOG)
        .parent(ids::CHOICE_COLUMN)
        .label("Save view")
        .accessible_description("Sheet with a text field, a cancel button and a default button")
        .presented(false)
        .create(ui)?;
    Text::builder(ids::DIALOG_TEXT)
        .parent(ids::DIALOG)
        .text("Name this view. Return saves it; Escape cancels.")
        .role(TextRole::Body)
        .create(ui)?;
    TextInput::builder(ids::DIALOG_INPUT)
        .parent(ids::DIALOG)
        .label("View name")
        .role(InputRole::Plain)
        .value(BASELINE_DIALOG_INPUT)
        .placeholder("View name")
        .read_only(false)
        .validation_state(ValidationState::Valid)
        .create(ui)?;
    Row::builder(ids::DIALOG_BUTTON_ROW)
        .parent(ids::DIALOG)
        .spacing_role(SpacingRole::Normal)
        .accessible_description("Dialog actions")
        .create(ui)?;
    Button::builder(ids::DIALOG_CANCEL)
        .parent(ids::DIALOG_BUTTON_ROW)
        .label("Cancel")
        .role(ActionRole::Normal)
        .shortcut(Dialog::CANCEL_SHORTCUT)
        .action_key(ids::ACTION_DIALOG_CANCEL)
        .create(ui)?;
    Button::builder(ids::DIALOG_SAVE)
        .parent(ids::DIALOG_BUTTON_ROW)
        .label("Save")
        .role(ActionRole::Primary)
        .shortcut(Dialog::DEFAULT_SHORTCUT)
        .action_key(ids::ACTION_DIALOG_SAVE)
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Window shell — Toolbar, menu-bar Menus, context Menu (§7.2, §7.3, §7.6, §22.4; PX-016-G02)
// =============================================================================

/// Builds the window's `Toolbar` and menu-bar `Menu`s under the root `Surface`, the context
/// `Menu` of the collections `Table`, and the status line that names the last shell event.
///
/// Every property a handler later changes is set explicitly, so Reset restores exactly this.
fn build_shell(ui: &mut UiTransaction) -> Result<(), StoreError> {
    build_window_toolbar(ui)?;
    build_view_menu(ui)?;
    build_process_menu(ui)?;
    build_context_menu(ui)?;

    // Above the scroll view, under the scene row: in view whatever section is scrolled to.
    Text::builder(ids::SHELL_STATUS)
        .parent(ids::ROOT_COLUMN)
        .child_index(1)
        .text(BASELINE_SHELL_STATUS)
        .role(TextRole::Status)
        .accessible_description(
            "Most recent toolbar, menu, context-menu or icon event the server committed",
        )
        .create(ui)?;
    Ok(())
}

fn build_window_toolbar(ui: &mut UiTransaction) -> Result<(), StoreError> {
    let toolbar = ids::WINDOW_TOOLBAR;
    Toolbar::builder(toolbar)
        .parent(ids::SURFACE)
        .label("Gallery toolbar")
        .accessible_description("One item of every kind a Toolbar admits")
        .create(ui)?;

    // A Button or Toggle with an icon draws the icon in place of its title; the label stays its
    // tooltip and accessible name. The commands also offered by a menu carry no shortcut here:
    // the menu item holds it.
    Button::builder(ids::TOOL_PAUSE)
        .parent(toolbar)
        .label(TOOL_PAUSE_LABEL)
        .icon(Icon::Pause)
        .action_key(ids::ACTION_SHELL_PAUSE)
        .create(ui)?;
    Button::builder(ids::TOOL_REFRESH)
        .parent(toolbar)
        .label("Refresh")
        .icon(Icon::Refresh)
        .enabled(true)
        .action_key(ids::ACTION_SHELL_REFRESH)
        .create(ui)?;
    ChoiceGroup::builder(ids::TOOL_MODE)
        .parent(toolbar)
        .label("Mode")
        .accessible_description("Live or History; in step with the View menu")
        .choices(choices(&MODE_CHOICES))
        .selected(BASELINE_TOOL_MODE)
        .create(ui)?;
    Spacer::builder(ids::TOOL_SPACER)
        .parent(toolbar)
        .create(ui)?;
    Button::builder(ids::TOOL_TAG)
        .parent(toolbar)
        .label("Tag")
        .icon(Icon::Tag)
        .action_key(ids::ACTION_SHELL_TAG)
        .create(ui)?;
    Button::builder(ids::TOOL_TERMINATE)
        .parent(toolbar)
        .label("Terminate\u{2026}")
        .icon(Icon::Stop)
        .action_key(ids::ACTION_SHELL_TERMINATE)
        .create(ui)?;
    Select::builder(ids::TOOL_VIEW)
        .parent(toolbar)
        .label("Saved view")
        .accessible_description("One of three saved views")
        .choices(choices(&VIEW_CHOICES))
        .selected(BASELINE_TOOL_VIEW)
        .create(ui)?;
    Toggle::builder(ids::TOOL_GRAPHS)
        .parent(toolbar)
        .label("Graphs")
        .icon(Icon::TopPane)
        .value(BASELINE_SHOW_GRAPHS)
        .create(ui)?;
    Toggle::builder(ids::TOOL_INSPECTOR)
        .parent(toolbar)
        .label("Inspector")
        .icon(Icon::TrailingSidebar)
        .value(BASELINE_SHOW_INSPECTOR)
        .create(ui)?;
    // A TextInput is a toolbar item only with the search role.
    TextInput::builder(ids::TOOL_FILTER)
        .parent(toolbar)
        .label("Filter")
        .role(InputRole::Search)
        .value(BASELINE_TOOL_FILTER)
        .placeholder("Filter")
        .read_only(false)
        .validation_state(ValidationState::Valid)
        .shortcut(SHORTCUT_FILTER)
        .create(ui)?;
    Ok(())
}

fn build_view_menu(ui: &mut UiTransaction) -> Result<(), StoreError> {
    let menu = ids::MENU_VIEW;
    Menu::builder(menu)
        .parent(ids::SURFACE)
        .label("View")
        .create(ui)?;

    // Commands: a Button is a command item.
    Button::builder(ids::MENU_VIEW_PAUSE)
        .parent(menu)
        .label(MENU_PAUSE_LABEL)
        .shortcut(SHORTCUT_PAUSE)
        .action_key(ids::ACTION_SHELL_PAUSE)
        .create(ui)?;
    Button::builder(ids::MENU_VIEW_REFRESH)
        .parent(menu)
        .label("Refresh Now")
        .shortcut(SHORTCUT_REFRESH)
        .enabled(true)
        .action_key(ids::ACTION_SHELL_REFRESH)
        .create(ui)?;
    Separator::builder(ids::MENU_VIEW_SEPARATOR_MODE)
        .parent(menu)
        .create(ui)?;

    // One of many: a Toggle is a check item, and the server keeps exactly one of these checked.
    for ((item, title), node) in MODE_CHOICES.into_iter().zip(ids::MENU_VIEW_MODE_ITEMS) {
        Toggle::builder(node)
            .parent(menu)
            .label(title)
            .value(ItemId::new(item) == BASELINE_TOOL_MODE)
            .create(ui)?;
    }
    Separator::builder(ids::MENU_VIEW_SEPARATOR_PANES)
        .parent(menu)
        .create(ui)?;

    // Independent check items.
    Toggle::builder(ids::MENU_VIEW_GRAPHS)
        .parent(menu)
        .label("Show Graphs")
        .value(BASELINE_SHOW_GRAPHS)
        .create(ui)?;
    Toggle::builder(ids::MENU_VIEW_INSPECTOR)
        .parent(menu)
        .label("Show Inspector")
        .value(BASELINE_SHOW_INSPECTOR)
        .create(ui)?;
    Separator::builder(ids::MENU_VIEW_SEPARATOR_INTERVAL)
        .parent(menu)
        .create(ui)?;

    // A Menu under a Menu is a submenu.
    Menu::builder(ids::MENU_INTERVAL)
        .parent(menu)
        .label("Update Interval")
        .create(ui)?;
    for (index, (node, title)) in ids::MENU_INTERVAL_ITEMS
        .into_iter()
        .zip(INTERVAL_TITLES)
        .enumerate()
    {
        Toggle::builder(node)
            .parent(ids::MENU_INTERVAL)
            .label(title)
            .value(index == BASELINE_INTERVAL)
            .create(ui)?;
    }
    Ok(())
}

fn build_process_menu(ui: &mut UiTransaction) -> Result<(), StoreError> {
    Menu::builder(ids::MENU_PROCESS)
        .parent(ids::SURFACE)
        .label("Process")
        .create(ui)?;
    // Disabled until the collections Table reports a selected row; the handler of that
    // SELECTION_CHANGED enables it in place.
    Button::builder(ids::MENU_PROCESS_TAG)
        .parent(ids::MENU_PROCESS)
        .label("Tag Selected")
        .shortcut(SHORTCUT_TAG)
        .enabled(false)
        .accessible_description("Enabled while a row of the Subsystem limits table is selected")
        .action_key(ids::ACTION_SHELL_TAG)
        .create(ui)?;
    Button::builder(ids::MENU_PROCESS_TERMINATE)
        .parent(ids::MENU_PROCESS)
        .label("Terminate\u{2026}")
        .action_key(ids::ACTION_SHELL_TERMINATE)
        .create(ui)?;
    Ok(())
}

/// A `Menu` under a `Table` is that table's context menu.
fn build_context_menu(ui: &mut UiTransaction) -> Result<(), StoreError> {
    let menu = ids::CONTEXT_MENU;
    Menu::builder(menu)
        .parent(ids::TABLE)
        .label("Row actions")
        .accessible_description("Context menu of the Subsystem limits table")
        .create(ui)?;
    Button::builder(ids::CONTEXT_TAG)
        .parent(menu)
        .label("Tag")
        .action_key(ids::ACTION_SHELL_TAG)
        .create(ui)?;
    Button::builder(ids::CONTEXT_INFO)
        .parent(menu)
        .label("Show Info")
        .action_key(ids::ACTION_SHELL_INFO)
        .create(ui)?;
    Separator::builder(ids::CONTEXT_SEPARATOR)
        .parent(menu)
        .create(ui)?;
    Button::builder(ids::CONTEXT_TERMINATE)
        .parent(menu)
        .label("Terminate\u{2026}")
        .action_key(ids::ACTION_SHELL_TERMINATE)
        .create(ui)?;
    Ok(())
}

// =============================================================================
// Icons — the icon of a Button or Toggle in content (§7.2, §7.4, §22.4; PX-016-G02)
// =============================================================================

fn build_icons(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::ICON_COLUMN,
        ids::ICON_HEADING,
        ids::ICON_SEPARATOR,
        "Icons \u{b7} The icon of a Button or Toggle",
    )?;

    Row::builder(ids::ICON_ROW)
        .parent(ids::ICON_COLUMN)
        .spacing_role(SpacingRole::Tight)
        .accessible_description("One button per value of the Icon enum, then a toggle")
        .create(ui)?;
    for (node, (icon, name)) in ids::ICON_BUTTONS.into_iter().zip(ICON_SAMPLES) {
        Button::builder(node)
            .parent(ids::ICON_ROW)
            .label(name)
            .icon(icon)
            .create(ui)?;
    }
    Toggle::builder(ids::ICON_TOGGLE)
        .parent(ids::ICON_ROW)
        .label(ICON_TOGGLE_LABEL)
        .icon(ICON_TOGGLE_ICON)
        .value(BASELINE_ICON_TOGGLE)
        .create(ui)?;

    let names: Vec<&str> = ICON_SAMPLES.iter().map(|(_, name)| *name).collect();
    Text::builder(ids::ICON_CAPTION)
        .parent(ids::ICON_COLUMN)
        .text(format!(
            "{} \u{2014} one Button per value of the Icon enum, in this order, then a Toggle \
             with the filter icon. An icon is drawn in place of the title; the label stays the \
             tooltip and accessible name.",
            names.join(" \u{b7} ")
        ))
        .role(TextRole::Caption)
        .create(ui)?;
    Ok(())
}

// =============================================================================
// Protocol inspector (§7.6, §12.1, §13)
// =============================================================================

fn build_inspector(ui: &mut UiTransaction, scene_label: &str) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::INSPECT_COLUMN,
        ids::INSPECT_HEADING,
        ids::INSPECT_SEPARATOR,
        "Protocol inspector \u{b7} Semantic traffic, both directions",
    )?;

    Table::builder(ids::TRACE_TABLE)
        .parent(ids::INSPECT_COLUMN)
        .model_ref(ids::TRACE_MODEL)
        .columns(
            TRACE_COLUMNS
                .iter()
                .map(|title| Value::String((*title).to_string())),
        )
        .selection_mode(SelectionMode::None)
        .label("Semantic traffic")
        .accessible_description("Newest first: client events and the operations they produced")
        .grow(1.0)
        .create(ui)?;

    Text::builder(ids::TRACE_NOTE)
        .parent(ids::INSPECT_COLUMN)
        .text(concat!(
            "S\u{2192}C rows are operations this server committed; C\u{2192}S rows are events that ",
            "reached a handler. Each batch is appended inside the very transaction it describes, ",
            "so a row and its change arrive at the same revision. Framing, the handshake, ",
            "EVENT_ACK, and RESOURCE_* chunk frames are produced below the Session API and are ",
            "not visible to an application \u{2014} they are deliberately absent rather than faked."
        ))
        .role(TextRole::Caption)
        .create(ui)?;

    Text::builder(ids::INSPECT_LAST_EVENT)
        .parent(ids::INSPECT_COLUMN)
        .text("Last event: none")
        .role(TextRole::Code)
        .create(ui)?;
    Text::builder(ids::INSPECT_REVISION)
        .parent(ids::INSPECT_COLUMN)
        .text("Revision: 1")
        .role(TextRole::Status)
        .create(ui)?;
    Text::builder(ids::INSPECT_SCENE)
        .parent(ids::INSPECT_COLUMN)
        .text(scene_label)
        .role(TextRole::Status)
        .create(ui)?;

    Ok(())
}

// =============================================================================
// Connection statistics (§18.1, §19, §20.2, §26)
// =============================================================================

fn build_connection(ui: &mut UiTransaction) -> Result<(), StoreError> {
    open_section(
        ui,
        ids::CONN_COLUMN,
        ids::CONN_HEADING,
        ids::CONN_SEPARATOR,
        "Connection \u{b7} Throughput and server-side latency",
    )?;

    for node in [
        ids::CONN_CLIENTS,
        ids::CONN_REVISION,
        ids::CONN_QUEUE,
        ids::CONN_RETAINED,
        ids::CONN_THROUGHPUT,
        ids::CONN_RESOURCE,
        ids::CONN_LATENCY,
        ids::CONN_LAG,
    ] {
        Text::builder(node)
            .parent(ids::CONN_COLUMN)
            .text("collecting\u{2026}")
            .role(TextRole::Code)
            .create(ui)?;
    }

    Text::builder(ids::CONN_HIST_HEADING)
        .parent(ids::CONN_COLUMN)
        .text("Framed transaction size distribution")
        .role(TextRole::Caption)
        .create(ui)?;

    Column::builder(ids::CONN_HIST_COLUMN)
        .parent(ids::CONN_COLUMN)
        .spacing_role(SpacingRole::Tight)
        .create(ui)?;
    for (index, node) in ids::CONN_HIST_BARS.iter().enumerate() {
        Progress::builder(*node)
            .parent(ids::CONN_HIST_COLUMN)
            .label(crate::stats::SIZE_BUCKETS[index].0)
            .value(0.0)
            .value_description(format!("{} \u{b7} 0", crate::stats::SIZE_BUCKETS[index].0))
            .grow(1.0)
            .create(ui)?;
    }

    Text::builder(ids::CONN_NOTE)
        .parent(ids::CONN_COLUMN)
        .text(concat!(
            "Measured above the Session API. Throughput re-encodes each committed operation list ",
            "into the exact SruiMessage frame the connection writes, before SSH encryption. ",
            "Latency is server-side handling time only \u{2014} the server never sees the client's ",
            "clock, so this is not a round-trip measurement."
        ))
        .role(TextRole::Caption)
        .create(ui)?;

    Ok(())
}
