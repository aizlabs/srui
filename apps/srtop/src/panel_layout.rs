//! The dashboard's panel layout and its controls (PX-073-G03; dashboard.md
//! §4; D1 §§6.2–6.3, 7.4, 10, 12.1).
//!
//! A [`PanelLayout`] is the saved semantic choice for the four host panels:
//! their order, which are shown, each panel's presentation and the devices
//! whose own series an expanded Disk or Network panel shows, named by their
//! series key (`disk:major:minor[:diskseq]`, `net:if<index>[:<instance>]`,
//! metrics-profile.md §5.6), never by a name alone. It holds no geometry,
//! divider position, colour or theme: those are the client's (§22.5).
//!
//! Every user control ([`PanelAction`], and since PX-073-G16 a device
//! table's selection) and every saved-view apply turns the layout the
//! server holds into another one and hands it to one path,
//! `Dashboard::set_layout`, which commits the difference as one
//! transaction of `MOVE_NODE`s, visibility, label and enablement sets and
//! series added or removed: never a node created or deleted after the
//! shell (§6.2). A control whose action would change nothing is published
//! disabled, so event validation refuses it (§7.4, the PX-070 rule).

use crate::dashboard::{Panel, Presentation, MAX_EXPANDED_DEVICES};

/// The most bytes of one device series key.
pub const MAX_SERIES_KEY_BYTES: usize = 64;

/// The panels whose devices can show their own series, and their index in
/// [`PanelLayout`]'s device lists.
pub const fn device_slot(panel: Panel) -> Option<usize> {
    match panel {
        Panel::Disk => Some(0),
        Panel::Network => Some(1),
        Panel::Cpu | Panel::Memory => None,
    }
}

/// Whether `key` is a series key a device of `panel` is published under:
/// `disk:<major>:<minor>` with an optional `:<diskseq>` for the Disk panel,
/// `net:if<index>` with an optional `:<instance>` for the Network panel,
/// every number in canonical decimal. Nothing else is ever saved or
/// restored.
pub fn is_series_key(panel: Panel, key: &str) -> bool {
    fn canonical<T: std::str::FromStr + ToString>(text: &str) -> bool {
        text.parse::<T>()
            .is_ok_and(|number| number.to_string() == text)
    }
    if key.len() > MAX_SERIES_KEY_BYTES {
        return false;
    }
    match panel {
        Panel::Disk => {
            let Some(rest) = key.strip_prefix("disk:") else {
                return false;
            };
            let parts: Vec<&str> = rest.split(':').collect();
            match parts.as_slice() {
                [major, minor] => canonical::<u32>(major) && canonical::<u32>(minor),
                [major, minor, seq] => {
                    canonical::<u32>(major) && canonical::<u32>(minor) && canonical::<u64>(seq)
                }
                _ => false,
            }
        }
        Panel::Network => {
            let Some(rest) = key.strip_prefix("net:if") else {
                return false;
            };
            let parts: Vec<&str> = rest.split(':').collect();
            match parts.as_slice() {
                [index] => canonical::<u32>(index),
                [index, instance] => canonical::<u32>(index) && canonical::<u64>(instance),
                _ => false,
            }
        }
        Panel::Cpu | Panel::Memory => false,
    }
}

/// Why a layout could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    /// The order is not the four panels once each.
    Order,
    /// A device key that is not a series key of its panel.
    SeriesKey,
    /// More than [`MAX_EXPANDED_DEVICES`] devices in one panel.
    TooManyDevices,
    /// A device listed on a compact panel.
    CompactDevices,
}

/// Why a device's series could not be added to a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddRefusal {
    /// The panel is hidden or compact, or holds no devices.
    NotExpanded,
    /// [`MAX_EXPANDED_DEVICES`] devices already show series there.
    Limit,
    /// Not a series key of that panel.
    SeriesKey,
}

/// The four panels' order, visibility and presentation, and each expanded
/// device panel's device series keys (sorted, once each).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PanelLayout {
    order: [Panel; 4],
    hidden: [bool; 4],
    presentation: [Presentation; 4],
    devices: [Vec<String>; 2],
}

impl Default for PanelLayout {
    /// dashboard.md §4: every panel shown in the order CPU, Memory and swap,
    /// Disk, Network; CPU and memory expanded; no device's series.
    fn default() -> Self {
        Self {
            order: Panel::ALL,
            hidden: [false; 4],
            presentation: Panel::ALL.map(Panel::default_presentation),
            devices: [Vec::new(), Vec::new()],
        }
    }
}

impl PanelLayout {
    /// A layout from its parts, checked: `order` is the four panels once
    /// each; each device list holds at most [`MAX_EXPANDED_DEVICES`] series
    /// keys of its panel and only on an expanded panel. Duplicates are kept
    /// once.
    pub fn new(
        order: [Panel; 4],
        hidden: [bool; 4],
        presentation: [Presentation; 4],
        devices: [Vec<String>; 2],
    ) -> Result<Self, LayoutError> {
        if Panel::ALL.iter().any(|panel| !order.contains(panel)) {
            return Err(LayoutError::Order);
        }
        let mut layout = Self {
            order,
            hidden,
            presentation,
            devices: [Vec::new(), Vec::new()],
        };
        for panel in [Panel::Disk, Panel::Network] {
            let slot = device_slot(panel).expect("a device panel");
            let mut keys = devices[slot].clone();
            keys.sort();
            keys.dedup();
            if keys.iter().any(|key| !is_series_key(panel, key)) {
                return Err(LayoutError::SeriesKey);
            }
            if keys.len() > MAX_EXPANDED_DEVICES {
                return Err(LayoutError::TooManyDevices);
            }
            if !keys.is_empty() && presentation[panel.index()] == Presentation::Compact {
                return Err(LayoutError::CompactDevices);
            }
            layout.devices[slot] = keys;
        }
        Ok(layout)
    }

    /// The layout a dashboard holds, from its parts: each device list
    /// sorted and kept once. Its state keeps the other invariants (a device
    /// only on an expanded panel, at most [`MAX_EXPANDED_DEVICES`]), so
    /// nothing is checked here.
    pub(crate) fn assembled(
        order: [Panel; 4],
        hidden: [bool; 4],
        presentation: [Presentation; 4],
        mut devices: [Vec<String>; 2],
    ) -> Self {
        for keys in &mut devices {
            keys.sort();
            keys.dedup();
        }
        Self {
            order,
            hidden,
            presentation,
            devices,
        }
    }

    /// The panels in order, hidden ones included where they stand.
    pub fn order(&self) -> [Panel; 4] {
        self.order
    }

    pub fn is_shown(&self, panel: Panel) -> bool {
        !self.hidden[panel.index()]
    }

    pub fn presentation(&self, panel: Panel) -> Presentation {
        self.presentation[panel.index()]
    }

    /// The series keys of the devices `panel` shows (sorted); none for CPU
    /// and memory.
    pub fn devices(&self, panel: Panel) -> &[String] {
        device_slot(panel).map_or(&[], |slot| self.devices[slot].as_slice())
    }

    /// The shown panels, in order.
    pub fn shown(&self) -> Vec<Panel> {
        self.order
            .into_iter()
            .filter(|panel| self.is_shown(*panel))
            .collect()
    }

    /// The hidden panels, in order.
    pub fn hidden(&self) -> Vec<Panel> {
        self.order
            .into_iter()
            .filter(|panel| !self.is_shown(*panel))
            .collect()
    }

    /// The two panel groups (at most two, the PX-070 rule): the first two
    /// shown panels, then the rest.
    pub fn groups(&self) -> [Vec<Panel>; 2] {
        let shown = self.shown();
        let split = shown.len().min(2);
        [shown[..split].to_vec(), shown[split..].to_vec()]
    }

    /// `panel` hidden when shown, shown when hidden; its presentation and
    /// devices are kept.
    pub fn toggling_shown(&self, panel: Panel) -> Self {
        let mut next = self.clone();
        next.hidden[panel.index()] = !next.hidden[panel.index()];
        next
    }

    /// The layout as the window shows it since PX-073-G16: every panel
    /// records its history (the Compact/Expanded control is gone,
    /// window-chrome.md decision D3, so a file that says `compact` is shown
    /// expanded), and each device panel names at most one device, the one
    /// its page's inspector shows (the first of a file that names several).
    pub fn as_shown(&self) -> Self {
        let mut next = self.clone();
        next.presentation = [Presentation::Expanded; 4];
        for keys in &mut next.devices {
            keys.truncate(1);
        }
        next
    }

    /// The layout with `key` as the one device `panel`'s inspector shows,
    /// or with none for `None`: what selecting a row in its table asks for.
    pub fn selecting_device(&self, panel: Panel, key: Option<&str>) -> Self {
        let mut next = self.clone();
        if let Some(slot) = device_slot(panel) {
            next.devices[slot] = key
                .filter(|key| is_series_key(panel, key))
                .map(str::to_string)
                .into_iter()
                .collect();
        }
        next
    }

    /// `panel` swapped with the shown panel before it; unchanged when hidden
    /// or first.
    pub fn moving_earlier(&self, panel: Panel) -> Self {
        self.swapping(panel, -1)
    }

    /// `panel` swapped with the shown panel after it; unchanged when hidden
    /// or last.
    pub fn moving_later(&self, panel: Panel) -> Self {
        self.swapping(panel, 1)
    }

    fn swapping(&self, panel: Panel, step: isize) -> Self {
        let mut next = self.clone();
        let shown = self.shown();
        let Some(at) = shown.iter().position(|shown| *shown == panel) else {
            return next;
        };
        let Some(other) = at
            .checked_add_signed(step)
            .and_then(|other| shown.get(other))
        else {
            return next;
        };
        let position = |wanted: Panel| {
            self.order
                .iter()
                .position(|panel| *panel == wanted)
                .expect("every panel is in the order")
        };
        next.order.swap(position(panel), position(*other));
        next
    }

    /// The layout with `key` among `panel`'s device series.
    pub fn with_device(&self, panel: Panel, key: &str) -> Result<Self, AddRefusal> {
        let Some(slot) = device_slot(panel) else {
            return Err(AddRefusal::NotExpanded);
        };
        if !is_series_key(panel, key) {
            return Err(AddRefusal::SeriesKey);
        }
        if !self.is_shown(panel) || self.presentation(panel) == Presentation::Compact {
            return Err(AddRefusal::NotExpanded);
        }
        let mut next = self.clone();
        if next.devices[slot].iter().any(|held| held == key) {
            return Ok(next);
        }
        if next.devices[slot].len() >= MAX_EXPANDED_DEVICES {
            return Err(AddRefusal::Limit);
        }
        next.devices[slot].push(key.to_string());
        next.devices[slot].sort();
        Ok(next)
    }

    /// The layout without `key` among `panel`'s device series.
    pub fn without_device(&self, panel: Panel, key: &str) -> Self {
        let mut next = self.clone();
        if let Some(slot) = device_slot(panel) {
            next.devices[slot].retain(|held| held != key);
        }
        next
    }

    /// The layout's words for assistive technology and the panel layout's
    /// accessible description: each shown panel in order with its
    /// presentation, then the hidden ones.
    pub fn describe(&self) -> String {
        let shown: Vec<String> = self
            .shown()
            .into_iter()
            .map(|panel| {
                let devices = self.devices(panel).len();
                let presentation = match self.presentation(panel) {
                    Presentation::Compact => "compact".to_string(),
                    Presentation::Expanded if devices > 0 => {
                        format!("expanded, {devices} device series")
                    }
                    Presentation::Expanded => "expanded".to_string(),
                };
                format!("{} ({presentation})", panel.name())
            })
            .collect();
        let hidden: Vec<&str> = self.hidden().into_iter().map(Panel::name).collect();
        format!(
            "Panels shown: {}; hidden: {}",
            if shown.is_empty() {
                "none".to_string()
            } else {
                shown.join(", ")
            },
            if hidden.is_empty() {
                "none".to_string()
            } else {
                hidden.join(", ")
            }
        )
    }
}

/// What one panel layout button does, resolved against the layout the
/// server holds when the click is applied, never against anything the client
/// supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelAction {
    /// Hide the panel when it is shown, show it when it is hidden.
    Visibility(Panel),
    /// Swap the panel with the shown panel before it.
    Earlier(Panel),
    /// Swap the panel with the shown panel after it.
    Later(Panel),
    /// Bring back the default layout (dashboard.md §4).
    RestoreDefaults,
}

impl PanelAction {
    /// The layout this action turns `layout` into.
    pub fn apply(self, layout: &PanelLayout) -> PanelLayout {
        match self {
            Self::Visibility(panel) => layout.toggling_shown(panel),
            Self::Earlier(panel) => layout.moving_earlier(panel),
            Self::Later(panel) => layout.moving_later(panel),
            // The cards' default arrangement. The device each page's
            // inspector shows is its table's selection, not an arrangement:
            // it is kept (PX-073-G16).
            Self::RestoreDefaults => PanelLayout {
                devices: layout.devices.clone(),
                ..PanelLayout::default()
            },
        }
    }

    /// Whether the action would change `layout`: otherwise its button is
    /// published disabled and event validation refuses a click on it.
    pub fn enabled(self, layout: &PanelLayout) -> bool {
        self.apply(layout) != *layout
    }

    /// The button's label in `layout`.
    pub fn label(self, layout: &PanelLayout) -> String {
        match self {
            Self::Visibility(panel) if layout.is_shown(panel) => {
                format!("Hide {} panel", panel.name())
            }
            Self::Visibility(panel) => format!("Show {} panel", panel.name()),
            Self::Earlier(panel) => format!("Move {} panel earlier", panel.name()),
            Self::Later(panel) => format!("Move {} panel later", panel.name()),
            Self::RestoreDefaults => "Restore default panels".to_string(),
        }
    }

    /// What the button says to assistive technology.
    pub fn description(self) -> &'static str {
        match self {
            Self::Visibility(_) => {
                "Hides the panel, or shows it again. A hidden panel keeps its presentation and \
                 the history it records. Changes nothing on the host."
            }
            Self::Earlier(_) => {
                "Swaps the panel with the shown panel before it. Changes nothing on the host."
            }
            Self::Later(_) => {
                "Swaps the panel with the shown panel after it. Changes nothing on the host."
            }
            Self::RestoreDefaults => {
                "Shows every panel in the default order: CPU, Memory and swap, Disk, Network. \
                 The device each inspector shows is kept. Changes nothing on the host."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(count: usize) -> Vec<String> {
        (0..count).map(|index| format!("disk:8:{index}")).collect()
    }

    #[test]
    fn the_default_layout_is_dashboard_md_section_4() {
        let layout = PanelLayout::default();
        assert_eq!(layout.order(), Panel::ALL);
        assert_eq!(
            layout.groups(),
            [
                vec![Panel::Cpu, Panel::Memory],
                vec![Panel::Disk, Panel::Network]
            ]
        );
        assert!(layout.hidden().is_empty());
        // Every card records its history since PX-073-G16 (decision D3).
        for panel in Panel::ALL {
            assert_eq!(layout.presentation(panel), Presentation::Expanded);
        }
        assert_eq!(layout.as_shown(), layout);
        assert!(layout.devices(Panel::Disk).is_empty());
        assert!(!PanelAction::RestoreDefaults.enabled(&layout));
    }

    /// Every control at and past its bound: the first panel cannot move
    /// earlier nor the last later, a hidden panel does not move, and the
    /// moves skip hidden panels.
    #[test]
    fn controls_at_their_bounds_change_nothing() {
        let layout = PanelLayout::default();
        assert!(!PanelAction::Earlier(Panel::Cpu).enabled(&layout));
        assert!(!PanelAction::Later(Panel::Network).enabled(&layout));
        assert!(PanelAction::Later(Panel::Cpu).enabled(&layout));
        let hidden = layout.toggling_shown(Panel::Memory);
        assert_eq!(
            hidden.groups(),
            [vec![Panel::Cpu, Panel::Disk], vec![Panel::Network]]
        );
        for action in [
            PanelAction::Earlier(Panel::Memory),
            PanelAction::Later(Panel::Memory),
        ] {
            assert!(!action.enabled(&hidden), "{action:?}");
        }
        // Moving the disk panel earlier skips the hidden memory panel.
        let moved = hidden.moving_earlier(Panel::Disk);
        assert_eq!(
            moved.order(),
            [Panel::Disk, Panel::Memory, Panel::Cpu, Panel::Network]
        );
        assert_eq!(moved.shown(), [Panel::Disk, Panel::Cpu, Panel::Network]);
        // Every panel hidden: both groups empty, nothing moves.
        let none = Panel::ALL
            .into_iter()
            .fold(layout.clone(), |layout, panel| layout.toggling_shown(panel));
        assert_eq!(none.groups(), [vec![], vec![]]);
        for panel in Panel::ALL {
            assert!(!PanelAction::Earlier(panel).enabled(&none));
            assert!(!PanelAction::Later(panel).enabled(&none));
            assert!(PanelAction::Visibility(panel).enabled(&none));
        }
        assert!(PanelAction::RestoreDefaults.enabled(&none));
    }

    #[test]
    fn device_series_are_bounded_and_only_on_an_expanded_panel() {
        let layout = PanelLayout::default();
        // A layout only a settings file still holds: the disk panel compact.
        let compact = |devices: [Vec<String>; 2]| {
            PanelLayout::new(
                Panel::ALL,
                [false; 4],
                [
                    Presentation::Expanded,
                    Presentation::Expanded,
                    Presentation::Compact,
                    Presentation::Expanded,
                ],
                devices,
            )
        };
        assert_eq!(
            compact([Vec::new(), Vec::new()])
                .unwrap()
                .with_device(Panel::Disk, "disk:8:0"),
            Err(AddRefusal::NotExpanded)
        );
        assert_eq!(
            layout
                .toggling_shown(Panel::Disk)
                .with_device(Panel::Disk, "disk:8:0"),
            Err(AddRefusal::NotExpanded)
        );
        assert_eq!(
            layout.with_device(Panel::Cpu, "disk:8:0"),
            Err(AddRefusal::NotExpanded)
        );
        let mut expanded = layout.clone();
        for key in keys(MAX_EXPANDED_DEVICES) {
            expanded = expanded.with_device(Panel::Disk, &key).unwrap();
        }
        assert_eq!(expanded.devices(Panel::Disk).len(), MAX_EXPANDED_DEVICES);
        // At the bound a key already held changes nothing; the ninth is refused.
        assert_eq!(
            expanded.with_device(Panel::Disk, "disk:8:0"),
            Ok(expanded.clone())
        );
        assert_eq!(
            expanded.with_device(Panel::Disk, "disk:8:99"),
            Err(AddRefusal::Limit)
        );
        assert_eq!(
            expanded.with_device(Panel::Disk, "net:if2"),
            Err(AddRefusal::SeriesKey)
        );
        // Hiding keeps the devices.
        assert_eq!(
            expanded
                .toggling_shown(Panel::Disk)
                .devices(Panel::Disk)
                .len(),
            MAX_EXPANDED_DEVICES
        );
        assert_eq!(
            compact([keys(1), Vec::new()]),
            Err(LayoutError::CompactDevices)
        );
        assert_eq!(
            PanelLayout::new(
                Panel::ALL,
                [false; 4],
                [Presentation::Expanded; 4],
                [keys(MAX_EXPANDED_DEVICES + 1), Vec::new()],
            ),
            Err(LayoutError::TooManyDevices)
        );
        assert_eq!(
            PanelLayout::new(
                [Panel::Cpu, Panel::Cpu, Panel::Disk, Panel::Network],
                [false; 4],
                Panel::ALL.map(Panel::default_presentation),
                [Vec::new(), Vec::new()],
            ),
            Err(LayoutError::Order)
        );
    }

    /// PX-073-G16: the window shows every panel expanded and one device per
    /// panel, whatever a saved layout holds; a table's selection names that
    /// one device or none.
    #[test]
    fn the_shown_layout_is_expanded_with_at_most_one_device_per_panel() {
        let mut saved = PanelLayout::new(
            [Panel::Network, Panel::Cpu, Panel::Disk, Panel::Memory],
            [false, true, false, false],
            [
                Presentation::Compact,
                Presentation::Compact,
                Presentation::Expanded,
                Presentation::Expanded,
            ],
            [Vec::new(), Vec::new()],
        )
        .unwrap();
        for key in keys(MAX_EXPANDED_DEVICES) {
            saved = saved.with_device(Panel::Disk, &key).unwrap();
        }
        saved = saved.with_device(Panel::Network, "net:if3").unwrap();
        saved = saved.with_device(Panel::Network, "net:if2:7").unwrap();
        let shown = saved.as_shown();
        for panel in Panel::ALL {
            assert_eq!(shown.presentation(panel), Presentation::Expanded);
            assert_eq!(shown.is_shown(panel), saved.is_shown(panel));
        }
        assert_eq!(shown.order(), saved.order());
        // The first of the sorted keys a file names.
        assert_eq!(shown.devices(Panel::Disk), ["disk:8:0"]);
        assert_eq!(shown.devices(Panel::Network), ["net:if2:7"]);
        assert_eq!(shown.as_shown(), shown, "idempotent");

        // Selecting replaces the one device; `None` and a key that is not
        // the panel's leave none; CPU and memory have no device.
        let selected = shown.selecting_device(Panel::Disk, Some("disk:259:0:4"));
        assert_eq!(selected.devices(Panel::Disk), ["disk:259:0:4"]);
        assert_eq!(selected.devices(Panel::Network), ["net:if2:7"]);
        assert_eq!(
            saved
                .selecting_device(Panel::Disk, Some("disk:8:5"))
                .devices(Panel::Disk),
            ["disk:8:5"],
            "one device, even over a layout that held eight"
        );
        assert!(selected
            .selecting_device(Panel::Disk, None)
            .devices(Panel::Disk)
            .is_empty());
        assert!(selected
            .selecting_device(Panel::Disk, Some("net:if2"))
            .devices(Panel::Disk)
            .is_empty());
        assert_eq!(
            selected.selecting_device(Panel::Cpu, Some("disk:8:0")),
            selected
        );
    }

    #[test]
    fn series_keys_are_the_published_grammar_only() {
        for key in ["disk:8:0", "disk:259:1:42", "disk:0:0:0"] {
            assert!(is_series_key(Panel::Disk, key), "{key}");
        }
        for key in ["net:if2", "net:if3:100"] {
            assert!(is_series_key(Panel::Network, key), "{key}");
        }
        for key in [
            "disk:8",
            "disk:08:0",
            "disk:8:0:1:2",
            "disk:+8:0",
            "disk:8:-1",
            "disk:a:b",
            "sda",
            "net:if2",
            "disk:4294967296:0",
            "",
        ] {
            assert!(!is_series_key(Panel::Disk, key), "{key}");
        }
        for key in [
            "net:if",
            "net:2",
            "net:if2:",
            "net:ifeth0",
            "disk:8:0",
            "eth0",
        ] {
            assert!(!is_series_key(Panel::Network, key), "{key}");
        }
        assert!(!is_series_key(Panel::Cpu, "disk:8:0"));
    }
}
