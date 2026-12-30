//! Handlers of the window shell and the Icons section: the `Toolbar`, the menu-bar `Menu`s, the
//! `Table`'s context `Menu`, and the icon `Button`s and `Toggle` in content
//! (§4 inv. 13, §7.2, §7.3, §7.6, §7.7, §22.4, §23; PX-016-G02).
//!
//! # Architecture & Design Invariants
//!
//! - **Items are ordinary nodes**: a command is a `Button` (`ACTIVATE`), a check item or a
//!   toolbar toggle is a `Toggle` (`VALUE_CHANGED`), the toolbar's `ChoiceGroup` and `Select`
//!   report `SELECTION_CHANGED` and its search field `TEXT_EDIT`. Nothing here is specific to
//!   where the item stands; a handler is bound to a `(NodeId, TypeRef)` pair like every other.
//! - **One command, one state**: a command offered by the toolbar and by a menu runs the same
//!   code and reads the same authoritative state, which is the graph itself. No shell state is
//!   kept beside it, so the two can never disagree and a refused commit rolls both back.
//! - **One-of-many is the server's rule**: a check item reports only its own `VALUE_CHANGED`.
//!   The server answers by committing every member of the group, checked or not, so exactly one
//!   stays checked, whatever value the client reported.
//! - **In place (§23)**: every reaction is `SET_PROPERTY` on nodes that already exist. A title,
//!   an icon, a check mark and an enabled state change without creating or deleting a node.
//! - **One status line per event**: each accepted event writes [`ids::SHELL_STATUS`] once,
//!   naming where the item stands, the item, its new value, and the client's event sequence, so
//!   two identical actions in a row still read as two.

use std::sync::{Arc, Weak};
use std::time::Instant;

use srui_protocol::{Event as WireEvent, Transaction as WireTransaction};
use srui_sdk::*;
use srui_sessiond::SessionError;

use crate::{
    decode_bool, decode_semantic_event, event_trigger, handler_target_unavailable, ids, ui,
    GalleryApp, GalleryState,
};

/// Where a shell item stands. Its title opens the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Toolbar,
    ViewMenu,
    ProcessMenu,
    ContextMenu,
    Icons,
}

impl Place {
    fn title(self) -> &'static str {
        match self {
            Self::Toolbar => "Toolbar",
            Self::ViewMenu => "View menu",
            Self::ProcessMenu => "Process menu",
            Self::ContextMenu => "Context menu",
            Self::Icons => "Icons",
        }
    }
}

/// What a shell `Button` does when activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    /// Pauses or resumes updates: swaps the titles and the toolbar icon, and disables Refresh
    /// while paused.
    Pause,
    Refresh,
    /// Acts on the row selected in the collections `Table`.
    Tag,
    Info,
    Terminate,
    /// An icon sample in content: reported, nothing else.
    Sample,
}

impl Command {
    fn detail(self) -> &'static str {
        match self {
            Self::Pause => "pause or resume",
            Self::Refresh => "refresh",
            Self::Tag => "tag",
            Self::Info => "show info",
            Self::Terminate => "terminate",
            Self::Sample => "icon sample",
        }
    }
}

/// What a shell `Toggle` stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    /// One of the one-of-many mode items: the choice of [`ui::MODE_CHOICES`] it stands for.
    Mode(ItemId),
    /// An independent pane switch, offered by the toolbar and by the View menu.
    Pane(Pane),
    /// One of the one-of-many Update Interval items: its index in [`ui::INTERVAL_TITLES`].
    Interval(usize),
    /// The icon `Toggle` in content: its own value, nothing else.
    Sample,
}

/// A pane the toolbar and the View menu both show or hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    Graphs,
    Inspector,
}

impl Pane {
    const ALL: [Self; 2] = [Self::Graphs, Self::Inspector];

    /// The toolbar `Toggle` and the View menu check item, which hold the same value.
    fn nodes(self) -> [NodeId; 2] {
        match self {
            Self::Graphs => [ids::TOOL_GRAPHS, ids::MENU_VIEW_GRAPHS],
            Self::Inspector => [ids::TOOL_INSPECTOR, ids::MENU_VIEW_INSPECTOR],
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Graphs => "Graphs",
            Self::Inspector => "Inspector",
        }
    }

    fn baseline(self) -> bool {
        match self {
            Self::Graphs => ui::BASELINE_SHOW_GRAPHS,
            Self::Inspector => ui::BASELINE_SHOW_INSPECTOR,
        }
    }
}

/// Which choice control of the toolbar reported a selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolChoice {
    Mode,
    View,
}

impl ToolChoice {
    fn node(self) -> NodeId {
        match self {
            Self::Mode => ids::TOOL_MODE,
            Self::View => ids::TOOL_VIEW,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Mode => "Mode",
            Self::View => "Saved view",
        }
    }

    /// Commits `item` as the control's selection, with everything that follows it; the store
    /// refuses an item the control does not offer.
    fn select(self, ui: &mut UiTransaction, item: ItemId) -> Result<(), StoreError> {
        match self {
            Self::Mode => set_mode(ui, item),
            Self::View => Select::new(ids::TOOL_VIEW)
                .set_selected(ui, item)
                .map(|_| ()),
        }
    }

    /// The choice the control holds as selected in `store`.
    fn selected(self, store: &SemanticStore) -> Option<Choice> {
        match self {
            Self::Mode => ChoiceGroup::new(ids::TOOL_MODE).selected_choice(store),
            Self::View => Select::new(ids::TOOL_VIEW).selected_choice(store),
        }
    }
}

// =============================================================================
// Authoritative shell state: read from, and written to, the graph
// =============================================================================

/// Whether updates are paused: the toolbar button then offers Resume.
fn is_paused(store: &SemanticStore) -> bool {
    Button::get_icon(store, ids::TOOL_PAUSE) == Some(Icon::Resume)
}

/// Pauses or resumes: the toolbar button's title and icon, the menu command's title, and the
/// enabled state of both Refresh items, all in the caller's one transaction.
fn set_paused(ui: &mut UiTransaction, paused: bool) -> Result<(), StoreError> {
    let (label, icon, menu_label) = if paused {
        (ui::TOOL_RESUME_LABEL, Icon::Resume, ui::MENU_RESUME_LABEL)
    } else {
        (ui::TOOL_PAUSE_LABEL, Icon::Pause, ui::MENU_PAUSE_LABEL)
    };
    Button::set_label_for(ui, ids::TOOL_PAUSE, label)?;
    Button::set_icon_for(ui, ids::TOOL_PAUSE, icon)?;
    Button::set_label_for(ui, ids::MENU_VIEW_PAUSE, menu_label)?;
    for refresh in [ids::TOOL_REFRESH, ids::MENU_VIEW_REFRESH] {
        Button::set_enabled_for(ui, refresh, !paused)?;
    }
    Ok(())
}

/// Selects `item` in the toolbar's mode control and checks exactly the matching View menu item.
/// Every member is committed, so the client's menu returns to the authoritative group state.
fn set_mode(ui: &mut UiTransaction, item: ItemId) -> Result<(), StoreError> {
    ChoiceGroup::new(ids::TOOL_MODE).set_selected(ui, item)?;
    for ((choice, _), node) in ui::MODE_CHOICES.into_iter().zip(ids::MENU_VIEW_MODE_ITEMS) {
        Toggle::set_value_for(ui, node, ItemId::new(choice) == item)?;
    }
    Ok(())
}

/// Shows or hides `pane` on the toolbar toggle and the View menu check item together.
fn set_pane(ui: &mut UiTransaction, pane: Pane, shown: bool) -> Result<(), StoreError> {
    for node in pane.nodes() {
        Toggle::set_value_for(ui, node, shown)?;
    }
    Ok(())
}

/// Checks exactly the Update Interval item at `index`.
fn set_interval(ui: &mut UiTransaction, index: usize) -> Result<(), StoreError> {
    for (position, node) in ids::MENU_INTERVAL_ITEMS.into_iter().enumerate() {
        Toggle::set_value_for(ui, node, position == index)?;
    }
    Ok(())
}

/// Enables the Process menu's Tag Selected command exactly while the collections `Table` has a
/// recorded selection. Writes only when the state changes.
pub(crate) fn sync_selection_commands(
    ui: &mut UiTransaction,
    state: &GalleryState,
) -> Result<(), StoreError> {
    let enabled = state.table_selection.is_some();
    if Button::get_enabled(ui, ids::MENU_PROCESS_TAG) != Some(enabled) {
        Button::set_enabled_for(ui, ids::MENU_PROCESS_TAG, enabled)?;
    }
    Ok(())
}

/// Restores every shell and icon value a handler may have changed. The caller has already
/// reset `state`, and restores the filter text with the other editors.
pub(crate) fn restore_baseline(
    ui: &mut UiTransaction,
    state: &GalleryState,
) -> Result<(), StoreError> {
    set_paused(ui, false)?;
    set_mode(ui, ui::BASELINE_TOOL_MODE)?;
    Select::new(ids::TOOL_VIEW).set_selected(ui, ui::BASELINE_TOOL_VIEW)?;
    for pane in Pane::ALL {
        set_pane(ui, pane, pane.baseline())?;
    }
    set_interval(ui, ui::BASELINE_INTERVAL)?;
    sync_selection_commands(ui, state)?;
    Toggle::set_value_for(ui, ids::ICON_TOGGLE, ui::BASELINE_ICON_TOGGLE)?;
    Text::set_text_for(ui, ids::SHELL_STATUS, ui::BASELINE_SHELL_STATUS)?;
    Ok(())
}

/// Writes the one status line of an accepted shell event.
fn set_status(
    ui: &mut UiTransaction,
    place: Place,
    what: &str,
    event_seq: u64,
) -> Result<(), StoreError> {
    Text::set_text_for(
        ui,
        ids::SHELL_STATUS,
        format!("{} \u{b7} {what} \u{b7} event {event_seq}", place.title()),
    )
    .map(|_| ())
}

/// The row a row command acts on: the collections `Table`'s recorded selection.
fn selected_row(state: &GalleryState) -> String {
    match state.table_selection {
        Some(item) => format!("table item {}", item.get()),
        None => "no table row selected".to_string(),
    }
}

// =============================================================================
// Event handlers (§7.6, §7.7, §29)
// =============================================================================

impl GalleryApp {
    pub(crate) fn register_shell_handlers(self: &Arc<Self>) {
        let commands = [
            (ids::TOOL_PAUSE, Place::Toolbar, Command::Pause),
            (ids::MENU_VIEW_PAUSE, Place::ViewMenu, Command::Pause),
            (ids::TOOL_REFRESH, Place::Toolbar, Command::Refresh),
            (ids::MENU_VIEW_REFRESH, Place::ViewMenu, Command::Refresh),
            (ids::TOOL_TAG, Place::Toolbar, Command::Tag),
            (ids::MENU_PROCESS_TAG, Place::ProcessMenu, Command::Tag),
            (ids::CONTEXT_TAG, Place::ContextMenu, Command::Tag),
            (ids::CONTEXT_INFO, Place::ContextMenu, Command::Info),
            (ids::TOOL_TERMINATE, Place::Toolbar, Command::Terminate),
            (
                ids::MENU_PROCESS_TERMINATE,
                Place::ProcessMenu,
                Command::Terminate,
            ),
            (
                ids::CONTEXT_TERMINATE,
                Place::ContextMenu,
                Command::Terminate,
            ),
        ];
        let samples = ids::ICON_BUTTONS.map(|node| (node, Place::Icons, Command::Sample));
        for (node, place, command) in commands.into_iter().chain(samples) {
            let target: Weak<Self> = Arc::downgrade(self);
            self.session.on_result(node, ACTIVATE, move |_, event| {
                let app = target.upgrade().ok_or_else(handler_target_unavailable)?;
                app.on_shell_command(node, place, command, event)
            });
        }

        let modes = ui::MODE_CHOICES
            .into_iter()
            .zip(ids::MENU_VIEW_MODE_ITEMS)
            .map(|((item, _), node)| (node, Place::ViewMenu, Check::Mode(ItemId::new(item))));
        let intervals = ids::MENU_INTERVAL_ITEMS
            .into_iter()
            .enumerate()
            .map(|(index, node)| (node, Place::ViewMenu, Check::Interval(index)));
        let panes = Pane::ALL.into_iter().flat_map(|pane| {
            let [tool, menu] = pane.nodes();
            [
                (tool, Place::Toolbar, Check::Pane(pane)),
                (menu, Place::ViewMenu, Check::Pane(pane)),
            ]
        });
        let sample = [(ids::ICON_TOGGLE, Place::Icons, Check::Sample)];
        for (node, place, check) in modes.chain(intervals).chain(panes).chain(sample) {
            let target: Weak<Self> = Arc::downgrade(self);
            self.session
                .on_result(node, VALUE_CHANGED, move |_, event| {
                    let app = target.upgrade().ok_or_else(handler_target_unavailable)?;
                    app.on_shell_check(node, place, check, event)
                });
        }

        for control in [ToolChoice::Mode, ToolChoice::View] {
            let target: Weak<Self> = Arc::downgrade(self);
            self.session
                .on_result(control.node(), SELECTION_CHANGED, move |_, event| {
                    let app = target.upgrade().ok_or_else(handler_target_unavailable)?;
                    app.on_tool_choice(control, event)
                });
        }

        let filter: Weak<Self> = Arc::downgrade(self);
        self.session.on_result_with_transaction(
            ids::TOOL_FILTER,
            TEXT_EDIT,
            move |_, event, committed| {
                let app = filter.upgrade().ok_or_else(handler_target_unavailable)?;
                let committed = committed.ok_or_else(|| {
                    SessionError::InvalidConfiguration(
                        "accepted gallery TEXT_EDIT did not carry its transaction".to_string(),
                    )
                })?;
                app.on_tool_filter_edit(event, committed)
            },
        );
    }

    /// Runs the command of a toolbar `Button`, a menu command or an icon sample.
    fn on_shell_command(
        &self,
        node: NodeId,
        place: Place,
        command: Command,
        event: &WireEvent,
    ) -> Result<(), SessionError> {
        let started = Instant::now();
        let seq = event.event_seq;
        let trigger = event_trigger(event, format!("{} command", command.detail()));
        self.commit(trigger, Vec::new(), Some(started), move |ui, state| {
            // The item is named by the title it had when it was activated.
            let label = Button::get_label(ui, node).unwrap_or_default().to_string();
            let outcome = match command {
                Command::Pause => {
                    let paused = !is_paused(ui);
                    set_paused(ui, paused)?;
                    let outcome = if paused {
                        "updates paused"
                    } else {
                        "updates resumed"
                    };
                    Some(outcome.to_string())
                }
                Command::Tag | Command::Info | Command::Terminate => Some(selected_row(state)),
                Command::Refresh | Command::Sample => None,
            };
            let what = match outcome {
                Some(outcome) => format!("{label} activated \u{b7} {outcome}"),
                None => format!("{label} activated"),
            };
            set_status(ui, place, &what, seq)
        })
        .map(|_| ())
    }

    /// Commits the value a toolbar `Toggle` or a menu check item reported, with every node that
    /// holds the same state or belongs to the same one-of-many group.
    fn on_shell_check(
        &self,
        node: NodeId,
        place: Place,
        check: Check,
        event: &WireEvent,
    ) -> Result<(), SessionError> {
        let started = Instant::now();
        let seq = event.event_seq;
        let value = decode_bool(event).ok_or_else(|| {
            SessionError::InvalidInput(format!(
                "VALUE_CHANGED on node {} requires a bool value",
                node.get()
            ))
        })?;
        let trigger = event_trigger(event, format!("value = {value}"));
        self.commit(trigger, Vec::new(), Some(started), move |ui, _| {
            let what = match check {
                // Choosing a check item of a one-of-many group selects it, checked or not when
                // the user chose it: the group never ends up with none or with two.
                Check::Mode(item) => {
                    set_mode(ui, item)?;
                    let title = ToolChoice::Mode
                        .selected(ui)
                        .map(|choice| choice.title)
                        .unwrap_or_default();
                    format!("Mode \u{2192} {title}")
                }
                Check::Interval(index) => {
                    set_interval(ui, index)?;
                    format!("Update Interval \u{2192} {}", ui::INTERVAL_TITLES[index])
                }
                Check::Pane(pane) => {
                    set_pane(ui, pane, value)?;
                    let state = if value { "shown" } else { "hidden" };
                    format!("{} \u{2192} {state}", pane.title())
                }
                Check::Sample => {
                    // The server is authoritative: it echoes the value back (§7.7).
                    Toggle::set_value_for(ui, node, value)?;
                    let label = Toggle::get_label(ui, node).unwrap_or_default();
                    let state = if value { "on" } else { "off" };
                    format!("{label} \u{2192} {state}")
                }
            };
            set_status(ui, place, &what, seq)
        })
        .map(|_| ())
    }

    /// Commits the choice the user made on the toolbar's `ChoiceGroup` or `Select`.
    fn on_tool_choice(&self, control: ToolChoice, event: &WireEvent) -> Result<(), SessionError> {
        let started = Instant::now();
        let seq = event.event_seq;
        let (semantic, requested) = decode_semantic_event(event)
            .and_then(|semantic| {
                let requested = ChoiceSelection::from_event(&semantic)?;
                Some((semantic, requested))
            })
            .ok_or_else(|| {
                SessionError::InvalidInput(format!(
                    "SELECTION_CHANGED on the toolbar {} control requires an item id value",
                    control.title()
                ))
            })?;
        let trigger = event_trigger(event, format!("choice item {}", requested.item.get()));

        self.commit(trigger, Vec::new(), Some(started), move |ui, _| {
            // Only the item id is trusted, and only if the control still offers that choice
            // (§7.7, §27).
            let what = match ChoiceSelection::read(ui, &semantic) {
                Ok(selection) => {
                    control.select(ui, selection.item)?;
                    let title = control
                        .selected(ui)
                        .map(|choice| choice.title)
                        .unwrap_or_default();
                    format!("{} \u{2192} {title}", control.title())
                }
                Err(_) => {
                    // Echo the authoritative selection so the client's control returns to it.
                    if let Some(current) = control.selected(ui) {
                        control.select(ui, current.item_id)?;
                    }
                    format!(
                        "{} choice refused \u{b7} item {} is not one of its choices",
                        control.title(),
                        requested.item.get()
                    )
                }
            };
            set_status(ui, Place::Toolbar, &what, seq)
        })
        .map(|_| ())
    }

    /// Reports the text Session committed for the toolbar's search field.
    fn on_tool_filter_edit(
        &self,
        event: &WireEvent,
        committed: &WireTransaction,
    ) -> Result<(), SessionError> {
        let seq = event.event_seq;
        self.instrument_text_edit(event, committed, move |ui, _| {
            let what = match TextInput::get_value(ui, ids::TOOL_FILTER) {
                Some(text) if !text.is_empty() => {
                    format!("Filter \u{2192} \u{201c}{text}\u{201d}")
                }
                _ => "Filter \u{2192} cleared".to_string(),
            };
            set_status(ui, Place::Toolbar, &what, seq)
        })
    }
}
