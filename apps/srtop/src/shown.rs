//! What each client of the dashboard's window was shown, and so what a command
//! of it is about (PX-073-G20, PX-073-G21; `design/window-chrome.md` §12, R4).
//!
//! Two things in a window name a process: the row it shows selected, which is
//! that client's own (§22.5), and the inspector, which every client shares. An
//! event carries the revision its client's native tree showed (§7.7, §12.2,
//! PX-018-G02), so the server need not guess at either: it keeps what was
//! published from which revision ([`Told`]) and what each client reported
//! selected ([`Selections`]), and [`crate::refresh::ProcessView`] compares the
//! two. Where they do not name one process a command is refused in words.
//!
//! Nothing here is sent to a client or read from one, but for the two fields of
//! an event, and everything is bounded.

use crate::recorded::{CR_RECORD, CT_RECORD, RECORD_BUTTON};
use crate::source::ProcessKey;
use crate::{chrome, window};
use srui_sdk::{ItemId, NodeId};
use std::collections::{HashMap, VecDeque};

/// How many changes of one thing are remembered: a client further behind than
/// that is told to choose again.
pub const MAX_TOLD: usize = 32;
/// How many clients' selections are remembered.
pub const MAX_CLIENTS: usize = crate::refresh::MAX_DISCLOSURE_CLIENTS;

/// Where in the window a command about the selected process was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOf {
    /// In the inspector: about the process it names.
    Inspector,
    /// In a row's context menu: about the row its client shows selected.
    Row,
    /// In the Process menu or the toolbar, which stand over both: about the
    /// process that both name.
    Window,
}

impl CommandOf {
    /// The place of the command `node`.
    pub fn node(node: NodeId) -> Self {
        const INSPECTOR: [NodeId; 4] = [
            RECORD_BUTTON,
            crate::TAG_TOGGLE,
            crate::TAG_DESCENDANTS,
            window::INSPECTOR_TERMINATE,
        ];
        if INSPECTOR.contains(&node) {
            Self::Inspector
        } else if chrome::ROW_ITEMS.contains(&node) || [CT_RECORD, CR_RECORD].contains(&node) {
            Self::Row
        } else {
            Self::Window
        }
    }
}

/// What was published of one thing, each with the revision from which it stood:
/// the newest [`MAX_TOLD`].
#[derive(Debug)]
pub(crate) struct Told<T> {
    entries: VecDeque<(u64, T)>,
    /// Whether an older one was dropped.
    dropped: bool,
}

impl<T> Default for Told<T> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
            dropped: false,
        }
    }
}

impl<T> Told<T> {
    fn push(&mut self, revision: u64, value: T) {
        if self.entries.len() >= MAX_TOLD {
            self.entries.pop_front();
            self.dropped = true;
        }
        self.entries.push_back((revision, value));
    }

    /// What a client that shows revision `observed` was told, and from which
    /// revision on.
    pub(crate) fn at(&self, observed: u64) -> Option<(u64, &T)> {
        let mut told = self.entries.iter().rev();
        told.find(|(from, _)| *from <= observed)
            .map(|(from, value)| (*from, value))
    }
}

impl<T: PartialEq> Told<T> {
    /// Notes `value` as what stands from `revision`, if it is another one.
    pub(crate) fn note(&mut self, revision: u64, value: T) {
        if self.entries.back().is_none_or(|(_, last)| *last != value) {
            self.push(revision, value);
        }
    }
}

/// What the window said that a command's meaning depends on.
#[derive(Debug, Default)]
pub(crate) struct Said {
    /// The process the inspector named.
    pub(crate) named: Told<Option<ProcessKey>>,
    /// Whether the recording control said Stop.
    pub(crate) stop: Told<bool>,
    /// Whether the inspector's Tag button said Untag.
    pub(crate) untag: Told<bool>,
    /// The newest recording there was
    /// ([`crate::history::Recorded::generation`]).
    pub(crate) started: Told<u64>,
}

/// A row of the process list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picked {
    pub(crate) item: ItemId,
    pub(crate) key: ProcessKey,
}

/// What a client shows selected in the process list, as far as the server
/// knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shown {
    Process(Picked),
    /// That row, or none: the client drops a selection whose row leaves the
    /// list or a branch it has collapsed, and reports nothing.
    Perhaps(Picked),
    Nothing,
    /// It may be any row.
    Unknown,
}

/// What a promotion (PX-011-G01) left every client with that has reported
/// nothing since revision `of`: its match, or nothing once it was withdrawn or
/// its row left.
#[derive(Debug)]
struct Promotion {
    of: u64,
    row: Option<Picked>,
}

/// What each client shows selected: what it reported last, or what was
/// promoted since, which takes the place of any selection without a report
/// (§7.6).
#[derive(Debug, Default)]
pub(crate) struct Selections {
    /// Per client, the revision it showed when it reported, and what.
    reports: HashMap<Vec<u8>, (u64, Shown)>,
    promotions: Told<Promotion>,
    /// The newest report that was forgotten, once one was: a client without a
    /// report may be the one that made it.
    forgotten: Option<u64>,
}

impl Selections {
    /// Records what `client` reported, showing revision `observed`. The client
    /// that reported longest ago is forgotten for a new one.
    pub(crate) fn reported(&mut self, client: &[u8], observed: u64, shown: Shown) {
        if self.reports.len() >= MAX_CLIENTS && !self.reports.contains_key(client) {
            // lc-debt: as `Disclosure::record`; drop a client's entry on its
            // detach once the SDK reports one.
            let oldest = self.reports.iter().min_by_key(|(_, (at, _))| *at);
            if let Some((oldest, at)) = oldest.map(|(client, (at, _))| (client.clone(), *at)) {
                self.reports.remove(&oldest);
                self.forgotten = self.forgotten.max(Some(at));
            }
        }
        self.reports.insert(client.to_vec(), (observed, shown));
    }

    /// Every client shows `row` selected from `revision` on.
    pub(crate) fn promoted(&mut self, revision: u64, row: Picked) {
        self.promotions.push(
            revision,
            Promotion {
                of: revision,
                row: Some(row),
            },
        );
    }

    /// The store holds no promotion from `revision` on.
    pub(crate) fn withdrawn(&mut self, revision: u64) {
        let last = self.promotions.entries.back();
        if let Some((_, Promotion { of, row: Some(_) })) = last {
            let of = *of;
            self.promotions.push(revision, Promotion { of, row: None });
        }
    }

    /// Whether a report made on revision `observed` was made before its client
    /// had the newest match, which has replaced that selection there since.
    pub(crate) fn overtaken(&self, observed: u64) -> bool {
        let last = self.promotions.entries.back();
        last.is_some_and(|(_, last)| observed < last.of)
    }

    /// Every reported row that `left` says is not in the list any more.
    pub(crate) fn rows_left(&mut self, left: impl Fn(ItemId) -> bool) {
        for (_, shown) in self.reports.values_mut() {
            if let Shown::Process(row) = shown {
                if left(row.item) {
                    *shown = Shown::Perhaps(row.clone());
                }
            }
        }
    }

    /// Whether any client reported a row it may still show.
    pub(crate) fn any_reported(&self) -> bool {
        let mut reported = self.reports.values();
        reported.any(|(_, shown)| matches!(shown, Shown::Process(_)))
    }

    /// What `client` shows selected where it shows revision `observed`, and
    /// from which revision on it has known that.
    pub(crate) fn at(&self, client: &[u8], observed: u64) -> (u64, Shown) {
        let report = self.reports.get(client);
        let Some((_, promotion)) = self.promotions.at(observed) else {
            return match report {
                _ if self.promotions.dropped => (0, Shown::Unknown),
                Some((at, shown)) => (*at, shown.clone()),
                None if self.forgotten.is_some() => (0, Shown::Unknown),
                None => (0, Shown::Nothing),
            };
        };
        match (report, self.forgotten) {
            (Some((at, shown)), _) if *at >= promotion.of => (*at, shown.clone()),
            (None, Some(at)) if at >= promotion.of => (0, Shown::Unknown),
            _ => (
                promotion.of,
                promotion.row.clone().map_or(Shown::Nothing, Shown::Process),
            ),
        }
    }
}
