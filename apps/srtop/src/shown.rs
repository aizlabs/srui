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

/// A selection the server could not take: its client had since been shown
/// another one, or another list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NotTaken;
/// A process, or none.
type Choice<'a> = Result<Option<&'a ProcessKey>, NotTaken>;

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
    /// The client whose search it was, if it was one's.
    by: Option<Vec<u8>>,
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
        let promotion = Promotion {
            of: revision,
            by: None,
            row: Some(row),
        };
        self.promotions.push(revision, promotion);
    }

    /// The newest promotion is the match `client` searched for.
    pub(crate) fn searched(&mut self, client: &[u8]) {
        if let Some((_, last)) = self.promotions.entries.back_mut() {
            last.by = Some(client.to_vec());
        }
    }

    /// The store holds no promotion from `revision` on.
    pub(crate) fn withdrawn(&mut self, revision: u64) {
        let last = self.promotions.entries.back();
        if let Some((_, last)) = last.filter(|(_, last)| last.row.is_some()) {
            let gone = Promotion {
                of: last.of,
                by: None,
                row: None,
            };
            self.promotions.push(revision, gone);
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

    /// `client` shows `row` no more, which was selected there, since it keeps
    /// the branch of it collapsed.
    pub(crate) fn collapsed(&mut self, client: &[u8], row: Picked) {
        let reported = self.reports.get(client).map_or(0, |(at, _)| *at);
        let last = self.promotions.entries.back();
        let promoted = last.map_or(0, |(_, last)| last.of);
        self.reported(client, reported.max(promoted), Shown::Perhaps(row));
    }

    /// Whether any client reported a row it may still show.
    pub(crate) fn any_reported(&self) -> bool {
        let mut reported = self.reports.values();
        reported.any(|(_, shown)| matches!(shown, Shown::Process(_)))
    }

    /// What `client` shows selected where it shows revision `observed`.
    pub(crate) fn at(&self, client: &[u8], observed: u64) -> Shown {
        let report = self.reports.get(client);
        let Some((_, promotion)) = self.promotions.at(observed) else {
            return match report {
                _ if self.promotions.dropped => Shown::Unknown,
                Some((_, shown)) => shown.clone(),
                None if self.forgotten.is_some() => Shown::Unknown,
                None => Shown::Nothing,
            };
        };
        match (report, &promotion.row) {
            (Some((at, shown)), _) if *at >= promotion.of => shown.clone(),
            (None, _) if self.forgotten.is_some_and(|at| at >= promotion.of) => Shown::Unknown,
            (_, Some(row)) => Shown::Process(row.clone()),
            (None, None) => Shown::Nothing,
            // Brought up by a snapshot, a client never showed a match that came
            // and went meanwhile, and has its own row still.
            (Some((_, Shown::Process(row))), None) => Shown::Perhaps(row.clone()),
            (Some((_, shown)), None) => shown.clone(),
        }
    }

    /// What `client` chose itself, by the row it reported last and by every
    /// search it made, and when: on which revision, or in which the match was
    /// promoted. `Err` is a report the server did not take. Another client's
    /// search is no choice of its own, whatever it shows.
    fn choices(&self, client: &[u8]) -> impl Iterator<Item = (u64, Choice<'_>)> + use<'_> {
        let searches = self.promotions.entries.iter().filter_map({
            let client = client.to_vec();
            move |(_, promotion)| {
                let row = promotion.row.as_ref()?;
                (promotion.by.as_ref() == Some(&client))
                    .then_some((promotion.of, Ok(Some(&row.key))))
            }
        });
        // The report last: of two at one revision it is the later one.
        searches.chain(self.reports.get(client).map(|(at, shown)| {
            let chosen = match shown {
                Shown::Process(row) | Shown::Perhaps(row) => Ok(Some(&row.key)),
                Shown::Nothing => Ok(None),
                Shown::Unknown => Err(NotTaken),
            };
            (*at, chosen)
        }))
    }

    /// Whether `process` is what `client` itself chose last, as far as its
    /// window shows that at revision `observed`: the match of a search is not
    /// known before.
    pub(crate) fn chose(&self, client: &[u8], observed: u64, process: Option<&ProcessKey>) -> bool {
        let shown = self.choices(client).filter(|(at, _)| *at <= observed);
        let last = shown.max_by_key(|(at, _)| *at);
        last.is_some_and(|(_, chosen)| chosen == Ok(process))
    }

    /// Whether `client` has itself chosen something else than `process` since
    /// it showed revision `from`, which nothing its window shows at `observed`
    /// has replaced there.
    pub(crate) fn left(
        &self,
        client: &[u8],
        observed: u64,
        from: u64,
        process: Option<&ProcessKey>,
    ) -> bool {
        let replaced = self.promotions.at(observed).map_or(0, |(_, last)| last.of);
        let from = from.max(replaced);
        let mut since = self.choices(client).filter(|(at, _)| *at >= from);
        since.any(|(_, chosen)| chosen != Ok(process))
    }
}
