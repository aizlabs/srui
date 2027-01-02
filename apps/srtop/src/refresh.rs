//! Periodic incremental refresh of the published process collection
//! (design §§8, 12.1, 13, 23; PX-004) and of the system summary beside it
//! (PX-007). The semantic node tree is built once, by
//! [`crate::initialize_from_source`]; every later tick emits nothing but model
//! mutations and — only when they actually changed — the status text and the
//! summary's scalar properties ([`crate::summary`]). Since PX-009 the
//! collection can also be sorted ([`crate::sort`]): a sort request reorders the
//! published rows, and every later refresh publishes in the active order. A row
//! that changes place keeps its item identity: it is moved, never replaced —
//! see [`plan_moves`]. Since PX-011 every publication that changes the rows
//! also re-counts the active search ([`crate::search`]) against the rows the
//! client is about to hold, in the same plan, so the search status never
//! describes a different collection than the one published with it. Since
//! PX-012 the rows shown are the ones the user filter, the PID set and the text
//! filter all keep ([`crate::owner`]), and every publication that applies them
//! also publishes the user filter's status in the same plan. Since PX-013
//! every publication that changes the rows also re-plans the selected-process
//! inspector ([`crate::inspector`]) against the rows it publishes, and the
//! inspector's detail worker publishes each detail result it accepts. Since
//! PX-015 the view can be paused ([`crate::sampling`]): a paused view
//! publishes no sample at all, every control keeps re-projecting the frozen
//! rows, and the refresh loop's one ticker follows the interval the sampling
//! controls set. Since PX-017 every publication that changes the rows also
//! re-plans follow ([`crate::follow`]) last, after every row operation: the
//! table's `keep_visible` hint (PX-017-G01) names the followed process while
//! follow is on and nothing otherwise, so the client reveals it wherever a
//! commit moves it, and follow never touches the selection. Since PX-018 the
//! rows can be shown as a process tree instead ([`crate::tree`]): the same
//! rows under the same item IDs, arranged on the server into one hierarchical
//! `Tree` model whose index space is the forest's preorder. Exactly one of the
//! two collections holds rows; a view switch empties one and fills the other
//! in one transaction, and every tree edit is one index-based transaction,
//! because a hierarchical model is judged whole after its last operation and a
//! sparse replica cannot place an identity delete (PX-018-G01).
//! Disclosure stays each client's own (§22.5): the view mirrors the collapsed
//! items each client instance reported, only to tell when the selecting
//! client's selection or followed process is hidden there. Since PX-019
//! the collection can hold user threads too ([`crate::threads`]): each thread
//! row follows its process row, in the table and under it in the tree, and the
//! thread controls decide which tasks the collection holds before any filter
//! applies. The refresh loop asks the source for threads only while they are
//! shown, and every publication that applies the controls also publishes the
//! threads status in the same plan. Since PX-020 rows can be tagged
//! ([`crate::tags`]): every publication marks the tag cell of each row it
//! publishes from the view's tag set, kept by process instance, and publishes
//! the tags status after the rows, carrying the set's generation; a request
//! or a sample whose tags status never committed puts the previous set back.
//! Since PX-021 a watched process that leaves the collection — the
//! inspector's target, the followed process, a tagged process — leaves a
//! bounded tombstone ([`crate::lastseen`]): what was last observed of it and
//! whether the scan it left with established that it exited, or only that it
//! is no longer observed. Tombstones are server-side knowledge, recorded when
//! the sample is applied whatever its commits do, and every view of them is
//! re-planned from them. Since PX-090 an instance started with
//! `--process-history` also records the inspector's target and the followed
//! process, and a limited host summary, at each accepted sample
//! ([`crate::history`]), in the same server-side way; the inspector's history
//! line is re-planned with the other inspector lines.
//!
//! Four rules shape this module:
//!
//! * A tick that observed no user-visible change opens no transaction at all.
//!   Nothing that changes on its own — an issue count, a sequence number, the
//!   source's internal state — is ever serialized, so an unchanging source
//!   produces an idle wire (§12.2). The sample time is the one exception, and
//!   only because a client sees it: the data-freshness line publishes it, to
//!   the second (PX-007). A sort request for the order already published is the
//!   same kind of non-change: it opens nothing (PX-009).
//! * Rows are deleted only on the word of a scan that is entitled to say a
//!   process is gone. A scan that could not list the process filesystem, or
//!   whose records this app refuses to identify, is an error published over the
//!   last-known rows, never a collection that emptied itself. Entitlement is
//!   scoped to the absences a scan could not account for
//!   ([`crate::source::Retention`]): a scan that named the records it skipped
//!   still deletes the rows of processes that really ended, so one permanently
//!   denied record cannot freeze the collection and let it grow without bound.
//! * Every published change is recorded as it commits, so the view's idea of
//!   what the client holds is exactly what the store holds even when a later
//!   batch of one refresh fails.
//! * A refresh is split into transactions no client can refuse: by the §26
//!   operation bound, by the §26 items-per-operation bound, *and* by the §26
//!   frame size. The three are independent — a host that grows from a handful
//!   of rows to tens of thousands of long names needs only four operations to
//!   publish, and those four operations still encode to more than one 16 MiB
//!   frame. A transaction that the store commits and the codec then refuses to
//!   write would advance the server's revision, detach the client, and leave
//!   nothing to republish on the next tick, because the next tick diffs clean.
//! * The collection this app publishes is never larger than a client can be
//!   *sent*. Splitting the live mutations is not enough on its own: a client
//!   that attaches, or resyncs after a journal gap, is brought up by one
//!   catch-up snapshot transaction (§18, §21) that carries every cached range
//!   of the model at once and is bounded only by its operation count. A model
//!   that encodes to more than one frame is therefore a collection no fresh
//!   client can attach to at all, however carefully each refresh was split. The
//!   rows that do not fit are not published, and the status says how many.
//! * The rows that fit never depend on what the status says. The status travels
//!   in the same catch-up snapshot as the rows, so it is charged against that
//!   frame first — at a fixed reserve covering the longest status this app can
//!   emit, never at this tick's length. Charging the current text would let a
//!   failed scan, whose status is the longest of all because it carries both the
//!   failure and the retained-row clause, shrink the row budget and delete rows
//!   that same scan had just said it could not account for. A refresh that
//!   confirmed nothing and may delete nothing goes further and plans no row
//!   mutation at all.
//! * The collection is bounded in rows as well as in bytes. Retention keeps a
//!   row whose absence a scan could not account for, and a scan that cannot
//!   enumerate its uncertainty accounts for nothing, so on such a host every
//!   absent row would be kept for ever — short rows fit a frame in their tens of
//!   thousands, so the frame ceiling does not stop that growth. No refresh ever
//!   publishes more than [`MAX_PUBLISHED_ROWS`] rows: the unconfirmed rows
//!   beyond that are evicted, leading window first, and the status says how
//!   many.
//!
//! ## Why the collection is bounded rather than the snapshot chunked
//!
//! Chunked snapshot delivery is runtime work: it needs a snapshot-framing
//! signal on the wire and conformance coverage on both replicas, which is
//! tracked as PX-004-G01 and is not this app's to invent. What is this app's
//! is what it publishes, so the ceiling is applied where the rows are chosen —
//! on the start path and on every refresh alike, since both produce the model a
//! later snapshot must carry.
//!
//! ## Why the size bound holds
//!
//! Splitting by size needs a per-operation number the encoder cannot exceed,
//! not one it usually stays under, so every quantity below is an upper bound on
//! what protobuf will emit. Strings are counted in encoded UTF-8 bytes rather
//! than in characters: a display name is bounded to
//! [`crate::source::MAX_DISPLAY_NAME_CHARS`] *characters*, and one character
//! encodes to as many as four bytes, so counting characters would understate a
//! full-width name fourfold. Every length prefix is charged its widest varint,
//! every field its tag, and the ceiling itself is
//! [`srui_protocol::DEFAULT_MAX_FRAME_SIZE`] less a fixed allowance for the
//! envelope the operations travel in, so payload is never mistaken for frame.

use crate::catalogue::{ColumnLayout, LayoutError, ProcessField};
use crate::filter::{FilterGeneration, FilterQuery, PendingFilter};
use crate::follow::{Follow, FollowView};
use crate::history::{
    History, HistoryConfig, LineTarget, Observation, Recording, RecordingId, Watched,
};
use crate::inspector::{
    DetailRead, DetailReads, DetailReadsIdle, DetailRequest, DetailSource, HeldSelection,
    Inspector, InspectorView,
};
use crate::lastseen::{Departure, Evidence, Exit, LastSeen, ReadThreads, Tombstone, Unobserved};
use crate::meters::{MeterAction, MeterLayout};
use crate::owner::{OwnerChoice, OwnerFilter, OwnerView};
use crate::procfs::{MonotonicClock, SystemMonotonicClock};
use crate::projection::{Row, SessionItemIds};
use crate::sampling::{relabel_freshness, Frozen, IntervalError, Sampling, SamplingView};
use crate::search::{Search, SearchStep, SearchView};
pub use crate::shown::CommandOf;
use crate::shown::{Picked, Said, Selections, Shown};
use crate::sort::{self, SortOrder};
use crate::source::{ProcessKey, ProcessSnapshot, ProcessSource, Retention};
use crate::summary::{self, CollectorError, Sample};
use crate::tags::{TagCounts, Tags, TagsView};
use crate::threads::{self, ThreadCounts, ThreadReport, ThreadSettings, ThreadsView};
use crate::tree::{self, ForestSummary, Generation, ScanGaps};
use crate::KERNEL_THREADS_TOGGLE;
use crate::{
    bounded, initialize_rows, published_status_from, sort_button_of, ColumnAction, ScanReport,
    COLUMN_CHOOSER_BUTTONS, FILTER_INPUT, FILTER_STATUS, FOLLOW_STATUS, FOLLOW_TOGGLE,
    INSPECTOR_COMMAND, INSPECTOR_DETAILS, INSPECTOR_HISTORY, INSPECTOR_METRICS, INSPECTOR_PROCESS,
    INSPECTOR_STATUS, INTERVAL_INPUT, LIST_SHORTCUT, MAX_PUBLISHED_LABEL_BYTES, MODEL, OWNER_ALL,
    OWNER_INPUT, OWNER_MINE, OWNER_STATUS, PID_GO, PID_INPUT, PID_SET_INPUT, SAMPLING_PAUSE,
    SAMPLING_REFRESH, SAMPLING_STATUS, SEARCH_INPUT, SEARCH_NEXT, SEARCH_PREVIOUS, SEARCH_STATUS,
    STATUS, TABLE, TAGS_STATUS, THREADS_STATUS, TREE, TREE_MODEL, USER_THREADS_TOGGLE, VIEW_STATUS,
    VIEW_TOGGLE,
};
use srui_protocol::DEFAULT_MAX_FRAME_SIZE;
use srui_sdk::{
    ColumnSensitivity, ColumnUnit, EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef,
    Tree, Value, Visibility, COLUMNS, COLUMN_SENSITIVITIES, COLUMN_UNITS, ENABLED, KEEP_VISIBLE,
    LABEL, TEXT, VALUE,
};
use srui_semantic_tree::{
    DEFAULT_MAX_CACHED_ITEMS_PER_MODEL, DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION,
    DEFAULT_MAX_MODEL_TREE_DEPTH,
};
use srui_sessiond::{Session, SessionError};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tokio_util::sync::CancellationToken;

/// Sampling interval used unless the operator configures another one.
pub const DEFAULT_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
/// Fastest configurable interval. A shorter one would spend more of the host on
/// scanning it than on running it, and this app is a read-only observer.
pub const MIN_REFRESH_INTERVAL: Duration = Duration::from_millis(50);
/// Slowest configurable interval.
pub const MAX_REFRESH_INTERVAL: Duration = Duration::from_secs(300);

/// Bytes of a transaction's frame that carry no operation payload: the
/// `SruiMessage.transaction` tag and length prefix, and the transaction's own
/// `base_revision`, `new_revision` and `priority` fields. Each of those is one
/// tag byte plus a varint of at most ten bytes, and the length prefix of a frame
/// below 16 MiB needs at most five, so 64 is above every encoding of them. The
/// allowance exists so this module never mistakes payload for frame.
const TRANSACTION_ENVELOPE_BYTES: usize = 64;
/// The client instance a pre-fill's selection is recorded under: no client's,
/// so the first real selection takes it over.
const PREFILL_CLIENT: &[u8] = b"srtop-prefill";

/// How long a button of the Recorded page is disabled once it has come up, or
/// has moved (PX-073-G20): Remove comes up where Stop was, and the next entry
/// where a removed one was, so the second click of a double click would do
/// what nobody asked to, and it can have seen the button it falls on.
pub const MOVED_GUARD: Duration = Duration::from_millis(600);
/// How long the status bar says why a command was not carried out: time to
/// read a sentence, and then the page's own words come back.
pub const NOTICE_FOR: Duration = Duration::from_secs(10);
/// Why a command whose process is not certain is not carried out, and the way on
/// that always works: a click on the row that is already selected reports
/// nothing.
pub const CHANGED_MEANWHILE: &str =
    "The selection has changed: click another row, then the one you mean, and choose again.";
/// Why a tag command whose commit was refused changed nothing.
pub const TAGS_NOT_PUBLISHED: &str =
    "The tags were not changed: the window could not be updated. Choose the command again.";
/// The same for a button of the Recorded page.
pub const ENTRY_CHANGED_MEANWHILE: &str =
    "Nothing more was done: the recordings had changed before this command arrived.";
/// The meter that shows or hides the status bar's leading process count in
/// the dashboard's window.
const PROCESS_COUNT_METER: crate::meters::Meter = crate::meters::Meter::Processes;
/// The shell controls that act on the selected process and are published
/// enabled only while one is selected, in the dashboard's window.
pub const SELECTION_CONTROLS: [NodeId; 2] = [crate::TAG_TOGGLE, crate::TAG_DESCENDANTS];

/// The most operation payload one transaction may carry and still encode into a
/// frame every conforming decoder accepts (§26).
///
/// Derived from the protocol's own frame limit rather than from a number of this
/// app's choosing, so raising or lowering that limit moves this bound with it.
const MAX_TRANSACTION_PAYLOAD_BYTES: usize = DEFAULT_MAX_FRAME_SIZE - TRANSACTION_ENVELOPE_BYTES;

/// Bytes one operation costs a transaction beyond its own body: the
/// `Transaction.operations` tag and length prefix, and the `Operation` oneof tag
/// and length prefix. Every tag here is one byte, and no length below 16 MiB
/// needs more than five varint bytes.
const OPERATION_FRAMING_BYTES: usize = 12;

/// Bytes an operation body costs before its first item: the widest fixed header
/// any operation this module plans carries. `ModelDeleteOp` is the widest at
/// three uint64 fields plus the tag and length prefix of its packed `item_ids`;
/// `SetPropertyOp` carries a node ID and a two-field `PropertyRef` submessage;
/// `ModelInsertOp` and `ModelUpdateOp` carry only a model ID and an index. Every
/// field is a tag byte plus a varint of at most ten, so 48 is above all of them.
const OPERATION_HEADER_BYTES: usize = 48;

/// Bytes one `ModelItem` costs beyond its value: its `items` tag and length
/// prefix, and its `item_id` tag and varint.
const MODEL_ITEM_FRAMING_BYTES: usize = 17;

/// Bytes one item ID costs inside `ModelDeleteOp.item_ids`: a tag byte and a
/// ten-byte varint. That field is packed on the wire, which is smaller still.
const ITEM_ID_BYTES: usize = 11;

/// Bytes one `Value` costs beyond its own body: its oneof tag, which is two
/// bytes for the highest field numbers this module reaches, and a length prefix
/// of at most five.
const VALUE_FRAMING_BYTES: usize = 7;

/// Bytes any `Value` variant that nests no other value occupies at most: the
/// widest is a rectangle's four doubles at nine bytes each, and a 32-byte
/// resource hash is smaller still.
const SCALAR_VALUE_BYTES: usize = 64;

/// Bytes one record property costs beyond its own value: its `properties` tag
/// and length prefix and its two-field `PropertyRef` submessage.
const RECORD_PROPERTY_BYTES: usize = 24;

/// Bytes a catch-up snapshot spends on everything that is not a model row: the
/// `CREATE_MODEL` operation and one `CREATE_NODE` operation per shell node,
/// each with its framing, header and properties (§13, §18).
///
/// The shell's structure — heading, status, table, the summary's nodes, the
/// sort row with its four short-labelled buttons (PX-009), the filter row
/// (PX-010) and the column chooser's row with its thirteen short-labelled
/// buttons (PX-068) — costs a few kilobytes at most; 8 KiB is above every
/// encoding of them and leaves the ceiling insensitive to a later label. The status text and the
/// system summary are what a scan can lengthen, so each is charged separately,
/// at its own fixed reserve ([`STATUS_RESERVE_BYTES`], [`SUMMARY_RESERVE_BYTES`];
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures all
/// three on the snapshot a client is sent).
const SNAPSHOT_SHELL_BYTES: usize = 8192;

/// Bytes one `MODEL_RESET_RANGE` operation of a snapshot costs beyond its items.
/// A snapshot emits one per [`DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION`] rows.
const SNAPSHOT_RANGE_BYTES: usize = OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES;

/// Bytes reserved for everything the status builders can add to a source's own
/// label: every clause they can emit, each stating its widest count, and the
/// widest rejection reason one of them can quote.
///
/// Reserved rather than measured. A status is charged against the snapshot frame
/// before the rows are, so measuring *this tick's* text would let a scan that
/// failed — whose status is the longest this app publishes, because it carries
/// the failure and the retained-row clause — shrink the row budget and evict
/// rows a failed scan is entitled to keep. The allowance is asserted against the
/// real builder, with every count at `usize::MAX`, by
/// `the_reserved_status_allowance_covers_the_longest_status_the_builder_can_emit`.
const MAX_STATUS_CLAUSE_BYTES: usize = 1024;

/// Bytes the published status is charged against the catch-up snapshot frame,
/// whatever this tick's status turns out to say: the widest label a source can
/// publish plus the widest set of clauses a scan can add to it.
const STATUS_RESERVE_BYTES: usize = MAX_PUBLISHED_LABEL_BYTES + MAX_STATUS_CLAUSE_BYTES;

/// Bytes the system summary is charged against the catch-up snapshot frame,
/// whatever it says this tick (PX-007): one `CREATE_NODE` per summary node, each
/// with its fixed properties and every published one at its widest.
///
/// Reserved rather than measured, for the status's reason: the summary travels
/// in the same snapshot as the rows, and its lines are longest exactly when a
/// collector error is being reported, so charging this tick's text would let a
/// failing collector shrink the row budget and delete rows no scan said had
/// ended. Every line is bounded ([`summary::MAX_SUMMARY_TEXT_BYTES`],
/// [`summary::MAX_BAR_DESCRIPTION_BYTES`]), so the widest summary is a constant,
/// and `the_summary_reserve_covers_the_widest_summary_on_the_real_encoder`
/// asserts this allowance against it, on the planner's own accounting and on
/// the protocol's encoder.
const SUMMARY_RESERVE_BYTES: usize = 8 * 1024;

/// Bytes reserved for the command filter input and status in a catch-up snapshot (PX-010):
/// one `TextInput` and one status `Text` with their properties and max query/status lengths.
pub const FILTER_RESERVE_BYTES: usize = 2048;

/// Bytes reserved for the search controls in a catch-up snapshot (PX-011): the
/// row, the search and PID `TextInput`s with their labels and bounded values,
/// the three buttons and the status line at
/// [`crate::search::MAX_SEARCH_STATUS_BYTES`], and the table's promoted
/// selection (one `ItemId` `value`, PX-011-G01). Charged at this fixed reserve,
/// like the status and the filter, so a long search status can never shrink
/// the row budget. `the_shell_status_and_summary_fit_their_snapshot_allowances`
/// measures it with every search value at its widest.
pub const SEARCH_RESERVE_BYTES: usize = 4096;

/// Bytes reserved for the user filter and PID set in a catch-up snapshot
/// (PX-012): the row, the two buttons, the user and PID-set `TextInput`s with
/// their labels, descriptions and values at [`crate::owner::MAX_OWNER_INPUT_BYTES`]
/// and [`crate::owner::MAX_PID_SET_INPUT_BYTES`], and the status line at
/// [`crate::owner::MAX_OWNER_STATUS_BYTES`]. Charged at this fixed reserve, so
/// a long status can never shrink the row budget;
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures it
/// with every value at its widest.
pub const OWNER_RESERVE_BYTES: usize = 4096;

/// Bytes reserved for the selected-process inspector in a catch-up snapshot
/// (PX-013): its Column with its description, and four status `Text`s, each
/// at [`crate::inspector::MAX_INSPECTOR_LINE_BYTES`] plus the cut mark, and
/// the history line (PX-090) at [`crate::history::MAX_HISTORY_LINE_BYTES`].
/// Charged at this fixed reserve, so a long name or a long line can never
/// shrink the row budget;
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures it
/// with every line at its widest.
pub const INSPECTOR_RESERVE_BYTES: usize = 6144;

/// Bytes reserved for the inspector's command-line view in a catch-up snapshot
/// (PX-014): one `RichText` with its label, description and read-only flag,
/// and its text at [`crate::command::MAX_COMMAND_TEXT_BYTES`]. Charged at this
/// fixed reserve, so a long command line can never shrink the row budget;
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures it
/// with the text at its widest.
pub const COMMAND_RESERVE_BYTES: usize = 10_240;

/// Bytes reserved for the sampling controls in a catch-up snapshot (PX-015):
/// the row, the Pause view/Resume view, Refresh now and Apply interval
/// buttons, the interval `TextInput` with its label, placeholder, description
/// and a value of at most [`crate::sampling::MAX_INTERVAL_INPUT_BYTES`], and
/// the status line at [`crate::sampling::MAX_SAMPLING_STATUS_BYTES`]. Charged
/// at this fixed reserve, so a long sampling status can never shrink the row
/// budget; `the_shell_status_and_summary_fit_their_snapshot_allowances`
/// measures it with every value at its widest.
pub const SAMPLING_RESERVE_BYTES: usize = 2048;

/// Bytes reserved for the follow controls in a catch-up snapshot (PX-017):
/// the row, the "Follow selected process" `Toggle` with its label,
/// description, shortcut and value, and the status line at
/// [`crate::follow::MAX_FOLLOW_STATUS_BYTES`], and the table's `keep_visible`
/// hint (one `ItemId`, PX-017-G01). Charged at this fixed reserve, so a long
/// follow status can never shrink the row budget;
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures it
/// with the status at its widest.
pub const FOLLOW_RESERVE_BYTES: usize = 2048;

/// Bytes reserved for the view switch and the process tree in a catch-up
/// snapshot (PX-018): the row, the "Show process tree" `Toggle` with its
/// label, description, shortcut and value, the view status at
/// [`MAX_VIEW_STATUS_BYTES`], the tree's `CREATE_MODEL`, and the `Tree` node
/// with its label, headings, selection mode, visibility, shortcut, promoted
/// selection and `keep_visible` hint. Charged at this fixed reserve in both
/// views, so switching views never changes the row budget's overheads;
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures it.
pub const VIEW_RESERVE_BYTES: usize = 4096;

/// The longest view status, before the cut mark (PX-018).
pub const MAX_VIEW_STATUS_BYTES: usize = 512;
/// The thread controls' allowance in the catch-up snapshot (PX-019): the
/// row, the two checkboxes with their fixed labels and descriptions, and the
/// threads status at its widest. Charged at this fixed reserve, never at the
/// status's current length.
pub const THREADS_RESERVE_BYTES: usize = 4096;
/// The tag controls' allowance in the catch-up snapshot (PX-020): the row,
/// the three buttons with their fixed labels, descriptions and shortcuts,
/// and the tags status at [`crate::tags::MAX_TAGS_STATUS_BYTES`] plus the
/// cut mark. Charged at this fixed reserve, never at the status's current
/// length.
pub const TAGS_RESERVE_BYTES: usize = 4096;
/// The action controls' allowance in the catch-up snapshot (PX-028): the
/// row, the three buttons with their fixed labels and descriptions, the
/// Confirm label at [`crate::actions::MAX_CONFIRM_LABEL_BYTES`], the
/// actions status at [`crate::actions::MAX_ACTIONS_STATUS_BYTES`], the
/// observed outcome at [`crate::actions::MAX_OBSERVED_BYTES`] (PX-031) and
/// Prepare's description at
/// [`crate::actions::MAX_PREPARE_DESCRIPTION_BYTES`] (PX-031-G01), each
/// with the cut mark. Charged whether or not the instance was started with
/// `--actions`, so the controls never change which rows fit.
pub const ACTIONS_RESERVE_BYTES: usize = 4096;

/// What the saved views' controls are charged in the row ceiling (PX-069):
/// the row, every slot button with a name at
/// [`crate::settings::MAX_VIEW_NAME_BYTES`] and its description, the name
/// field holding [`crate::saved_views::MAX_NAME_INPUT_BYTES`], the four
/// buttons and the status at [`crate::saved_views::MAX_VIEWS_STATUS_BYTES`].
/// Charged whether or not the instance has a settings store, so the controls
/// never change which rows fit.
pub const SAVED_VIEWS_RESERVE_BYTES: usize = 6144;

/// What the Live/History view is charged in the row ceiling (PX-091), only
/// once it is installed: its column, rows, buttons with their labels and
/// descriptions, the status at [`crate::history_view::MAX_STATUS_BYTES`],
/// the table with its headings, and [`crate::history_view::MAX_ROWS`] rows
/// of every cell at [`crate::history_view::MAX_CELL_BYTES`]; and the
/// comparison (PX-092): its row, two buttons, its status at the same bound,
/// and its table with as many rows of as many cells at the same bound.
/// `the_widest_history_view_fits_its_reserve` measures it on the encoder
/// (15,748 bytes).
pub const HISTORY_VIEW_RESERVE_BYTES: usize = 20_480;

/// What the threshold alerts list is charged in the row ceiling (PX-093),
/// only once it is installed: its column, the status at
/// [`crate::alerts_view::MAX_STATUS_BYTES`], the two tables with their
/// headings, [`crate::alerts::MAX_ALERT_RULES`] rule rows and
/// [`crate::alerts::MAX_ALERTS`] alert rows of every cell at
/// [`crate::alerts_view::MAX_CELL_BYTES`].
/// `the_widest_alerts_view_fits_its_reserve` measures it on the encoder
/// (31,778 bytes).
pub const ALERTS_VIEW_RESERVE_BYTES: usize = 36_864;

/// What the explanations view is charged in the row ceiling (PX-096), only
/// once it is installed: its column, the status at
/// [`crate::explain_view::MAX_STATUS_BYTES`], its tables with their
/// headings, the fixed definition and guide rows,
/// [`crate::explain::MAX_SUMMARIES`] summary rows of every cell at
/// [`crate::explain_view::MAX_CELL_BYTES`] and
/// [`crate::explain::MAX_OBSERVATIONS`] observation rows of every cell at
/// [`crate::explain_view::MAX_OBSERVATION_CELL_BYTES`].
/// `the_widest_explanations_view_fits_its_reserve` measures it on the
/// encoder (48,274 bytes, the guide's table included).
pub const EXPLAIN_VIEW_RESERVE_BYTES: usize = 53_248;

/// Bytes reserved for the meter layout controls in a catch-up snapshot
/// (PX-070): their row, the twenty-three buttons with their widest labels and
/// descriptions, and the layout status at
/// [`crate::meters::MAX_METERS_STATUS_BYTES`]. Charged at this fixed reserve
/// whatever the layout is, so a layout change never moves the row ceiling;
/// `the_shell_status_and_summary_fit_their_snapshot_allowances` measures it.
/// The summary's own nodes, in any layout, stay inside
/// [`SUMMARY_RESERVE_BYTES`]: no layout publishes more of them than the
/// default does.
pub const METERS_RESERVE_BYTES: usize = 6144;

/// Bytes reserved for the memory detail in a catch-up snapshot (PX-054): its
/// column and its five lines, each at [`summary::MAX_SUMMARY_TEXT_BYTES`].
/// Charged at this fixed reserve whatever the lines say, for the summary's
/// reason: a detail that grew because a figure failed must not shrink the
/// row budget. `the_shell_status_and_summary_fit_their_snapshot_allowances`
/// measures it on the protocol's encoder.
pub const MEMORY_DETAIL_RESERVE_BYTES: usize = 4096;

/// What every row's tag cell is charged in the row ceiling (PX-020): an
/// untagged, empty cell, whether the row is tagged or not, so tagging or
/// untagging a row never changes which rows fit.
const TAG_CELL_BYTES: usize = VALUE_FRAMING_BYTES;

/// What the tagged cells add beyond [`TAG_CELL_BYTES`] at most, reserved once
/// in the catch-up snapshot (PX-020): at most [`crate::tags::MAX_TAGGED`]
/// rows are tagged, each tag cell that many bytes longer than an empty one.
pub const TAG_CELLS_RESERVE_BYTES: usize = crate::tags::MAX_TAGGED * crate::tags::TAGGED_CELL.len();

/// What a model item of the process tree carries beyond a table row's: the
/// two standard item properties `tree_depth` and `descendant_count`, each a
/// property record holding one unsigned integer (PX-018).
const TREE_ITEM_PROPERTIES_BYTES: usize =
    2 * (RECORD_PROPERTY_BYTES + VALUE_FRAMING_BYTES + SCALAR_VALUE_BYTES);

/// The view status while the table is shown (PX-018).
pub const TABLE_VIEW_STATUS: &str =
    "View: process table · Show process tree arranges the same processes under their parents";
/// The view status of a shell that collects nothing (PX-018).
pub const UNCOLLECTED_VIEW_STATUS: &str = "View disabled: process collection not started";

/// Which collection shows the processes (PX-018): the table, or the process
/// tree. Exactly one is shown and holds rows; the other's model is empty, so a
/// catch-up snapshot never carries the collection twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Table,
    Tree,
}

impl ViewMode {
    /// The collection node of this view.
    pub fn node(self) -> NodeId {
        match self {
            Self::Table => TABLE,
            Self::Tree => TREE,
        }
    }

    /// The model the collection node references.
    pub fn model(self) -> ModelId {
        match self {
            Self::Table => MODEL,
            Self::Tree => TREE_MODEL,
        }
    }
}

/// Bytes one `CLEAR_PROPERTY` settlement adds when a commit removes the
/// promoted row (PX-011-G01) or the hinted row (PX-017-G01): a clear carries
/// no value.
const PROMOTION_CLEAR_BYTES: usize = OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES;

/// The most of a rejection reason the status quotes. The reason is this app's
/// own error text, not a record's, and it is bounded all the same so that the
/// status stays inside [`MAX_STATUS_CLAUSE_BYTES`] whatever a later error says.
const MAX_REJECTION_BYTES: usize = 128;

/// The most rows this app ever publishes, however a scan degrades and however
/// long it stays degraded (§26; PX-004 review round 7).
///
/// The frame ceiling bounds a collection of *wide* rows, and the scan's own
/// ledgers bound the identities one scan can leave uncertain — but a ledger that
/// overflows reports itself unenumerable, and a scan that cannot enumerate its
/// uncertainty keeps every absent row. Short rows fit a frame in their tens of
/// thousands, so without a bound on the rows carried forward, ordinary churn on
/// a host whose ledger overflows grows the collection past the model's own §26
/// cached-item limit, after which every insert is refused and no refresh can
/// converge again. This is that bound, and it is a bound on the published
/// collection rather than on one scan's memory, so no ledger, issue list or
/// retention decision can lift it.
pub const MAX_PUBLISHED_ROWS: usize = DEFAULT_MAX_CACHED_ITEMS_PER_MODEL;
const _: () = assert!(MAX_PUBLISHED_ROWS <= DEFAULT_MAX_CACHED_ITEMS_PER_MODEL);

/// An upper bound on the bytes `value` occupies inside an encoded operation,
/// its own tag and length prefix included.
///
/// A string is charged its encoded UTF-8 length, never its character count: the
/// display name in a row is bounded in characters, and one character encodes to
/// as many as four bytes. Lists and records recurse; every other variant nests
/// nothing and fits in [`SCALAR_VALUE_BYTES`].
fn value_wire_bytes(value: &Value) -> usize {
    VALUE_FRAMING_BYTES
        + match value {
            Value::String(text) => text.len(),
            Value::List(values) => values.iter().map(value_wire_bytes).sum(),
            Value::Record(record) => {
                RECORD_PROPERTY_BYTES
                    + record
                        .properties
                        .iter()
                        .map(|property| RECORD_PROPERTY_BYTES + value_wire_bytes(&property.value))
                        .sum::<usize>()
            }
            _ => SCALAR_VALUE_BYTES,
        }
}

/// An upper bound on the bytes one row occupies inside a `MODEL_INSERT` or
/// `MODEL_UPDATE` operation.
pub(crate) fn row_wire_bytes(row: &Row) -> usize {
    MODEL_ITEM_FRAMING_BYTES
        + value_wire_bytes(&row.value)
        + row.tree.as_ref().map_or(0, |_| TREE_ITEM_PROPERTIES_BYTES)
}

/// What one refresh published.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refreshed {
    pub inserted: usize,
    pub deleted: usize,
    pub updated: usize,
    /// Rows that changed place and kept their item identity (PX-009): each is
    /// deleted and reinserted under its own item ID in one transaction, and is
    /// counted here rather than in `inserted` or `deleted`.
    pub moved: usize,
    /// Rows the scan did not confirm and that were kept rather than deleted.
    pub retained: usize,
    /// Rows the scan did not confirm and that were dropped anyway, because
    /// carrying them would publish more than [`MAX_PUBLISHED_ROWS`] rows.
    pub evicted: usize,
    /// Rows this app declined to publish because the resulting collection would
    /// not fit in one catch-up snapshot frame, or would hold more rows than a
    /// model may cache (§18, §26).
    pub truncated: usize,
    pub status_changed: bool,
    /// Summary properties this refresh set or cleared (PX-007).
    pub summary: usize,
    /// Transactions that published the disk activity section (PX-055),
    /// counted in `transactions` too.
    pub disks: usize,
    /// Transactions that published the network activity section (PX-056),
    /// counted in `transactions` too.
    pub network: usize,
    /// Sort-button labels a sort request set (PX-009), filter controls
    /// (PX-010), and the table headings and chooser buttons a column layout
    /// change set (PX-068).
    pub controls: usize,
    /// Transactions this refresh committed. Zero means the snapshot held no
    /// user-visible change and nothing was sent.
    pub transactions: usize,
}

impl Refreshed {
    pub fn published(&self) -> bool {
        self.transactions > 0
    }
}

/// The rows, status and summary this session has published, and the identity
/// allocator that owns the rows' item IDs.
pub struct ProcessView {
    ids: SessionItemIds,
    unfiltered_rows: Vec<Row>,
    rows: Vec<Row>,
    status: String,
    filter_status: String,
    /// The summary's properties as the client holds them (PX-007): only the
    /// nodes the meter layout publishes (PX-070).
    summary: summary::Properties,
    /// The latest summary for every summary node, whatever the meter layout
    /// shows (PX-070): what a meter that is shown again is created with.
    /// Server-side memory only.
    summary_full: summary::Properties,
    /// The published meter layout (PX-070).
    meters: MeterLayout,
    /// The last successful sample, which the summary shows until another
    /// replaces it. Server-side memory only: what reaches the wire is
    /// `summary`.
    sample: Option<Sample>,
    /// The most rows this view publishes: [`MAX_PUBLISHED_ROWS`], further
    /// lowered to whatever this session's store will cache.
    published_limit: usize,
    /// The order the collection is published in (PX-009), or `None` until the
    /// first sort request: the source's own order, as before sorting existed.
    /// Every refresh publishes its target in this order, so a snapshot sampled
    /// before a newer request is still published in the newer order.
    sort: Option<SortOrder>,
    /// The active committed filter query (PX-010).
    committed_filter: FilterQuery,
    /// Generation of the active committed filter query (PX-010).
    committed_generation: FilterGeneration,
    /// Counter allocating monotonic generations for staged queries (PX-010).
    filter_generation: FilterGeneration,
    /// Currently staged pending filter awaiting commit (PX-010).
    pending_filter: Option<PendingFilter>,
    /// The visible columns the table's headings and every row's cells are
    /// published in (PX-068). Every refresh projects its rows in it.
    columns: ColumnLayout,
    /// The server's search state (PX-011): query, PID field and the current
    /// match, held by item ID.
    search: Search,
    /// The search controls as the client holds them (PX-011).
    search_published: SearchView,
    /// Item IDs of the server-side rows the latest scan did not confirm (they
    /// are retained from an earlier scan). Bounded by the collection, which is
    /// bounded by [`MAX_PUBLISHED_ROWS`]; replaced, never grown, on every
    /// refresh. A PID jump never selects one of these (PX-011).
    unconfirmed: HashSet<ItemId>,
    /// The table's promoted selection (PX-011-G01) as the store holds it after
    /// the last commit: set only by an explicit search, withdrawn by a follow
    /// retarget that names another process (PX-017), cleared by settlement
    /// when its row leaves the model.
    promoted: Option<ItemId>,
    /// The table's `keep_visible` hint (PX-017-G01) as the store holds it
    /// after the last commit: the followed process while follow is on (PX-017),
    /// cleared by settlement when its row leaves the model.
    keep_visible: Option<ItemId>,
    /// Follow selected process (PX-017).
    follow: Follow,
    /// The follow controls as the client holds them (PX-017).
    follow_published: FollowView,
    /// The user filter, the PID set and the account-name cache (PX-012).
    owner: OwnerFilter,
    /// The user-filter controls as the client holds them (PX-012).
    owner_published: OwnerView,
    /// The selected-process inspector's target, generation and details, and
    /// its detail worker once installed (PX-013).
    inspector: Inspector,
    /// The inspector's lines as the client holds them (PX-013).
    inspector_published: InspectorView,
    /// The interval, the pause state and the refresh loop's requests (PX-015).
    sampling: Sampling,
    /// The sampling controls as the client holds them (PX-015).
    sampling_published: SamplingView,
    /// Which collection shows the processes (PX-018), as the store holds it
    /// after the last commit. `rows` are that collection's model, in its
    /// index order: the table's rows in the active order, or the tree's
    /// preorder.
    mode: ViewMode,
    /// What the latest scan could not see (PX-018), which explains an absent
    /// parent. Replaced, never grown, by every sample.
    gaps: ScanGaps,
    /// The tree items each client last reported collapsed (PX-018), through
    /// `EXPANSION_CHANGED`, by the client instance that reported them.
    /// Disclosure is each client's own (§22.5): this is only what the server
    /// was told, used to say when a followed or selected process is hidden
    /// under a collapsed parent on the client whose selection it is
    /// (`holder`). A client that never reported is all expanded, as a fresh
    /// `OutlineCollectionAdapter` is. Bounded by the published rows and
    /// [`MAX_DISCLOSURE_CLIENTS`], pruned to the rows on every publication;
    /// emptied with the tree.
    disclosure: Disclosure,
    /// Whose selection the inspector and follow describe (PX-018): the client
    /// that reported it, or every client for a promotion made in process.
    /// Only that client's disclosure can hide it.
    holder: Holder,
    /// The latest revealing promotion committed in the tree (PX-018, Codex
    /// review round 5): every client applies it after the reports it sent
    /// before it, and expands the collapsed parents above its match then.
    revealing: Option<Revealing>,
    /// The §26 `max_model_tree_depth` the tree is arranged under (PX-018): the
    /// store's own limit, at most the wire default every client enforces.
    tree_levels: usize,
    /// The view status as the client holds it (PX-018).
    view_status: String,
    /// What the status line is built from (PX-004, PX-018): the source's own
    /// label and the last scan's report, and the counts last stated. A
    /// republish that changes which rows are shown — a view switch, a sort, a
    /// filter — restates the status from these with its own row counts, so a
    /// row the ceiling newly leaves out is counted in that commit, not only at
    /// the next sample.
    status_source: String,
    status_scan: ScanReport,
    status_counts: RefreshCounts,
    /// Which tasks the collection holds (PX-019): user threads and kernel
    /// threads, each shown or hidden. Session-wide, like the filters.
    threads: ThreadSettings,
    /// The thread controls as the client holds them (PX-019).
    threads_published: ThreadsView,
    /// What the last accepted sample said about user threads (PX-019).
    /// Replaced, never grown, by every sample.
    thread_report: ThreadReport,
    /// The tagged process instances and the historical tags (PX-020).
    /// Bounded by the collection and [`crate::tags::MAX_HISTORICAL_TAGS`].
    tags: Tags,
    /// The tags status as the client holds it, with the generation it states
    /// (PX-020).
    tags_published: TagsView,
    /// The counts the tags status the client holds states (PX-020): those of
    /// the last row publication whose plan committed through its tags status,
    /// its rows and view before it. A plan that committed its rows but not
    /// its tags status leaves the earlier counts, which match the status the
    /// client still shows rather than its rows; the next accepted sample or
    /// republish restates both. What a change that republishes no row (a
    /// scan that could not read the process list, a late detail read) states
    /// the tags status with. Re-deriving it then would arrange the
    /// tree from a generation whose every row is unconfirmed, which is not
    /// the one the client holds (PX-021, verification of PR #107's review).
    tag_counts: TagCounts,
    /// The tombstones of watched processes that left the collection (PX-021),
    /// bounded by count, age and bytes.
    last_seen: LastSeen,
    /// The monotonic clock tombstones age by (PX-021): injected, so a test
    /// drives their expiry exactly.
    clock: Arc<dyn MonotonicClock>,
    /// The sample time of the scan whose confirmations `unconfirmed` is the
    /// complement of: when every confirmed row was last observed (PX-021).
    confirmed_at: SystemTime,
    /// For each row in `unconfirmed`, the sample time of the last scan that
    /// listed it (PX-021). Bounded by `unconfirmed`; replaced with it.
    unconfirmed_since: HashMap<ItemId, SystemTime>,
    /// The action gate whose controls follow this view's sampling state
    /// (PX-028): set by [`crate::install_actions`]. Lock order is always this
    /// view, then the gate.
    actions: Option<crate::actions::SharedActions>,
    /// How many samples this view has applied since the first (PX-031), so
    /// the gate can tell a scan sampled after a request from one that may
    /// have been taken before it.
    scans: u64,
    /// How many deadline-timer observations the loop made (PX-031): a
    /// counter only, never reset, for the bound a test checks.
    observation_rechecks: std::sync::atomic::AtomicU64,
    /// Wakes the refresh loop when the action gate starts watching a
    /// request (PX-031, verification round 3 F1): its own notify, so it
    /// never consumes or stands in for a sampling wake.
    observation_wake: Arc<tokio::sync::Notify>,
    /// The disk activity section as the client holds it (PX-055).
    disks: crate::disks::DiskView,
    /// The network activity section as the client holds it (PX-056).
    network: crate::network::NetworkView,
    /// Whether the last applied scan was a successful sample whose disk
    /// and network figures are not yet published (PX-055, PX-056): set
    /// where the summary accepts a sample, so the sections show the same
    /// sample as the summary, and a failed or rejected scan keeps them as
    /// they are.
    disks_due: bool,
    /// The opt-in history of the watched processes and the host summary
    /// (PX-090), or `None` while it is off. Server-side memory only, bounded
    /// by [`crate::history`]; its one wire presence is the inspector's
    /// history line.
    history: Option<History>,
    /// The host dashboard and drill-down (PX-073-G01), once installed.
    /// Server-side metadata only: the samples live in the store's models.
    dashboard: Option<crate::dashboard::Dashboard>,
    /// Whether the last applied scan still has to reach the dashboard, and
    /// whether it was a successful sample (`false`: a collector error).
    dashboard_due: Option<bool>,
    /// The deadline (monotonic instant) at or past which the stale timer
    /// fired and marked nothing: that deadline alone no longer arms the
    /// timer, so it can never spin, while any other deadline does
    /// (PX-073-G01, Codex review of PR #139).
    dashboard_quiet: Option<Duration>,
    /// The device rows a client last reported selected in the disk and the
    /// network tables (PX-073-G03), by [`crate::panel_layout::device_slot`]:
    /// resolved against the rows this view published whenever they are
    /// used, so a row that left selects nothing.
    device_selection: [Option<ItemId>; 2],
    /// The row each device table has selected on the client, as far as the
    /// server knows: what a client reported last, or what was promoted since
    /// ([`Self::sync_devices`]).
    device_reported: [Option<ItemId>; 2],
    /// What the window states of the samples: the record of what committed.
    stated: Stated,
    /// What each client shows selected, and what the window's inspector said:
    /// what a command is about ([`Self::aim`]).
    selections: Selections,
    said: Said,
    /// Why the last command was not carried out, and when that was: what the
    /// status bar says for [`NOTICE_FOR`].
    notice: Option<(String, Duration)>,
    /// Whether the Terminate sheet is to be dismissed and the commit that
    /// dismisses it was refused: the next publication tries again.
    question_leaving: bool,
    /// Per device table, the newest promotion the server made: its revision,
    /// and what a client shows selected once it applied it and what followed.
    device_stated: [Option<(u64, Option<ItemId>)>; 2],
    /// Whether the window's last publication failed and is still due, and
    /// whether a device table's selection is.
    window_due: bool,
    devices_due: bool,
    /// The panel layout of the saved view applied last while no dashboard
    /// is installed (PX-073-G03): what a view saved then keeps, so a run
    /// without `--dashboard` never resets a saved layout to the default.
    carried_panels: crate::panel_layout::PanelLayout,
    /// Whether the graph band and the inspectors are shown, as the saved
    /// view applied last asked, while no dashboard is installed
    /// (PX-073-G16): kept so a view saved next keeps it.
    carried_window: (bool, bool),
    /// What the button of each place of the Recorded page was last published
    /// to do (PX-073-G20).
    recording_offers: [Offered; crate::history::MAX_RECORDINGS],
    /// Whether a change to the recordings is not published in full yet: a
    /// refused commit, tried again without waiting for a sample.
    recordings_due: bool,
    /// The watched process instances ([`Self::watching`]) whose exit was
    /// established, by the evidence of a scan or by a detail read, and when:
    /// the one place that says so to the history, the recording control and
    /// its caption. Independent of the tombstones, which are bounded in
    /// number and age; kept while the instance is watched.
    exits: Vec<(ProcessKey, Departure, Duration)>,
    /// The Live/History view (PX-091), once installed: its mode, chosen
    /// time and published controls and rows, bounded by
    /// [`crate::history_view::MAX_ROWS`].
    history_view: Option<crate::history_view::HistoryView>,
    /// The threshold rules and their alerts (PX-093), when srtop was
    /// started with `--alert-rule`: server-side, bounded by
    /// [`crate::alerts`], evaluated on every scan this view accepts.
    alerts: Option<crate::alerts::Alerts>,
    /// The alerts list (PX-093), installed with the rules.
    alerts_view: Option<crate::alerts_view::AlertsView>,
    /// The explanations view (PX-096), when srtop was started with
    /// `--explanations` or `--guided-demo`: summaries of the history above.
    explain_view: Option<crate::explain_view::ExplainView>,
}

/// What a recording button does (PX-073-G20): the control of the selected
/// process starts and stops, the buttons of the Recorded page stop and remove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordingAct {
    Start,
    Stop,
    Remove,
}

/// What a button of the Recorded page offers, and for what: the process instance, which
/// of its recordings ([`crate::history::Recorded::generation`]), and where
/// the button stands in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordingOffer {
    act: RecordingAct,
    key: ProcessKey,
    generation: u64,
    place: usize,
}

/// An offer as it was published: the revision a client has to have applied to
/// have read it, and when that was. Its button is published enabled once it
/// has stood for [`MOVED_GUARD`]; `ready` is whether it is.
#[derive(Debug, Clone, Default)]
struct Offered {
    offer: Option<RecordingOffer>,
    revision: u64,
    at: Duration,
    ready: bool,
}

/// The rows every active filter keeps, and what the filters' controls say
/// about them (PX-010, PX-012).
struct Visible {
    /// The kept rows, bounded to what one snapshot can carry.
    rows: Vec<Row>,
    /// How many rows every filter keeps, before that bound.
    matched: usize,
    /// Of `matched`, the process rows (PX-019): what the user filter and the
    /// summary count, which never count a thread.
    matched_processes: usize,
    /// How many rows the thread controls let the collection hold, before any
    /// filter (PX-019): the text filter's total.
    total: usize,
    /// How many kept rows the bound left out.
    truncated: usize,
    /// Whether any filter is active.
    restricted: bool,
    /// Whether the user filter or the PID set is active.
    beyond_text: bool,
    owner: OwnerView,
    /// What the published forest holds, in the tree view (PX-018).
    forest: Option<ForestSummary>,
    /// Where the tagged processes the rows do not show are (PX-020).
    tags: TagCounts,
}

/// Why a column layout request was not published (PX-068).
#[derive(Debug)]
pub enum ColumnsError {
    /// The request is not a layout; nothing was committed.
    Layout(LayoutError),
    /// A transaction failed; the view holds what did commit.
    Session(SessionError),
}

impl std::fmt::Display for ColumnsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Layout(error) => write!(formatter, "not a column layout: {error}"),
            Self::Session(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for ColumnsError {}

impl From<SessionError> for ColumnsError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

/// The table's headings for `layout`: each visible column's catalogued
/// heading, in the layout's order, so a heading always names the cell beneath
/// it (PX-042, PX-068).
pub fn column_headings(layout: &ColumnLayout) -> Vec<Value> {
    layout
        .fields()
        .iter()
        .map(|field| Value::String(field.heading().into()))
        // The tag column follows the chosen columns (PX-020).
        .chain(std::iter::once(Value::String(
            crate::tags::TAG_HEADING.into(),
        )))
        .collect()
}

impl ProcessView {
    fn published(&mut self) -> Published<'_> {
        Published {
            rows: &mut self.rows,
            status: &mut self.status,
            summary: &mut self.summary,
            sort: &mut self.sort,
            filter_status: &mut self.filter_status,
            columns: &mut self.columns,
            search: &mut self.search_published,
            promoted: &mut self.promoted,
            selections: &mut self.selections,
            keep_visible: &mut self.keep_visible,
            owner: &mut self.owner_published,
            inspector: &mut self.inspector_published,
            sampling: &mut self.sampling_published,
            follow: &mut self.follow_published,
            mode: &mut self.mode,
            view_status: &mut self.view_status,
            threads: &mut self.threads_published,
            tags: &mut self.tags_published,
        }
    }

    /// This store's mutation bounds for a plan that may remove rows. While the
    /// table holds a promoted selection (PX-011-G01) or a `keep_visible` hint
    /// (PX-017-G01), the SDK's settlement adds one `CLEAR_PROPERTY` for each
    /// to the transaction that removes its row, and those operations count
    /// against the same operation and frame bounds, so one operation and its
    /// bytes are left free for each.
    fn planning_limits(&self, session: &Session) -> (usize, usize, usize) {
        let (batch, max_ops) = mutation_limits(session);
        let held = usize::from(self.promoted.is_some()) + usize::from(self.keep_visible.is_some());
        (
            batch,
            max_ops.saturating_sub(held).max(1),
            MAX_TRANSACTION_PAYLOAD_BYTES - held * PROMOTION_CLEAR_BYTES,
        )
    }

    /// Publishes the shell and the first snapshot in one transaction, and keeps
    /// the state a later [`Self::refresh`] diffs against. The sampling
    /// controls state [`DEFAULT_REFRESH_INTERVAL`].
    pub fn start(
        session: &Session,
        source: &mut impl ProcessSource,
    ) -> Result<(Self, ProcessSnapshot), Box<dyn std::error::Error>> {
        Self::start_with_interval(session, source, DEFAULT_REFRESH_INTERVAL)
    }

    /// [`Self::start`], with the sampling controls stating `interval` from
    /// the first transaction (PX-015), so a loop polling at that interval
    /// publishes nothing to adopt it.
    pub fn start_with_interval(
        session: &Session,
        source: &mut impl ProcessSource,
        interval: Duration,
    ) -> Result<(Self, ProcessSnapshot), Box<dyn std::error::Error>> {
        let sampling = Sampling::new(interval.clamp(MIN_REFRESH_INTERVAL, MAX_REFRESH_INTERVAL));
        let source_status = source.status_text().to_string();
        let snapshot = source.snapshot();
        let mut ids = SessionItemIds::default();
        // The shell starts in the default layout (PX-068).
        let columns = ColumnLayout::default();
        let unfiltered_rows = ids.project(&snapshot, &columns)?;
        // The thread controls start at their defaults (PX-019): no thread row
        // is shown, whatever the first sample read, and the kernel's are.
        let threads = ThreadSettings::default();
        let thread_report = ThreadReport::of(&snapshot.threads);
        // The user filter starts at every visible user, and its cache starts
        // naming the daemon's own account at once (PX-012).
        let owner = OwnerFilter::new(&source.accounts());
        let committed_filter = FilterQuery::default();
        // Both bounds are this store's as well as the protocol's: a session
        // minted with a lower cached-item limit publishes fewer rows, never rows
        // its own store would refuse.
        let published_limit = session
            .with_store(|store| MAX_PUBLISHED_ROWS.min(store.limits().max_cached_items_per_model));
        // The start path is exactly the attach path the ceiling exists for: the
        // first publication is one transaction, and every client that attaches
        // later is brought up by one snapshot of this same model. The status is
        // charged its fixed reserve, never its current length, so the rows that
        // fit do not depend on what this tick's status happens to say.
        let mut rows: Vec<Row> = unfiltered_rows
            .iter()
            .filter(|row| threads::admits(threads, row))
            .cloned()
            .collect();
        let truncated = bound_to_publishable_collection(&mut rows, published_limit, 0);
        let status_counts = RefreshCounts {
            truncated,
            ..RefreshCounts::default()
        };
        let status = refresh_status(&source_status, &snapshot, &status_counts);
        debug_assert!(status.len() <= STATUS_RESERVE_BYTES);
        // The first sample is shown if it is one; a first scan that could not
        // list its processes publishes a collector error and no figure.
        let (sample, error) = match Sample::of(&snapshot) {
            Ok(sample) => (Some(sample), None),
            Err(error) => (None, Some(error)),
        };
        let summary_full = summary::properties(&summary::summarize(&summary::State::Collecting {
            last: sample.as_ref(),
            error,
            source: &snapshot.source,
            filter_matches: None,
        }));
        // The disk activity section (PX-055) shows the first sample's disk
        // figures, or that nothing was sampled.
        let disk_target = match &sample {
            Some(sample) => crate::disks::target(&sample.system.disks),
            None => crate::disks::unsampled(),
        };
        let disk_batch = session.with_store(|store| {
            store
                .limits()
                .max_items_per_model_operation
                .clamp(1, srui_semantic_tree::DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION)
        });
        let (disks, disk_model, disk_nodes) =
            crate::disks::DiskView::start(disk_target, disk_batch);
        // The network activity section (PX-056) likewise.
        let network_target = match &sample {
            Some(sample) => crate::network::target(&sample.system.network),
            None => crate::network::unsampled(),
        };
        let (network, network_model, network_nodes) =
            crate::network::NetworkView::start(network_target, disk_batch);
        // The shell starts in the default meter layout (PX-070); a saved view
        // may change it once the first snapshot is published.
        let meters = MeterLayout::default();
        let summary = meters.properties(&summary_full, &summary::Properties::new());
        let owner_published = {
            let scope = owner.scope(&unfiltered_rows, &committed_filter);
            let shown = rows.iter().filter(|row| !row.key.is_thread()).count();
            owner.view(&scope, &unfiltered_rows, shown, shown + truncated)
        };
        let threads_published = ThreadsView {
            status: threads::status(
                threads,
                thread_report,
                ThreadCounts::of(&unfiltered_rows),
                false,
            ),
            user: threads.user,
            kernel: threads.kernel,
        };
        // Nothing starts tagged (PX-020).
        let tags = Tags::default();
        let last_seen = LastSeen::default();
        let tags_published = TagsView {
            status: tags.status(TagCounts::default(), &last_seen),
            generation: tags.generation(),
        };
        initialize_rows(
            session,
            rows.iter().map(Row::to_model_item).collect(),
            rows.len() + truncated,
            &status,
            &summary,
            &owner_published,
            true,
            Some(&sampling),
            &threads_published.status,
            &tags_published.status,
            (
                &[disk_model, network_model].concat(),
                &[disk_nodes, network_nodes].concat(),
            ),
        )?;
        let sampling_published = sampling.view();
        ids.retain(&unfiltered_rows);
        let committed_generation = FilterGeneration::INITIAL;
        let filter_status = committed_filter.format_committed_status(
            committed_generation,
            rows.len(),
            rows.len() + truncated,
            rows.len() + truncated,
        );
        // The first scan's rows and figures are in the commit above.
        let stated = Stated {
            processes: sample.as_ref().map(|sample| {
                StatedProcesses::of(
                    sample,
                    unfiltered_rows.iter().map(|row| row.item_id).collect(),
                )
            }),
            ..Stated::default()
        };
        Ok((
            Self {
                ids,
                unfiltered_rows,
                rows,
                status,
                filter_status,
                summary,
                summary_full,
                meters,
                sample,
                published_limit,
                sort: None,
                committed_filter,
                committed_generation,
                filter_generation: FilterGeneration::INITIAL,
                pending_filter: None,
                columns,
                search: Search::default(),
                search_published: SearchView::initial(true),
                unconfirmed: HashSet::new(),
                promoted: None,
                keep_visible: None,
                follow: Follow::default(),
                follow_published: FollowView::initial(true),
                owner,
                owner_published,
                inspector: Inspector::default(),
                inspector_published: InspectorView::initial(true),
                sampling,
                sampling_published,
                mode: ViewMode::Table,
                gaps: ScanGaps::of(&snapshot),
                disclosure: Disclosure::default(),
                holder: Holder::Every,
                revealing: None,
                tree_levels: session.with_store(|store| {
                    store
                        .limits()
                        .max_model_tree_depth
                        .min(DEFAULT_MAX_MODEL_TREE_DEPTH)
                }),
                view_status: TABLE_VIEW_STATUS.to_string(),
                status_source: source_status,
                status_scan: ScanReport::of(&snapshot),
                status_counts,
                threads,
                threads_published,
                thread_report,
                tags,
                tags_published,
                tag_counts: TagCounts::default(),
                last_seen,
                clock: Arc::new(SystemMonotonicClock::default()),
                confirmed_at: snapshot.sampled_at.0,
                unconfirmed_since: HashMap::new(),
                actions: None,
                scans: 0,
                observation_rechecks: std::sync::atomic::AtomicU64::new(0),
                observation_wake: Arc::new(tokio::sync::Notify::new()),
                disks,
                network,
                disks_due: false,
                history: None,
                dashboard: None,
                dashboard_due: None,
                dashboard_quiet: None,
                device_selection: [None, None],
                device_reported: [None, None],
                stated,
                selections: Selections::default(),
                said: Said::default(),
                notice: None,
                question_leaving: false,
                device_stated: [None, None],
                window_due: false,
                devices_due: false,
                carried_panels: crate::panel_layout::PanelLayout::default(),
                carried_window: (true, true),
                recording_offers: std::array::from_fn(|_| Offered::default()),
                recordings_due: false,
                exits: Vec::new(),
                history_view: None,
                alerts: None,
                alerts_view: None,
                explain_view: None,
            },
            snapshot,
        ))
    }

    /// Lowers this view's published-row ceiling.
    ///
    /// The ceiling can only ever be lowered: whatever a caller asks for, no view
    /// publishes more than [`MAX_PUBLISHED_ROWS`] rows, or more than its own
    /// store will cache. It exists so a test can drive the eviction that ceiling
    /// causes without publishing a hundred thousand rows per tick.
    #[must_use]
    pub fn with_published_limit(mut self, limit: usize) -> Self {
        self.published_limit = self.published_limit.min(limit.max(1));
        self
    }

    /// Replaces the monotonic clock tombstones age by (PX-021), so a test can
    /// drive their expiry exactly.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn MonotonicClock>) -> Self {
        self.clock = clock;
        self
    }

    /// The tombstones of watched processes that left the collection (PX-021).
    pub fn last_seen(&self) -> &LastSeen {
        &self.last_seen
    }

    /// The historical tags kept, oldest first: each the PID and name the
    /// process was last shown with (PX-020, PX-021).
    pub fn historical_tags(&self) -> Vec<String> {
        self.last_seen.tagged().map(Tombstone::subject).collect()
    }

    /// The sample time of the last scan that listed `item`, a row of the
    /// collection (PX-021).
    fn last_observed(&self, item: ItemId) -> Option<SystemTime> {
        if self.unconfirmed.contains(&item) {
            self.unconfirmed_since.get(&item).copied()
        } else {
            Some(self.confirmed_at)
        }
    }

    /// Records a tombstone for every watched row of the collection that is
    /// not in the next one, `kept` (PX-021), and drops the tombstones that
    /// are too old or no longer watched. Watched is [`Self::watching`]: the
    /// inspector's target, the followed process, a sent request's process,
    /// a tagged process, or a history History keeps (PX-091).
    ///
    /// A row in `evicted` was kept unconfirmed because scans could not
    /// account for it, and the row ceiling then dropped it: nothing
    /// established an exit, so it is `no longer observed`, whatever else the
    /// scan says (merge with main: PX-013's review round never calls an
    /// evicted row ended), unless the inspector's detail read found it gone.
    ///
    /// Returns the keys of the historical tags it recorded, so a tag whose
    /// record a bound dropped at once is not counted forgotten twice.
    fn record_departures(
        &mut self,
        kept: impl Fn(ItemId) -> bool,
        evicted: &HashSet<ItemId>,
        evidence: &Evidence<'_>,
        sampled_at: SystemTime,
    ) -> HashSet<ProcessKey> {
        let now = self.clock.now();
        let watching = self.watching();
        let tags = &self.tags;
        let watched = |key: &ProcessKey| watching.watches(key, tags);
        let mut left = Vec::new();
        for row in &self.unfiltered_rows {
            if kept(row.item_id) {
                continue;
            }
            let tagged = self.tags.is_tagged(&row.key);
            if !tagged && !watched(&row.key) {
                continue;
            }
            let mut departure = if evicted.contains(&row.item_id) {
                Departure::NotObserved(Unobserved::Evicted)
            } else {
                evidence.departure(&row.key)
            };
            // A detail read that found the record gone established the
            // exit, whatever this scan can say.
            if !departure.exited() && self.inspector.read_exit(&row.key) {
                departure = Departure::Exited(Exit::DetailRead);
            }
            let mut tombstone = Tombstone::new(
                row.clone(),
                self.inspector.read_details(&row.key).cloned(),
                self.last_observed(row.item_id),
                sampled_at,
                now,
                departure,
            );
            tombstone.tagged = tagged;
            left.push(tombstone);
        }
        let recorded_tags: HashSet<ProcessKey> = left
            .iter()
            .filter(|tombstone| tombstone.tagged)
            .map(|tombstone| tombstone.key().clone())
            .collect();
        for tombstone in left {
            self.last_seen.record(tombstone);
        }
        self.last_seen.expire(now, watched);
        recorded_tags
    }

    /// The process instance the action gate watches after a sent request
    /// (PX-031). Takes the gate's lock, after this view's, which every caller
    /// holds: never call it while the gate is held.
    fn action_watch(&self) -> Option<ProcessKey> {
        self.actions
            .as_ref()
            .and_then(|gate| crate::actions::lock_actions(gate).observing().cloned())
    }

    /// Every process whose departure this view records and whose record it
    /// keeps (PX-021): the inspector's target, the followed process, the
    /// process a sent request is watched for (PX-031, so its exit can be
    /// established), and every history History keeps (PX-091: a history is
    /// kept there only while its departure is tracked, so an established
    /// exit ends it and a reused PID is told apart); tagged processes are
    /// asked of the tags themselves. Bounded: three keys and at most
    /// [`crate::history::MAX_HISTORY_PROCESSES`] histories. The one set both
    /// [`Self::record_departures`] and [`Self::expire_tombstones`] use, so a
    /// record is kept exactly while its departure is tracked; a history
    /// Live releases loses its record at the next expiry.
    fn watching(&self) -> Watching {
        let (inspected, followed) = self.watched_keys();
        let keys = [inspected, followed, self.action_watch()]
            .into_iter()
            .flatten()
            .chain(self.history_retained().into_iter().cloned())
            .collect();
        Watching { keys }
    }

    /// Notes the watched instances this scan establishes to have exited:
    /// those not among `listed`, the collection it leaves. Asked again at
    /// every scan that cannot tell yet.
    fn establish_exits(&mut self, listed: &[Row], evidence: &Evidence<'_>) {
        let watched = self.watching().keys;
        self.exits.retain(|(key, ..)| watched.contains(key));
        for key in &watched {
            if listed.iter().any(|row| &row.key == key) {
                continue;
            }
            let departure = evidence.departure(key);
            if departure.exited() {
                self.note_exit(key, departure);
            }
        }
    }

    fn note_exit(&mut self, key: &ProcessKey, departure: Departure) {
        if self.exit_of(key).is_none() {
            let now = self.clock.now();
            self.exits.push((key.clone(), departure, now));
        }
    }

    /// How a watched instance exited and when that was established, if it
    /// was.
    fn exit_of(&self, key: &ProcessKey) -> Option<(Departure, Duration)> {
        self.exits
            .iter()
            .find(|(exited, ..)| exited == key)
            .map(|(_, departure, at)| (*departure, *at))
    }

    /// The histories kept whether or not anything else watches their
    /// process: every recorded history while History is shown, none in Live
    /// (PX-091); where the user starts the recordings, every process being
    /// recorded (PX-073-G20).
    fn history_retained(&self) -> Vec<&ProcessKey> {
        match &self.history {
            Some(history) if history.is_by_hand() => history
                .recordings()
                .iter()
                .filter(|recorded| recorded.is_recording())
                .map(crate::history::Recorded::key)
                .collect(),
            Some(history) if self.inspecting_history() => history
                .processes()
                .iter()
                .map(crate::history::ProcessHistory::key)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The inspector's target and the followed process (PX-021).
    fn watched_keys(&self) -> (Option<ProcessKey>, Option<ProcessKey>) {
        (
            self.inspector.selected_row().map(|row| row.key.clone()),
            self.follow.followed().map(|row| row.key.clone()),
        )
    }

    /// Drops the tombstones that are too old by the injected clock, or no
    /// longer watched (PX-021), on every sample the view accepts, whatever
    /// the scan could read: age is time, not a scan outcome.
    ///
    ///
    /// The followed process watches its record too: follow can be turned on
    /// for a row a failed commit left on the client after its process left,
    /// and stays on it when a collapse clears the inspector. So does a live
    /// tag: one put back because the sample that retired it never committed
    /// its tags status watches its record until a committed sample retires
    /// it, or the tag is removed (Codex review of PR #107). The age, count
    /// and byte bounds still apply; a record they drop meanwhile makes the
    /// retired tag forgotten.
    fn expire_tombstones(&mut self) {
        let now = self.clock.now();
        let watching = self.watching();
        let tags = &self.tags;
        self.last_seen
            .expire(now, |key| watching.watches(key, tags));
    }

    /// The most rows this view will publish.
    pub fn published_limit(&self) -> usize {
        self.published_limit
    }

    /// Lowers the levels the process tree may hold (PX-018).
    ///
    /// Like the row ceiling, it can only be lowered: never above the store's
    /// own `max_model_tree_depth` or the wire default every client enforces,
    /// and never below one level. It exists so a test can drive the depth
    /// limit without a chain of 256 processes.
    #[must_use]
    pub fn with_tree_levels(mut self, levels: usize) -> Self {
        self.tree_levels = self.tree_levels.min(levels.max(1));
        self
    }

    /// The levels the process tree may hold (PX-018).
    pub fn tree_levels(&self) -> usize {
        self.tree_levels
    }

    /// Which collection shows the processes (PX-018).
    pub fn view_mode(&self) -> ViewMode {
        self.mode
    }

    /// The view status this view last published (PX-018).
    pub fn view_status(&self) -> &str {
        &self.view_status
    }

    /// The tree items `client` last reported collapsed (PX-018); empty for a
    /// client that reported none, which shows the tree all expanded.
    pub fn collapsed_by(&self, client: &[u8]) -> HashSet<ItemId> {
        self.disclosure.of(client).cloned().unwrap_or_default()
    }

    /// How many clients' disclosure this view mirrors (PX-018).
    pub fn disclosure_clients(&self) -> usize {
        self.disclosure.clients.len()
    }

    /// Samples the source once and publishes the difference.
    pub fn refresh(
        &mut self,
        session: &Session,
        source: &mut impl ProcessSource,
    ) -> Result<Refreshed, SessionError> {
        let source_status = source.status_text().to_string();
        // User threads are read only while they are shown (PX-019).
        source.collect_threads(self.threads_requested());
        let snapshot = source.snapshot();
        self.apply(session, &source_status, &snapshot)
    }

    /// Publishes the difference between the published rows and `snapshot`.
    ///
    /// Sampling is separated from publishing so a caller can sample off the
    /// async runtime: reading a host's process filesystem is blocking work.
    pub fn apply(
        &mut self,
        session: &Session,
        source_status: &str,
        snapshot: &ProcessSnapshot,
    ) -> Result<Refreshed, SessionError> {
        let applied = self.apply_sample(session, source_status, snapshot);
        // The disk activity section (PX-055) and the network activity
        // section (PX-056) follow the sample the summary accepted, each in
        // its own transaction after the rows and the summary.
        let applied = match (applied, std::mem::take(&mut self.disks_due)) {
            (Ok(mut refreshed), true) => {
                match self.publish_disks(session).and_then(|disks| {
                    refreshed.disks = disks;
                    self.publish_network(session)
                }) {
                    Ok(network) => {
                        refreshed.network = network;
                        refreshed.transactions += refreshed.disks + network;
                        Ok(refreshed)
                    }
                    Err(error) => Err(error),
                }
            }
            (applied, _) => applied,
        };
        // The dashboard follows the same scan, in its own transaction after
        // the sections (PX-073-G01): scalar summaries and series appends only.
        let applied = match (applied, self.dashboard_due.take()) {
            (Ok(mut refreshed), Some(success)) if self.dashboard.is_some() => {
                match self.publish_dashboard_sample(session, success) {
                    Ok(()) => {
                        refreshed.transactions += 1;
                        Ok(refreshed)
                    }
                    Err(error) => Err(error),
                }
            }
            (Err(error), Some(false)) => {
                // The scan failed, whatever else could not be published.
                let now = self.clock.now();
                if let Some(dashboard) = &mut self.dashboard {
                    dashboard.missed_scan(now);
                }
                Err(error)
            }
            (applied, _) => applied,
        };
        // The Live/History view follows the same sample, in its own
        // transaction, and only when what it shows changed (PX-091).
        let applied = match applied {
            Ok(mut refreshed) => match self.publish_history_view(session) {
                Ok(published) => {
                    refreshed.transactions += usize::from(published);
                    Ok(refreshed)
                }
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        // The alerts list follows the same sample, in its own transaction,
        // and only when what it shows changed (PX-093).
        let applied = match applied {
            Ok(mut refreshed) => match self.publish_alerts_view(session) {
                Ok(published) => {
                    refreshed.transactions += usize::from(published);
                    Ok(refreshed)
                }
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        // The explanations follow the same sample's history, in their own
        // transaction, and only when what they show changed (PX-096).
        let applied = match applied {
            Ok(mut refreshed) => match self.publish_explain_view(session) {
                Ok(published) => {
                    refreshed.transactions += usize::from(published);
                    Ok(refreshed)
                }
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };
        self.debug_check_tag_accounting();
        // The window's texts follow the same sample, in their own
        // transaction, and only when what they say changed (PX-073-G16).
        // After a failure too: what did commit (the rows, the inspector) is
        // what the window has to say, and the rest waits for the next sample.
        if self.recordings_due {
            self.retry_recordings(session);
        }
        let synced = self.sync_window(session);
        let applied = applied.map(|mut refreshed| {
            refreshed.transactions += synced;
            refreshed
        });
        // The first sample after Resume view ends the resume: the action
        // controls are republished for the rows it confirmed (PX-028).
        self.sync_actions(session);
        applied
    }

    /// Has `gate`'s controls follow this view's sampling state (PX-028) and
    /// publishes them for the state it is in now. The caller holds neither
    /// lock: this takes the view's, then the gate's.
    pub fn attach_actions(
        view: &std::sync::Mutex<ProcessView>,
        session: &Session,
        gate: &crate::actions::SharedActions,
    ) {
        let mut view = lock_view(view);
        view.actions = Some(Arc::clone(gate));
        view.sync_actions(session);
    }

    /// The action gate that follows this view, once one is attached: what
    /// the window's Terminate… asks through (PX-073-G21).
    pub fn action_gate(&self) -> Option<crate::actions::SharedActions> {
        self.actions.clone()
    }

    /// Has the action gate observe a watched request now (PX-031): what the
    /// refresh loop's deadline timer calls, so a deadline settles on time
    /// even while the view is paused and no sample is taken. Takes the
    /// gate's lock after this view's.
    pub fn observe_actions(&self, session: &Session) {
        self.observation_rechecks
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.sync_actions(session);
    }

    /// How many times the refresh loop's deadline timer has had the gate
    /// observe (PX-031): bounded by one per [`OBSERVATION_RECHECK`] while a
    /// request is watched, which a test checks so the timer cannot spin.
    pub fn observation_rechecks(&self) -> u64 {
        self.observation_rechecks
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How long until the deadline of the request the action gate watches,
    /// if it watches one (PX-031). Takes the gate's lock after this view's.
    pub fn action_observation_due(&self) -> Option<Duration> {
        self.actions
            .as_ref()
            .and_then(|gate| crate::actions::lock_actions(gate).observation_due())
    }

    /// Tells the refresh loop the action gate started watching a request
    /// (PX-031), so it arms that request's deadline timer, between samples
    /// or while a scan is in flight (verification round 3, F1). Asks for no
    /// sample and leaves the sampling wake's permit alone.
    pub fn wake_observation(&self) {
        self.observation_wake.notify_one();
    }

    /// Tells the action gate whether this view's rows are the latest scan
    /// (PX-028): paused, resuming before its first sample, or current; and
    /// has it withdraw a pending intent this view no longer supports
    /// (PX-030): expired, the selection moved off it, or its target no longer
    /// the latest scan's eligible instance. The gate republishes its controls
    /// when that changes what they show, or when an earlier publication of
    /// them failed. Called after every sample, pause, resume, republication
    /// and inspector publication, so a selection change withdraws a stale
    /// confirmation in the same handler.
    fn sync_actions(&self, session: &Session) {
        let Some(gate) = &self.actions else {
            return;
        };
        let mut gate = crate::actions::lock_actions(gate);
        gate.hold_for(self);
        gate.revalidate(self);
        // What this sample, or the deadline, says of a sent request (PX-031).
        gate.observe(self);
        if let Err(error) = gate.publish_if_changed(session) {
            eprintln!("srtop: action controls not published: {error}");
        }
        drop(gate);
        // Terminate… follows Prepare (PX-073-G14).
        self.sync_chrome(session, None);
    }

    /// [`Self::apply`], before the tag accounting is checked.
    fn apply_sample(
        &mut self,
        session: &Session,
        source_status: &str,
        snapshot: &ProcessSnapshot,
    ) -> Result<Refreshed, SessionError> {
        // A paused view publishes no sample: its rows, cells and summary stay
        // those of the revision it was paused at (PX-015). The loop takes no
        // sample while paused; this refuses one that reaches it all the same.
        if self.sampling.frozen().is_some() {
            self.sampling.discard();
            return Ok(Refreshed::default());
        }
        self.scans = self.scans.saturating_add(1);
        // This sample ends a resume: the sampling status says live again.
        self.sampling.published_sample();
        // Tombstones age on every accepted sample, a failed one too (PX-021).
        self.last_seen.begin_sample();
        self.expire_tombstones();
        // A snapshot this app cannot identify is not evidence that any process
        // ended. It is published as an error over the last-known rows, exactly
        // like a scan that could not list the process filesystem at all.
        let (confirmed, rejected) = match self.ids.project(snapshot, &self.columns) {
            Ok(rows) => (rows, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        // A scan says which absences it cannot account for, and only those rows
        // survive not being confirmed. A rejected snapshot confirmed nothing at
        // all, so no absence in it is evidence of anything.
        let retention = if rejected.is_some() {
            Retention::Unenumerable
        } else {
            snapshot.retention()
        };
        let confirmed_ids: HashSet<ItemId> = confirmed.iter().map(|row| row.item_id).collect();
        let confirmed_empty = confirmed.is_empty();
        // A thread row this scan did not confirm is kept only beside the
        // process instance it belongs to, confirmed by this scan under the
        // same whole key, and only when the scan says it could not read that
        // process's threads (PX-019): never a process row, and never a thread
        // of an earlier instance under a reused PID.
        let thread_retention = if rejected.is_some() {
            crate::source::ThreadRetention::None
        } else {
            snapshot.thread_retention()
        };
        let live_processes: HashSet<crate::source::ProcessKey> = confirmed
            .iter()
            .filter(|row| !row.key.is_thread())
            .map(|row| row.key.clone())
            .collect();
        // The TIDs this scan read, each with the process instance it read it
        // under. A thread row this scan did not confirm under a TID it read
        // there is an earlier instance the new one replaced: it has ended,
        // whatever else the scan could not read (PX-019, Codex review).
        let read_threads = ReadThreads::of(&confirmed);
        let superseded = |key: &crate::source::ProcessKey| read_threads.supersedes(key);
        let mut unfiltered_target =
            retain_unconfirmed_by(&self.unfiltered_rows, confirmed, |row| {
                !superseded(&row.key)
                    && (retention.keeps(&row.key)
                        || (row.key.is_thread()
                            && thread_retention.covers(&row.key.pid)
                            && live_processes.contains(&row.key.process_key())))
            });
        // A scan that read no threads (PX-019) says nothing about any thread:
        // they were hidden when it was taken, or its source reads none. Its
        // earlier thread rows leave the collection rather than linger as rows
        // kept from an earlier scan; a scan that did read threads keeps only
        // those of the processes whose threads it could not read.
        if rejected.is_none() && snapshot.threads.read().is_none() {
            unfiltered_target.retain(|row| !row.key.is_thread());
        }
        // Once a sort is active the target is published in it, confirmed and
        // retained rows alike: a retained row sorts under the values it was
        // published with, not last as though its values were missing. The order
        // is the view's at publication time, never the one in force when the
        // snapshot was sampled (PX-009).
        if let Some(order) = self.sort {
            unfiltered_target.sort_by(|left, right| sort::compare(order, left, right));
        }
        // Each process's threads follow it, in that order among themselves
        // (PX-019); a thread whose process row is gone goes with it.
        let (grouped, orphaned) = threads::group(unfiltered_target);
        let mut unfiltered_target = grouped;
        // Retention is bounded by construction, whatever a scan can and cannot
        // enumerate: the rows carried forward are evicted down to what the
        // published-row ceiling leaves once this scan's own rows are counted.
        let evicted_ids =
            evict_unconfirmed_beyond(&mut unfiltered_target, &confirmed_ids, self.published_limit);
        // A guard, not a case that occurs: every thread row follows its
        // process, a thread of an unconfirmed process is itself unconfirmed,
        // and eviction works from the end, so it takes a process's threads
        // before the process and this regrouping drops nothing. Were it ever
        // to drop a thread, that thread would be evicted, never ended
        // (PX-019).
        let mut evicted_ids = evicted_ids;
        let (unfiltered_target, evicted_threads) = threads::group_dropping(unfiltered_target);
        evicted_ids.extend(evicted_threads);
        let evicted = evicted_ids.len() + orphaned;
        // The absences this scan cannot account for (PX-013 review round): a
        // key it would have kept unconfirmed. A thread's absence is left
        // unaccounted for, beyond the record retention, only while its own
        // process instance is confirmed by this scan and the scan read no
        // threads or could not read that process's threads (PX-019): the same
        // whole-key rule the row retention above keeps thread rows by. A TID
        // this scan read under another instance is accounted for.
        let threads_read = snapshot.threads.read().is_some();
        let retains = |key: &ProcessKey| {
            !superseded(key)
                && (retention.keeps(key)
                    || (key.is_thread()
                        && live_processes.contains(&key.process_key())
                        && (!threads_read || thread_retention.covers(&key.pid))))
        };
        // The inspector's target takes this scan's projection of it before
        // anything is planned (PX-013 review round). Whether a target that
        // left exited is its tombstone's verdict (PX-021, below).
        self.inspector.observe_scan(&unfiltered_target);
        // The rows this scan did not confirm, which a PID jump never selects
        // (PX-011) and the tree never takes a parent from (PX-018): bounded by
        // the collection, and replaced on every refresh.
        let unconfirmed: HashSet<ItemId> = unfiltered_target
            .iter()
            .map(|row| row.item_id)
            .filter(|id| !confirmed_ids.contains(id))
            .collect();
        // What this scan could not see, which explains an absent parent in the
        // tree (PX-018). A rejected snapshot saw nothing it can be trusted on.
        let gaps = if rejected.is_some() {
            ScanGaps::default()
        } else {
            ScanGaps::of(snapshot)
        };
        // Every filter is applied to the collection together (PX-012): the
        // user filter, the PID set and the text filter. The tree is arranged
        // from this generation (PX-018).
        if rejected.is_none() {
            // What this sample said about threads (PX-019).
            self.thread_report = ThreadReport::of(&snapshot.threads);
        }
        // A record that said only "no longer observed" of an instance this
        // scan lists again is dropped: it was observed after all, so its
        // last-observed time is no longer true (PX-021). An established exit
        // is final and stays. A historical tag dropped so is the same
        // instance's tag, under the same whole key, and is live again, before
        // the rows are chosen so that its row carries its tag cell; the set
        // before is held until the tags status commits.
        let relisted = {
            // The thread instances this collection holds, built only if a
            // thread record asks. A recorded instance had left the collection,
            // and rows carried forward are only rows it already held, so one
            // it holds again is one this scan listed.
            let listed_threads: std::cell::OnceCell<HashSet<&ProcessKey>> =
                std::cell::OnceCell::new();
            self.last_seen.drop_relisted(|key: &ProcessKey| {
                if key.is_thread() {
                    listed_threads
                        .get_or_init(|| {
                            unfiltered_target
                                .iter()
                                .filter(|row| row.key.is_thread())
                                .map(|row| &row.key)
                                .collect()
                        })
                        .contains(key)
                } else {
                    live_processes.contains(key)
                }
            })
        };
        let mut retagged: Vec<Tombstone> =
            relisted.into_iter().filter(Tombstone::is_tagged).collect();
        let held_retag = (!retagged.is_empty()).then(|| self.tags.clone());
        // The room is counted before this sample's departed tags retire, so
        // a tag that leaves in the same sample frees its place only from the
        // next one.
        let room = crate::tags::MAX_TAGGED.saturating_sub(self.tags.tagged());
        let mut forgotten = None;
        if retagged.len() > room {
            // No room under the tag limit: their records are no longer true,
            // so they go, and their tags are counted as forgotten.
            let beyond = retagged.split_off(room);
            for tombstone in &beyond {
                self.last_seen.forget_tag(tombstone.key());
            }
            forgotten = Some(match beyond.as_slice() {
                [one] => format!(
                    "{} listed again, but the tag limit of {} is reached: its historical tag is forgotten",
                    one.subject(),
                    crate::tags::MAX_TAGGED
                ),
                _ => format!(
                    "{} processes listed again, but the tag limit of {} is reached: their historical tags are forgotten",
                    beyond.len(),
                    crate::tags::MAX_TAGGED
                ),
            });
        }
        self.tags.retag(
            &retagged
                .iter()
                .map(|tombstone| &tombstone.row)
                .collect::<Vec<_>>(),
            forgotten,
        );
        let visible = self.visible_in(self.mode, &unfiltered_target, &unconfirmed, &gaps);
        let forest = visible.forest;
        let total = visible.total;
        let tag_counts = visible.tags;
        let (target, matched, filter_truncated) =
            (visible.rows, visible.matched, visible.truncated);
        let filter_matches = visible.restricted.then_some(visible.matched_processes);
        let owner_view = visible.owner;
        let beyond_text = visible.beyond_text;
        // The summary shows the last successful sample (PX-007): this scan, if
        // its process list was read and accepted, and otherwise the one before
        // it, marked with this scan's collector error.
        let summary = self.summarize(snapshot, rejected.is_some(), filter_matches);
        // A scan that confirmed nothing and is entitled to delete nothing has no
        // row work to do at all: the target *is* the published rows. It plans
        // only its status and summary, so a failure whose text is the longest
        // this app emits cannot cost a row — there is no row budget, no diff and
        // no eviction on this path to cost one.
        if confirmed_empty && retention.is_global() {
            // Every row is kept on this path, so nothing has left: no tag is
            // retired and no tombstone recorded (PX-020, PX-021). The history
            // records a collector error for every watched process (PX-090),
            // and every alert subject is unknown (PX-093).
            self.record_history(None);
            self.record_alerts(None);
            return self.publish_status_only(session, source_status, snapshot, rejected, summary);
        }
        self.stated.processes_due = self
            .sample
            .as_ref()
            .map(|sample| StatedProcesses::of(sample, confirmed_ids.clone()));
        // A watched process this generation no longer holds leaves a
        // tombstone that says how it left (PX-021), recorded now whatever the
        // commits do: it is what the server knows, not what a client holds.
        // First, a record that said only "no longer observed" (the row limit
        // dropped it unconfirmed, say) turns `exited` once this scan is
        // entitled to account for its instance and no longer lists it: the
        // PX-013 review round's rule, under PX-021's identity rule.
        let recorded_tags = {
            let evidence = Evidence::new(
                snapshot,
                &retention,
                &thread_retention,
                &live_processes,
                &read_threads,
            );
            self.last_seen.establish_exits(|key| {
                if retains(key) {
                    return None;
                }
                match evidence.departure(key) {
                    Departure::Exited(exit) => Some(exit),
                    Departure::NotObserved(_) => None,
                }
            });
            let recorded = self.record_departures(
                |item| confirmed_ids.contains(&item) || unconfirmed.contains(&item),
                &evicted_ids,
                &evidence,
                snapshot.sampled_at.0,
            );
            // The alerts take this scan (PX-093), with the same evidence: a
            // tracked instance it does not list ends only on an established
            // exit.
            self.record_alerts(Some((snapshot, &evidence)));
            self.establish_exits(&unfiltered_target, &evidence);
            recorded
        };
        // A tagged process this generation no longer holds keeps a
        // historical tag (PX-020): its tombstone. The set before is held
        // until the tags status commits.
        let departed = self
            .tags
            .departed(&self.unfiltered_rows, &unfiltered_target);
        let held_tags = held_retag.or_else(|| (!departed.is_empty()).then(|| self.tags.clone()));
        // The history takes this sample now that every departure it may
        // end a history on is recorded (PX-090), whatever the commits do: it
        // is what the server observed, not what a client holds.
        self.record_history(Some(snapshot));
        for (key, _) in &departed {
            // A sample that never committed put this tag back; its tombstone,
            // which the live tag kept watched, is historical again. Had a
            // bound dropped that record meanwhile, the tag is forgotten, and
            // counted, rather than silently lost (Codex review of PR #107). A
            // record this sample made and a bound dropped at once was counted
            // when it was dropped.
            if !self.last_seen.tag(key) && !recorded_tags.contains(key) {
                self.last_seen.forget_tag(key);
            }
        }
        self.tags.retire(&departed);
        // When each row this scan did not confirm was last observed.
        let unconfirmed_since: HashMap<ItemId, SystemTime> = unconfirmed
            .iter()
            .filter_map(|item| self.last_observed(*item).map(|at| (*item, at)))
            .collect();
        // A client receives the status and the rows in the same catch-up
        // snapshot, so the status is charged against the frame before the rows
        // are — at its fixed reserve, never at this tick's length, so no clause a
        // degraded scan adds can shrink the row budget and delete a row the scan
        // never said had ended.
        let truncated = filter_truncated;
        let retained = target
            .iter()
            .filter(|row| !confirmed_ids.contains(&row.item_id))
            .count();
        let counts = RefreshCounts {
            retained,
            rejected,
            evicted,
            truncated,
        };
        let status = refresh_status(source_status, snapshot, &counts);
        debug_assert!(status.len() <= STATUS_RESERVE_BYTES);
        self.remember_status(source_status, snapshot, counts);
        let filter_status = self.filter_status_for(target.len(), matched, total, beyond_text);

        let (batch, max_ops, max_bytes) = self.planning_limits(session);

        let mut plan = Vec::new();
        if status != self.status {
            // First, so a scan that failed explains itself even if a later batch
            // of the same refresh does not commit.
            plan.push(Planned::new(Effect::Status(status)));
        }
        plan.extend(self.sampling_effects());
        if filter_status != self.filter_status {
            plan.push(Planned::new(Effect::FilterStatus(filter_status)));
        }
        plan.extend(self.owner_effects(owner_view));
        plan.extend(self.threads_effects(&unfiltered_target));
        // Then the summary, whose lines are scalar properties: only the ones a
        // client would see change are planned (PX-007).
        plan.extend(summary_effects(&self.summary, &summary));
        // Then the rows that changed place, each moved under its own item ID
        // (PX-009), and only then what really appeared, ended or changed; in
        // the tree, one index-range unit (PX-018).
        let rows = self.plan_headed_rows(session, self.sort, &target, batch, max_ops, max_bytes);
        plan.extend(rows);
        // The rows reach the client once every entry before this one has.
        let rows_end = plan.len();
        #[cfg(test)]
        commit_fault::note_rows_end(rows_end);
        plan.extend(self.view_effects(self.mode, forest.as_ref()));
        // The tags status after the rows whose tag cells it describes
        // (PX-020).
        plan.extend(self.tags_effects(tag_counts));
        // The client holds these rows, in this view, under this tag set and
        // its status, once every entry up to here has committed.
        let counts_end = plan.len();
        // Last, the search re-counted against the rows this plan publishes, so
        // it commits with the final rows rather than ahead of them (PX-011),
        // and the inspector, whose metrics and state follow them (PX-013).
        plan.extend(self.search_effects(&target, &unfiltered_target, &unconfirmed));
        // A row this sample moved under a parent the client keeps collapsed is
        // no longer selected there (PX-018).
        let held = self.reconcile_disclosure(&target, false);
        plan.extend(self.inspector_effects(&target, &unfiltered_target, &unconfirmed));
        // Follow last of all (PX-017): it stops when this plan hides or ends
        // the followed process, and a hint it sets names the row's final
        // place, after every row operation of this plan.
        self.follow.track(
            &target,
            &unfiltered_target,
            self.threads.user,
            &self.last_seen,
        );
        let follow = self.follow_after(self.mode, &target, false, &plan);
        plan.extend(follow);

        let mut result = Refreshed {
            retained,
            evicted,
            truncated,
            ..Refreshed::default()
        };
        count(&plan, &mut result);
        if plan.is_empty() {
            // Nothing a client can see changed: no transaction is opened, so an
            // unchanging host produces no traffic at all. The rows stand, so the
            // identities worth keeping are still exactly theirs. Their order
            // values may still have moved without a cell changing — bytes
            // inside one displayed unit — and are brought up to this sample.
            refresh_sort_values(&mut self.rows, &target);
            refresh_sort_values(&mut self.unfiltered_rows, &unfiltered_target);
            self.unfiltered_rows = unfiltered_target;
            self.ids.retain(&self.unfiltered_rows);
            self.unconfirmed = unconfirmed;
            self.unconfirmed_since = unconfirmed_since;
            self.confirmed_at = snapshot.sampled_at.0;
            self.gaps = gaps;
            self.search.observe(&self.rows);
            self.inspector.reread(&self.rows, &confirmed_ids);
            self.state_processes();
            // Nothing was planned, so no tag change waited on a commit: a
            // retag or a retire takes a new generation, whose tags status is
            // always planned.
            let put_back = self.settle_tags(held_tags);
            debug_assert!(
                !put_back && retagged.is_empty(),
                "a tag change planned nothing"
            );
            return Ok(result);
        }

        let (transactions, reached, outcome) =
            commit_reaching(session, &plan, max_ops, max_bytes, &mut self.published());
        result.transactions = transactions;
        self.settle_disclosure(held, reached >= rows_end);
        self.settle_tag_counts(tag_counts, reached >= counts_end);
        let put_back = self.settle_tags(held_tags);
        if put_back {
            self.unretag(retagged);
        }
        // A tag put back live is not forgotten yet (codex4 verification).
        let tags = &self.tags;
        self.last_seen
            .settle_forgotten(put_back, |key| tags.is_tagged(key));
        // Order values never reach the wire, so every published row takes this
        // sample's whatever committed: a later click sorts by current values,
        // never by the ones a row was first published with.
        refresh_sort_values(&mut self.rows, &target);
        refresh_sort_values(&mut self.unfiltered_rows, &unfiltered_target);
        self.unfiltered_rows = unfiltered_target;
        self.ids.retain(&self.unfiltered_rows);
        self.unconfirmed = unconfirmed;
        self.unconfirmed_since = unconfirmed_since;
        self.confirmed_at = snapshot.sampled_at.0;
        self.gaps = gaps;
        self.prune_collapsed();
        self.search.observe(&self.rows);
        // The selected process's state is read again for this sample, if the
        // scan confirmed its row (PX-013).
        self.inspector.reread(&self.rows, &confirmed_ids);
        if reached >= rows_end {
            self.state_processes();
        }
        outcome.map(|()| result)
    }

    /// The rows of the newest accepted scan reached the client, by its own
    /// commit or by a later republication: they are what the window counts.
    fn state_processes(&mut self) {
        if let Some(due) = self.stated.processes_due.take() {
            self.stated.processes = Some(due);
        }
    }

    /// The graphs took `self.sample`: its figures, and the collection's as it
    /// left them, are what the window states.
    fn state_graphs(&mut self) {
        self.stated.graphs = self.sample.clone().map(|sample| StatedGraphs {
            sample,
            processes: self
                .unfiltered_rows
                .iter()
                .map(|row| (row.item_id, measured(row)))
                .collect(),
        });
    }

    /// The disk or the interface table took `self.sample`.
    fn state_listing(&mut self, table: NodeId) {
        let Some(sample) = self.sample.as_ref().filter(|_| self.dashboard.is_some()) else {
            return;
        };
        let listing = self
            .stated
            .listing
            .get_or_insert_with(crate::source::SystemSample::not_provided);
        if table == crate::disks::DISK_TABLE {
            listing.disks = sample.system.disks.clone();
        } else {
            listing.network = sample.system.network.clone();
        }
    }

    /// The order this view publishes in (PX-009), or `None` while the
    /// collection is still in its source's order.
    pub fn sort(&self) -> Option<SortOrder> {
        self.sort
    }

    /// Applies one click on `field`'s sort button (§7.6, PX-009): the column's
    /// catalogued default direction when it is not the active column, the
    /// reverse of the active direction when it is.
    ///
    /// A click is resolved against the order this view holds when the click is
    /// applied, and clicks are applied one at a time in the order they arrive,
    /// so the last click always decides the order the client ends up with.
    pub fn click_sort(
        &mut self,
        session: &Session,
        field: ProcessField,
    ) -> Result<Refreshed, SessionError> {
        self.set_sort(session, SortOrder::resolve(self.sort, field))
    }

    /// Makes `order` the collection's active sort and republishes the rows in
    /// it (PX-009).
    ///
    /// Every row keeps its item identity: a row that changes place is moved —
    /// deleted and reinserted under its own item ID inside one transaction
    /// ([`plan_moves`]) — never replaced by a new row, so a client's native
    /// selection, which is anchored to item IDs, stays on the same process
    /// (§6.2, §8). Nothing is sampled: the rows are the server's collection,
    /// filtered again. Normally the published set does not change, only its
    /// order; when the filters' result has changed since the last publication
    /// (an account name resolved, or the published-row ceiling keeps a
    /// different leading window in the new order), the rows that joined or
    /// left are inserted or deleted in the same plan, with the filter and
    /// search statuses that describe them (PX-012 review round, F1). A request
    /// for the order already published commits nothing at all.
    ///
    /// The buttons' labels are planned ahead of the rows, like the status on a
    /// refresh, and the view's record of the active order advances when the
    /// label naming it commits. Should a later transaction of the same request
    /// fail, the view still holds what the store holds — the new order, with
    /// the rows partly moved — and the next refresh completes the move, since it
    /// publishes in that order.
    pub fn set_sort(
        &mut self,
        session: &Session,
        order: SortOrder,
    ) -> Result<Refreshed, SessionError> {
        if self.sort == Some(order) {
            // A request for the order already published changes nothing a
            // client can see, so it opens no transaction, exactly as an
            // unchanged snapshot does.
            self.ids.retain(&self.unfiltered_rows);
            return Ok(Refreshed::default());
        }
        self.unfiltered_rows
            .sort_by(|left, right| sort::compare(order, left, right));
        // Each process's threads follow it, sorted among themselves (PX-019).
        // Every thread row's process row is here, so none is dropped.
        let (grouped, _) = threads::group(std::mem::take(&mut self.unfiltered_rows));
        self.unfiltered_rows = grouped;
        let mut plan = Vec::new();
        if let Some(previous) = self.sort.filter(|previous| previous.field != order.field) {
            plan.push(Planned::new(Effect::SortLabel {
                node: sort_button_of(previous.field),
                label: sort::sort_button_label(previous.field, None),
                activates: None,
            }));
        }
        plan.push(Planned::new(Effect::SortLabel {
            node: sort_button_of(order.field),
            label: sort::sort_button_label(order.field, Some(order.direction)),
            activates: Some(order),
        }));
        // A sort re-applies every filter and publishes through the full path
        // (PX-012 review round, F1): moves for the rows that stay, insertions
        // and deletions for any whose membership changed since the last
        // publication — an account name resolved in between, or a different
        // leading window under the published-row ceiling — and the filters'
        // statuses, the search and the inspector (PX-013) re-planned against
        // exactly those rows, in the same plan. Every row keeps its item ID,
        // and the inspector follows its own wherever it moved, or reports it
        // as not shown when the new order's row ceiling drops it.
        self.republish(session, plan)
    }

    /// The visible columns, in published order (PX-068).
    pub fn columns(&self) -> Vec<ProcessField> {
        self.columns.fields().to_vec()
    }

    /// The published column layout (PX-068).
    pub fn column_layout(&self) -> &ColumnLayout {
        &self.columns
    }

    /// Applies one click on a column chooser button (§7.6, PX-068), resolved
    /// against the layout this view holds when the click is applied.
    pub fn click_column(
        &mut self,
        session: &Session,
        action: ColumnAction,
    ) -> Result<Refreshed, SessionError> {
        let layout = action.apply(&self.columns);
        let published = self.publish_layout(session, layout);
        // The Columns items and the Customize Layout sheet's list follow
        // the layout (PX-073-G14).
        self.sync_window(session);
        published
    }

    /// Shows exactly `fields`, in that order (PX-068). A request that is not a
    /// layout — no column, or one column twice — is refused and commits
    /// nothing.
    pub fn set_columns(
        &mut self,
        session: &Session,
        fields: &[ProcessField],
    ) -> Result<Refreshed, ColumnsError> {
        let layout = ColumnLayout::new(fields).map_err(ColumnsError::Layout)?;
        let published = self.publish_layout(session, layout);
        self.sync_window(session);
        published.map_err(ColumnsError::Session)
    }

    /// Shows the catalogued default columns again (PX-068).
    pub fn restore_default_columns(
        &mut self,
        session: &Session,
    ) -> Result<Refreshed, SessionError> {
        let published = self.publish_layout(session, ColumnLayout::default());
        self.sync_window(session);
        published
    }

    /// Makes `layout` the published column layout (PX-068).
    ///
    /// A layout is presentation, not identity: the published rows, their item
    /// IDs, their order and the active sort are all kept. The table's headings
    /// are set, the chooser buttons whose label or enablement changes are
    /// updated, and every published row whose cells change is updated in place
    /// — `MODEL_UPDATE`s only, never a deletion, so no client revision lacks a
    /// row it had selected, and the table and its model are never recreated.
    /// Rows keep every catalogued cell and typed order value, so a hidden
    /// sorted column still orders the rows exactly, and showing it again needs
    /// no new sample. When the whole change fits one transaction it is
    /// committed as one, so headings and cells never disagree on the wire.
    fn publish_layout(
        &mut self,
        session: &Session,
        layout: ColumnLayout,
    ) -> Result<Refreshed, SessionError> {
        if layout == self.columns {
            self.ids.retain(&self.unfiltered_rows);
            return Ok(Refreshed::default());
        }
        let target: Vec<Row> = self.rows.iter().map(|row| row.laid_out(&layout)).collect();
        let (batch, max_ops, max_bytes) = self.planning_limits(session);
        // Both collections' headings follow the one layout, whichever is
        // shown, so switching views never re-lays out a column (PX-018).
        let (table, tree) = self.window_headings(&layout, self.sort).unzip();
        let mut plan = vec![
            Planned::new(Effect::Columns(layout.clone(), self.marks(), table)),
            Planned::new(Effect::TreeColumns(layout.clone(), self.marks(), tree)),
        ];
        for (node, action) in COLUMN_CHOOSER_BUTTONS {
            let label = action.label(&layout);
            if label != action.label(&self.columns) {
                plan.push(Planned::new(Effect::ChooserLabel { node, label }));
            }
            let enabled = action.enabled(&layout);
            if enabled != action.enabled(&self.columns) {
                plan.push(Planned::new(Effect::ChooserEnabled { node, enabled }));
            }
        }
        plan.extend(self.plan_rows(&self.rows, &target, batch, max_ops, max_bytes));
        let bytes: usize = plan.iter().map(|planned| planned.bytes).sum();
        if plan.len() <= max_ops && bytes <= max_bytes {
            let last = plan.len() - 1;
            for planned in &mut plan[..last] {
                planned.joins_next = true;
            }
        }
        let mut result = Refreshed::default();
        count(&plan, &mut result);
        // In the table; the tree may replace its preorder whole when its
        // in-place updates exceed a bound (PX-018).
        debug_assert!(
            self.mode == ViewMode::Tree
                || (result.inserted, result.deleted, result.moved) == (0, 0, 0),
            "a layout change only updates rows in place"
        );
        let (transactions, outcome) =
            commit(session, &plan, max_ops, max_bytes, &mut self.published());
        result.transactions = transactions;
        // The server-side rows follow whatever layout committed, so a later
        // sort, filter or refresh publishes from cells in that layout.
        let committed = self.columns.clone();
        for row in &mut self.unfiltered_rows {
            *row = row.laid_out(&committed);
        }
        self.ids.retain(&self.unfiltered_rows);
        outcome.map(|()| result)
    }

    /// The table's and the tree's headings for `layout` and the order `sort`
    /// as the dashboard's window words them ([`crate::chrome::headings`]), with
    /// the heading of the recording marks and of the tags while there are any;
    /// `None` in the shell, whose own they are.
    fn window_headings(
        &self,
        layout: &ColumnLayout,
        sort: Option<SortOrder>,
    ) -> Option<(Vec<Value>, Vec<Value>)> {
        self.dashboard.as_ref()?;
        let recorded = self.history.as_ref().is_some_and(|history| {
            let mut recordings = history.recordings().iter();
            recordings.any(crate::history::Recorded::is_recording)
        });
        let tagged = self.tags.tagged() > 0;
        let table = crate::chrome::headings(layout.fields(), sort, recorded, tagged);
        let mut tree = table.clone();
        tree.push(Value::from(crate::tree::PARENT_HEADING));
        Some((table, tree))
    }

    /// The headings the store has not, of rows about to be planned in the order
    /// `sort`.
    fn heading_effects(&self, session: &Session, sort: Option<SortOrder>) -> Vec<Planned> {
        let Some((table, tree)) = self.window_headings(&self.columns, sort) else {
            return Vec::new();
        };
        let (layout, marks) = (&self.columns, self.marks());
        let mut plan = Vec::new();
        session.with_store(|store| {
            let holds = |node: NodeId, headings: &[Value]| {
                let held = store
                    .get_node(node)
                    .and_then(|node| node.get_property(COLUMNS));
                matches!(held, Some(Value::List(held)) if held == headings)
            };
            if !holds(TABLE, &table) {
                let effect = Effect::Columns(layout.clone(), marks, Some(table));
                plan.push(Planned::new(effect));
            }
            if !holds(TREE, &tree) {
                let effect = Effect::TreeColumns(layout.clone(), marks, Some(tree));
                plan.push(Planned::new(effect));
            }
        });
        plan
    }

    /// [`Self::plan_rows`] with the headings those rows need, which nothing
    /// else writes in the window: the first mark or tag brings its column's
    /// heading and the last one takes it away in the transaction that changes
    /// the cell, and a sort's arrow moves in the one that begins to reorder the
    /// rows. So the table's marks and tags come first, in place, and the first
    /// of the other row operations goes with them; the tree is one unit anyway.
    /// The room the headings take is left out of what those are planned for.
    fn plan_headed_rows(
        &self,
        session: &Session,
        sort: Option<SortOrder>,
        target: &[Row],
        batch: usize,
        max_ops: usize,
        max_bytes: usize,
    ) -> Vec<Planned> {
        let mut plan = self.heading_effects(session, sort);
        if plan.is_empty() {
            return self.plan_rows(&self.rows, target, batch, max_ops, max_bytes);
        }
        let mut from = std::borrow::Cow::Borrowed(self.rows.as_slice());
        if self.mode == ViewMode::Table {
            let wanted: HashMap<ItemId, &Row> =
                target.iter().map(|row| (row.item_id, row)).collect();
            let worn = |row: &Row| (row.recorded == Some(true), row.tagged);
            let worn_now = |row: &Row| {
                wanted
                    .get(&row.item_id)
                    .map_or((false, false), |row| worn(row))
            };
            if from.iter().any(|row| worn(row) != worn_now(row)) {
                let marked: Vec<Row> = from
                    .iter()
                    .filter_map(|row| match wanted.get(&row.item_id) {
                        _ if worn(row) == worn_now(row) => Some(row.clone()),
                        Some(wanted) => Some((*wanted).clone()),
                        None => None,
                    })
                    .collect();
                plan.extend(diff(&from, &marked, batch, max_bytes));
                from = marked.into();
            }
        }
        let size = |unit: &[Planned]| {
            let ops: usize = unit.iter().map(Planned::operations).sum();
            (ops, unit.iter().map(|planned| planned.bytes).sum::<usize>())
        };
        let (ops, bytes) = size(&plan);
        // What a unit beside the headings may be: a move is two operations.
        let (left_ops, left_bytes) = (max_ops.saturating_sub(ops), max_bytes.saturating_sub(bytes));
        let beside = left_ops >= 2 && left_bytes >= max_bytes / 2;
        let rows = if beside {
            self.plan_rows(&from, target, batch, left_ops, left_bytes)
        } else {
            self.plan_rows(&from, target, batch, max_ops, max_bytes)
        };
        let unit = rows
            .iter()
            .position(|planned| !planned.joins_next)
            .map_or(0, |last| last + 1);
        let first = size(&rows[..unit]);
        let fits = |(ops, bytes): (usize, usize)| ops <= max_ops && bytes <= max_bytes;
        // A store whose transactions hold fewer takes them one after another.
        let alone = fits((ops, bytes));
        let joined = unit > 0 && fits((ops + first.0, bytes + first.1));
        let last = plan.len() - 1;
        for (index, planned) in plan.iter_mut().enumerate() {
            planned.joins_next = if index == last { joined } else { alone };
        }
        plan.extend(rows);
        plan
    }

    /// The item identities of the published rows, in published order.
    pub fn item_ids(&self) -> Vec<ItemId> {
        self.rows.iter().map(|row| row.item_id).collect()
    }

    /// Re-evaluates the summary using the last sample and updated filter match count.
    fn summarize_with_matches(&mut self, filter_matches: Option<usize>) -> summary::Properties {
        let full = match &self.sample {
            Some(sample) => summary::properties(&summary::summarize(&summary::State::Collecting {
                last: Some(sample),
                error: None,
                source: &sample.source,
                filter_matches,
            })),
            None => summary::properties(&summary::summarize(&summary::State::NotStarted)),
        };
        self.laid_out(full)
    }

    /// The summary this refresh publishes (PX-007): this scan's sample if it is
    /// one, and otherwise the last successful sample marked with this scan's
    /// collector error. A scan this app rejected is not a sample, whatever it
    /// read.
    fn summarize(
        &mut self,
        snapshot: &ProcessSnapshot,
        rejected: bool,
        filter_matches: Option<usize>,
    ) -> summary::Properties {
        let error = if rejected {
            Some(CollectorError::Rejected)
        } else {
            match Sample::of(snapshot) {
                Ok(sample) => {
                    self.sample = Some(sample);
                    // Its disk and network figures are published with it
                    // (PX-055, PX-056).
                    self.disks_due = true;
                    None
                }
                Err(error) => Some(error),
            }
        };
        let full = summary::properties(&summary::summarize(&summary::State::Collecting {
            last: self.sample.as_ref(),
            error,
            source: &snapshot.source,
            filter_matches,
        }));
        self.laid_out(full)
    }

    /// `full`, the summary of every node, kept for a meter shown later, and
    /// what the published meter layout sends of it (PX-070): a sample only
    /// ever sets properties on the nodes that exist.
    fn laid_out(&mut self, full: summary::Properties) -> summary::Properties {
        let target = self.meters.properties(&full, &self.summary);
        self.summary_full = full;
        target
    }

    /// Publishes the last successful sample's disk figures (PX-055) and
    /// says how many transactions that committed: none when the client
    /// already holds them.
    fn publish_disks(&mut self, session: &Session) -> Result<usize, SessionError> {
        if self.sample.is_none() {
            return Ok(0);
        }
        let target = self.disk_target();
        let published = self.disks.publish(session, target)?;
        self.state_listing(crate::disks::DISK_TABLE);
        Ok(published)
    }

    /// The disk activity section as the client holds it (PX-055).
    pub fn disks(&self) -> &crate::disks::DiskView {
        &self.disks
    }

    /// Publishes the last successful sample's network figures (PX-056) and
    /// says how many transactions that committed: none when the client
    /// already holds them.
    fn publish_network(&mut self, session: &Session) -> Result<usize, SessionError> {
        if self.sample.is_none() {
            return Ok(0);
        }
        let target = self.network_target();
        let published = self.network.publish(session, target)?;
        self.state_listing(crate::network::NETWORK_TABLE);
        Ok(published)
    }

    /// The network activity section as the client holds it (PX-056).
    pub fn network(&self) -> &crate::network::NetworkView {
        &self.network
    }

    /// The published meter layout (PX-070).
    pub fn meter_layout(&self) -> &MeterLayout {
        &self.meters
    }

    /// Applies one click on a meter layout button (§7.6, PX-070), resolved
    /// against the layout this view holds when the click is applied.
    pub fn click_meter(
        &mut self,
        session: &Session,
        action: MeterAction,
    ) -> Result<bool, SessionError> {
        let layout = action.apply(&self.meters);
        self.set_meter_layout(session, layout)
    }

    /// Makes `layout` the published meter layout (PX-070), in one transaction,
    /// and says whether anything was committed.
    ///
    /// The same layout commits nothing. Another one commits only structure —
    /// the moves [`crate::meters::transition`] plans (no node is created or
    /// deleted after startup; a hidden meter or bar moves into the collapsed
    /// container) — with the group visibility and the controls whose label, enablement
    /// or status changes: no figure a client already holds is re-sent, and
    /// no row, sort, filter or selection changes. A paused view (PX-015)
    /// shows a meter again with the frozen sample's figures, which are the
    /// last ones this view computed. A failed transaction leaves the view
    /// holding what the store holds.
    pub fn set_meter_layout(
        &mut self,
        session: &Session,
        layout: MeterLayout,
    ) -> Result<bool, SessionError> {
        if layout == self.meters {
            return Ok(false);
        }
        let (mut operations, published) =
            crate::meters::transition(&self.meters, &layout, &self.summary, &self.summary_full);
        operations.extend(crate::meters::control_operations(&self.meters, &layout));
        session.transaction(|ui| {
            for operation in &operations {
                ui.apply_op(operation)?;
            }
            Ok(())
        })?;
        self.summary = published;
        self.meters = layout;
        // The meter line shows the layout's meters in its order (PX-073-G16).
        self.sync_window(session);
        Ok(true)
    }

    /// Publishes an error over the last-known rows and mutates no row.
    ///
    /// This is the whole of a refresh whose scan confirmed nothing and accounted
    /// for no absence — a rejected snapshot, or a process list that could not be
    /// listed. Such a tick is evidence about the scan, never about a process, so
    /// there is nothing to diff: the published rows are already inside every
    /// bound they were published under, and re-choosing them here is exactly how
    /// a longer status could evict one.
    fn publish_status_only(
        &mut self,
        session: &Session,
        source_status: &str,
        snapshot: &ProcessSnapshot,
        rejected: Option<String>,
        summary: summary::Properties,
    ) -> Result<Refreshed, SessionError> {
        let retained = self.rows.len();
        let counts = RefreshCounts {
            retained,
            rejected,
            ..RefreshCounts::default()
        };
        let status = refresh_status(source_status, snapshot, &counts);
        debug_assert!(status.len() <= STATUS_RESERVE_BYTES);
        self.remember_status(source_status, snapshot, counts);
        let mut result = Refreshed {
            retained,
            ..Refreshed::default()
        };
        let mut plan = Vec::new();
        if status != self.status {
            result.status_changed = true;
            plan.push(Planned::new(Effect::Status(status)));
        }
        plan.extend(summary_effects(&self.summary, &summary));
        result.summary = plan.len() - usize::from(result.status_changed);
        let sampling = self.sampling_effects();
        result.controls += sampling.len();
        plan.extend(sampling);
        // This scan confirmed no row, so none is the currently observed
        // instance a PID jump may select (PX-011). The rows themselves stand.
        // Each row was last observed when it was before (PX-021).
        self.unconfirmed_since = self
            .unfiltered_rows
            .iter()
            .filter_map(|row| self.last_observed(row.item_id).map(|at| (row.item_id, at)))
            .collect();
        self.unconfirmed = self.unfiltered_rows.iter().map(|row| row.item_id).collect();
        let search = self.search_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed);
        result.controls += search.len();
        plan.extend(search);
        let inspector =
            self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed);
        result.controls += inspector.len();
        plan.extend(inspector);
        // A historical tag that aged out leaves the tags status now, not at
        // the next readable scan (PX-021). The status is reconciled with the
        // one the client holds on every such scan, not only the one that
        // expired it, so a status that one could not publish is published by
        // the next (Codex review of PR #107).
        let tags = self.current_tags_effects();
        result.controls += tags.len();
        plan.extend(tags);
        if plan.is_empty() {
            // An identical failure republishes nothing at all.
            self.ids.retain(&self.unfiltered_rows);
            return Ok(result);
        }
        let max_ops = session.with_store(|store| store.limits().max_transaction_operations.max(1));
        let (transactions, outcome) = commit(
            session,
            &plan,
            max_ops,
            MAX_TRANSACTION_PAYLOAD_BYTES,
            &mut self.published(),
        );
        result.transactions = transactions;
        self.ids.retain(&self.unfiltered_rows);
        outcome.map(|()| result)
    }

    /// The status text this view last published.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Number of published rows.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Stages a filter query change with a new monotonic generation (PX-010).
    ///
    /// Updates the filter status line to show that the new generation is pending,
    /// while the table continues to show the currently committed results.
    pub fn stage_filter(
        &mut self,
        session: &Session,
        query: &str,
    ) -> Result<FilterGeneration, SessionError> {
        let next_gen = self.filter_generation.next();
        self.filter_generation = next_gen;
        let filter_query = FilterQuery::parse(query);
        let pending = PendingFilter {
            generation: next_gen,
            query: filter_query,
        };
        let pending_status = pending.query.format_pending_status(
            next_gen,
            self.committed_generation,
            self.rows.len(),
            self.admitted_rows(),
        );
        self.pending_filter = Some(pending);

        if pending_status != self.filter_status {
            let plan = vec![Planned::new(Effect::FilterStatus(pending_status))];
            let max_ops =
                session.with_store(|store| store.limits().max_transaction_operations.max(1));
            let (_, outcome) = commit(
                session,
                &plan,
                max_ops,
                MAX_TRANSACTION_PAYLOAD_BYTES,
                &mut self.published(),
            );
            outcome?;
        }
        Ok(next_gen)
    }

    /// Commits a staged query generation (PX-010).
    ///
    /// Rejects stale or out-of-order generations so older query results cannot
    /// replace the newest result set. When applied, filters visible rows from
    /// `unfiltered_rows` preserving item identity and selection, updates the
    /// system summary with matching counts, and publishes the committed filter status.
    pub fn commit_filter(
        &mut self,
        session: &Session,
        generation: FilterGeneration,
    ) -> Result<Refreshed, SessionError> {
        if generation < self.committed_generation {
            return Ok(Refreshed::default());
        }

        let query = match &self.pending_filter {
            Some(pending) if pending.generation == generation => {
                let q = pending.query.clone();
                self.pending_filter = None;
                q
            }
            _ => {
                if generation == self.committed_generation {
                    return Ok(Refreshed::default());
                }
                return Ok(Refreshed::default());
            }
        };

        self.committed_generation = generation;
        self.committed_filter = query;

        let mut plan = Vec::new();
        if input_value(session, FILTER_INPUT) != self.committed_filter.raw() {
            plan.push(Planned::new(Effect::FilterValue(
                self.committed_filter.raw().to_string(),
            )));
        }
        self.republish(session, plan)
    }

    /// Keeps what a sample's status line was built from (PX-018), so a
    /// republish can restate it with its own row counts.
    fn remember_status(
        &mut self,
        source_status: &str,
        snapshot: &ProcessSnapshot,
        counts: RefreshCounts,
    ) {
        self.status_source = source_status.to_string();
        self.status_scan = ScanReport::of(snapshot);
        self.status_counts = counts;
    }

    /// The status line for a republish that shows `target`, of which the
    /// ceiling left `truncated` matching rows out (PX-018): the last sample's
    /// scan and counts, with the rows kept from an earlier scan and the rows
    /// beyond the publishable size limit counted again for these rows. A
    /// republish samples nothing, so its scan clauses are the last sample's.
    fn republished_status(&self, target: &[Row], truncated: usize) -> (String, RefreshCounts) {
        let counts = RefreshCounts {
            retained: target
                .iter()
                .filter(|row| self.unconfirmed.contains(&row.item_id))
                .count(),
            truncated,
            ..self.status_counts.clone()
        };
        let status = refresh_status_from(&self.status_source, &self.status_scan, &counts);
        debug_assert!(status.len() <= STATUS_RESERVE_BYTES);
        (status, counts)
    }

    /// The rows every active filter keeps out of `unfiltered`, and the
    /// user-filter controls for them (PX-010, PX-012), as `mode` shows
    /// them (PX-018): the table's leading rows in the active order, or the
    /// tree's leading preorder.
    ///
    /// The row ceiling applies to a forest exactly as to a table: the rows
    /// kept are the leading ones in the order the collection is published in
    /// — here the forest's preorder, each level in the active order — up to
    /// the same frame budget and row limit, each tree row charged its parent
    /// cell and item properties too. A prefix of a preorder is itself a
    /// forest, and every kept row's ancestors precede it, so the ceiling
    /// never orphans a shown process: a subtree it cuts is shown with the
    /// descendants that fit. `truncated` counts the rest, which the status
    /// line states in the same commit on every path that publishes these rows
    /// — a sample, a view switch either way, a sort, a filter — and the
    /// filter status says how many of the matching rows are shown.
    ///
    /// The thread controls (PX-019) first choose the rows the collection
    /// holds at all — thread rows only while user threads are shown, kernel
    /// threads only while they are — and the filters then choose processes
    /// among those: a thread row is kept exactly when its process row is.
    fn visible_in(
        &self,
        mode: ViewMode,
        unfiltered: &[Row],
        unconfirmed: &HashSet<ItemId>,
        gaps: &ScanGaps,
    ) -> Visible {
        let settings = self.threads;
        let admitted: std::borrow::Cow<'_, [Row]> =
            if unfiltered.iter().all(|row| threads::admits(settings, row)) {
                std::borrow::Cow::Borrowed(unfiltered)
            } else {
                std::borrow::Cow::Owned(
                    unfiltered
                        .iter()
                        .filter(|row| threads::admits(settings, row))
                        .cloned()
                        .collect(),
                )
            };
        let scope = self.owner.scope(&admitted, &self.committed_filter);
        let mut kept = threads::kept_with_processes(&admitted, |row| scope.keeps(row));
        // Every kept row's tag cell says whether its process instance is
        // tagged (PX-020), and every tagged process not kept is counted where
        // it is hidden.
        let mut tags = TagCounts::default();
        let mut tagged_kept = 0usize;
        if self.tags.tagged() > 0 {
            let mut kept_ids: HashSet<ItemId> = HashSet::new();
            for row in &mut kept {
                let tagged = self.tags.is_tagged(&row.key);
                row.set_tagged(tagged, &self.columns);
                if tagged {
                    kept_ids.insert(row.item_id);
                }
            }
            tagged_kept = kept_ids.len();
            for row in unfiltered {
                if !self.tags.is_tagged(&row.key) || kept_ids.contains(&row.item_id) {
                    continue;
                }
                if threads::admits(settings, row) {
                    tags.filtered += 1;
                } else {
                    tags.kernel_hidden += 1;
                }
            }
        }
        if self.marks() {
            for row in &mut kept {
                let recorded = self
                    .history
                    .as_ref()
                    .is_some_and(|history| history.is_recording(&row.key));
                row.set_recorded(recorded, &self.columns);
            }
        }
        let matched = kept.len();
        let matched_processes = kept.iter().filter(|row| !row.key.is_thread()).count();
        let (rows, truncated, forest) = match mode {
            ViewMode::Table => {
                let mut rows = kept;
                let truncated = bound_to_publishable_collection(
                    &mut rows,
                    self.published_limit,
                    self.dashboard_reserve(),
                );
                (rows, truncated, None)
            }
            ViewMode::Tree => {
                let generation = Generation {
                    unfiltered,
                    unconfirmed,
                    gaps,
                };
                let mut rows = tree::arrange(kept, &generation, &self.columns, self.tree_levels);
                let truncated = bound_to_publishable_collection(
                    &mut rows,
                    self.published_limit,
                    self.dashboard_reserve(),
                );
                // The arrangement never exceeds the depth limit, so the SDK
                // refuses nothing here; a refusal would be this app's defect,
                // and it publishes the rows flat rather than a refused shape.
                if let Err(error) = tree::stamp(&mut rows, self.tree_levels) {
                    debug_assert!(false, "the arranged forest was refused: {error}");
                    eprintln!("srtop: process tree refused: {error}");
                    for row in &mut rows {
                        *row = row.flat(&self.columns);
                    }
                }
                let forest = ForestSummary::of(&rows);
                (rows, truncated, Some(forest))
            }
        };
        let shown_processes = rows.iter().filter(|row| !row.key.is_thread()).count();
        let owner = self
            .owner
            .view(&scope, &admitted, shown_processes, matched_processes);
        if tagged_kept > 0 {
            tags.beyond_limit = tagged_kept - rows.iter().filter(|row| row.tagged).count();
        }
        Visible {
            tags,
            restricted: scope.is_restricted(),
            beyond_text: scope.restricts_beyond_text(),
            total: admitted.len(),
            rows,
            matched,
            matched_processes,
            truncated,
            owner,
            forest,
        }
    }

    /// The text filter's status when `shown` of the `matched` rows every filter
    /// keeps are published out of `total`. While the user filter or the PID
    /// set is active, the text filter's own counts say they are counted after
    /// them (PX-012).
    fn filter_status_for(
        &self,
        shown: usize,
        matched: usize,
        total: usize,
        beyond_text: bool,
    ) -> String {
        if !beyond_text {
            return self.committed_filter.format_committed_status(
                self.committed_generation,
                shown,
                matched,
                total,
            );
        }
        if self.committed_filter.is_empty() {
            let head = if self.committed_generation.get() == 0 {
                "Filter: none".to_string()
            } else {
                format!("Committed filter (gen {}): none", self.committed_generation)
            };
            format!("{head} · {shown} of {total} rows shown by the user filter and PID set")
        } else {
            format!(
                "{} · counted after the user filter and PID set",
                self.committed_filter.format_committed_status(
                    self.committed_generation,
                    shown,
                    matched,
                    total,
                )
            )
        }
    }

    /// The user-filter controls' changes when they say `target` (PX-012).
    fn owner_effects(&self, target: OwnerView) -> Vec<Planned> {
        let published = &self.owner_published;
        let mut plan = Vec::new();
        if target.status != published.status {
            plan.push(Planned::new(Effect::OwnerStatus(target.status)));
        }
        for (node, was, now) in [
            (OWNER_MINE, published.mine, target.mine),
            (OWNER_ALL, published.all, target.all),
        ] {
            if was != now {
                plan.push(Planned::new(Effect::OwnerEnabled { node, enabled: now }));
            }
        }
        plan
    }

    /// Re-applies every filter to the server-side collection and publishes the
    /// result after `plan` (PX-010, PX-012): the filters' status lines, the
    /// summary's match count, the rows that leave, return or move — each under
    /// its own item ID, never a new one — and the search re-counted against
    /// them, all in one plan. A row that leaves takes the table's promoted
    /// selection with it, which the SDK's settlement clears in the same commit
    /// (PX-011-G01).
    fn republish(
        &mut self,
        session: &Session,
        plan: Vec<Planned>,
    ) -> Result<Refreshed, SessionError> {
        self.republish_in(session, plan, None)
    }

    /// [`Self::republish`], into the view `switch` names when it names one
    /// (PX-018): the shown collection's model is emptied, the other's filled
    /// with the same rows under the same item IDs, and the two swap
    /// visibility, all in one transaction, so no client revision shows both
    /// collections or neither.
    fn republish_in(
        &mut self,
        session: &Session,
        plan: Vec<Planned>,
        switch: Option<ViewMode>,
    ) -> Result<Refreshed, SessionError> {
        let published = self.republish_rows(session, plan, switch);
        self.sync_republished(session);
        published
    }

    /// Brings what follows the rows to what a republication left, committed
    /// or not: the action controls, the drill-down and the window. Called
    /// once every server-side set the republication may put back is settled.
    fn sync_republished(&mut self, session: &Session) {
        self.debug_check_tag_accounting();
        // A filter, search, sort, thread or view change can move the
        // selection off a prepared intent's process (PX-030), and the
        // drill-down follows the inspector (PX-073-G01).
        self.sync_actions(session);
        self.sync_drill_target(session);
        self.sync_window(session);
    }

    /// [`Self::republish_in`], before what follows the rows is brought along.
    fn republish_rows(
        &mut self,
        session: &Session,
        mut plan: Vec<Planned>,
        switch: Option<ViewMode>,
    ) -> Result<Refreshed, SessionError> {
        let mode = switch.unwrap_or(self.mode);
        let visible = self.visible_in(mode, &self.unfiltered_rows, &self.unconfirmed, &self.gaps);
        let forest = visible.forest;
        let tag_counts = visible.tags;
        let target = visible.rows;
        let filter_matches = visible.restricted.then_some(visible.matched_processes);
        // A paused view re-projects its frozen rows, and its freshness line
        // keeps saying it is paused (PX-015).
        let summary = self.summarize_with_matches(filter_matches);
        let summary = self.labelled(summary);
        let filter_status = self.filter_status_for(
            target.len(),
            visible.matched,
            visible.total,
            visible.beyond_text,
        );
        let (batch, max_ops, max_bytes) = self.planning_limits(session);
        // The rows this publishes may not be the ones the last sample's
        // status counted: a switch to the tree, whose rows cost more bytes,
        // or a sort or filter that brings other rows under the ceiling
        // (PX-018). The status counts these rows, in this commit.
        let (status, counts) = self.republished_status(&target, visible.truncated);
        if status != self.status {
            plan.push(Planned::new(Effect::Status(status)));
        }
        self.status_counts = counts;
        if filter_status != self.filter_status {
            plan.push(Planned::new(Effect::FilterStatus(filter_status)));
        }
        plan.extend(self.owner_effects(visible.owner));
        plan.extend(self.threads_effects(&self.unfiltered_rows));
        plan.extend(summary_effects(&self.summary, &summary));

        let switched = match switch {
            Some(to) => {
                plan.extend(self.plan_switch(to, &target, batch, max_bytes));
                true
            }
            None => {
                // The order this very plan announces, which its rows are in.
                let announced = plan.iter().find_map(|planned| match &planned.effect {
                    Effect::SortLabel { activates, .. } => *activates,
                    _ => None,
                });
                let sort = announced.or(self.sort);
                plan.extend(
                    self.plan_headed_rows(session, sort, &target, batch, max_ops, max_bytes),
                );
                false
            }
        };
        // The rows reach the client once every entry before this one has.
        let rows_end = plan.len();
        #[cfg(test)]
        commit_fault::note_rows_end(rows_end);
        plan.extend(self.view_effects(mode, forest.as_ref()));
        // The tags status after the rows whose tag cells it describes
        // (PX-020).
        plan.extend(self.tags_effects(tag_counts));
        // The client holds these rows, in this view, under this tag set and
        // its status, once every entry up to here has committed.
        let counts_end = plan.len();
        // The search counts the newly filtered rows; a target a filter hid is
        // reported as no longer shown, never replaced (PX-011). So is the
        // inspector's (PX-013), and a row these rows put under a parent the
        // client keeps collapsed is no longer selected there (PX-018).
        plan.extend(self.search_effects(&target, &self.unfiltered_rows, &self.unconfirmed));
        let held = self.reconcile_disclosure(&target, switched);
        plan.extend(self.inspector_effects(&target, &self.unfiltered_rows, &self.unconfirmed));
        if switched {
            // The selection survives the switch by item ID (PX-018): the
            // other view never held it, so the server promotes the process
            // the inspector describes — the user's own last selection — in the
            // same commit that shows the view. While follow is on, only the
            // followed process may be promoted (PX-017).
            let selected = self
                .inspector
                .selected_row()
                .and_then(|selected| target.iter().find(|row| row.item_id == selected.item_id))
                .filter(|row| {
                    self.follow
                        .following()
                        .is_none_or(|followed| followed == row.item_id)
                })
                .cloned();
            if let Some(row) = selected {
                // A promotion reveals: in a freshly filled tree nothing is
                // collapsed, so the mirror has nothing to expand (PX-018).
                self.reveal_in_mirror(&target, row.item_id);
                plan.push(Planned::new(Effect::Promote(mode.node(), Box::new(row))));
            }
        }
        // Follow last (PX-017): a filter that hides the followed process
        // stops follow; a sort or a filter that moves it needs nothing, as the
        // client reveals the hinted item wherever it moves. A switch carries
        // it into the shown view: the new collection holds no hint yet
        // (PX-018).
        self.follow.track(
            &target,
            &self.unfiltered_rows,
            self.threads.user,
            &self.last_seen,
        );
        let follow = self.follow_after(mode, &target, switched, &plan);
        plan.extend(follow);
        if switched {
            // The whole switch is one transaction when it fits one, so the
            // shown view, its selection and its hint arrive together.
            let ops: usize = plan.iter().map(Planned::operations).sum();
            let bytes: usize = plan.iter().map(|planned| planned.bytes).sum();
            if ops <= max_ops && bytes <= max_bytes {
                let last = plan.len() - 1;
                for planned in &mut plan[..last] {
                    planned.joins_next = true;
                }
            }
        }

        let mut result = Refreshed::default();
        count(&plan, &mut result);

        if plan.is_empty() {
            refresh_sort_values(&mut self.rows, &target);
            self.ids.retain(&self.unfiltered_rows);
            self.search.observe(&self.rows);
            self.state_processes();
            return Ok(result);
        }

        let (transactions, reached, outcome) =
            commit_reaching(session, &plan, max_ops, max_bytes, &mut self.published());
        result.transactions = transactions;
        if reached >= rows_end {
            // The collection's rows, a scan's that could not commit included.
            self.state_processes();
        }
        self.settle_disclosure(held, reached >= rows_end);
        self.settle_tag_counts(tag_counts, reached >= counts_end);
        refresh_sort_values(&mut self.rows, &target);
        self.ids.retain(&self.unfiltered_rows);
        self.prune_collapsed();
        self.search.observe(&self.rows);
        outcome.map(|()| result)
    }

    /// Makes `choice` the user filter (PX-012), as a button does: the user
    /// field is emptied, and every filter is applied again. The rows keep
    /// their item IDs whichever are shown.
    pub fn choose_owner(
        &mut self,
        session: &Session,
        choice: OwnerChoice,
    ) -> Result<Refreshed, SessionError> {
        self.owner.choose(choice);
        let mut plan = Vec::new();
        if !input_value(session, OWNER_INPUT).is_empty() {
            plan.push(Planned::new(Effect::OwnerValue {
                node: OWNER_INPUT,
                value: String::new(),
            }));
        }
        self.republish(session, plan)
    }

    /// The user field's new text (PX-012): empty is every visible user, digits
    /// a UID, anything else an account name.
    pub fn set_owner_input(
        &mut self,
        session: &Session,
        text: &str,
    ) -> Result<Refreshed, SessionError> {
        let kept = self.owner.set_input(text).to_string();
        let mut plan = Vec::new();
        if input_value(session, OWNER_INPUT) != kept {
            plan.push(Planned::new(Effect::OwnerValue {
                node: OWNER_INPUT,
                value: kept,
            }));
        }
        self.republish(session, plan)
    }

    /// The PID-set field's new text (PX-012).
    pub fn set_pid_set(
        &mut self,
        session: &Session,
        text: &str,
    ) -> Result<Refreshed, SessionError> {
        let kept = self.owner.set_pid_set(text).to_string();
        let mut plan = Vec::new();
        if input_value(session, PID_SET_INPUT) != kept {
            plan.push(Planned::new(Effect::OwnerValue {
                node: PID_SET_INPUT,
                value: kept,
            }));
        }
        self.republish(session, plan)
    }

    /// The user filter, PID set and account-name cache (PX-012).
    pub fn owner_filter(&self) -> &OwnerFilter {
        &self.owner
    }

    /// The user-filter status this view last published (PX-012).
    pub fn owner_status(&self) -> &str {
        &self.owner_published.status
    }

    /// Stages and commits a filter query (PX-010).
    pub fn set_filter(
        &mut self,
        session: &Session,
        query: &str,
    ) -> Result<Refreshed, SessionError> {
        let generation = self.stage_filter(session, query)?;
        self.commit_filter(session, generation)
    }

    /// Handles a client `TEXT_EDIT` event on the filter input (PX-010).
    pub fn handle_client_text_edit(
        &mut self,
        session: &Session,
        text: &str,
    ) -> Result<Refreshed, SessionError> {
        self.set_filter(session, text)
    }

    /// The active committed filter query.
    pub fn committed_filter(&self) -> &FilterQuery {
        &self.committed_filter
    }

    /// Monotonic generation of the active committed filter query.
    pub fn committed_generation(&self) -> FilterGeneration {
        self.committed_generation
    }

    /// Currently allocated filter generation.
    pub fn filter_generation(&self) -> FilterGeneration {
        self.filter_generation
    }

    /// Pending staged filter, if any.
    pub fn pending_filter(&self) -> Option<&PendingFilter> {
        self.pending_filter.as_ref()
    }

    /// Current filter status text.
    pub fn filter_status(&self) -> &str {
        &self.filter_status
    }

    /// Count of unfiltered rows retained server-side.
    pub fn unfiltered_row_count(&self) -> usize {
        self.unfiltered_rows.len()
    }

    /// Unfiltered rows retained server-side.
    #[allow(dead_code)]
    pub(crate) fn unfiltered_rows(&self) -> &[Row] {
        &self.unfiltered_rows
    }

    /// The server's search state (PX-011).
    pub fn search(&self) -> &Search {
        &self.search
    }

    /// The search status text this view last published (PX-011).
    pub fn search_status(&self) -> &str {
        &self.search_published.status
    }

    /// Replaces the search query (PX-011): parsed by the filter's rules under a
    /// new monotonic generation, and targeting the first match in published
    /// order. No row is hidden, moved or changed: only the search controls are
    /// published.
    pub fn set_search(
        &mut self,
        session: &Session,
        query: &str,
    ) -> Result<Refreshed, SessionError> {
        self.search_as(session, Holder::Every, query)
    }

    /// [`Self::set_search`], typed by `client` (PX-018): the match it
    /// promotes is that client's selection.
    pub fn set_search_from(
        &mut self,
        session: &Session,
        client: &[u8],
        query: &str,
    ) -> Result<Refreshed, SessionError> {
        self.search_as(session, Holder::Client(client.to_vec()), query)
    }

    fn search_as(
        &mut self,
        session: &Session,
        holder: Holder,
        query: &str,
    ) -> Result<Refreshed, SessionError> {
        let selected = self.search.set_query(query, &self.rows);
        let raw = self.search.query().raw().to_string();
        let mut plan = Vec::new();
        if input_value(session, SEARCH_INPUT) != raw {
            plan.push(Planned::new(Effect::SearchValue {
                node: SEARCH_INPUT,
                value: raw,
            }));
        }
        plan.extend(self.promotion(selected));
        self.publish_search(session, plan, holder)
    }

    /// Applies one Next or Previous click (PX-011).
    pub fn step_search(
        &mut self,
        session: &Session,
        step: SearchStep,
    ) -> Result<Refreshed, SessionError> {
        self.step_search_as(session, Holder::Every, step)
    }

    /// [`Self::step_search`], clicked by `client` (PX-018).
    pub fn step_search_from(
        &mut self,
        session: &Session,
        client: &[u8],
        step: SearchStep,
    ) -> Result<Refreshed, SessionError> {
        self.step_search_as(session, Holder::Client(client.to_vec()), step)
    }

    fn step_search_as(
        &mut self,
        session: &Session,
        holder: Holder,
        step: SearchStep,
    ) -> Result<Refreshed, SessionError> {
        let selected = self.search.step(step, &self.rows);
        let plan = self.promotion(selected).into_iter().collect();
        self.publish_search(session, plan, holder)
    }

    /// Keeps the PID field's text (PX-011). Typing never moves the target; it
    /// only enables Go to PID when the text is a PID.
    pub fn set_pid_input(
        &mut self,
        session: &Session,
        text: &str,
    ) -> Result<Refreshed, SessionError> {
        let kept = self.search.set_pid_input(text).to_string();
        let mut plan = Vec::new();
        if input_value(session, PID_INPUT) != kept {
            plan.push(Planned::new(Effect::SearchValue {
                node: PID_INPUT,
                value: kept,
            }));
        }
        self.publish_search(session, plan, Holder::Every)
    }

    /// Applies one Go to PID click (PX-011): an explicit new search that
    /// resolves the PID field to the published row the latest scan confirmed
    /// with that PID.
    pub fn go_to_pid(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        self.go_to_pid_as(session, Holder::Every)
    }

    /// [`Self::go_to_pid`], clicked by `client` (PX-018).
    pub fn go_to_pid_from(
        &mut self,
        session: &Session,
        client: &[u8],
    ) -> Result<Refreshed, SessionError> {
        self.go_to_pid_as(session, Holder::Client(client.to_vec()))
    }

    fn go_to_pid_as(
        &mut self,
        session: &Session,
        holder: Holder,
    ) -> Result<Refreshed, SessionError> {
        let selected = self.search.go_to_pid(&self.rows, &self.unconfirmed);
        let plan = self.promotion(selected).into_iter().collect();
        self.publish_search(session, plan, holder)
    }

    /// The promotion of the row an explicit search just `selected` (PX-011,
    /// PX-011-G01). Promoting the item already promoted is a new promotion and
    /// reveals it again. A search that selected nothing plans nothing, so the
    /// promotion — and the client's native selection — stay as they were.
    fn promotion(&self, selected: Option<ItemId>) -> Option<Planned> {
        let item = selected?;
        let row = self.rows.iter().find(|row| row.item_id == item)?;
        // On the shown collection (PX-018): in the tree, the client expands
        // exactly the collapsed parents above the match to reveal it, and
        // reports each with `EXPANSION_CHANGED` (PX-018-G01).
        Some(Planned::new(Effect::Promote(
            self.mode.node(),
            Box::new(row.clone()),
        )))
    }

    /// The item the table's promoted selection names, as the store holds it
    /// after the last commit (PX-011).
    pub fn promoted_selection(&self) -> Option<ItemId> {
        self.promoted
    }

    /// Types `text` into the PID field and clicks Go to PID (PX-011).
    pub fn jump_to_pid(
        &mut self,
        session: &Session,
        text: &str,
    ) -> Result<Refreshed, SessionError> {
        self.set_pid_input(session, text)?;
        self.go_to_pid(session)
    }

    /// The search controls' changes when the client holds `rows` (PX-011).
    fn search_effects(
        &self,
        rows: &[Row],
        unfiltered: &[Row],
        unconfirmed: &HashSet<ItemId>,
    ) -> Vec<Planned> {
        let target = self.search.view(rows, unfiltered, unconfirmed);
        let published = &self.search_published;
        let mut plan = Vec::new();
        if target.status != published.status {
            plan.push(Planned::new(Effect::SearchStatus(target.status)));
        }
        for (node, was, now) in [
            (SEARCH_PREVIOUS, published.previous, target.previous),
            (SEARCH_NEXT, published.next, target.next),
            (PID_GO, published.go, target.go),
        ] {
            if was != now {
                plan.push(Planned::new(Effect::SearchEnabled { node, enabled: now }));
            }
        }
        plan
    }

    /// Publishes `plan` and the search controls' changes over the rows already
    /// published (PX-011). The rows are not touched. A promotion in `plan` is
    /// `holder`'s selection (PX-018).
    fn publish_search(
        &mut self,
        session: &Session,
        mut plan: Vec<Planned>,
        holder: Holder,
    ) -> Result<Refreshed, SessionError> {
        // A promotion is a selection too: the inspector follows it, under a
        // new generation, exactly as it follows a click (PX-013).
        let promoted = plan.iter().find_map(|planned| match &planned.effect {
            Effect::Promote(_, row) => Some(row.as_ref().clone()),
            _ => None,
        });
        // The promotion reveals its match: in the tree every client expands
        // the collapsed parents above it before it reports them, so every
        // client's mirror expands them now (PX-018).
        let mut unrevealed = None;
        let unselected = (self.inspector.hold(), self.holder.clone());
        if let Some(row) = &promoted {
            self.inspector.select(row);
            self.holder = holder;
            // While follow is on, the match is the process followed next
            // (PX-017): the hint moves to it.
            self.follow.selected(Some(row));
            let held = self.disclosure.clone();
            let rows = std::mem::take(&mut self.rows);
            if self.reveal_in_mirror(&rows, row.item_id) {
                unrevealed = Some(held);
            }
            self.rows = rows;
        }
        plan.extend(self.search_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed));
        plan.extend(self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed));
        let follow = self.follow_table_effects(&plan);
        plan.extend(follow);
        plan.extend(self.follow_view_effects());
        let promotion_at = plan
            .iter()
            .position(|planned| matches!(planned.effect, Effect::Promote(..)));
        // What every client held before the promotion: a report observed at
        // this revision or earlier was sent before the client applied it.
        let before = session.current_revision();
        let (published, reached) = self.publish_controls_reaching(session, plan);
        // A promotion that never committed revealed nothing on a client, even
        // when the same item was already promoted before: the mirror keeps
        // the parents the clients keep collapsed, and the inspector keeps the
        // selection the clients still show (verification V5-I1). Follow's
        // retarget is not put back.
        if promotion_at.is_some_and(|at| reached <= at) {
            if let Some(held) = unrevealed {
                self.disclosure = held;
            }
            let (inspector, holder) = unselected;
            self.inspector.restore(inspector);
            self.holder = holder;
        } else if let (Some(row), Some(_)) = (&promoted, promotion_at) {
            if let Holder::Client(client) = &self.holder {
                self.selections.searched(client);
            }
            if self.mode == ViewMode::Tree {
                self.revealing = Some(Revealing {
                    item: row.item_id,
                    before,
                });
            }
        }
        // A promotion is a selection: the drill-down follows the inspector
        // once the promotion committed or was put back (PX-073-G01, Codex
        // review of PR #139).
        self.sync_drill_target(session);
        self.sync_window(session);
        published
    }

    /// Commits `plan`, which changes controls only and no row, in bounded
    /// transactions, then brings the drill-down to the inspector's target
    /// (PX-073-G01): every inspector publication but a search's goes
    /// through here.
    fn publish_controls(
        &mut self,
        session: &Session,
        plan: Vec<Planned>,
    ) -> Result<Refreshed, SessionError> {
        let published = self.publish_controls_reaching(session, plan).0;
        self.sync_drill_target(session);
        self.sync_window(session);
        published
    }

    /// [`Self::publish_controls`], and how many of `plan`'s entries
    /// committed ([`commit_reaching`]).
    fn publish_controls_reaching(
        &mut self,
        session: &Session,
        plan: Vec<Planned>,
    ) -> (Result<Refreshed, SessionError>, usize) {
        let mut result = Refreshed::default();
        if plan.is_empty() {
            // The selection may still have moved (PX-030).
            self.sync_actions(session);
            return (Ok(result), 0);
        }
        count(&plan, &mut result);
        let max_ops = session.with_store(|store| store.limits().max_transaction_operations.max(1));
        let (transactions, reached, outcome) = commit_reaching(
            session,
            &plan,
            max_ops,
            MAX_TRANSACTION_PAYLOAD_BYTES,
            &mut self.published(),
        );
        result.transactions = transactions;
        // An inspector publication follows a selection change: one that
        // moved off a prepared intent's process withdraws it (PX-030).
        self.sync_actions(session);
        (outcome.map(|()| result), reached)
    }

    /// The inspector's changes when the client holds `rows` out of the
    /// server-side collection `unfiltered` (PX-013).
    fn inspector_effects(
        &self,
        rows: &[Row],
        unfiltered: &[Row],
        unconfirmed: &HashSet<ItemId>,
    ) -> Vec<Planned> {
        let target = self.inspector.view(
            rows,
            unfiltered,
            unconfirmed,
            self.owner.names(),
            &self.last_seen,
        );
        let published = &self.inspector_published;
        let lines: Vec<Planned> = [
            (INSPECTOR_STATUS, target.status, &published.status),
            (INSPECTOR_PROCESS, target.process, &published.process),
            (INSPECTOR_DETAILS, target.details, &published.details),
            (INSPECTOR_METRICS, target.metrics, &published.metrics),
            (INSPECTOR_HISTORY, self.history_line(), &published.history),
            (INSPECTOR_COMMAND, target.command, &published.command),
        ]
        .into_iter()
        .filter(|(_, now, was)| now != *was)
        .map(|(node, text, _)| Planned::new(Effect::InspectorText { node, text }))
        .collect();
        let mut planned = self.ineligible_target_effects(unfiltered, unconfirmed);
        // One unit with the inspector's status line, which says the target
        // is a historical record (PX-031-G01): no revision shows that line
        // with an action enabled for it. Its lines come first in `lines`.
        let with_status = matches!(
            lines.first().map(|line| &line.effect),
            Some(Effect::InspectorText { node, .. }) if *node == INSPECTOR_STATUS
        );
        let count = planned.len();
        for (index, effect) in planned.iter_mut().enumerate() {
            effect.joins_next = index + 1 < count || with_status;
        }
        planned.extend(lines);
        planned
    }

    /// Prepare and the shown Confirm disabled, and Prepare's description
    /// saying why, when no action applies to the inspector's target as a
    /// plan publishing `unfiltered` rows, `unconfirmed` of them kept, leaves
    /// it (PX-031-G01): not the latest scan's own listed instance, or a
    /// listed one a detail read found exited. The gate records the reason
    /// now; only what it last published differently is planned, so an
    /// unchanged target plans nothing. Never enables a control: the gate
    /// does that, after this view tells it the target is live. Takes the
    /// gate's lock after this view's, the order every holder of both takes
    /// them.
    fn ineligible_target_effects(
        &self,
        unfiltered: &[Row],
        unconfirmed: &HashSet<ItemId>,
    ) -> Vec<Planned> {
        let Some(gate) = &self.actions else {
            return Vec::new();
        };
        let Some(key) = self.inspector.selected_row().map(|row| &row.key) else {
            return Vec::new();
        };
        let state = self.state_in(key, unfiltered, unconfirmed);
        let Some(reason) = crate::actions::ineligible(&state, self.inspector.read_exit(key)) else {
            return Vec::new();
        };
        let controls = crate::actions::lock_actions(gate).ineligible_target_controls(&reason);
        controls
            .disable
            .into_iter()
            .map(|node| Planned::new(Effect::ActionDisabled(node)))
            .chain(
                controls
                    .prepare_description
                    .map(|text| Planned::new(Effect::PrepareDescription(text))),
            )
            .collect()
    }

    /// Applies one table selection (PX-013). `item` is the only thing the
    /// server reads from a `SELECTION_CHANGED`, and it is untrusted: it is
    /// resolved against the rows this view publishes, and only a published
    /// row becomes the inspector's target, under a new generation, with its
    /// details asked of the worker. Any other item — unknown, no longer
    /// published, or no item at all — is refused under a new generation too,
    /// so no earlier read can land on it, and nothing is read for it. The
    /// native highlight is the client's; nothing here selects a row.
    ///
    /// While follow is on (PX-017), a selection of another shown row makes
    /// that row the followed process: the table's `keep_visible` hint moves to
    /// it, and a promoted `value` naming another process is withdrawn in the
    /// same commit, which keeps the user's later local selection
    /// (PX-011-G01). A selection that names no shown row stops follow and
    /// clears the hint. Nothing is ever promoted on a selection, so no reply
    /// can replace a newer local selection, whatever the round trip.
    pub fn select_item(
        &mut self,
        session: &Session,
        client: &[u8],
        item: Option<ItemId>,
    ) -> Result<Refreshed, SessionError> {
        let observed = session.current_revision();
        self.select_item_in(session, client, observed, self.mode.node(), item)
    }

    /// [`Self::select_item`], reported by `client`, which showed revision
    /// `observed`, on the collection `node` (PX-018). Only the shown collection's selection is the user's: a
    /// report from the hidden one — sent before a switch reached that client
    /// — names rows it no longer holds, and is ignored rather than taken for
    /// an empty selection, so it neither clears the inspector nor stops
    /// follow. A report naming a tree row now hidden under a parent the
    /// reporting client keeps collapsed is a selection that client has since
    /// dropped: the inspector is cleared and follow is left as it is. Another
    /// client's disclosure never hides it: each client discloses on its own,
    /// and one that attaches later starts all expanded.
    pub fn select_item_in(
        &mut self,
        session: &Session,
        client: &[u8],
        observed: u64,
        node: NodeId,
        item: Option<ItemId>,
    ) -> Result<Refreshed, SessionError> {
        if node != self.mode.node() {
            return Ok(Refreshed::default());
        }
        let row = item.and_then(|item| self.rows.iter().find(|row| row.item_id == item).cloned());
        // The selection is now this client's: its disclosure, and no other
        // client's, decides whether the inspector's and follow's process is
        // hidden (PX-018).
        self.holder = Holder::Client(client.to_vec());
        // A row hidden under a parent the client keeps collapsed cannot be
        // selected there: a report naming one was sent before a commit moved
        // the row under that parent, and the client has since dropped the
        // selection (`OutlineCollectionAdapter.update` restores it only to a
        // shown row, with selection events suppressed, and a later expand
        // restores nothing). The client now has no selection, so neither has
        // the inspector; follow is not a selection and stays on its process
        // (PX-018).
        let hidden = row
            .as_ref()
            .is_some_and(|row| self.hidden_under(&self.rows, row.item_id).is_some());
        let shown = match row.as_ref().map(picked) {
            Some(row) if hidden => Shown::Perhaps(row),
            Some(row) => Shown::Process(row),
            None => Shown::Nothing,
        };
        self.selections.reported(client, observed, shown);
        if hidden {
            self.inspector.clear_hidden();
        } else {
            match &row {
                Some(row) => self.inspector.select(row),
                None => self.inspector.refuse(item),
            }
            self.follow.selected(row.as_ref());
        }
        self.publish_selection(session)
    }

    /// Applies a user-cleared selection (PX-017-G02): a `SELECTION_CHANGED`
    /// with no `value`, sent when the user left the shown collection with
    /// nothing selected. The inspector says the selection was cleared under a
    /// new generation and reads nothing; follow, if on, stops with that reason
    /// and clears its hint, and turning it on again is refused until a row is
    /// selected.
    pub fn clear_selection(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        let observed = session.current_revision();
        self.clear_selection_in(session, &[], observed, self.mode.node())
    }

    /// [`Self::clear_selection`], reported by `client`, which showed revision
    /// `observed`, on the collection `node` (PX-018): a clear from the hidden collection, sent before a
    /// switch reached that client, is ignored like a selection from it. A
    /// clear is that client's selection, as a selection is. A collapse is
    /// not a clear: it sends only `EXPANSION_CHANGED`
    /// ([`Self::expansion_changed`]).
    pub fn clear_selection_in(
        &mut self,
        session: &Session,
        client: &[u8],
        observed: u64,
        node: NodeId,
    ) -> Result<Refreshed, SessionError> {
        if node != self.mode.node() {
            return Ok(Refreshed::default());
        }
        self.holder = Holder::Client(client.to_vec());
        self.selections.reported(client, observed, Shown::Nothing);
        self.inspector.clear();
        self.follow.cleared();
        self.publish_selection(session)
    }

    /// Decides which process a command is about that `client`, showing revision
    /// `observed`, gave `of` a place of the window, and has the inspector
    /// describe it; or says that it is not certain (R4).
    ///
    /// Where nobody has selected anything since this client did, the command is
    /// about that process, given anywhere and over any delay: the inspector was
    /// about to follow. Otherwise the inspector's command is about the process
    /// it named there, a context menu's about the row its client shows
    /// selected, to which the inspector is brought back, and one of the Process
    /// menu or the toolbar needs both to be one process; where its client has
    /// nothing selected the inspector alone counts. A client that has chosen
    /// another process after it read what the inspector named no longer means
    /// that one.
    pub(crate) fn aim(
        &mut self,
        session: &Session,
        client: &[u8],
        observed: u64,
        of: CommandOf,
    ) -> Result<Result<(), String>, SessionError> {
        let present = self.inspector.selected_row().map(|row| &row.key);
        let shown = self.selections.at(client, observed);
        let last = matches!(&self.holder, Holder::Client(holder) if holder == client);
        if last && self.selections.chose(client, observed, present) {
            return Ok(Ok(()));
        }
        // What the inspector said there, and says now.
        let named = self.said.named.at(observed);
        let named = named.filter(|(_, named)| named.as_ref() == present);
        let stands =
            named.is_some_and(|(from, _)| !self.selections.left(client, observed, from, present));
        let certain = match (&shown, of) {
            (Shown::Process(row), CommandOf::Row) if Some(&row.key) != present => {
                let item = row.item;
                let Some(row) = self.rows.iter().find(|row| row.item_id == item).cloned() else {
                    return Ok(Err(CHANGED_MEANWHILE.to_string()));
                };
                // A command, and no selection of this client's: what it shows
                // selected may be another one by now, whose command the next is.
                self.holder = Holder::Brought(client.to_vec());
                self.inspector.select(&row);
                self.follow.selected(Some(&row));
                self.publish_selection(session)?;
                true
            }
            (Shown::Process(_), CommandOf::Row) => true,
            (_, CommandOf::Inspector) | (Shown::Nothing, _) => stands,
            (Shown::Process(row), _) => stands && Some(&row.key) == present,
            (Shown::Perhaps(row), _) => stands && present.is_none_or(|key| *key == row.key),
            (Shown::Unknown, _) => false,
        };
        Ok(certain.then_some(()).ok_or(CHANGED_MEANWHILE.to_string()))
    }

    /// Has the status bar say `why` a command was not carried out, for
    /// [`NOTICE_FOR`].
    fn refuse_command(&mut self, session: &Session, why: String) {
        self.notice = Some((why, self.clock.now()));
        self.sync_window(session);
        // The refresh loop's timer takes it back.
        self.wake_observation();
    }

    /// Whether a report of `collection` observed at `observed` is not taken: it
    /// was sent before its client had the newest match of a search, which then
    /// replaced that selection there without a further report (§7.6), or the
    /// switch to the other list. Only the window asks (PX-073-G21): the shell
    /// takes the former as it always did.
    fn overtaken(&self, collection: NodeId, observed: u64) -> bool {
        self.dashboard.is_some()
            && (collection != self.mode.node() || self.selections.overtaken(observed))
    }

    /// The selection of every client whose row is now in a branch it keeps
    /// collapsed is gone there.
    fn drop_collapsed_selections(&mut self) {
        for (client, entry) in &self.disclosure.clients {
            if let Shown::Process(row) = self.selections.at(client, u64::MAX) {
                let collapsed = |item: &ItemId| entry.collapsed.contains(item);
                if outermost_collapsed(&self.rows, row.item, collapsed).is_some() {
                    self.selections.collapsed(client, row);
                }
            }
        }
    }

    /// Publishes the inspector and follow after a selection or a clear.
    fn publish_selection(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        let mut plan = self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed);
        let follow = self.follow_table_effects(&plan);
        plan.extend(follow);
        plan.extend(self.follow_view_effects());
        // In the window a match stands until something else is selected. The
        // client that selected it keeps its own row, and one that attaches
        // later does not show the match beside an inspector of another process.
        if self.dashboard.is_some()
            && self.promoted.is_some()
            && self.inspector.selected() != self.promoted
        {
            plan.push(Planned::new(Effect::Withdraw(self.mode.node())));
        }
        // The drill-down follows the inspector's target (PX-073-G01):
        // `publish_controls` brings it along.
        self.publish_controls(session, plan)
    }

    /// Follow selected process (PX-017).
    pub fn follow(&self) -> &Follow {
        &self.follow
    }

    /// Whether the published rows hold the recording mark (PX-073-G20): in
    /// the dashboard's window, always, so a recording changes one cell.
    fn marks(&self) -> bool {
        self.dashboard.is_some()
    }

    /// The follow controls as this view last published them (PX-017).
    pub fn follow_view(&self) -> &FollowView {
        &self.follow_published
    }

    /// Applies one follow toggle request (PX-017): `Some(true)` turns follow
    /// on for the process the inspector describes, the user's own selection,
    /// and sets the table's `keep_visible` hint to it, which reveals it at
    /// once without touching the selection; `Some(false)` turns follow off and
    /// clears the hint; `None` (a request without a boolean) changes nothing.
    /// A selection that is not a shown row is refused with its reason. Nothing
    /// is promoted: a promoted `value` naming another process is withdrawn
    /// instead (PX-011-G01). The toggle's value is always published: the
    /// client's checkbox already shows what was asked, so a refusal puts it
    /// back (§6.3).
    pub fn set_follow(
        &mut self,
        session: &Session,
        on: Option<bool>,
    ) -> Result<Refreshed, SessionError> {
        // The dashboard's window has no follow and no control of it
        // (PX-073-G20): nothing can turn it on there.
        if self.dashboard.is_some() {
            return Ok(Refreshed::default());
        }
        match on {
            Some(true) => {
                let selected = self.inspector.selected_row().cloned();
                self.follow.turn_on(
                    selected.as_ref(),
                    &self.rows,
                    &self.unfiltered_rows,
                    &self.last_seen,
                );
            }
            Some(false) => self.follow.turn_off(),
            None => {}
        }
        let mut plan = self.follow_table_effects(&[]);
        let target = self.follow_view_in(self.mode, &self.rows);
        plan.push(Planned::new(Effect::FollowValue(target.checked)));
        if target.status != self.follow_published.status {
            plan.push(Planned::new(Effect::FollowStatus(target.status)));
        }
        self.publish_controls(session, plan)
    }

    /// The follow controls' changes over the rows already published (PX-017).
    fn follow_view_effects(&self) -> Vec<Planned> {
        if self.dashboard.is_some() {
            return Vec::new();
        }
        follow_view_effects(
            &self.follow_view_in(self.mode, &self.rows),
            &self.follow_published,
        )
    }

    /// Follow's hold on the shown collection once `plan`, which changes no
    /// row, commits (PX-017): see [`follow_table_effects`]. A search
    /// promotion in `plan` is the promoted `value` after it.
    fn follow_table_effects(&self, plan: &[Planned]) -> Vec<Planned> {
        let promoted = promotion_in(plan).or(self.promoted);
        follow_table_effects(
            self.mode.node(),
            self.follow.followed(),
            self.keep_visible,
            promoted,
        )
    }

    /// Follow's plan once `plan` commits and the client holds `rows` in
    /// `mode` (PX-017, PX-018): its hold on that view's collection and the
    /// follow controls' changes. `fresh` is a collection this plan just filled
    /// by a view switch, which holds no hint and no promotion of its own yet:
    /// follow carries over by hinting the same item ID there.
    fn follow_after(
        &self,
        mode: ViewMode,
        rows: &[Row],
        fresh: bool,
        plan: &[Planned],
    ) -> Vec<Planned> {
        let (hinted, held) = if fresh {
            (None, None)
        } else {
            (self.keep_visible, self.promoted)
        };
        let promoted = promotion_in(plan).or(held);
        let mut follow =
            follow_table_effects(mode.node(), self.follow.followed(), hinted, promoted);
        if self.dashboard.is_none() {
            follow.extend(follow_view_effects(
                &self.follow_view_in(mode, rows),
                &self.follow_published,
            ));
        }
        follow
    }

    /// The follow controls for a client that holds `rows` in `mode`: in the
    /// tree, the status also says when the followed process is hidden under a
    /// parent the selecting client (`holder`) reported collapsed, because
    /// `keep_visible` never expands one and a local expand never scrolls
    /// (PX-017-G01, PX-018).
    fn follow_view_in(&self, mode: ViewMode, rows: &[Row]) -> FollowView {
        match mode {
            ViewMode::Table => self.follow.view(rows),
            ViewMode::Tree => {
                let hidden = self
                    .follow
                    .following()
                    .and_then(|item| self.hidden_under(rows, item));
                self.follow.view_tree(rows, hidden)
            }
        }
    }

    /// The outermost tree row the selecting client (`holder`) reported
    /// collapsed whose subtree in `rows` holds `item`, if any (PX-018). Every
    /// client holds a promotion made in process, so any client's collapsed
    /// parent hides that one.
    fn hidden_under<'a>(&self, rows: &'a [Row], item: ItemId) -> Option<&'a Row> {
        match &self.holder {
            Holder::Client(client) | Holder::Brought(client) => {
                let collapsed = self.disclosure.of(client)?;
                outermost_collapsed(rows, item, |row| collapsed.contains(row))
            }
            Holder::Every => {
                if self.disclosure.clients.is_empty() {
                    return None;
                }
                outermost_collapsed(rows, item, |row| self.disclosure.any_collapsed(row))
            }
        }
    }

    /// Forgets every collapsed item the published tree no longer holds, with
    /// exactly the client's rule (`OutlineCollectionAdapter.pruneCollapsedItems`
    /// keeps every collapsed item its model still holds), for every client:
    /// an item that has no children for a while stays collapsed, and hides the
    /// children it gains again (PX-018-G01, PX-018). Outside the tree nothing
    /// is collapsed.
    fn prune_collapsed(&mut self) {
        if self.mode != ViewMode::Tree {
            self.disclosure.clear();
            self.revealing = None;
            return;
        }
        self.disclosure.prune_to(&self.rows);
        self.drop_collapsed_selections();
    }

    /// Brings the server's mirror of the clients' disclosure and of the
    /// selection up to `target`, the rows a plan is about to publish (PX-018).
    ///
    /// A client keeps a collapsed item while its model holds it, and every
    /// item starts expanded in a tree a view switch (`fresh`) just filled. A
    /// shown row that `target` places under an item the selecting client
    /// keeps collapsed has no row on that client, so its native selection is
    /// gone: the outline restores a selection only to a shown row, with
    /// selection events suppressed while it applies the commit, so no
    /// `SELECTION_CHANGED` reports it. The inspector is cleared to match,
    /// exactly as for a collapse ([`Self::expansion_changed`]). Another
    /// client's collapsed items never clear it. Follow is not a selection: it
    /// stays on its process, and its status says it is hidden under the
    /// collapsed parent.
    ///
    /// The plan has not committed yet, so what this changes is held: if the
    /// rows never reach the client ([`Self::settle_disclosure`]), the mirror
    /// and the inspector are put back exactly as they were. Only a sample or
    /// a filter (the text filter, the user filter, the PID set) can move a
    /// row under a collapsed parent: a sort only reorders siblings, and a
    /// switch fills a tree that starts expanded.
    fn reconcile_disclosure(&mut self, target: &[Row], fresh: bool) -> HeldDisclosure {
        let held = HeldDisclosure {
            disclosure: self.disclosure.clone(),
            inspector: self.inspector.hold(),
        };
        if fresh {
            self.disclosure.clear();
        }
        self.disclosure.prune_to(target);
        let hidden = self
            .inspector
            .selected()
            .and_then(|selected| self.hidden_under(target, selected))
            .is_some();
        if hidden {
            self.inspector.clear_hidden();
        }
        held
    }

    /// Keeps what [`Self::reconcile_disclosure`] changed when the plan's rows
    /// `landed` — every row entry of the plan committed, as the commit itself
    /// reports ([`commit_reaching`]) — and puts it back when the commit
    /// stopped before them (PX-018): the client then still shows the old
    /// rows, its collapsed set and its selection. Comparing the rows instead
    /// would miss a reparent that keeps the preorder's item IDs in place.
    fn settle_disclosure(&mut self, held: HeldDisclosure, landed: bool) {
        if !landed {
            self.disclosure = held.disclosure;
            self.inspector.restore(held.inspector);
        }
    }

    /// Mirrors a revealing promotion of `item` on the tree (PX-018): every
    /// client applies the promotion and expands exactly its collapsed items
    /// whose subtree holds it
    /// (`OutlineCollectionAdapter.expandCollapsedAncestors`), and only then
    /// reports each with `EXPANSION_CHANGED(true)`. Every client's mirror
    /// expands them when the promotion is planned, so a sample landing before
    /// those reports sees the match shown, and the reports change nothing.
    /// Returns whether it expanded any.
    fn reveal_in_mirror(&mut self, rows: &[Row], item: ItemId) -> bool {
        if self.mode != ViewMode::Tree {
            return false;
        }
        self.disclosure.reveal(rows, item)
    }

    /// The row operations that turn `from`, which are or stand for the published
    /// rows, into `target` in the shown view: moves and a diff in the table (PX-009), one index-range
    /// unit in the tree (PX-018).
    fn plan_rows(
        &self,
        from: &[Row],
        target: &[Row],
        batch: usize,
        max_ops: usize,
        max_bytes: usize,
    ) -> Vec<Planned> {
        match self.mode {
            ViewMode::Table => {
                let moved = plan_moves(from, target, batch, max_ops, max_bytes);
                let mut plan = moved.plan;
                plan.extend(diff(&moved.rows, target, batch, max_bytes));
                plan
            }
            ViewMode::Tree => plan_tree(from, target, batch, max_ops, max_bytes),
        }
    }

    /// The joined unit that switches the shown view to `to` holding `target`
    /// (PX-018): the shown collection's model emptied by one index range, the
    /// other's filled with `target` under the same item IDs, the two
    /// collections' visibility swapped, the list-focus shortcut moved with
    /// them, and the switch's own value. The emptied model takes its
    /// collection's promoted selection and hint with it, which the SDK's
    /// settlement clears in the same commit.
    fn plan_switch(
        &self,
        to: ViewMode,
        target: &[Row],
        batch: usize,
        max_bytes: usize,
    ) -> Vec<Planned> {
        let from = self.mode;
        let mut plan = Vec::new();
        if !self.rows.is_empty() {
            plan.push(Planned::new(Effect::DeleteRange {
                model: from.model(),
                index: 0,
                count: self.rows.len() as u64,
            }));
        }
        push_inserts(&mut plan, to, 0, target, batch, max_bytes);
        plan.push(Planned::new(Effect::Shortcut {
            node: from.node(),
            set: false,
        }));
        plan.push(Planned::new(Effect::Visibility {
            node: from.node(),
            shown: false,
        }));
        plan.push(Planned::new(Effect::Visibility {
            node: to.node(),
            shown: true,
        }));
        plan.push(Planned::new(Effect::Shortcut {
            node: to.node(),
            set: true,
        }));
        plan.push(Planned::new(Effect::ViewMode(to)));
        let last = plan.len() - 1;
        for planned in &mut plan[..last] {
            planned.joins_next = true;
        }
        plan
    }

    /// The view status's change for `mode` showing `forest` (PX-018).
    fn view_effects(&self, mode: ViewMode, forest: Option<&ForestSummary>) -> Vec<Planned> {
        let status = view_status(mode, forest);
        if status == self.view_status {
            Vec::new()
        } else {
            vec![Planned::new(Effect::ViewStatus(status))]
        }
    }

    /// Applies one view switch request (PX-018): `Some(true)` shows the
    /// process tree, `Some(false)` the table, `None` (a request without a
    /// boolean) changes nothing. The same rows are published under the same
    /// item IDs, the selection is carried over by item ID, and follow is
    /// carried into the shown view by hinting the same item there. The
    /// switch's value is always published: the client's checkbox already
    /// shows what was asked, so a request that changes nothing puts it back
    /// (§6.3). A paused view switches too, over its frozen rows.
    pub fn set_view(
        &mut self,
        session: &Session,
        on: Option<bool>,
    ) -> Result<Refreshed, SessionError> {
        let to = match on {
            Some(true) => ViewMode::Tree,
            Some(false) => ViewMode::Table,
            None => self.mode,
        };
        if to == self.mode {
            let plan = vec![Planned::new(Effect::ViewMode(to))];
            return self.publish_controls(session, plan);
        }
        self.republish_in(session, Vec::new(), Some(to))
    }

    /// Which tasks the collection holds (PX-019).
    pub fn thread_settings(&self) -> ThreadSettings {
        self.threads
    }

    /// The threads status this view last published (PX-019).
    pub fn threads_status(&self) -> &str {
        &self.threads_published.status
    }

    /// Whether the next sample should read user threads (PX-019): while they
    /// are shown, or one is being recorded (PX-073-G20), whose rows stay
    /// hidden all the same. The refresh loop asks the source before every
    /// sample.
    pub fn threads_requested(&self) -> bool {
        self.threads.user
            || self.history.as_ref().is_some_and(|history| {
                history
                    .recordings()
                    .iter()
                    .any(|recorded| recorded.is_recording() && recorded.key().is_thread())
            })
    }

    /// How many rows the thread controls let the collection hold (PX-019).
    fn admitted_rows(&self) -> usize {
        self.unfiltered_rows
            .iter()
            .filter(|row| threads::admits(self.threads, row))
            .count()
    }

    /// The thread controls' changes for the server-side collection
    /// `unfiltered` (PX-019).
    fn threads_effects(&self, unfiltered: &[Row]) -> Vec<Planned> {
        let status = threads::status(
            self.threads,
            self.thread_report,
            ThreadCounts::of(unfiltered),
            self.sampling.frozen().is_some(),
        );
        let published = &self.threads_published;
        let mut plan = Vec::new();
        if status != published.status {
            plan.push(Planned::new(Effect::ThreadsStatus(status)));
        }
        for (node, was, now) in [
            (USER_THREADS_TOGGLE, published.user, self.threads.user),
            (KERNEL_THREADS_TOGGLE, published.kernel, self.threads.kernel),
        ] {
            if was != now {
                plan.push(Planned::new(Effect::ThreadToggle { node, on: now }));
            }
        }
        plan
    }

    /// Applies one "Show user threads" request (PX-019): `Some(true)` shows
    /// user threads, `Some(false)` hides them, `None` (a request without a
    /// boolean) changes nothing. The checkbox's value is always published, so
    /// a request that changes nothing puts the client's checkbox back (§6.3).
    ///
    /// Either change retires a sample already being taken, which was taken
    /// under the other setting, and asks the refresh loop for one sample at
    /// once in its place; a paused view takes none until it is resumed.
    /// Showing them: that sample reads them, and until it is published the
    /// threads status says they appear with the next sample. Hiding them
    /// republishes at once without their rows; an inspector that
    /// described a thread is cleared, as the client's selection of that row is
    /// gone with it. That is not a user deselect (PX-017-G02): the inspector
    /// says nothing is selected, not that the selection was cleared, and
    /// follow states its own reason.
    pub fn set_user_threads(
        &mut self,
        session: &Session,
        on: Option<bool>,
    ) -> Result<Refreshed, SessionError> {
        let Some(on) = on.filter(|on| *on != self.threads.user) else {
            let plan = vec![Planned::new(Effect::ThreadToggle {
                node: USER_THREADS_TOGGLE,
                on: self.threads.user,
            })];
            return self.publish_controls(session, plan);
        };
        let before = self.threads;
        // A sample already being taken was taken under the other setting: it
        // is discarded when it returns, so a scan that read no threads never
        // lands after they are shown again, nor one that read them after they
        // are hidden (PX-019, merge verification F3). One sample is asked for
        // in its place, so a Resume view or Refresh now sample it retires is
        // still taken (merge verification N1); when showing, that sample
        // reads the threads.
        self.sampling.invalidate();
        let held = self.inspector.hold();
        let selected_thread = self
            .inspector
            .selected_row()
            .filter(|row| row.key.is_thread())
            .map(|row| row.item_id);
        self.threads.user = on;
        if !on && selected_thread.is_some() {
            // The row left the collection; the user did not deselect it
            // (PX-017-G02's `clear`), so this is the hidden-row clear.
            self.inspector.clear_hidden();
        }
        let published = self.republish(session, Vec::new());
        self.settle_thread_request(before, held, selected_thread);
        published
    }

    /// Puts back what a thread checkbox request changed ahead of its plan
    /// when the plan did not reach the client (PX-019, on PX-018's rule): the
    /// setting, when the checkbox's own value never committed, and the
    /// inspector on a thread, when that thread's row is still published —
    /// the client then still shows it, selected.
    fn settle_thread_request(
        &mut self,
        before: ThreadSettings,
        held: crate::inspector::HeldSelection,
        selected_thread: Option<ItemId>,
    ) {
        if self.threads_published.user != self.threads.user
            || self.threads_published.kernel != self.threads.kernel
        {
            self.threads = ThreadSettings {
                user: if self.threads_published.user == self.threads.user {
                    self.threads.user
                } else {
                    before.user
                },
                kernel: if self.threads_published.kernel == self.threads.kernel {
                    self.threads.kernel
                } else {
                    before.kernel
                },
            };
        }
        if selected_thread.is_some_and(|item| self.rows.iter().any(|row| row.item_id == item))
            && self.inspector.selected() != selected_thread
        {
            self.inspector.restore(held);
        }
    }

    /// Applies one "Show kernel threads" request (PX-019), like
    /// [`Self::set_user_threads`]: the kernel's tasks are already in every
    /// sample, so hiding or showing them republishes at once and samples
    /// nothing. A hidden kernel thread is hidden as a filter hides a row.
    pub fn set_kernel_threads(
        &mut self,
        session: &Session,
        on: Option<bool>,
    ) -> Result<Refreshed, SessionError> {
        let Some(on) = on.filter(|on| *on != self.threads.kernel) else {
            let plan = vec![Planned::new(Effect::ThreadToggle {
                node: KERNEL_THREADS_TOGGLE,
                on: self.threads.kernel,
            })];
            return self.publish_controls(session, plan);
        };
        let before = self.threads;
        let held = self.inspector.hold();
        self.threads.kernel = on;
        let published = self.republish(session, Vec::new());
        self.settle_thread_request(before, held, None);
        published
    }

    /// The tag set (PX-020).
    pub fn tags(&self) -> &Tags {
        &self.tags
    }

    /// The tags status this view last published (PX-020).
    pub fn tags_status(&self) -> &str {
        &self.tags_published.status
    }

    /// The tags status's change for a change that touches no row, such as
    /// a record that aged out or turned `exited` (PX-021): counted among the
    /// rows the client holds ([`Self::settle_tag_counts`]).
    fn current_tags_effects(&self) -> Vec<Planned> {
        self.tags_effects(self.tag_counts)
    }

    /// The tags status's change for tag counts `counts` (PX-020): planned
    /// when its text or the set's generation changed, so a change that keeps
    /// the same words still records the generation the client now holds.
    fn tags_effects(&self, counts: TagCounts) -> Vec<Planned> {
        let status = self.tags.status(counts, &self.last_seen);
        if status == self.tags_published.status
            && self.tags.generation() == self.tags_published.generation
        {
            return Vec::new();
        }
        vec![Planned::new(Effect::TagsStatus {
            text: status,
            generation: self.tags.generation(),
        })]
    }

    /// Takes `counts`, those of the rows and the tag set a plan published, as
    /// the counts the client holds once that plan's rows, view and tags
    /// status `reached` it. A plan that failed before then leaves the client,
    /// and so the counts, as they were, as [`Self::settle_tags`] leaves the
    /// set (verification of PR #107's review, G1).
    fn settle_tag_counts(&mut self, counts: TagCounts, reached: bool) {
        if reached {
            self.tag_counts = counts;
        }
    }

    /// Keeps the tag accounting invariant after the live set grows (PX-021,
    /// codex5 verification): every tagged process instance is exactly one of
    /// live (in the tag set; any record of it is not a historical tag),
    /// historical (a record that is a historical tag, not in the tag set) or
    /// forgotten (counted once). A record whose instance's tag is live is
    /// therefore no historical tag: its tag is live again, and the live tag
    /// watches the record until a committed sample retires it.
    fn promote_live_tags(&mut self) {
        let live: Vec<ProcessKey> = self
            .last_seen
            .tagged()
            .filter(|tombstone| self.tags.is_tagged(tombstone.key()))
            .map(|tombstone| tombstone.key().clone())
            .collect();
        for key in &live {
            self.last_seen.untag(key);
        }
    }

    /// Asserts the invariant [`Self::promote_live_tags`] keeps: no instance
    /// is a live and a historical tag at once. Every sample, republish and
    /// tag request ends with it, in debug builds and tests.
    fn debug_check_tag_accounting(&self) {
        debug_assert!(
            self.last_seen
                .tagged()
                .all(|tombstone| !self.tags.is_tagged(tombstone.key())),
            "an instance is a live and a historical tag at once"
        );
    }

    /// Puts back `held`, the tag set before a request or a sample changed it,
    /// when the tags status stating the change never committed (PX-020): the
    /// client then still shows the rows and status of the set before, and the
    /// set may not run ahead of them. A plan that committed its rows in part
    /// leaves cells the next publication restates from the set put back.
    ///
    /// Says whether it put the set back.
    fn settle_tags(&mut self, held: Option<Tags>) -> bool {
        let mut put_back = false;
        if let Some(held) = held {
            if self.tags_published.generation != self.tags.generation() {
                put_back = true;
                self.tags = held;
                // A tag put back is live again, not historical (PX-021); its
                // tombstone is kept, and is historical again when a sample
                // that commits retires it.
                self.promote_live_tags();
            }
        }
        put_back
    }

    /// Keeps `retagged` historical again (PX-021): the sample that made their
    /// tags live never committed its tags status, so the set was put back
    /// without them (it was held before they were tagged again, so none of
    /// them is live in it), and the next committed sample makes them live.
    fn unretag(&mut self, retagged: Vec<Tombstone>) {
        for tombstone in retagged {
            self.last_seen.record(tombstone);
        }
    }

    /// The published process row a tag request acts on (PX-020): the row
    /// the inspector describes, the user's own resolved selection, while this
    /// view still publishes it; otherwise why nothing can be tagged.
    fn tag_target(&self) -> Result<Row, String> {
        let Some(selected) = self.inspector.selected_row() else {
            return Err("Nothing tagged: select a process row first".to_string());
        };
        if let Some(row) = self.rows.iter().find(|row| row.item_id == selected.item_id) {
            return Ok(row.clone());
        }
        let listed = self
            .unfiltered_rows
            .iter()
            .any(|row| row.item_id == selected.item_id);
        Err(match self.last_seen.get(&selected.key) {
            // A tombstone is never a target (PX-021).
            Some(tombstone) if !listed => format!(
                "Nothing tagged: {} {}: a historical record is never tagged",
                crate::tags::who(selected),
                tombstone.departure().predicate()
            ),
            _ => format!(
                "Nothing tagged: {} is no longer shown",
                crate::tags::who(selected)
            ),
        })
    }

    /// [`Self::request_tags`] in the dashboard's window, given `of` a place of
    /// it by `client`, which showed `observed`: for the process
    /// [`Self::aim`] says. The inspector's button also has to have said then
    /// what it does now (`Tag` or `Untag`). What is refused, here or by the
    /// request, the status bar says.
    pub fn command_tags(
        &mut self,
        session: &Session,
        client: &[u8],
        observed: u64,
        request: TagRequest,
        of: CommandOf,
    ) -> Result<Refreshed, SessionError> {
        if request != TagRequest::Clear {
            let aimed = self.aim(session, client, observed, of)?;
            let refused = aimed.err().or_else(|| {
                let row = self.inspector.selected_row()?;
                if (request, of) != (TagRequest::Toggle, CommandOf::Inspector) {
                    return None;
                }
                let (said, tagged) = (self.said.untag.at(observed), self.tags.is_tagged(&row.key));
                let named = crate::question::named(&crate::tags::who(row));
                match said {
                    Some((_, said)) if *said == tagged => None,
                    Some(_) if tagged => Some(format!("{named} is tagged already.")),
                    Some(_) => Some(format!("{named} is not tagged.")),
                    None => Some(CHANGED_MEANWHILE.to_string()),
                }
            });
            if let Some(why) = refused {
                self.refuse_command(session, why);
                return Ok(Refreshed::default());
            }
        }
        self.notice = None;
        let before = self.tags.generation();
        let published = self.request_tags(session, request);
        if published.is_err() && self.tags.generation() == before {
            // The commit was refused and the set put back as it was: what it
            // says of itself is about an earlier request.
            self.refuse_command(session, TAGS_NOT_PUBLISHED.to_string());
        } else if let Some(why) = self.tags.refused().map(str::to_string) {
            self.refuse_command(session, why);
        }
        published
    }

    /// Applies one tag request (PX-020) and republishes: the rows whose tag
    /// cells changed, under their own item IDs and in their places, and the
    /// tags status. The selection, the promoted `value`, follow and every
    /// filter are untouched; no process is.
    ///
    /// - [`TagRequest::Toggle`] tags the process the inspector describes,
    ///   or untags it when it is tagged.
    /// - [`TagRequest::Descendants`] tags it and the descendants the latest
    ///   sample shows under it ([`tree::descendants`]), each by its own
    ///   process instance, frozen now: a child started later is not added.
    /// - [`TagRequest::Clear`] removes every tag, live and historical.
    ///
    /// A request with no shown process row selected, or on a thread row,
    /// says why in the tags status and tags nothing. The set before is put
    /// back when the tags status stating the change never committed.
    pub fn request_tags(
        &mut self,
        session: &Session,
        request: TagRequest,
    ) -> Result<Refreshed, SessionError> {
        let held = self.tags.clone();
        let held_last_seen = self.last_seen.clone();
        match request {
            TagRequest::Clear => {
                let historical = self.last_seen.untag_all();
                self.tags.clear(historical);
            }
            TagRequest::Toggle => match self.tag_target() {
                Ok(row) => self.tags.toggle(&row),
                Err(why) => self.tags.refuse(why),
            },
            TagRequest::Descendants => match self.tag_target() {
                Ok(row) if !row.key.is_thread() => {
                    let generation = Generation {
                        unfiltered: &self.unfiltered_rows,
                        unconfirmed: &self.unconfirmed,
                        gaps: &self.gaps,
                    };
                    let found: Vec<&Row> = tree::descendants(&generation, row.item_id)
                        .into_iter()
                        .map(|index| &self.unfiltered_rows[index])
                        .collect();
                    self.tags.tag_with_descendants(&row, &found);
                }
                Ok(row) => self.tags.tag_with_descendants(&row, &[]),
                Err(why) => self.tags.refuse(why),
            },
        }
        // An instance this request tags whose record is still a historical
        // tag (a sample relisted it, and its tags status never committed)
        // is now one live tag, not a second one (codex5 verification).
        self.promote_live_tags();
        let published = self.republish_rows(session, Vec::new(), None);
        if self.tags_published.generation != self.tags.generation() {
            // The historical tags a clear removed come back with it.
            self.last_seen = held_last_seen;
        }
        self.settle_tags(Some(held));
        // Only now: the window's Tags row and Tag button, and the heading of
        // the tag column, say the set that stands.
        self.sync_republished(session);
        published
    }

    /// Applies one `EXPANSION_CHANGED` report from the tree (PX-018): the
    /// reporting `client` has already expanded or collapsed `item` locally,
    /// and the server only records what that client was told. Nothing about
    /// the rows is published: disclosure is each client's own (§22.5), and a
    /// report changes only its own client's mirror.
    ///
    /// A collapse that hides the inspector's process on the client whose
    /// selection it is (`holder`) has also deselected its row there, without
    /// a `SELECTION_CHANGED` (an `NSOutlineView` cannot select a row it does
    /// not show), so the inspector is cleared to match instead of describing
    /// a selection that client no longer shows; another client's collapse
    /// leaves it. Follow is not a selection and stays on its process; its
    /// status says it is hidden under the collapsed parent until that is
    /// expanded again.
    /// A report from the hidden collection, about an item the tree does not
    /// hold, or one that changes nothing, publishes nothing. A report about
    /// an item that has become a leaf since the client acted is applied: the
    /// client keeps that item's state, and its children hide or show by it
    /// when they return.
    pub fn expansion_changed(
        &mut self,
        session: &Session,
        client: &[u8],
        node: NodeId,
        item: ItemId,
        expanded: bool,
    ) -> Result<Refreshed, SessionError> {
        let observed = session.current_revision();
        self.expansion_changed_at(session, client, node, item, expanded, observed)
    }

    /// [`Self::expansion_changed`], stamped by the client with revision
    /// `observed` (Codex review round 5). A collapse stamped at or before the
    /// revision every client held before the latest revealing promotion, of
    /// an item whose subtree holds that promotion's match, was made before
    /// the client applied the promotion, and the client undoes it then: it
    /// expands the collapsed items above the match, selects the match with
    /// selection events suppressed
    /// (`OutlineCollectionAdapter.resolvePendingPromotion`,
    /// `expandCollapsedAncestors`) and reports the expand. Such a collapse
    /// therefore leaves the mirror and the inspector as they are, so the
    /// newer selection the promotion made is kept.
    ///
    /// The generic client stamps a disclosure or selection report with the
    /// revision its outline showed when the user acted, not the one its
    /// store had received (PX-018-G02,
    /// `SessionController.enqueueNativeSemanticAction`). So a collapse made
    /// after the promotion reached the client but before the outline applied
    /// it is stamped `before` or earlier and is undone here too, and one made
    /// after the render carries the promotion's revision or later and is
    /// applied. A client without PX-018-G02 stamps the received revision: a
    /// collapse in that gap then carries the promotion's own revision and
    /// clears the inspector while the render selects the match (verification
    /// V6-F1). No server-side boundary separates that report from a collapse
    /// made after the render, so nothing here guesses.
    pub fn expansion_changed_at(
        &mut self,
        session: &Session,
        client: &[u8],
        node: NodeId,
        item: ItemId,
        expanded: bool,
        observed: u64,
    ) -> Result<Refreshed, SessionError> {
        if node != TREE || self.mode != ViewMode::Tree {
            return Ok(Refreshed::default());
        }
        let undone = !expanded
            && self.revealing.as_ref().is_some_and(|revealing| {
                observed <= revealing.before && subtree_holds(&self.rows, item, revealing.item)
            });
        if undone {
            return Ok(Refreshed::default());
        }
        // The client reports only an item that had children in the revision
        // it acted on (`OutlineCollectionAdapter.setExpanded`), but a sample
        // may have taken its last child since: the report is applied whatever
        // the item's children are now, exactly as the client applied it, and
        // ignored only for an item the tree no longer holds, which the client
        // has dropped from its own collapsed set (`pruneCollapsedItems`).
        if !self.rows.iter().any(|row| row.item_id == item) {
            return Ok(Refreshed::default());
        }
        if !self.disclosure.record(client, item, expanded) {
            return Ok(Refreshed::default());
        }
        self.drop_collapsed_selections();
        // Only a collapse by the client that holds the selection can hide it.
        if !expanded && self.holder.is(client) {
            let hidden = self
                .inspector
                .selected()
                .and_then(|selected| self.hidden_under(&self.rows, selected))
                .is_some();
            if hidden {
                self.inspector.clear_hidden();
            }
        }
        let mut plan = self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed);
        plan.extend(self.follow_view_effects());
        self.publish_controls(session, plan)
    }

    /// Publishes one detail result (PX-013), if it answers the inspector's
    /// current target and generation; any other result is dropped.
    pub fn details_read(
        &mut self,
        session: &Session,
        request: &DetailRequest,
        read: DetailRead,
    ) -> Result<Refreshed, SessionError> {
        if !self.inspector.completed(request, read) {
            return Ok(Refreshed::default());
        }
        // A read that was loading when a scan recorded the target's
        // departure establishes that record's exit now (PX-021, Codex review
        // of PR #107): the inspector accepted it only for the target's exact
        // instance and generation, and the tags status names the record too.
        let exited = self.inspector.read_exit(&request.key)
            && self.last_seen.establish_detail_exit(&request.key);
        if self.inspector.read_exit(&request.key) {
            self.note_exit(&request.key, Departure::Exited(Exit::DetailRead));
        }
        let mut plan = self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed);
        if exited {
            plan.extend(self.current_tags_effects());
        }
        self.publish_controls(session, plan)
    }

    /// The sampling interval, the pause state and the loop's requests
    /// (PX-015).
    pub fn sampling(&self) -> &Sampling {
        &self.sampling
    }

    /// Where this view is frozen, if it is paused (PX-015). The rows it then
    /// shows are historical data, not the host's current processes: the
    /// action gate refuses every target while this is `Some`, and until the
    /// first sample after Resume view is applied, and its controls are
    /// published disabled (PX-028).
    pub fn frozen(&self) -> Option<Frozen> {
        self.sampling.frozen()
    }

    /// The sampling controls as this view last published them (PX-015).
    pub fn sampling_view(&self) -> &SamplingView {
        &self.sampling_published
    }

    /// The sampling controls' changes (PX-015).
    fn sampling_effects(&self) -> Vec<Planned> {
        let target = self.sampling.view();
        let published = &self.sampling_published;
        let mut plan = Vec::new();
        if target.status != published.status {
            plan.push(Planned::new(Effect::SamplingStatus(target.status)));
        }
        if target.pause_label != published.pause_label {
            plan.push(Planned::new(Effect::SamplingLabel(target.pause_label)));
        }
        if target.refresh_enabled != published.refresh_enabled {
            plan.push(Planned::new(Effect::SamplingEnabled(
                target.refresh_enabled,
            )));
        }
        plan
    }

    /// `summary` with its data-freshness line labelled for the sampling
    /// state (PX-007, PX-015): paused, resuming, or unlabelled while live.
    /// Only that line changes; every figure stays the one it was.
    fn labelled(&self, mut summary: summary::Properties) -> summary::Properties {
        let key = (summary::FRESHNESS_TEXT, TEXT);
        if let Some(Value::String(text)) = summary.get(&key) {
            let text = crate::bounded(
                &relabel_freshness(text, self.sampling.freshness_prefix()),
                summary::MAX_SUMMARY_TEXT_BYTES,
            );
            summary.insert(key, Value::String(text));
        }
        summary
    }

    /// Applies one Pause view/Resume view click (PX-015), resolved against
    /// the state this view holds when the click is applied.
    pub fn toggle_pause(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        if self.sampling.frozen().is_some() {
            self.resume_view(session)
        } else {
            self.pause_view(session)
        }
    }

    /// Freezes the published view at the session's current revision
    /// (PX-015). The rows, cells and summary figures stay exactly what that
    /// revision holds: the refresh loop takes no sample until Resume view,
    /// and a sample already being taken is discarded when it returns. This
    /// commits only the sampling controls, the freshness line's label and
    /// the inspector, so nothing a client already shows is replaced, and
    /// every other control keeps working on the frozen rows. Pausing a paused
    /// view changes nothing.
    pub fn pause_view(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        if self.sampling.frozen().is_some() {
            return Ok(Refreshed::default());
        }
        self.sampling.pause(Frozen {
            revision: session.current_revision(),
            paused_at: SystemTime::now(),
        });
        self.inspector.pause();
        // Nothing is sampled while paused: the history says so (PX-090).
        let now = self.clock.now();
        if let Some(history) = &mut self.history {
            history.pause(now);
        }
        // Every dashboard series gets its pause gap now (PX-073-G01).
        self.publish_dashboard_pause(session, now);
        // The pause gap is a recorded time the History view can reach.
        if let Err(error) = self.publish_history_view(session) {
            eprintln!("srtop: history view not published: {error}");
        }
        // Nothing is evaluated while paused: every open alert is unknown
        // (PX-093).
        if let Some(alerts) = &mut self.alerts {
            alerts.pause(now);
        }
        if let Err(error) = self.publish_alerts_view(session) {
            eprintln!("srtop: alerts not published: {error}");
        }
        // The pause gap makes every listed summary uncertain (PX-096).
        if let Err(error) = self.publish_explain_view(session) {
            eprintln!("srtop: explanations not published: {error}");
        }
        let published = self.publish_sampling(session);
        // Frozen rows are not the latest scan: no action may be prepared or
        // confirmed on them (PX-028).
        self.sync_actions(session);
        published
    }

    /// Resumes a paused view (PX-015): the sampling status says the view is
    /// resuming, and the refresh loop takes one sample at once and publishes
    /// it as one current view — rows keep their item IDs, ended processes
    /// are deleted and new ones inserted, by the same diff every refresh
    /// uses. No sample missed while paused was ever taken, so none is
    /// replayed. Resuming a live view changes nothing.
    pub fn resume_view(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        if self.sampling.frozen().is_none() {
            return Ok(Refreshed::default());
        }
        self.sampling.resume();
        self.inspector.resume();
        // Age is time: what aged out while paused goes now (PX-090).
        let now = self.clock.now();
        if let Some(dashboard) = &mut self.dashboard {
            dashboard.resume(now);
        }
        if let Some(history) = &mut self.history {
            history.expire(now);
        }
        if let Err(error) = self.publish_history_view(session) {
            eprintln!("srtop: history view not published: {error}");
        }
        if let Err(error) = self.publish_explain_view(session) {
            eprintln!("srtop: explanations not published: {error}");
        }
        let published = self.publish_sampling(session);
        // Until the resume's sample is applied the rows are still the frozen
        // ones, so actions stay on hold (PX-028, Codex review round 1).
        self.sync_actions(session);
        published
    }

    /// Commits the sampling controls, the freshness label and the inspector
    /// for the current sampling state.
    fn publish_sampling(&mut self, session: &Session) -> Result<Refreshed, SessionError> {
        let mut plan = self.sampling_effects();
        // The threads status says whether a hidden-until-sampled thread waits
        // for Resume view (PX-019), so it changes with the pause too.
        plan.extend(self.threads_effects(&self.unfiltered_rows));
        let summary = self.labelled(self.summary.clone());
        plan.extend(summary_effects(&self.summary, &summary));
        plan.extend(self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed));
        self.publish_controls(session, plan)
    }

    /// Applies one Refresh now click (PX-015): asks the refresh loop for one
    /// bounded sample through the ordinary refresh path, coalesced with any
    /// press it has not taken yet. Refused while paused, where the button is
    /// disabled: a paused view is refreshed only by Resume view. Commits
    /// nothing itself; says whether a sample was asked for.
    pub fn refresh_now(&mut self) -> bool {
        self.sampling.refresh_now()
    }

    /// Keeps the interval field's text (PX-015), at most
    /// [`crate::sampling::MAX_INTERVAL_INPUT_BYTES`] of it, and clears a
    /// refusal of the text it replaced. Nothing is applied until Apply
    /// interval.
    pub fn set_interval_input(
        &mut self,
        session: &Session,
        text: &str,
    ) -> Result<Refreshed, SessionError> {
        let kept = self.sampling.set_input(text).to_string();
        let mut plan = self.sampling_effects();
        if input_value(session, INTERVAL_INPUT) != kept {
            plan.push(Planned::new(Effect::SamplingValue(kept)));
        }
        self.publish_controls(session, plan)
    }

    /// Applies one Apply interval click (PX-015): the interval field's text
    /// becomes the sampling interval, or is refused with its reason on the
    /// sampling status while the previous interval is kept. An accepted
    /// interval restarts the loop's one ticker, so the next periodic sample
    /// is one new interval later.
    pub fn apply_interval(
        &mut self,
        session: &Session,
    ) -> Result<Result<Duration, IntervalError>, SessionError> {
        let outcome = self.sampling.apply_input();
        let plan = self.sampling_effects();
        self.publish_controls(session, plan)?;
        // The dashboard's descriptors, summaries and stale deadlines follow
        // the accepted interval now, not at the next sample (PX-073-G01).
        self.adopt_dashboard_interval(session);
        Ok(outcome)
    }

    /// Makes `interval` the interval the controls state, as the refresh loop
    /// starts with it. Publishes nothing when it already is.
    pub fn adopt_interval(
        &mut self,
        session: &Session,
        interval: Duration,
    ) -> Result<Refreshed, SessionError> {
        if self.sampling.interval() == interval {
            return Ok(Refreshed::default());
        }
        self.sampling.set_interval(interval);
        let kept = self
            .sampling
            .set_input(&self.sampling.interval().as_millis().to_string())
            .to_string();
        let mut plan = self.sampling_effects();
        if input_value(session, INTERVAL_INPUT) != kept {
            plan.push(Planned::new(Effect::SamplingValue(kept)));
        }
        let published = self.publish_controls(session, plan);
        self.adopt_dashboard_interval(session);
        published
    }

    /// Has the dashboard adopt the interval the view samples at now
    /// (PX-073-G01, Codex review of PR #139). A failure is logged; the next
    /// sample retimes it.
    fn adopt_dashboard_interval(&mut self, session: &Session) {
        let target = self.drill_subject();
        let interval = self.sampling.interval();
        if let Some(dashboard) = &mut self.dashboard {
            let adopted = dashboard.adopt_interval(
                session,
                interval,
                self.history.as_ref(),
                target
                    .as_ref()
                    .map(|(key, subject)| crate::dashboard::DrillTarget { key, subject }),
            );
            if let Err(error) = adopted {
                eprintln!("srtop: dashboard interval not published: {error}");
            }
        }
    }

    /// Publishes `snapshot`, sampled under `epoch`, if that is still this
    /// view's epoch and the view is live (PX-015). A sample taken before a
    /// pause or a resume is discarded, so it can neither change frozen rows
    /// nor stand in for the sample Resume view asked for.
    pub fn apply_sampled(
        &mut self,
        session: &Session,
        epoch: u64,
        source_status: &str,
        snapshot: &ProcessSnapshot,
    ) -> Result<Refreshed, SessionError> {
        if !self.sampling.accepts(epoch) {
            return Ok(Refreshed::default());
        }
        self.apply(session, source_status, snapshot)
    }

    /// The inspector's server-side state (PX-013).
    pub fn inspector(&self) -> &Inspector {
        &self.inspector
    }

    /// The inspector's lines as this view last published them (PX-013).
    pub fn inspector_view(&self) -> &InspectorView {
        &self.inspector_published
    }

    /// Turns the process history on (PX-090) under a new recording, started
    /// now on this view's monotonic clock, and publishes the inspector's
    /// history line. Call it after [`Self::with_clock`]: offsets count on
    /// the clock in force here.
    pub fn enable_history(
        &mut self,
        session: &Session,
        config: HistoryConfig,
    ) -> Result<Refreshed, SessionError> {
        let started_at = SystemTime::now();
        let recording =
            Recording::new(RecordingId::fresh(started_at), started_at, self.clock.now());
        self.enable_history_with(session, History::new(config, recording))
    }

    /// [`Self::enable_history`] with a recording the caller made, so a test
    /// fixes its identifier and start.
    pub fn enable_history_with(
        &mut self,
        session: &Session,
        history: History,
    ) -> Result<Refreshed, SessionError> {
        // The dashboard's CPU and memory panels keep the host figures, so
        // the history keeps only processes (PX-090 hand-off (b)), and in its
        // window the user says which are recorded (PX-073-G20).
        let history = if self.dashboard.is_some() {
            history.by_hand()
        } else {
            history
        };
        self.history = Some(history);
        if let (Some(dashboard), Some(history)) = (&mut self.dashboard, &self.history) {
            dashboard.enable_drill(session, history)?;
        }
        let plan = self.inspector_effects(&self.rows, &self.unfiltered_rows, &self.unconfirmed);
        self.publish_controls(session, plan)
    }

    /// Registers the metrics profile and its commit validator and installs
    /// the host dashboard and, while the process history is on, its
    /// drill-down (PX-073-G01). Call it before any client attaches: the
    /// profile is registered before negotiation (§15) and its validator
    /// before any profile content is written (PX-072-G01). Installing it a
    /// second time is refused.
    pub fn install_dashboard(&mut self, session: &Session) -> Result<(), SessionError> {
        if self.dashboard.is_some() {
            return Err(SessionError::InvalidInput(
                "the dashboard is already installed".to_string(),
            ));
        }
        // Follow is not part of this window (PX-073-G20): off, before the
        // dashboard deletes its controls.
        if self.follow.following().is_some() {
            self.set_follow(session, Some(false))?;
        }
        self.history = self.history.take().map(History::by_hand);
        let dashboard = crate::dashboard::Dashboard::install(
            session,
            self.clock.now(),
            self.sampling.interval(),
            self.history.as_ref(),
        )?;
        self.dashboard = Some(dashboard);
        // The window's first figures are the sample the view started with.
        self.state_graphs();
        if let (Some(dashboard), Some(_)) = (&mut self.dashboard, &self.stated.graphs) {
            dashboard.adopt_first_sample();
        }
        // The device tables lose `Rate baseline` and `Identity`, which the
        // pages' inspectors state (PX-073-G16, window-chrome.md §4): their
        // headings first, then the rows this view republishes without them.
        session.transaction(|ui| {
            for operation in crate::disks::window_columns()
                .into_iter()
                .chain(crate::network::window_columns())
            {
                ui.apply_op(&operation)?;
            }
            Ok(())
        })?;
        // And the process list gains the recording mark before the name
        // (PX-073-G20): its headings first, then its rows.
        session.transaction(|ui| {
            for (node, properties) in [
                (TABLE, table_column_properties(&self.columns, true)),
                (TREE, tree_column_properties(&self.columns, true)),
            ] {
                ui.apply_op(&Operation::batch_property_set(node, properties))?;
            }
            Ok(())
        })?;
        self.republish_rows(session, Vec::new(), None)?;
        let disks = self.disk_target();
        self.disks.publish(session, disks)?;
        self.state_listing(crate::disks::DISK_TABLE);
        let network = self.network_target();
        self.network.publish(session, network)?;
        self.state_listing(crate::network::NETWORK_TABLE);
        // The drill-down starts with the inspector's current target.
        self.publish_drill(session);
        self.sync_window(session);
        // The window opens with the busiest process first (PX-073-G17),
        // before any client attaches; a saved view applied later has its own
        // order.
        if self.sort.is_none() {
            self.set_sort(session, SortOrder::BUSIEST_FIRST)?;
        }
        Ok(())
    }

    /// The disk section's target for the last accepted sample: without the
    /// two columns the Disks page's inspector states once the dashboard is
    /// installed (PX-073-G16).
    fn disk_target(&self) -> crate::disks::Target {
        let target = match &self.sample {
            Some(sample) => crate::disks::target(&sample.system.disks),
            None => crate::disks::unsampled(),
        };
        if self.dashboard.is_some() {
            let withheld = self
                .sample
                .as_ref()
                .is_some_and(|sample| crate::diskio::withheld(&sample.system.disks));
            crate::devtable::without_inspector_columns(target, withheld)
        } else {
            target
        }
    }

    /// The network section's target, likewise.
    fn network_target(&self) -> crate::network::Target {
        let target = match &self.sample {
            Some(sample) => crate::network::target(&sample.system.network),
            None => crate::network::unsampled(),
        };
        if self.dashboard.is_some() {
            let withheld = self
                .sample
                .as_ref()
                .is_some_and(|sample| crate::netio::withheld(&sample.system.network));
            crate::devtable::without_inspector_columns(target, withheld)
        } else {
            target
        }
    }

    /// What the dashboard and its drill-down are charged in the row ceiling
    /// (PX-073-G01): [`crate::dashboard::DASHBOARD_RESERVE_BYTES`] and
    /// [`crate::dashboard::HISTORY_RESERVE_BYTES`] once the dashboard is
    /// installed, nothing without it, so an instance started without
    /// `--dashboard` keeps the row ceiling it always had; plus
    /// [`HISTORY_VIEW_RESERVE_BYTES`] once the Live/History view is installed
    /// (PX-091), likewise.
    fn dashboard_reserve(&self) -> usize {
        let dashboard = if self.dashboard.is_some() {
            crate::dashboard::DASHBOARD_RESERVE_BYTES + crate::dashboard::HISTORY_RESERVE_BYTES
        } else {
            0
        };
        // The Live/History view (PX-091), likewise only once installed.
        let history_view = if self.history_view.is_some() {
            HISTORY_VIEW_RESERVE_BYTES
        } else {
            0
        };
        // The alerts list (PX-093), likewise only once installed.
        let alerts_view = if self.alerts_view.is_some() {
            ALERTS_VIEW_RESERVE_BYTES
        } else {
            0
        };
        // The explanations view (PX-096), likewise only once installed.
        let explain_view = if self.explain_view.is_some() {
            EXPLAIN_VIEW_RESERVE_BYTES
        } else {
            0
        };
        // The recording marks' own text, of at most every recording.
        let marks = if self.marks() {
            crate::history::MAX_RECORDINGS * crate::recorded::MARK_CELL.len()
        } else {
            0
        };
        dashboard + history_view + alerts_view + explain_view + marks
    }

    /// The host dashboard, once installed (PX-073-G01).
    pub fn dashboard(&self) -> Option<&crate::dashboard::Dashboard> {
        self.dashboard.as_ref()
    }

    /// The panel layout (PX-073-G03): the dashboard's, or without one the
    /// layout of the saved view applied last.
    pub fn panel_layout(&self) -> crate::panel_layout::PanelLayout {
        match &self.dashboard {
            Some(dashboard) => dashboard.layout(),
            None => self.carried_panels.clone(),
        }
    }

    /// Makes `layout` the panel layout (PX-073-G03): what every panel
    /// control, device control and saved-view apply calls, one transaction
    /// ([`crate::dashboard::Dashboard::set_layout`]). Without the dashboard
    /// it is only kept, for a view saved next. Returns whether anything was
    /// committed.
    pub fn set_panel_layout(
        &mut self,
        session: &Session,
        layout: crate::panel_layout::PanelLayout,
    ) -> Result<bool, SessionError> {
        let committed = self.commit_panel_layout(session, layout);
        // The device inspectors' lines and the tables' selections follow the
        // devices now shown.
        self.sync_window(session);
        committed
    }

    /// [`Self::set_panel_layout`], before the window follows it.
    fn commit_panel_layout(
        &mut self,
        session: &Session,
        layout: crate::panel_layout::PanelLayout,
    ) -> Result<bool, SessionError> {
        let system = self.sample.as_ref().map(|sample| &sample.system);
        match &mut self.dashboard {
            Some(dashboard) => dashboard.set_layout(session, &layout, system),
            None => {
                self.carried_panels = layout;
                Ok(false)
            }
        }
    }

    /// Applies one click on a panel layout button (PX-073-G03), resolved
    /// against the layout this view holds when the click is applied. A
    /// button whose action would change nothing is published disabled, so
    /// event validation refuses it; one that arrives all the same commits
    /// nothing.
    pub fn click_panel(
        &mut self,
        session: &Session,
        action: crate::panel_layout::PanelAction,
    ) -> Result<bool, SessionError> {
        if self.dashboard.is_none() {
            return Ok(false);
        }
        let layout = action.apply(&self.panel_layout());
        self.set_panel_layout(session, layout)
    }

    /// The devices selected in the disk and network tables, resolved against
    /// the rows this view published (PX-073-G03).
    pub fn selected_devices(&self) -> [Option<crate::dashboard::DeviceRef>; 2] {
        [
            self.device_selection[0]
                .and_then(|item| self.disks.key_of(item))
                .map(|key| crate::dashboard::DeviceRef::Disk(key.clone())),
            self.device_selection[1]
                .and_then(|item| self.network.key_of(item))
                .map(|key| crate::dashboard::DeviceRef::Interface(key.clone())),
        ]
    }

    /// Pre-fills the recorded history of a fixture (PX-073-G15, second
    /// round; `--prefill-history`, only with `--fake-host --dashboard`):
    /// takes `scans` scans of `source`, calling `advance` with `interval`
    /// before each so they are one interval apart on this view's clock, and
    /// after the first selects the process `pid`, the disk `disk` and the
    /// interface `interface` through the paths a client's selection takes,
    /// so the process history and the two device graphs record them from
    /// then on. They stay selected, in the tables a client receives too. Each
    /// of `recordings`, a PID and the scan it is started at, is recorded from
    /// then on (PX-073-G20).
    /// Nothing but the fixture is read, and
    /// nothing is done that a client could not do by selecting three rows
    /// and waiting.
    pub fn prefill(
        &mut self,
        session: &Session,
        source: &mut impl ProcessSource,
        advance: &dyn Fn(Duration),
        (scans, interval): (u32, Duration),
        (pid, disk, interface): (u32, &str, &str),
        recordings: &[(u32, u32)],
    ) -> Result<(), SessionError> {
        let row_of = |view: &Self, pid: u32| {
            view.rows
                .iter()
                .find(|row| row.key.pid == crate::source::Observed::Known(pid))
                .cloned()
        };
        for scan in 0..scans {
            advance(interval);
            self.refresh(session, source)?;
            let mut left = scan == 0;
            for (recorded, _) in recordings.iter().filter(|(_, at)| *at == scan) {
                // As a user does: select the process, start, and go back.
                let item = row_of(self, *recorded).map(|row| row.item_id);
                self.select_item(session, PREFILL_CLIENT, item)?;
                let now = session.current_revision();
                self.request_recording(session, PREFILL_CLIENT, now, CommandOf::Inspector)?;
                left = true;
            }
            if let Some(row) = row_of(self, pid).filter(|_| left) {
                self.select_item(session, PREFILL_CLIENT, Some(row.item_id))?;
                // No client reported it: the table has to say it, so the
                // first one to attach shows the row its inspector describes.
                let promoted = Planned::new(Effect::Promote(self.mode.node(), Box::new(row)));
                self.publish_controls_reaching(session, vec![promoted]).0?;
            }
            if scan > 0 {
                continue;
            }
            for (slot, rows, name) in [
                (0, self.disks.rows(), disk),
                (1, self.network.rows(), interface),
            ] {
                let item = rows
                    .into_iter()
                    .find(|(listed, _)| listed == name)
                    .map(|(_, item)| item);
                if item.is_some() {
                    // Promoted in the table with it: no client reported it.
                    self.inspect_device(session, slot, item)?;
                }
            }
        }
        Ok(())
    }

    /// Records the row a client reported selected in a device table
    /// (PX-073-G03): an item ID this view published in that table, or
    /// nothing (`None`: cleared, or an item it does not hold), and makes
    /// that device the one its page's inspector shows (PX-073-G16): its
    /// identity and totals, and its own two series in the page's graph, in
    /// one transaction through [`Self::set_panel_layout`], replacing the
    /// device shown before. A device with no stable identity shows its
    /// figures and no series. Touches no row or process.
    pub fn select_device(
        &mut self,
        session: &Session,
        table: NodeId,
        item: Option<ItemId>,
    ) -> Result<(), SessionError> {
        self.select_device_at(session, table, item, session.current_revision())
    }

    /// [`Self::select_device`], stamped by the client with revision
    /// `observed`. A row selected before the client applied the newest
    /// promotion the server made there is replaced by it when it arrives, so
    /// the client ends up showing what that promotion says, and the row
    /// selected here has to be promoted to it.
    pub fn select_device_at(
        &mut self,
        session: &Session,
        table: NodeId,
        item: Option<ItemId>,
        observed: u64,
    ) -> Result<(), SessionError> {
        let Some(slot) = [crate::disks::DISK_TABLE, crate::network::NETWORK_TABLE]
            .into_iter()
            .position(|device_table| device_table == table)
        else {
            return Ok(());
        };
        let item = item.filter(|item| match slot {
            0 => self.disks.key_of(*item).is_some(),
            _ => self.network.key_of(*item).is_some(),
        });
        self.device_reported[slot] = match self.device_stated[slot] {
            Some((promoted, shown)) if observed < promoted => shown,
            _ => item,
        };
        self.inspect_device(session, slot, item)
    }

    /// Makes the row `item` of the device table `slot` the one its page is
    /// about: its series first, and the selection only once they committed.
    /// When they did not, the page keeps the device it showed, and the table's
    /// selection is brought back to it ([`Self::sync_devices`]).
    fn inspect_device(
        &mut self,
        session: &Session,
        slot: usize,
        item: Option<ItemId>,
    ) -> Result<(), SessionError> {
        let held = self.device_selection[slot];
        self.device_selection[slot] = item;
        if self.dashboard.is_none() {
            return Ok(());
        }
        let panel = [
            crate::dashboard::Panel::Disk,
            crate::dashboard::Panel::Network,
        ][slot];
        let key = self.selected_devices()[slot]
            .as_ref()
            .and_then(crate::dashboard::DeviceRef::series_key);
        let layout = self.panel_layout().selecting_device(panel, key.as_deref());
        let committed = self.commit_panel_layout(session, layout);
        if committed.is_err() {
            self.device_selection[slot] = held;
        }
        self.sync_window(session);
        committed.map(|_| ())
    }

    /// Shows a disk's or an interface's own series in its expanded panel,
    /// bound to the device instance the latest accepted sample lists
    /// (PX-073-G01; at most [`crate::dashboard::MAX_EXPANDED_DEVICES`]).
    pub fn show_device_series(
        &mut self,
        session: &Session,
        device: crate::dashboard::DeviceRef,
    ) -> Result<Result<(), crate::dashboard::DeviceRefusal>, SessionError> {
        let system = self.sample.as_ref().map(|sample| &sample.system);
        match &mut self.dashboard {
            Some(dashboard) => dashboard.show_device(session, device, system),
            None => Ok(Err(crate::dashboard::DeviceRefusal::PanelCompact)),
        }
    }

    /// Stops showing a device's series (PX-073-G01).
    pub fn hide_device_series(
        &mut self,
        session: &Session,
        device: &crate::dashboard::DeviceRef,
    ) -> Result<bool, SessionError> {
        match &mut self.dashboard {
            Some(dashboard) => dashboard.hide_device(session, device),
            None => Ok(false),
        }
    }

    /// How long until the dashboard has something to do without a sample, on
    /// this view's monotonic clock: a series' `stale` deadline (PX-073-G01),
    /// or the end of a recording's time (PX-073-G20), or what the window says
    /// or disables for a while only. What the refresh loop's own deadline
    /// timer waits for; `None` while there is nothing. Whoever makes one
    /// between samples wakes the loop ([`Self::wake_observation`]).
    pub fn dashboard_stale_due(&self) -> Option<Duration> {
        [
            self.series_stale_due(),
            self.recordings_due_in(),
            self.passing_due_in(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// How long until the status bar takes back what it says for a while, or a
    /// button of the Recorded page has stood long enough to be enabled; or
    /// until what the window could not say is tried again.
    fn passing_due_in(&self) -> Option<Duration> {
        if self.window_due {
            return Some(OBSERVATION_RECHECK);
        }
        let moved = self
            .recording_offers
            .iter()
            .filter(|offered| offered.offer.is_some() && !offered.ready)
            .map(|offered| offered.at + MOVED_GUARD);
        let notice = self.notice.iter().map(|(_, since)| *since + NOTICE_FOR);
        let due = moved.chain(notice).min()?;
        Some(due.saturating_sub(self.clock.now()))
    }

    /// How long until a recording's end is older than the window, or until a
    /// change to the recordings that was not published is tried again.
    fn recordings_due_in(&self) -> Option<Duration> {
        if self.recordings_due {
            return Some(OBSERVATION_RECHECK);
        }
        let due = self.history.as_ref()?.next_expiry()?;
        Some(due.saturating_sub(self.clock.now()))
    }

    fn series_stale_due(&self) -> Option<Duration> {
        let dashboard = self.dashboard.as_ref()?;
        let due = dashboard.stale_due_at(self.history.as_ref())?;
        if self.dashboard_quiet == Some(due) {
            return None;
        }
        Some(due.saturating_sub(self.clock.now()))
    }

    /// The refresh loop's stale timer fired (PX-073-G01). The timer wakes at
    /// least every [`OBSERVATION_RECHECK`], so it may fire before the
    /// earliest deadline: that early recheck changes nothing and the timer
    /// stays armed for the deadline (Codex review of PR #139). Only a firing
    /// at or past the deadline that marks nothing (or fails) quiets the
    /// timer, for that deadline alone: any other deadline (a sample, a
    /// selection, an interval change) arms it again, so it can never spin
    /// and never stays disarmed while another deadline is pending.
    ///
    /// The recordings whose time is over go here too (PX-073-G20), by the
    /// clock alone: the list, the graphs and what Start Recording offers
    /// follow while the view is paused or a scan hangs.
    pub fn dashboard_timer_fired(&mut self, session: &Session) {
        let now = self.clock.now();
        let expired = self
            .history
            .as_mut()
            .is_some_and(|history| history.expire_ended(now));
        let passed = self.window_due || self.passing_due_in() == Some(Duration::ZERO);
        if expired || self.recordings_due {
            self.retry_recordings(session);
        } else if passed {
            self.sync_window(session);
        }
        let Some(due) = self
            .dashboard
            .as_ref()
            .and_then(|dashboard| dashboard.stale_due_at(self.history.as_ref()))
        else {
            return;
        };
        if due > self.clock.now() {
            return;
        }
        match self.mark_dashboard_stale(session) {
            Ok(0) => self.dashboard_quiet = Some(due),
            Ok(_) => {}
            Err(error) => {
                self.dashboard_quiet = Some(due);
                eprintln!("srtop: stale dashboard series not published: {error}");
            }
        }
    }

    /// Writes the dashboard's `stale` gaps due now (PX-073-G01): what the
    /// refresh loop's deadline timer calls, between samples or while a scan
    /// is in flight. Returns how many series were marked.
    pub fn mark_dashboard_stale(&mut self, session: &Session) -> Result<usize, SessionError> {
        let now = self.clock.now();
        let Some(dashboard) = &mut self.dashboard else {
            return Ok(0);
        };
        let marked = dashboard.mark_stale(session, now, self.history.as_ref());
        // The meters, the cards and the inspectors go stale with their
        // graphs, whatever the timer could write there. So does what they
        // would terminate (PX-073-G21).
        self.sync_window(session);
        self.sync_actions(session);
        marked
    }

    /// The inspector's target as the drill-down names it: its key and the
    /// current row's subject.
    fn drill_subject(&self) -> Option<(ProcessKey, String)> {
        self.inspector
            .selected_row()
            .map(|row| (row.key.clone(), history_subject(row)))
    }

    /// Publishes one scan to the dashboard (PX-073-G01): the last accepted
    /// sample's figures, or a collector error for every series.
    fn publish_dashboard_sample(
        &mut self,
        session: &Session,
        success: bool,
    ) -> Result<(), SessionError> {
        let target = self.drill_subject();
        let now = self.clock.now();
        let interval = self.sampling.interval();
        let system = if success {
            self.sample.as_ref().map(|sample| &sample.system)
        } else {
            None
        };
        let Some(dashboard) = &mut self.dashboard else {
            return Ok(());
        };
        dashboard.publish_sample(
            session,
            now,
            interval,
            system,
            self.history.as_ref(),
            target
                .as_ref()
                .map(|(key, subject)| crate::dashboard::DrillTarget { key, subject }),
        )?;
        if success {
            self.state_graphs();
        }
        Ok(())
    }

    /// The dashboard's pause gaps (PX-073-G01). A failure is logged: the
    /// pause itself stands, and the next sample brings the series forward.
    fn publish_dashboard_pause(&mut self, session: &Session, now: Duration) {
        let target = self.drill_subject();
        let interval = self.sampling.interval();
        if let Some(dashboard) = &mut self.dashboard {
            let paused = dashboard.pause(
                session,
                now,
                interval,
                self.history.as_ref(),
                target
                    .as_ref()
                    .map(|(key, subject)| crate::dashboard::DrillTarget { key, subject }),
            );
            if let Err(error) = paused {
                eprintln!("srtop: dashboard pause not published: {error}");
            }
        }
    }

    /// Brings the drill-down to the inspector's target when it shows another
    /// process (PX-073-G01): the instance the inspector describes, if the
    /// history recorded it, or nothing. Called after every path that can
    /// change the inspector's target (a selection, a clear, a search
    /// promotion or PID jump, a republication, a view switch, a pause or
    /// resume); commits nothing when the drill-down already shows it, so an
    /// unchanged target keeps the wire idle.
    fn sync_drill_target(&mut self, session: &Session) {
        if let Some(history) = &mut self.history {
            history.select(self.inspector.selected_row().map(|row| &row.key));
        }
        let Some(dashboard) = &self.dashboard else {
            return;
        };
        if dashboard.drill_graph().is_none() {
            return;
        }
        let wanted = self
            .inspector
            .selected_row()
            .map(|row| &row.key)
            .filter(|key| {
                self.history
                    .as_ref()
                    .is_some_and(|history| history.get(key).is_some())
            });
        if wanted != dashboard.drill_key() {
            self.publish_drill(session);
        }
    }

    /// Brings the drill-down to the inspector's target (PX-073-G01). A
    /// failure is logged; the next sample tries again. Returns whether it
    /// committed.
    fn publish_drill(&mut self, session: &Session) -> bool {
        let target = self.drill_subject();
        let interval = self.sampling.interval();
        if let Some(dashboard) = &mut self.dashboard {
            let published = dashboard.publish_drill(
                session,
                interval,
                self.history.as_ref(),
                target
                    .as_ref()
                    .map(|(key, subject)| crate::dashboard::DrillTarget { key, subject }),
            );
            if let Err(error) = published {
                eprintln!("srtop: drill-down not published: {error}");
                return false;
            }
        }
        true
    }

    /// What this view states for the window's regions (PX-073-G16): the
    /// meter layout, the process count, the match count, the status bar's
    /// two sides, the history caption and the device pages' status lines,
    /// all from what the view holds and already publishes elsewhere. Every
    /// time is UTC, the server's clock, and says so.
    fn window_chrome(&self, offers: &[Offered]) -> crate::window::Chrome {
        let meters = if self.meters.header() {
            self.meters
                .groups()
                .iter()
                .flatten()
                .map(|placed| {
                    (
                        placed.meter,
                        placed.presentation == crate::meters::Presentation::Bar,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        let processes = match &self.sample {
            Some(sample) if sample.processes.complete => {
                format!("Processes {}", sample.processes.listed)
            }
            Some(sample) => format!("Processes {} · incomplete scan", sample.processes.listed),
            None => "Processes not sampled".to_string(),
        };
        // The process count leads the status bar while the Processes meter
        // is shown: its place since the meter line holds four meters
        // (PX-073-G15).
        let counted = meters
            .iter()
            .any(|(meter, _): &(crate::meters::Meter, bool)| *meter == PROCESS_COUNT_METER);
        let left = self.processes_status(counted);
        let interval = self.sampling.interval().as_millis();
        let every = if interval.is_multiple_of(1000) {
            format!("every {} s", interval / 1000)
        } else {
            format!("every {interval} ms")
        };
        let warning = self
            .summary
            .get(&(summary::FRESHNESS_TEXT, PropertyRef::ROLE))
            == Some(&Value::from(EnumToken::from(srui_sdk::TextRole::Warning)));
        let figures = self.stated.graphs.as_ref().map(|graphs| &graphs.sample);
        let mut sampled = Vec::new();
        // `format_utc` names the zone itself.
        sampled.push(
            match figures.and_then(|sample| crate::metric::format_utc(sample.sampled_at.0)) {
                Some(time) => format!("Sampled {time}"),
                None => "No sample yet".to_string(),
            },
        );
        sampled.push(every);
        if let Some(sample) = figures {
            sampled.push(crate::bounded(&sample.source.0, 48));
        }
        // Each device page's summary: what the sample lists and counts and
        // what its rates were measured over. The section's own device line,
        // with every count and warning, is in the card's About sheet; the
        // summary points there while that line warns.
        let system = self.stated.listing.as_ref();
        let warns = |line: &crate::summary::Line| line.role == srui_sdk::TextRole::Warning;
        let device_status_warning = [
            warns(&self.disks.lines().devices),
            warns(&self.network.lines().devices),
        ];
        let summarized = |summary: Option<String>, slot: usize, panel| match summary {
            Some(summary) if device_status_warning[slot] => {
                format!("{summary} · see {}", crate::window::about_label(panel))
            }
            Some(summary) => summary,
            None if slot == 0 => self.disks.lines().devices.text.clone(),
            None => self.network.lines().devices.text.clone(),
        };
        let device_status = [
            summarized(
                system
                    .and_then(|system| system.disks.as_ref().ok())
                    .map(crate::diskio::window_summary),
                0,
                crate::dashboard::Panel::Disk,
            ),
            summarized(
                system
                    .and_then(|system| system.network.as_ref().ok())
                    .map(crate::netio::window_summary),
                1,
                crate::dashboard::Panel::Network,
            ),
        ];
        crate::window::Chrome {
            meters,
            processes,
            find_count: self.search.count_text(&self.rows),
            processes_status: left,
            notice: self.notice.as_ref().map(|(why, _)| why.clone()),
            sampled: sampled.join(" · "),
            collector_error: warning,
            recorded: self.recorded_view(offers),
            device_status,
            device_status_warning,
            listing: self.stated.listing.clone(),
            device_rows: [self.disks.rows().len(), self.network.rows().len()],
            // A device that still has a row: one that left its table is not
            // selected, whatever was.
            device_selected: self.selected_devices().map(|device| device.is_some()),
            selected_devices: self.selected_devices(),
            alerts: self.alerts_view.is_some(),
            explanations: self.explain_view.is_some(),
            inspected: self.inspector.selected_row().map(|row| row.key.clone()),
            inspector: self.inspector.summary(
                &self.rows,
                &self.unfiltered_rows,
                &self.unconfirmed,
                self.owner.names(),
                &self.last_seen,
                self.inspected_figures(),
            ),
            tagged: self
                .inspector
                .selected_row()
                .map(|row| self.tags.is_tagged(&row.key)),
            any_tagged: self.tags.tagged() > 0,
            history_values: self.inspected_figures().unwrap_or_default(),
            customize: self.customize_rows(),
            commands: self.chrome_model(),
            filter_bar_status: match self.search_status() {
                crate::search::IDLE_STATUS => String::new(),
                status => status
                    .strip_prefix("Search: ")
                    .unwrap_or(status)
                    .to_string(),
            },
        }
    }

    /// The inspected process's CPU and memory as the window states them: those
    /// of the sample its graphs hold, whatever newer rows committed. Of a
    /// process that left, the ones it was last held with.
    fn inspected_figures(&self) -> Option<[String; 2]> {
        let selected = self.inspector.selected_row()?;
        let item = selected.item_id;
        let held = self
            .rows
            .iter()
            .chain(&self.unfiltered_rows)
            .find(|row| row.item_id == item);
        Some(match (held, &self.stated.graphs) {
            (Some(_), Some(graphs)) => graphs.processes.get(&item).cloned().unwrap_or_else(|| {
                let word = crate::window::capitalized(crate::window::NOT_SAMPLED);
                [word.clone(), word]
            }),
            (held, _) => measured(held.unwrap_or(selected)),
        })
    }

    /// Whether the inspector's target is a row this view publishes now.
    fn selection_published(&self) -> bool {
        self.inspector
            .selected()
            .is_some_and(|item| self.rows.iter().any(|row| row.item_id == item))
    }

    /// The Processes page's status text: how many processes it lists, how
    /// many are selected, and every restriction and mode in force, whether or
    /// not the filter bar is shown, so a hidden bar never hides why rows are
    /// missing. Processes are counted, not rows: a thread is counted as one,
    /// and a row kept from an earlier scan as none. With the Processes meter
    /// hidden (`counted` false) the count is left out, unless a filter narrows
    /// the list: `12 of 36 processes` says why rows are missing, and stays.
    fn processes_status(&self, counted: bool) -> String {
        use crate::owner::OwnerChoice;
        // Counted by the newest sample whose rows committed: a failed scan
        // confirms nothing and changes no count.
        let stated = self.stated.processes.as_ref();
        let confirmed = |thread: bool| {
            self.rows
                .iter()
                .filter(|row| row.key.is_thread() == thread)
                .filter(|row| stated.is_some_and(|stated| stated.confirmed.contains(&row.item_id)))
                .count()
        };
        let (shown, threads) = (confirmed(false), confirmed(true));
        let total = stated.map_or(0, |stated| stated.listed);
        let mut lead = Vec::new();
        let mut with_threads = None;
        if stated.is_none() {
            lead.push("processes not sampled".to_string());
        } else {
            if shown != total {
                lead.push(format!("{shown} of {total} processes"));
            } else if counted {
                lead.push(format!(
                    "{shown} {}",
                    if shown == 1 { "process" } else { "processes" }
                ));
            }
            if let Some(count) = lead.first().filter(|_| threads > 0) {
                with_threads = Some(format!(
                    "{count}, {threads} {}",
                    if threads == 1 { "thread" } else { "threads" }
                ));
            }
        }
        if stated.is_some_and(|stated| !stated.complete) {
            lead.push("incomplete scan".to_string());
        }
        lead.push(
            if self.selection_published() {
                "1 selected"
            } else {
                "none selected"
            }
            .to_string(),
        );
        let mut restrictions: Vec<(&str, String, &str)> = Vec::new();
        if !self.committed_filter().is_empty() {
            let query = self.committed_filter().raw_bounded().to_string();
            restrictions.push((" · filter \"", query, "\""));
        }
        let user = match self.owner.choice() {
            OwnerChoice::AllVisible => None,
            OwnerChoice::Current => Some("only mine".to_string()),
            OwnerChoice::Uid(uid) => Some(format!("UID {uid}")),
            OwnerChoice::Name(name) => Some(name.to_string()),
            OwnerChoice::NotAUid(_) | OwnerChoice::TooLong => Some("no such user".to_string()),
        };
        restrictions.extend(user.map(|user| (" · user: ", user, "")));
        if self.owner.pid_set().is_active() {
            restrictions.push((" · PIDs: ", self.owner.pid_set().text().to_string(), ""));
        }
        let full = match with_threads {
            Some(with_threads) => {
                let mut full = lead.clone();
                full[0] = with_threads;
                full
            }
            None => lead.clone(),
        };
        let capitalized = |lead: &[String]| crate::window::capitalized(&lead.join(" · "));
        // The words that are always there first; what they leave of the line
        // is shared by the restrictions' own text, so none is cut away whole.
        status_line(
            &[(capitalized(&full), ""), (capitalized(&lead), "")],
            &restrictions,
        )
    }

    /// The rows of the Customize Layout sheet's three lists (PX-073-G14),
    /// each in its layout's order with what is hidden last: the item's
    /// name, whether it is shown, and a meter's style.
    fn customize_rows(&self) -> Vec<(crate::chrome::Item, [String; 3])> {
        use crate::chrome::Item;
        let cells = |item: Item, shown: bool, style: &str| {
            (
                item,
                [
                    item.name().to_string(),
                    if shown { "Shown" } else { "Hidden" }.to_string(),
                    style.to_string(),
                ],
            )
        };
        let mut rows = Vec::new();
        let placed: Vec<_> = self.meters.groups().iter().flatten().collect();
        for placement in &placed {
            let style = match placement.presentation {
                crate::meters::Presentation::Bar => "Bar",
                crate::meters::Presentation::Text => "Text",
            };
            rows.push(cells(Item::Meter(placement.meter), true, style));
        }
        for meter in crate::meters::METERS {
            if !placed.iter().any(|placement| placement.meter == meter) {
                rows.push(cells(Item::Meter(meter), false, ""));
            }
        }
        let panels = self.panel_layout();
        for panel in panels.order() {
            rows.push(cells(Item::Graph(panel), panels.is_shown(panel), ""));
        }
        for field in self.columns.fields() {
            rows.push(cells(Item::Column(*field), true, ""));
        }
        for field in crate::catalogue::PROCESS_LIST {
            if !self.columns.shows(field) {
                rows.push(cells(Item::Column(field), false, ""));
            }
        }
        rows
    }

    /// What the toolbar, the menus and the sheets read from this view and
    /// not from the shell's controls (PX-073-G14). The window adds its own
    /// part ([`crate::dashboard::Dashboard::commands`]).
    fn chrome_model(&self) -> crate::chrome::Model {
        use crate::owner::OwnerChoice;
        crate::chrome::Model {
            interval_ms: u64::try_from(self.sampling.interval().as_millis()).unwrap_or(u64::MAX),
            scope: match self.owner.choice() {
                _ if !self.owner.input().is_empty() => None,
                OwnerChoice::Current => Some(crate::chrome::SCOPE_MINE),
                OwnerChoice::AllVisible => Some(crate::chrome::SCOPE_ALL),
                _ => None,
            },
            tree: self.mode == ViewMode::Tree,
            terminates_none: self
                .actions
                .as_ref()
                .is_some_and(|gate| crate::actions::lock_actions(gate).acts_on_none()),
            ..crate::chrome::Model::default()
        }
    }

    /// Brings the toolbar, the menus and the sheets to what the shell's
    /// controls and this view say now (PX-073-G14): one transaction of
    /// scalar `SET_PROPERTY`s, or nothing. `reassert` is the check item or
    /// choice control a user just changed, whose value is sent whether it
    /// changed or not, so a refused or repeated change is put back (§6.3).
    /// A failure is logged; the next publication brings them forward.
    pub fn sync_chrome(&self, session: &Session, reassert: Option<NodeId>) -> bool {
        let Some(dashboard) = &self.dashboard else {
            return false;
        };
        let offers = self.recording_offers_at(self.clock.now());
        let model = dashboard.commands(&self.window_chrome(&offers));
        let targets = session.with_store(|store| crate::chrome::targets(store, &model));
        match crate::chrome::apply(session, &targets, reassert) {
            Ok(committed) => committed,
            Err(error) => {
                eprintln!("srtop: window commands not published: {error}");
                false
            }
        }
    }

    /// Applies an Update Interval preset (PX-073-G14): the interval field
    /// is given the preset's text and applied, exactly as typing it and
    /// Apply interval do, so the same bounds and the same refusal apply.
    pub fn apply_interval_preset(
        &mut self,
        session: &Session,
        milliseconds: u64,
    ) -> Result<(), SessionError> {
        self.set_interval_input(session, &milliseconds.to_string())?;
        // A refusal is stated on the sampling status, as for a typed value.
        let _refused = self.apply_interval(session)?;
        Ok(())
    }

    /// Puts the interval field back to the interval in force: what
    /// cancelling the Update Interval sheet leaves (PX-073-G14).
    pub fn reset_interval_input(&mut self, session: &Session) -> Result<(), SessionError> {
        let current = self.sampling.interval().as_millis().to_string();
        self.set_interval_input(session, &current)?;
        Ok(())
    }

    /// One control of the Customize Layout sheet (PX-073-G14): the layout
    /// action of the row the server holds as selected, through the path the
    /// shell's own layout button takes. Nothing without a selected row or
    /// for a control that does not apply to it.
    pub fn customize(
        &mut self,
        session: &Session,
        arrange: crate::chrome::Arrange,
    ) -> Result<(), SessionError> {
        let selected = self
            .dashboard
            .as_ref()
            .and_then(|dashboard| dashboard.customizing().1);
        let Some(action) = selected.and_then(|item| item.action(arrange)) else {
            return Ok(());
        };
        self.layout_action(session, action)
    }

    /// Restore Defaults in the Customize Layout sheet: the shown list's
    /// own restore action.
    pub fn customize_restore(&mut self, session: &Session) -> Result<(), SessionError> {
        use crate::chrome::{Action, Section};
        let section = self
            .dashboard
            .as_ref()
            .map(|dashboard| dashboard.customizing().0)
            .unwrap_or_default();
        self.layout_action(
            session,
            match section {
                Section::Meters => Action::Meter(crate::meters::MeterAction::RestoreDefaults),
                Section::Graphs => Action::Panel(crate::panel_layout::PanelAction::RestoreDefaults),
                Section::Columns => Action::Column(crate::ColumnAction::RestoreDefaults),
            },
        )
    }

    fn layout_action(
        &mut self,
        session: &Session,
        action: crate::chrome::Action,
    ) -> Result<(), SessionError> {
        use crate::chrome::Action;
        match action {
            Action::Meter(action) => {
                self.click_meter(session, action)?;
            }
            Action::Panel(action) => {
                self.click_panel(session, action)?;
            }
            Action::Column(action) => {
                self.click_column(session, action)?;
            }
        }
        Ok(())
    }

    /// Applies `change` to the window's own state (PX-073-G16) and brings
    /// its texts to what this view holds, in one transaction
    /// ([`crate::dashboard::Dashboard::update_window`]). Touches no row,
    /// selection, filter, series or process. Returns whether anything was
    /// committed; nothing is without the dashboard.
    pub fn set_window(
        &mut self,
        session: &Session,
        change: crate::dashboard::WindowChange,
    ) -> Result<bool, SessionError> {
        if self.dashboard.is_none() {
            return Ok(false);
        }
        // First, so the toolbar's and the menus' items mirror it in the
        // commit below.
        //
        // Due until both have committed: whatever fails here is published by
        // the next call, which starts from what did commit.
        self.window_due = true;
        let change = match change {
            crate::dashboard::WindowChange::Refresh if self.question_leaving => {
                crate::dashboard::WindowChange::Sheet(None)
            }
            change => change,
        };
        let selection = self.sync_selection_controls(session)?;
        let now = self.clock.now();
        let over = |since: Duration| now >= since + NOTICE_FOR;
        self.notice = self.notice.take().filter(|(_, since)| !over(*since));
        let offers = self.recording_offers_at(now);
        let chrome = self.window_chrome(&offers);
        let system = self
            .stated
            .graphs
            .as_ref()
            .map(|graphs| &graphs.sample.system);
        let committed = match &mut self.dashboard {
            Some(dashboard) => dashboard.update_window(session, change, system, &chrome)?,
            None => None,
        };
        self.window_due = false;
        // What the window says now, from the revision of the very commit that
        // said it. Where nothing had to be committed a client reads the same
        // as before of something else: no revision it has is late enough.
        let revision = committed.unwrap_or_else(|| session.current_revision() + 1);
        let mut waits = false;
        for (offered, next) in self.recording_offers.iter_mut().zip(offers) {
            waits |= next.offer.is_some() && !next.ready;
            *offered = Offered {
                revision: if next.offer == offered.offer {
                    offered.revision
                } else {
                    revision
                },
                ..next
            };
        }
        self.said.named.note(revision, chrome.inspected);
        if let (Some(recorded), Some(history)) = (&chrome.recorded, &self.history) {
            self.said.stop.note(revision, recorded.offer.stop);
            self.said.started.note(revision, history.newest_start());
        }
        self.said.untag.note(revision, chrome.tagged == Some(true));
        if waits {
            // The refresh loop's timer enables it.
            self.wake_observation();
        }
        self.follow_question(session);
        Ok(committed.is_some() || selection)
    }

    /// What the buttons of the Recorded page offer at `now`, each with since
    /// when and whether it has stood long enough; its revision is the
    /// publication's to say.
    fn recording_offers_at(&self, now: Duration) -> [Offered; crate::history::MAX_RECORDINGS] {
        let mut offers = self.recording_offers_now().into_iter();
        std::array::from_fn(|slot| {
            let (offer, before) = (offers.next().flatten(), &self.recording_offers[slot]);
            let at = if offer == before.offer {
                before.at
            } else {
                now
            };
            Offered {
                ready: offer.is_some() && now.saturating_sub(at) >= MOVED_GUARD,
                offer,
                revision: before.revision,
                at,
            }
        })
    }

    /// What each button of the Recorded page is for as this view is now;
    /// `None` where no recording is.
    fn recording_offers_now(&self) -> [Option<RecordingOffer>; crate::history::MAX_RECORDINGS] {
        let mut offers = std::array::from_fn(|_| None);
        let Some(history) = self.history.as_ref().filter(|history| history.is_by_hand()) else {
            return offers;
        };
        for (place, recorded) in history.recordings().iter().enumerate() {
            offers[recorded.slot()] = Some(RecordingOffer {
                act: if recorded.is_recording() {
                    RecordingAct::Stop
                } else {
                    RecordingAct::Remove
                },
                key: recorded.key().clone(),
                generation: recorded.generation(),
                place,
            });
        }
        offers
    }

    /// What the window says of the recordings (PX-073-G20), whose buttons
    /// offer `offers`, or `None` while srtop keeps no process history.
    fn recorded_view(&self, offers: &[Offered]) -> Option<crate::recorded::RecordedView> {
        use crate::recorded;
        let history = self
            .history
            .as_ref()
            .filter(|history| history.is_by_hand())?;
        let dashboard = self.dashboard.as_ref()?;
        let epoch = history.recording().epoch_unix_ms()?;
        let selected = self.inspector.selected_row().map(|row| &row.key);
        let refused = selected.and_then(|key| history.start_refusal(key));
        let offer = self.recording_offer(history);
        let caption = recorded::caption(
            selected
                .and_then(|key| history.recorded(key))
                .map(crate::history::Recorded::state),
            selected
                .and_then(|key| self.exit_of(key))
                .map(|(_, at)| history.recording().offset_ms(at)),
            selected
                .and_then(|key| history.get(key))
                .map_or(0, |entry| entry.since_ms()),
            &offer,
            refused == Some(crate::history::StartRefusal::Full),
            epoch,
        );
        let entries = history
            .recordings()
            .iter()
            .map(|entry| {
                let (process, name) = recorded::subject_parts(entry.history().subject());
                recorded::EntryView {
                    slot: entry.slot(),
                    name: name.to_string(),
                    process: process.to_string(),
                    state: recorded::state_line(entry.state(), entry.history().since_ms(), epoch),
                    recording: entry.is_recording(),
                    figures: dashboard.recorded_figures(entry.slot()),
                    ready: offers[entry.slot()].ready,
                }
            })
            .collect();
        Some(recorded::RecordedView {
            offer,
            caption,
            title: recorded::graphs_title(history.window_ms()),
            help: self.history_line(),
            note: recorded::note(history.window_ms()),
            axis: recorded::axis_words(history.window_ms(), dashboard.recorded_until(), epoch),
            entries,
        })
    }

    /// What the recording control offers for the selected process
    /// (PX-073-G20): Stop while it is being recorded, and Start otherwise,
    /// with the reason where it does not apply.
    fn recording_offer(&self, history: &History) -> crate::recorded::Offer {
        use crate::history::StartRefusal;
        use crate::recorded;
        let Some(row) = self.inspector.selected_row() else {
            return recorded::Offer {
                stop: false,
                refusal: Some(recorded::NOTHING_SELECTED.to_string()),
            };
        };
        if history.is_recording(&row.key) {
            return recorded::Offer {
                stop: true,
                refusal: None,
            };
        }
        let ended = self.exit_of(&row.key).is_some();
        let refusal = match history.start_refusal(&row.key) {
            _ if ended => Some(recorded::PROCESS_ENDED.to_string()),
            Some(StartRefusal::Ended) => Some(recorded::PROCESS_ENDED.to_string()),
            Some(StartRefusal::Full) => Some(recorded::all_held()),
            Some(StartRefusal::Memory) if history.recordings().is_empty() => {
                Some(recorded::TOO_LARGE.to_string())
            }
            Some(StartRefusal::Memory) => Some(recorded::MEMORY_FULL.to_string()),
            Some(StartRefusal::Recording) | None => None,
        };
        recorded::Offer {
            stop: false,
            refusal,
        }
    }

    /// One activation of the recording control (PX-073-G20), made `of` a place
    /// of the window by `client`, which showed `observed`: for the process
    /// [`Self::aim`] says, what the control's word was there. Where that word
    /// does not fit the process, or it cannot be recorded, or its recording is
    /// not one that was there, nothing is done and the status bar says why. Touches no process. Returns
    /// whether a recording started or stopped.
    pub fn request_recording(
        &mut self,
        session: &Session,
        client: &[u8],
        observed: u64,
        of: CommandOf,
    ) -> Result<bool, SessionError> {
        if !self.history.as_ref().is_some_and(History::is_by_hand) {
            return Ok(false);
        }
        let aimed = self.aim(session, client, observed, of)?;
        let stop = aimed.and_then(|()| {
            let said = self.said.stop.at(observed);
            self.recording_meant(*said.ok_or(CHANGED_MEANWHILE)?.1, observed)
        });
        match stop {
            Ok((act, key)) => self.change_recordings(session, act, &key),
            Err(why) => {
                self.refuse_command(session, why);
                Ok(false)
            }
        }
    }

    /// What Stop Recording (`stop`) or Start Recording, chosen on revision
    /// `observed`, means for the inspector's process now, or why it means
    /// nothing. A recording started after that is not the one to stop.
    fn recording_meant(
        &self,
        stop: bool,
        observed: u64,
    ) -> Result<(RecordingAct, ProcessKey), String> {
        let (Some(history), Some(row)) = (&self.history, self.inspector.selected_row()) else {
            return Err(crate::recorded::NOTHING_SELECTED.to_string());
        };
        let offer = self.recording_offer(history);
        let named = || crate::question::named(&crate::tags::who(row));
        let seen = self.said.started.at(observed).map(|(_, newest)| *newest);
        let recorded = history.recorded(&row.key);
        let anew = recorded.is_some_and(|held| Some(held.generation()) > seen);
        match (stop, offer.stop, offer.refusal) {
            (true, true, _) if anew => Err(format!(
                "Nothing stopped: the recording of {} was started again meanwhile.",
                named()
            )),
            (true, true, _) => Ok((RecordingAct::Stop, row.key.clone())),
            (false, false, None) => Ok((RecordingAct::Start, row.key.clone())),
            (false, false, Some(why)) => Err(why),
            (true, false, _) => Err(format!(
                "Nothing stopped: {} is not being recorded.",
                named()
            )),
            (false, true, _) => Err(format!("{} is being recorded already.", named())),
        }
    }

    /// Stops the recording in place `slot` of the Recorded page (PX-073-G20),
    /// if it is the one the button was for where its client had applied
    /// `observed`. Returns whether it stopped.
    pub fn stop_recording(
        &mut self,
        session: &Session,
        slot: usize,
        observed: u64,
    ) -> Result<bool, SessionError> {
        self.press_entry(session, slot, RecordingAct::Stop, observed)
    }

    /// Removes the stopped or ended recording in place `slot` of the Recorded
    /// page, by the same rule. Returns whether it went.
    pub fn remove_recording(
        &mut self,
        session: &Session,
        slot: usize,
        observed: u64,
    ) -> Result<bool, SessionError> {
        self.press_entry(session, slot, RecordingAct::Remove, observed)
    }

    fn press_entry(
        &mut self,
        session: &Session,
        slot: usize,
        act: RecordingAct,
        observed: u64,
    ) -> Result<bool, SessionError> {
        let now = self.recording_offers_now();
        let offered = &self.recording_offers[slot];
        let meant = now[slot]
            .as_ref()
            .filter(|offer| offered.offer.as_ref() == Some(*offer) && offer.act == act);
        let Some(key) = meant
            .filter(|_| observed >= offered.revision)
            .map(|offer| offer.key.clone())
        else {
            self.refuse_command(session, ENTRY_CHANGED_MEANWHILE.to_string());
            return Ok(false);
        };
        self.change_recordings(session, act, &key)
    }

    /// Does `act` to the recording of `key`, and publishes it.
    fn change_recordings(
        &mut self,
        session: &Session,
        act: RecordingAct,
        key: &ProcessKey,
    ) -> Result<bool, SessionError> {
        let now = self.clock.now();
        let selected = self.drill_subject().filter(|(held, _)| held == key);
        let Some(history) = &mut self.history else {
            return Ok(false);
        };
        let changed = match act {
            RecordingAct::Start => {
                selected.is_some_and(|(_, subject)| history.start(now, key, &subject).is_ok())
            }
            RecordingAct::Stop => history.stop(now, key, selected.is_some()),
            RecordingAct::Remove => history
                .recorded(key)
                .map(crate::history::Recorded::slot)
                .is_some_and(|slot| history.remove(slot)),
        };
        if changed {
            self.notice = None;
            let published = self.publish_recordings(session);
            // Its end, or the next try of a refused publication, is a deadline
            // the refresh loop does not know of: it may wait for none.
            self.wake_observation();
            published?;
        }
        Ok(changed)
    }

    /// Publishes what a change to the recordings changes: the marks in the
    /// process list, the process graphs, and the window's texts and controls.
    /// What fails stays due ([`Self::recordings_due_in`]).
    fn publish_recordings(&mut self, session: &Session) -> Result<(), SessionError> {
        self.recordings_due = true;
        let marked = self.republish_rows(session, Vec::new(), None);
        let drawn = self.publish_drill(session);
        self.sync_republished(session);
        self.recordings_due = marked.is_err() || !drawn || self.window_due;
        marked.map(|_| ())
    }

    /// [`Self::publish_recordings`] with nobody waiting for its outcome.
    fn retry_recordings(&mut self, session: &Session) {
        if let Err(error) = self.publish_recordings(session) {
            eprintln!("srtop: recordings not published: {error}");
        }
    }

    /// Dismisses the Terminate sheet, if it is the one presented
    /// (PX-073-G21). A refused commit leaves it presented and due to go: the
    /// next publication of the window dismisses it, and none shows its
    /// question as open again.
    pub fn dismiss_terminate(&mut self, session: &Session) -> Result<(), SessionError> {
        if !self.terminate_presented() {
            return Ok(());
        }
        self.question_leaving = true;
        self.set_window(session, crate::dashboard::WindowChange::Sheet(None))?;
        Ok(())
    }

    pub(crate) fn terminate_presented(&self) -> bool {
        self.dashboard
            .as_ref()
            .is_some_and(|dashboard| dashboard.sheet() == Some(crate::chrome::Sheet::Terminate))
    }

    /// Has the action gate withdraw its question once the sheet that asks it
    /// is gone, whatever dismissed it (PX-073-G21): another sheet's Done,
    /// sent before this one was presented, closes it too.
    fn follow_question(&mut self, session: &Session) {
        if self.terminate_presented() {
            return;
        }
        self.question_leaving = false;
        let Some(gate) = &self.actions else {
            return;
        };
        let mut gate = crate::actions::lock_actions(gate);
        if gate.sheet_gone() {
            gate.hold_for(self);
            if let Err(error) = gate.publish(session) {
                eprintln!("srtop: action controls not published: {error}");
            }
        }
    }

    /// In the dashboard's window the shell's Tag and Tag-with-descendants
    /// buttons are published enabled only while the selection is a process
    /// row this view publishes (PX-073-G15, second round): with none, the
    /// inspector shows no button and the toolbar's, which mirror these two,
    /// are disabled (not the menus': `chrome::is_menu_command`). The handlers
    /// refuse any other request whatever the buttons say, here as in the
    /// shell, where they stay enabled as they always were. Commits nothing when
    /// they already say it; returns whether it committed.
    fn sync_selection_controls(&self, session: &Session) -> Result<bool, SessionError> {
        // What both tag requests accept: a process row this view publishes
        // now ([`Self::tag_target`]). A record of one that left, a filtered
        // one or a thread is none.
        let selected = self.tag_target().is_ok_and(|row| !row.key.is_thread());
        let stale: Vec<NodeId> = session.with_store(|store| {
            SELECTION_CONTROLS
                .into_iter()
                .filter(|node| {
                    store.get_node(*node).is_some_and(|node| {
                        let enabled =
                            node.get_property(PropertyRef::ENABLED) != Some(&Value::Bool(false));
                        enabled != selected
                    })
                })
                .collect()
        });
        if stale.is_empty() {
            return Ok(false);
        }
        session.transaction(|ui| {
            for node in &stale {
                ui.apply_op(&Operation::set_property(
                    *node,
                    PropertyRef::ENABLED,
                    selected,
                ))?;
            }
            Ok(())
        })?;
        Ok(true)
    }

    /// Brings the window's texts to what this view holds now, after any
    /// publication that can change them, and the device tables' selections
    /// to the devices the pages are about. A failure is logged and stays due
    /// ([`Self::window_due`]): the next publication, or the next command
    /// ([`Self::retry_window`]), brings them forward. Returns how many
    /// transactions it committed.
    fn sync_window(&mut self, session: &Session) -> usize {
        let devices = self.sync_devices(session);
        let window = match self.set_window(session, crate::dashboard::WindowChange::Refresh) {
            Ok(committed) => usize::from(committed),
            Err(error) => {
                eprintln!("srtop: window not published: {error}");
                0
            }
        };
        devices + window
    }

    /// Publishes what an earlier window publication could not (a refused
    /// commit), and nothing while none is due: what every window command
    /// ends with, since a paused view has no next sample to bring it.
    pub fn retry_window(&mut self, session: &Session) {
        if self.recordings_due {
            self.retry_recordings(session);
        }
        if self.window_due() {
            self.sync_window(session);
        }
    }

    /// Whether the window does not say yet what this view holds: its last
    /// publication failed.
    pub fn window_due(&self) -> bool {
        self.window_due || self.devices_due
    }

    /// Sends the value the server holds for `toggle`, a window control the
    /// user just changed whose change did not commit or changed nothing, so
    /// the control shows it again (§6.3).
    pub fn restate_toggle(&mut self, session: &Session, toggle: NodeId) {
        if let Some(dashboard) = &mut self.dashboard {
            dashboard.restate(toggle, PropertyRef::VALUE);
        }
        self.sync_window(session);
    }

    /// Makes the selection of each device table the device its page is
    /// about, after every path that can part them: a layout change, a saved
    /// view, a device that left or came back, a selection whose commit
    /// failed. The page's device is the layout's (shown or waited for), or
    /// the selected one while it has no stable identity to be shown by; the
    /// server's record follows it, and a table a client shows with another
    /// row, or none, selected has this one promoted, or its selection
    /// withdrawn. Commits nothing when they agree, which after a client's
    /// own selection they do. Returns the transactions committed; a failure
    /// is logged and tried again by the next call.
    fn sync_devices(&mut self, session: &Session) -> usize {
        use crate::dashboard::{DeviceRef, Panel};
        let Some(dashboard) = &self.dashboard else {
            return 0;
        };
        let selected = self.selected_devices();
        for (slot, panel) in [Panel::Disk, Panel::Network].into_iter().enumerate() {
            let wanted = dashboard.inspected_devices(panel);
            let keep = match selected[slot].as_ref().map(DeviceRef::series_key) {
                Some(Some(key)) => wanted.contains(&key),
                // Known by name only: it is shown without series.
                Some(None) => wanted.is_empty(),
                None => false,
            };
            if !keep {
                self.device_selection[slot] = wanted.first().and_then(|key| {
                    let named = |device: DeviceRef| device.series_key().as_ref() == Some(key);
                    match panel {
                        Panel::Network => self
                            .network
                            .find(|key| named(DeviceRef::Interface(key.clone()))),
                        _ => self.disks.find(|key| named(DeviceRef::Disk(key.clone()))),
                    }
                });
            }
        }
        let mut committed = 0;
        for (slot, table) in [crate::disks::DISK_TABLE, crate::network::NETWORK_TABLE]
            .into_iter()
            .enumerate()
        {
            // A row that left its table left every client's selection too.
            let listed = |item: &ItemId| match slot {
                0 => self.disks.key_of(*item).is_some(),
                _ => self.network.key_of(*item).is_some(),
            };
            let reported = self.device_reported[slot].filter(listed);
            let wanted = self.device_selection[slot];
            let promoted = session.with_store(|store| {
                store
                    .get_node(table)
                    .and_then(|node| node.promoted_selection())
            });
            self.device_reported[slot] = reported;
            if reported == wanted && promoted.is_none_or(|item| Some(item) == wanted) {
                continue;
            }
            let steps: &[Option<ItemId>] = match (wanted, reported) {
                // A withdrawal keeps what a client's user selected since, so
                // the row a client shows selected is promoted first.
                (None, Some(shown)) if promoted != Some(shown) => &[Some(shown), None],
                (Some(_), _) if reported != wanted => &[wanted],
                // An older promotion: the client keeps its user's own later
                // selection, and one that attaches is told none.
                _ => &[None],
            };
            for step in steps {
                let published = session.transaction(|ui| match step {
                    Some(item) => ui.promote_selection(table, *item),
                    None => ui.clear_promoted_selection(table).map(|_| ()),
                });
                if let Err(error) = published {
                    eprintln!("srtop: device selection not published: {error}");
                    self.devices_due = true;
                    return committed;
                }
                committed += 1;
                // A promotion replaces what a client's user selected before
                // it arrived. A withdrawal does not by itself, but one that
                // follows a promotion still on its way ends in no selection:
                // it is that promotion's outcome, from its revision on.
                self.device_stated[slot] = match (*step, self.device_stated[slot]) {
                    (Some(item), _) => Some((session.current_revision(), Some(item))),
                    (None, stated) => stated.map(|(promoted, _)| (promoted, None)),
                };
            }
            self.device_reported[slot] = wanted;
        }
        self.devices_due = false;
        committed
    }

    /// Whether the graph band and the inspectors are shown (PX-073-G16):
    /// the dashboard's, or without one what the saved view applied last
    /// asked for, so a view saved next keeps it.
    pub fn window_shown(&self) -> (bool, bool) {
        match &self.dashboard {
            Some(dashboard) => (dashboard.graphs_shown(), dashboard.inspector_shown()),
            None => self.carried_window,
        }
    }

    /// Shows or hides the graph band and the inspectors, as a saved view
    /// asks (PX-073-G16).
    pub fn set_window_shown(
        &mut self,
        session: &Session,
        graphs: bool,
        inspector: bool,
    ) -> Result<(), SessionError> {
        use crate::dashboard::WindowChange;
        if self.dashboard.is_none() {
            self.carried_window = (graphs, inspector);
            return Ok(());
        }
        self.set_window(session, WindowChange::Graphs(graphs))?;
        self.set_window(session, WindowChange::Inspector(inspector))?;
        Ok(())
    }

    /// The process history, while it is on (PX-090).
    pub fn history(&self) -> Option<&History> {
        self.history.as_ref()
    }

    /// Installs the Live/History view (PX-091) under the process region, in
    /// Live, in one transaction. Needs the process history; installing it a
    /// second time is refused.
    pub fn install_history_view(&mut self, session: &Session) -> Result<(), SessionError> {
        if self.history_view.is_some() {
            return Err(SessionError::InvalidInput(
                "the history view is already installed".to_string(),
            ));
        }
        if self.dashboard.is_some() {
            return Err(SessionError::InvalidInput(
                "the dashboard's window has the Recorded page instead".to_string(),
            ));
        }
        let Some(history) = &self.history else {
            return Err(SessionError::InvalidInput(
                "the history view needs the process history (--process-history)".to_string(),
            ));
        };
        let now_ms = history.recording().offset_ms(self.clock.now());
        self.history_view = Some(crate::history_view::HistoryView::create(
            session,
            crate::COLUMN,
            history,
            now_ms,
        )?);
        Ok(())
    }

    /// The Live/History view, once installed (PX-091).
    pub fn history_view(&self) -> Option<&crate::history_view::HistoryView> {
        self.history_view.as_ref()
    }

    /// Whether the History view is shown (PX-091).
    pub fn inspecting_history(&self) -> bool {
        self.history_view
            .as_ref()
            .is_some_and(|view| view.mode() == crate::history_view::Mode::History)
    }

    /// Chooses Live or History (PX-091). Choosing the view already shown
    /// commits nothing. History takes the action gate off first (its own
    /// commit, withdrawing a pending intent), then shows the newest recorded
    /// time; Live shows the live view first, then puts the gate back. A
    /// failed publication puts the earlier choice back. Returns whether the
    /// view changed.
    pub fn choose_history_mode(
        &mut self,
        session: &Session,
        mode: crate::history_view::Mode,
    ) -> Result<bool, SessionError> {
        use crate::history_view::Mode;
        let now = self.clock.now();
        let (Some(view), Some(history)) = (&mut self.history_view, &mut self.history) else {
            return Ok(false);
        };
        // Nothing older than the window is offered (PX-090: a pause keeps
        // aged items in memory until resume).
        if mode == Mode::History {
            history.expire(now);
        }
        let before = view.choice();
        if !view.choose(history, mode) {
            // Already in it: only what an earlier window publication failed
            // to say (the page's tab, the mode control) is sent.
            self.sync_window(session);
            return Ok(false);
        }
        if mode == Mode::History {
            // Protective first: no action can be prepared or confirmed once
            // the gate knows, before any history is shown.
            self.sync_actions(session);
        }
        match self.publish_history_view(session) {
            Ok(_) => {
                if mode == Mode::Live {
                    self.sync_actions(session);
                }
                // The History page has a tab exactly while History is
                // chosen, and the controls say which is (PX-073-G14).
                self.sync_window(session);
                Ok(true)
            }
            Err(error) => {
                if let Some(view) = &mut self.history_view {
                    view.restore(before);
                }
                self.sync_actions(session);
                Err(error)
            }
        }
    }

    /// Takes one time step in History (PX-091): one transaction, or nothing
    /// in Live or when the step leads nowhere new. A failed publication
    /// keeps the time the client shows.
    pub fn step_history(
        &mut self,
        session: &Session,
        step: crate::history_view::Step,
    ) -> Result<bool, SessionError> {
        let now = self.clock.now();
        let (Some(view), Some(history)) = (&mut self.history_view, &mut self.history) else {
            return Ok(false);
        };
        if view.mode() != crate::history_view::Mode::History {
            return Ok(false);
        }
        history.expire(now);
        let before = view.choice();
        if !view.step(history, step) {
            return Ok(false);
        }
        match self.publish_history_view(session) {
            Ok(_) => {
                // The History Time items follow the time buttons.
                self.sync_window(session);
                Ok(true)
            }
            Err(error) => {
                if let Some(view) = &mut self.history_view {
                    view.restore(before);
                }
                Err(error)
            }
        }
    }

    /// Compare from this time (PX-092): keeps History's chosen time for
    /// comparison, in one transaction, or commits nothing in Live, at a
    /// time older than the window or one already kept
    /// ([`crate::history_view::can_mark`]). A failed publication keeps what
    /// the client shows.
    pub fn mark_comparison(&mut self, session: &Session) -> Result<bool, SessionError> {
        self.change_comparison(session, true)
    }

    /// Clear comparison (PX-092): forgets the kept time, in one transaction,
    /// or commits nothing in Live or when none is kept.
    pub fn clear_comparison(&mut self, session: &Session) -> Result<bool, SessionError> {
        self.change_comparison(session, false)
    }

    fn change_comparison(&mut self, session: &Session, mark: bool) -> Result<bool, SessionError> {
        let now = self.clock.now();
        let (Some(view), Some(history)) = (&mut self.history_view, &mut self.history) else {
            return Ok(false);
        };
        if view.mode() != crate::history_view::Mode::History {
            return Ok(false);
        }
        // Nothing older than the window is kept or compared (a pause keeps
        // aged items until resume, PX-090).
        history.expire(now);
        let before = view.choice();
        let changed = if mark {
            view.mark(history, history.recording().offset_ms(now))
        } else {
            view.clear()
        };
        if !changed {
            return Ok(false);
        }
        match self.publish_history_view(session) {
            Ok(_) => {
                self.sync_window(session);
                Ok(true)
            }
            Err(error) => {
                if let Some(view) = &mut self.history_view {
                    view.restore(before);
                }
                Err(error)
            }
        }
    }

    /// Publishes the Live/History view as it should be now (PX-091): one
    /// transaction when what it shows changed, nothing otherwise.
    fn publish_history_view(&mut self, session: &Session) -> Result<bool, SessionError> {
        let now = self.clock.now();
        let (Some(view), Some(history)) = (&mut self.history_view, &self.history) else {
            return Ok(false);
        };
        let now_ms = history.recording().offset_ms(now);
        view.publish(session, history, now_ms)
    }

    /// Installs the threshold rules (PX-093) on a new timeline started now
    /// on this view's monotonic clock, and their list under the process
    /// region, in one transaction. Installing them a second time is refused.
    pub fn install_alerts(
        &mut self,
        session: &Session,
        rules: Vec<crate::alerts::Rule>,
    ) -> Result<(), SessionError> {
        let started_at = SystemTime::now();
        let recording =
            Recording::new(RecordingId::fresh(started_at), started_at, self.clock.now());
        let alerts = crate::alerts::Alerts::new(rules, recording)
            .map_err(|error| SessionError::InvalidInput(error.to_string()))?;
        self.install_alerts_with(session, alerts)
    }

    /// [`Self::install_alerts`] with alerts the caller made, so a test fixes
    /// their timeline.
    pub fn install_alerts_with(
        &mut self,
        session: &Session,
        alerts: crate::alerts::Alerts,
    ) -> Result<(), SessionError> {
        if self.alerts.is_some() {
            return Err(SessionError::InvalidInput(
                "the threshold alerts are already installed".to_string(),
            ));
        }
        let parent = crate::dashboard::page_parent(session, crate::window::Page::Alerts);
        self.alerts_view = Some(crate::alerts_view::AlertsView::create(
            session, parent, &alerts,
        )?);
        self.alerts = Some(alerts);
        // The Alerts page has a tab from now on (PX-073-G14).
        self.sync_window(session);
        Ok(())
    }

    /// The threshold rules and their alerts, once installed (PX-093).
    pub fn alerts(&self) -> Option<&crate::alerts::Alerts> {
        self.alerts.as_ref()
    }

    /// The alerts list as the client holds it (PX-093).
    pub fn alerts_view(&self) -> Option<&crate::alerts_view::AlertsView> {
        self.alerts_view.as_ref()
    }

    /// Has the alerts, if installed, evaluate this scan (PX-093): `None` for
    /// a scan this view could not use, which reads nothing.
    fn record_alerts(&mut self, scan: Option<(&ProcessSnapshot, &Evidence<'_>)>) {
        let now = self.clock.now();
        let interval = self.sampling.interval();
        let ids = &self.ids;
        let Some(alerts) = &mut self.alerts else {
            return;
        };
        match scan {
            None => alerts.evaluate(now, interval, crate::alerts::Scan::Failed),
            // Each record under the key the projection anchored for its row
            // (PX-093, Codex review of PR #147): a scan that briefly could not
            // read the host, boot or PID namespace names the same instances,
            // and one that read a different value names different ones.
            Some((snapshot, evidence)) => alerts.evaluate_keyed(
                now,
                interval,
                crate::history::host_readings(&snapshot.system),
                snapshot
                    .records
                    .iter()
                    .map(|record| (ids.anchored(&record.key), record)),
                &|key| evidence.departure(key),
            ),
        }
    }

    /// Publishes the alerts list as it should be now (PX-093): one
    /// transaction when what it shows changed, nothing otherwise.
    fn publish_alerts_view(&mut self, session: &Session) -> Result<bool, SessionError> {
        let (Some(view), Some(alerts)) = (&mut self.alerts_view, &self.alerts) else {
            return Ok(false);
        };
        view.publish(session, alerts)
    }

    /// Installs the explanations view (PX-096) under the process region, in
    /// one transaction, with the guided demo's steps when `guide`. Needs the
    /// process history; installing it a second time is refused.
    pub fn install_explanations(
        &mut self,
        session: &Session,
        guide: bool,
    ) -> Result<(), SessionError> {
        if self.explain_view.is_some() {
            return Err(SessionError::InvalidInput(
                "the explanations are already installed".to_string(),
            ));
        }
        let Some(history) = &self.history else {
            return Err(SessionError::InvalidInput(
                "the explanations need the process history (--process-history)".to_string(),
            ));
        };
        let parent = crate::dashboard::page_parent(session, crate::window::Page::Explanations);
        self.explain_view = Some(crate::explain_view::ExplainView::create(
            session, parent, history, guide,
        )?);
        // The Explanations page has a tab from now on (PX-073-G14).
        self.sync_window(session);
        Ok(())
    }

    /// The explanations view as the client holds it (PX-096).
    pub fn explain_view(&self) -> Option<&crate::explain_view::ExplainView> {
        self.explain_view.as_ref()
    }

    /// Publishes the explanations as the history supports them now
    /// (PX-096): one transaction when what they show changed, nothing
    /// otherwise.
    fn publish_explain_view(&mut self, session: &Session) -> Result<bool, SessionError> {
        let (Some(view), Some(history)) = (&mut self.explain_view, &self.history) else {
            return Ok(false);
        };
        view.publish(session, history)
    }

    /// The inspector's history line for the current target (PX-090).
    fn history_line(&self) -> String {
        let target = self.inspector.selected_row();
        let subject = target.map(history_subject);
        crate::history::line(
            self.history.as_ref(),
            target
                .zip(subject.as_deref())
                .map(|(row, subject)| LineTarget {
                    key: &row.key,
                    subject,
                    departed: self.last_seen.get(&row.key).map(Tombstone::departure),
                }),
            self.sampling.frozen().is_some(),
        )
    }

    /// Has the history, if it is on, take this sample (PX-090): `None` for a
    /// scan this view could not use, a collector error for everything.
    fn record_history(&mut self, snapshot: Option<&ProcessSnapshot>) {
        // The dashboard takes the same scan (PX-073-G01).
        self.dashboard_due = Some(snapshot.is_some());
        if self.history.is_none() {
            return;
        }
        let watched = self.history_watched(snapshot);
        let host = snapshot.map_or(crate::history::FAILED_HOST_READINGS, |snapshot| {
            crate::history::host_readings(&snapshot.system)
        });
        let now = self.clock.now();
        let interval = self.sampling.interval();
        if let Some(history) = &mut self.history {
            history.record(now, interval, host, &watched);
        }
    }

    /// The record of exactly `key` in `snapshot`, a thread's included: under
    /// the identity its row has, so a scan that could not read the host, boot
    /// or PID namespace still finds it ([`SessionItemIds::anchored`]).
    fn sample_record<'a>(
        &self,
        snapshot: Option<&'a ProcessSnapshot>,
        key: &ProcessKey,
    ) -> Option<&'a crate::source::ProcessRecord> {
        let snapshot = snapshot?;
        snapshot
            .records
            .iter()
            .chain(snapshot.threads.records())
            .find(|record| self.ids.anchored(&record.key).as_ref() == key)
    }

    /// The watched processes as this sample saw them, in watch priority:
    /// the inspector's target, then the followed process (PX-090). Each is
    /// found in the scan by its whole key, never by PID; one the scan does
    /// not list ended only if a scan established its exit (PX-021).
    fn history_watched(&self, snapshot: Option<&ProcessSnapshot>) -> Vec<Watched> {
        let observe = |key: &ProcessKey| match snapshot {
            None => Observation::Missing(srui_sdk::metrics::GapReason::CollectorError),
            Some(_) => match self.sample_record(snapshot, key) {
                Some(record) => Observation::Read {
                    cpu: crate::history::cpu_reading(&record.cpu),
                    cpu_over_ms: crate::history::cpu_over_ms(&record.cpu),
                    resident: crate::history::resident_reading(&record.resident),
                    // From the same scan's `stat` read (PX-092-G01).
                    state: crate::history::RunState::of(&record.state),
                },
                None => match self.exit_of(key) {
                    Some((departure, _)) => Observation::Left(departure),
                    None => Observation::Missing(srui_sdk::metrics::GapReason::Unavailable),
                },
            },
        };
        let mut watched: Vec<Watched> =
            Vec::with_capacity(2 + crate::history::MAX_HISTORY_PROCESSES);
        for row in [self.inspector.selected_row(), self.follow.followed()]
            .into_iter()
            .flatten()
        {
            if watched.iter().any(|entry| entry.key == row.key) {
                continue;
            }
            watched.push(Watched {
                key: row.key.clone(),
                subject: history_subject(row),
                observation: observe(&row.key),
            });
        }
        // While History is shown (PX-091) no recorded history is dropped for
        // being unwatched: the one being inspected stays, within the store's
        // own bounds; and a process being recorded (PX-073-G20) is read
        // whatever is selected, filtered or shown. Each is observed by its
        // whole key, and its departure is tracked like the target's
        // ([`Self::watching`]), so a complete scan that establishes its exit
        // ends it.
        if let Some(history) = &self.history {
            for key in self.history_retained() {
                if watched.iter().any(|watched| &watched.key == key) {
                    continue;
                }
                let held = history.get(key).map_or("", |entry| entry.subject());
                // A recording is called what the scan calls its process.
                let named = self
                    .sample_record(snapshot, key)
                    .filter(|_| history.is_by_hand())
                    .and_then(|record| {
                        let (process, _) = held.split_once(" · ")?;
                        Some(format!("{process} · {}", record.display_name.as_str()))
                    });
                watched.push(Watched {
                    key: key.clone(),
                    subject: named.unwrap_or_else(|| held.to_string()),
                    observation: observe(key),
                });
            }
        }
        watched
    }
}

/// What the window states of the samples: only what committed. The process
/// rows, each device table and the graphs commit apart, so each has its own
/// record here, set where it commits, whichever path commits it. An incoming
/// sample ([`ProcessView::sample`]) may be ahead of any of them, and the
/// server's collection keeps rows no scan confirms any more; neither says what
/// the window may state.
#[derive(Debug, Default)]
struct Stated {
    /// The graphs: every figure and the time the window states are theirs.
    graphs: Option<StatedGraphs>,
    /// The process rows: the scan they are of.
    processes: Option<StatedProcesses>,
    /// The scan the newest accepted sample left, until its rows commit.
    processes_due: Option<StatedProcesses>,
    /// The device tables, each table's part of it set with that table: which
    /// devices there are, what they are and whether the host total is stated.
    listing: Option<crate::source::SystemSample>,
}

/// The sample the graphs hold.
#[derive(Debug)]
struct StatedGraphs {
    sample: Sample,
    /// Every process's CPU and memory as that sample had them, so the
    /// inspector states them beside their graphs though newer rows committed.
    /// Text cells of a collection the row ceiling bounds, replaced per sample.
    processes: HashMap<ItemId, [String; 2]>,
}

/// What an accepted scan listed, for counting.
#[derive(Debug)]
struct StatedProcesses {
    /// The rows it confirmed, threads included.
    confirmed: HashSet<ItemId>,
    listed: usize,
    complete: bool,
}

impl StatedProcesses {
    fn of(sample: &Sample, confirmed: HashSet<ItemId>) -> Self {
        Self {
            confirmed,
            listed: sample.processes.listed,
            complete: sample.processes.complete,
        }
    }
}

/// The two figures of `row` that its graphs show too.
fn measured(row: &Row) -> [String; 2] {
    [ProcessField::Cpu, ProcessField::Resident].map(|field| match &row.cells[field.index()] {
        Value::String(text) => text.clone(),
        Value::UnsignedInt(value) => value.to_string(),
        _ => String::new(),
    })
}

/// The fewest characters of a restriction's own text a status line shows
/// before it gives up words around it, and the fewest it ever shows.
const RESTRICTION_CHARS: usize = 12;
const MIN_RESTRICTION_CHARS: usize = 4;

/// A status line of at most [`crate::window::MAX_VISIBLE_TEXT_CHARS`]
/// characters that names every restriction: the first of `forms` (what leads
/// and what ends the line) that leaves each restriction's text
/// [`RESTRICTION_CHARS`], or the last, with each text cut to an equal share of
/// what is left (a shorter one leaves its rest to the others). A restriction
/// is the words before its text, the text, and the words after it.
fn status_line(forms: &[(String, &str)], restrictions: &[(&str, String, &str)]) -> String {
    let chars = |text: &str| text.chars().count();
    let fixed: usize = restrictions
        .iter()
        .map(|(before, _, after)| chars(before) + chars(after))
        .sum();
    let room = |(lead, mode): &(String, &str)| {
        crate::window::MAX_VISIBLE_TEXT_CHARS.saturating_sub(chars(lead) + chars(mode) + fixed)
    };
    let least: usize = restrictions
        .iter()
        .map(|(_, text, _)| chars(text).min(RESTRICTION_CHARS))
        .sum();
    let form = forms
        .iter()
        .find(|form| room(form) >= least)
        .or(forms.last())
        .expect("a status line has a form");
    let mut left = room(form);
    // The shortest take what they need, and the longer share the rest.
    let mut order: Vec<usize> = (0..restrictions.len()).collect();
    order.sort_by_key(|index| chars(&restrictions[*index].1));
    let mut shares = vec![0; restrictions.len()];
    for (taken, index) in order.into_iter().enumerate() {
        let share = (left / (restrictions.len() - taken)).max(MIN_RESTRICTION_CHARS);
        shares[index] = share.min(chars(&restrictions[index].1));
        left = left.saturating_sub(shares[index]);
    }
    let mut line = form.0.clone();
    for ((before, text, after), share) in restrictions.iter().zip(shares) {
        line.push_str(before);
        line.push_str(&crate::window::cut_chars(text, share));
        line.push_str(after);
    }
    line.push_str(form.1);
    line
}

/// The processes whose departure a view tracks and whose record it keeps
/// ([`ProcessView::watching`]), besides the tagged ones.
struct Watching {
    keys: Vec<ProcessKey>,
}

impl Watching {
    fn watches(&self, key: &ProcessKey, tags: &Tags) -> bool {
        self.keys.contains(key) || tags.is_tagged(key)
    }
}

/// What the history calls a row (PX-090): its PID, or its TID and PID, and
/// its sanitized name — never its command text.
fn history_subject(row: &Row) -> String {
    let subject = crate::threads::thread_subject(row).unwrap_or_else(|| match &row.key.pid {
        crate::source::Observed::Known(pid) => format!("PID {pid}"),
        crate::source::Observed::Missing(reason) => format!("PID {}", reason.describe()),
    });
    format!("{subject} · {}", row.display_name.as_str())
}

/// Dispatches one `SELECTION_CHANGED` on the table to the shared view
/// (PX-013). Only the event's `ItemId` argument is read. An event with no
/// `value` is the user clearing the selection (PX-017-G02); any other value
/// names no row.
pub fn selection_changed(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let client = event.client_instance_id.as_slice();
    // The table's and the tree's selections both reach here (PX-018); only
    // the shown collection's is the user's, and it is the reporting client's.
    let node = NodeId::new(event.node_id);
    // A report whose arguments do not decode names no row and is refused,
    // like one whose `value` is not an `ItemId`; it is never a clear
    // (PX-013, PX-017-G02).
    let change = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.selection_change());
    let mut view = lock_view(view);
    let observed = event.observed_revision;
    if view.overtaken(node, observed) {
        // Which row its client means until it is shown what came between is
        // not certain.
        view.selections.reported(client, observed, Shown::Unknown);
        return;
    }
    let item = match change {
        Some(srui_sdk::SelectionChange::Item(item)) => Some(item),
        _ => None,
    };
    let published = match change {
        Some(srui_sdk::SelectionChange::Cleared) => {
            view.clear_selection_in(session, client, observed, node)
        }
        _ => view.select_item_in(session, client, observed, node, item),
    };
    if let Err(error) = published {
        eprintln!("srtop: inspector not published: {error}");
    }
}

/// Dispatches one `SELECTION_CHANGED` on the disk or the network table to
/// the shared view (PX-073-G03): the row a client selected, whose device its
/// page's inspector shows (PX-073-G16). Only the event's `ItemId` is read, and
/// only a row this view published in that table is kept; a report whose
/// arguments do not decode changes nothing.
pub fn device_selected(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let node = NodeId::new(event.node_id);
    let Some(change) = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.selection_change())
    else {
        return;
    };
    let item = match change {
        srui_sdk::SelectionChange::Cleared => None,
        srui_sdk::SelectionChange::Item(item) => Some(item),
    };
    let observed = event.observed_revision;
    if let Err(error) = lock_view(view).select_device_at(session, node, item, observed) {
        eprintln!("srtop: device control not published: {error}");
    }
}

/// Dispatches one `VALUE_CHANGED` on the view switch to the shared view
/// (PX-018). Only the event's boolean argument is read.
pub fn view_toggled(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let on = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.bool_arg());
    if let Err(error) = lock_view(view).set_view(session, on) {
        eprintln!("srtop: view not published: {error}");
    }
}

/// Dispatches one `VALUE_CHANGED` on the user-thread checkbox to the shared
/// view (PX-019). Only the event's boolean argument is read.
pub fn user_threads_toggled(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let on = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.bool_arg());
    if let Err(error) = lock_view(view).set_user_threads(session, on) {
        eprintln!("srtop: user threads not published: {error}");
    }
}

/// Dispatches one `VALUE_CHANGED` on the kernel-thread checkbox to the
/// shared view (PX-019). Only the event's boolean argument is read.
pub fn kernel_threads_toggled(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let on = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.bool_arg());
    if let Err(error) = lock_view(view).set_kernel_threads(session, on) {
        eprintln!("srtop: kernel threads not published: {error}");
    }
}

/// One tag button's request (PX-020): which button was clicked, fixed when
/// its handler is installed. It names no process: the target is the view's
/// own resolved selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagRequest {
    /// "Tag or untag selected".
    Toggle,
    /// "Tag selected and descendants".
    Descendants,
    /// "Clear tags".
    Clear,
}

/// What the action gate asks of the view (PX-028): the account the source
/// states, whether the view is paused or resuming, the inspector's resolved
/// selection and what the latest scan says about one process instance.
/// Answered from the server's own rows and records; nothing here is anything
/// a client sent.
impl crate::actions::ActionTargets for ProcessView {
    fn account(&self) -> crate::source::Observed<u32> {
        self.owner.current().clone()
    }

    fn paused(&self) -> bool {
        self.sampling.frozen().is_some()
    }

    fn inspecting_history(&self) -> bool {
        ProcessView::inspecting_history(self)
    }

    fn resuming(&self) -> bool {
        self.sampling.resuming()
    }

    /// As the window's figures are (PX-073-G21); the shell marks none.
    fn stale(&self) -> bool {
        self.dashboard
            .as_ref()
            .is_some_and(|dashboard| dashboard.figures_stale(self.clock.now()))
    }

    fn selected(&self) -> Option<ProcessKey> {
        self.inspector.selected_row().map(|row| row.key.clone())
    }

    fn selection_published(&self) -> bool {
        self.selection_published()
    }

    fn account_name(&self, uid: u32) -> Option<String> {
        match self.owner.names().name(uid) {
            crate::owner::AccountName::Named(name) => Some(name.to_string()),
            _ => None,
        }
    }

    fn scans(&self) -> u64 {
        self.scans
    }

    /// Another instance confirmed under its PID (a PID is reused only once
    /// its holder is reaped), or a last-observed record whose verdict is an
    /// exit (PX-021). Never a row that is only unconfirmed, evicted or gone
    /// without a record.
    fn exited(&self, key: &ProcessKey) -> bool {
        use crate::actions::TargetState;
        matches!(
            self.state_of(key),
            TargetState::Replaced | TargetState::Historical
        )
    }

    /// A detail read found the inspector's target exited while its row is
    /// still listed (PX-021): what the inspector calls a historical record.
    fn departed(&self, key: &ProcessKey) -> bool {
        self.inspector.read_exit(key)
    }

    fn state_of(&self, key: &ProcessKey) -> crate::actions::TargetState {
        self.state_in(key, &self.unfiltered_rows, &self.unconfirmed)
    }
}

impl ProcessView {
    /// What a scan whose rows are `unfiltered`, `unconfirmed` of them kept
    /// from an earlier scan, says about `key` (PX-028): the published rows'
    /// [`crate::actions::ActionTargets::state_of`], and what a plan about to
    /// publish other rows says (PX-031-G01).
    fn state_in(
        &self,
        key: &ProcessKey,
        unfiltered: &[Row],
        unconfirmed: &HashSet<ItemId>,
    ) -> crate::actions::TargetState {
        use crate::actions::TargetState;
        use crate::source::Observed;
        let confirmed = |row: &Row| !unconfirmed.contains(&row.item_id);
        if let Some(row) = unfiltered.iter().find(|row| &row.key == key) {
            if !confirmed(row) {
                return TargetState::Unconfirmed;
            }
            return TargetState::Current {
                pid: row.key.pid.clone(),
                owner: row.owner.clone(),
                thread: row.key.is_thread(),
                who: crate::tags::who(row),
            };
        }
        // Another instance under the same PID, in the same source, host, boot
        // and PID namespace, confirmed by the latest scan.
        let replaced = matches!(key.pid, Observed::Known(_))
            && key.thread.is_none()
            && unfiltered.iter().any(|row| {
                confirmed(row)
                    && row.key.thread.is_none()
                    && row.key.source == key.source
                    && row.key.host == key.host
                    && row.key.boot == key.boot
                    && row.key.pid_namespace == key.pid_namespace
                    && row.key.pid == key.pid
            });
        if replaced {
            TargetState::Replaced
        } else {
            match self.last_seen.get(key) {
                Some(record) if record.departure().exited() => TargetState::Historical,
                Some(_) => TargetState::Unobserved,
                None => TargetState::Unknown,
            }
        }
    }
}

/// Dispatches one `ACTIVATE` of a tag command to the shared view (PX-020).
/// The shell reads nothing of the event; in the dashboard's window its node,
/// `client_instance_id` and `observed_revision` say which process it is about
/// ([`ProcessView::command_tags`]).
pub fn tag_requested(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
    request: TagRequest,
) {
    let mut view = lock_view(view);
    let published = if view.dashboard.is_some() {
        let of = CommandOf::node(NodeId::new(event.node_id));
        let client = &event.client_instance_id;
        view.command_tags(session, client, event.observed_revision, request, of)
    } else {
        view.request_tags(session, request)
    };
    if let Err(error) = published {
        eprintln!("srtop: tags not published: {error}");
    }
}

/// Dispatches one `EXPANSION_CHANGED` on the tree to the shared view
/// (PX-018). Only a well-formed report is read: its one `ItemId` and its
/// boolean; anything else names nothing. It is mirrored for the client
/// instance that sent it, which the session checked against that
/// connection's handshake.
pub fn expansion_reported(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let Some(change) = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .as_ref()
        .and_then(srui_sdk::ExpansionChange::from_event)
    else {
        return;
    };
    let published = lock_view(view).expansion_changed_at(
        session,
        &event.client_instance_id,
        change.node,
        change.item,
        change.expanded,
        event.observed_revision,
    );
    if let Err(error) = published {
        eprintln!("srtop: disclosure not published: {error}");
    }
}

/// Dispatches one `VALUE_CHANGED` on the follow toggle to the shared view
/// (PX-017). Only the event's boolean argument is read.
pub fn follow_toggled(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let on = srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.bool_arg());
    if let Err(error) = lock_view(view).set_follow(session, on) {
        eprintln!("srtop: follow not published: {error}");
    }
}

/// What [`ProcessView::reconcile_disclosure`] changed, held until its plan
/// commits (PX-018).
struct HeldDisclosure {
    disclosure: Disclosure,
    inspector: HeldSelection,
}

/// Most clients whose tree disclosure one view mirrors at once (PX-018).
///
/// Nothing srtop receives announces a detach, so the mirror of a client
/// that collapsed a parent and went away stays until its items leave the
/// tree, the view leaves the tree, or it is the least recently reporting of
/// more clients than this. An evicted client is mirrored all expanded until
/// it reports again.
pub const MAX_DISCLOSURE_CLIENTS: usize = 64;

/// The tree items each client reported collapsed (PX-018), by the
/// `client_instance_id` of the reports. A client with nothing collapsed has
/// no entry: it shows the tree all expanded, as every client does before it
/// first collapses an item, a fresh attachment included.
#[derive(Debug, Clone, Default)]
struct Disclosure {
    clients: HashMap<Vec<u8>, ClientDisclosure>,
    /// Orders the clients' last reports, for eviction.
    next_report: u64,
}

/// One client's collapsed items and when it last reported (PX-018).
#[derive(Debug, Clone)]
struct ClientDisclosure {
    collapsed: HashSet<ItemId>,
    reported: u64,
}

impl Disclosure {
    /// What `client` keeps collapsed; `None` when it keeps nothing collapsed.
    fn of(&self, client: &[u8]) -> Option<&HashSet<ItemId>> {
        self.clients.get(client).map(|entry| &entry.collapsed)
    }

    /// Whether any client keeps `item` collapsed.
    fn any_collapsed(&self, item: &ItemId) -> bool {
        self.clients
            .values()
            .any(|entry| entry.collapsed.contains(item))
    }

    /// Records one report from `client`; whether it changed its mirror.
    fn record(&mut self, client: &[u8], item: ItemId, expanded: bool) -> bool {
        let reported = self.next_report;
        self.next_report = self.next_report.wrapping_add(1);
        if expanded {
            let Some(entry) = self.clients.get_mut(client) else {
                return false;
            };
            entry.reported = reported;
            if !entry.collapsed.remove(&item) {
                return false;
            }
            if entry.collapsed.is_empty() {
                self.clients.remove(client);
            }
            return true;
        }
        if let Some(entry) = self.clients.get_mut(client) {
            entry.reported = reported;
            return entry.collapsed.insert(item);
        }
        if self.clients.len() >= MAX_DISCLOSURE_CLIENTS {
            // lc-debt: least-recently-reporting eviction stands in for a detach
            // notice srtop does not get (`srui_sessiond::handle_connection`
            // exposes no attachment identity); drop a client's entry on its
            // detach once the SDK reports one.
            let oldest = self
                .clients
                .iter()
                .min_by_key(|(_, entry)| entry.reported)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                self.clients.remove(&oldest);
            }
        }
        self.clients.insert(
            client.to_vec(),
            ClientDisclosure {
                collapsed: HashSet::from([item]),
                reported,
            },
        );
        true
    }

    /// Forgets every client's collapsed items: a tree that is emptied or
    /// filled afresh starts expanded on every client.
    fn clear(&mut self) {
        self.clients.clear();
    }

    /// Keeps only the collapsed items `rows` still hold, for every client.
    fn prune_to(&mut self, rows: &[Row]) {
        if self.clients.is_empty() {
            return;
        }
        let held: HashSet<ItemId> = rows.iter().map(|row| row.item_id).collect();
        self.clients.retain(|_, entry| {
            entry.collapsed.retain(|item| held.contains(item));
            !entry.collapsed.is_empty()
        });
    }

    /// Expands, for every client, the items whose subtree in `rows` holds
    /// `item`; whether any was collapsed.
    fn reveal(&mut self, rows: &[Row], item: ItemId) -> bool {
        if self.clients.is_empty() {
            return false;
        }
        let Some(at) = rows.iter().position(|row| row.item_id == item) else {
            return false;
        };
        let ancestors: Vec<ItemId> = rows[..at]
            .iter()
            .enumerate()
            .filter(|(index, row)| holds(row, *index, at))
            .map(|(_, row)| row.item_id)
            .collect();
        let mut opened = false;
        self.clients.retain(|_, entry| {
            for ancestor in &ancestors {
                opened |= entry.collapsed.remove(ancestor);
            }
            !entry.collapsed.is_empty()
        });
        opened
    }
}

/// A revealing promotion committed in the tree, and the revision every
/// client held before it (PX-018, Codex review round 5).
#[derive(Debug, Clone, Copy)]
struct Revealing {
    item: ItemId,
    before: u64,
}

/// Whether `ancestor`'s subtree in the tree `rows` holds `item`.
fn subtree_holds(rows: &[Row], ancestor: ItemId, item: ItemId) -> bool {
    let Some(at) = rows.iter().position(|row| row.item_id == item) else {
        return false;
    };
    rows[..at]
        .iter()
        .enumerate()
        .any(|(index, row)| row.item_id == ancestor && holds(row, index, at))
}

/// `row` as a client's selection names it.
fn picked(row: &Row) -> Picked {
    Picked {
        item: row.item_id,
        key: row.key.clone(),
    }
}

/// Whose selection the inspector and follow describe (PX-018).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Holder {
    /// A promotion made in process, which every client applies.
    Every,
    /// The selection one client reported, or a promotion it asked for.
    Client(Vec<u8>),
    /// A row that client shows, to which a command of its context menu brought
    /// the inspector back ([`ProcessView::aim`]): its disclosure hides it like
    /// its selection, but nobody has selected it last.
    Brought(Vec<u8>),
}

impl Holder {
    /// Whether `client`'s disclosure can hide this holder's selection.
    fn is(&self, client: &[u8]) -> bool {
        match self {
            Holder::Every => true,
            Holder::Client(holder) | Holder::Brought(holder) => holder.as_slice() == client,
        }
    }
}

/// Whether the tree row at `index` holds the row at `at` in its subtree.
fn holds(row: &Row, index: usize, at: usize) -> bool {
    row.tree
        .as_ref()
        .is_some_and(|place| at as u64 <= index as u64 + place.descendants)
}

/// The outermost row of `rows` that `collapsed` names and whose subtree
/// holds `item`, if any (PX-018).
fn outermost_collapsed(
    rows: &[Row],
    item: ItemId,
    collapsed: impl Fn(&ItemId) -> bool,
) -> Option<&Row> {
    let at = rows.iter().position(|row| row.item_id == item)?;
    rows[..at]
        .iter()
        .enumerate()
        .find(|(index, row)| collapsed(&row.item_id) && holds(row, *index, at))
        .map(|(_, row)| row)
}

/// The item the last promotion in `plan` names, if it promotes one.
fn promotion_in(plan: &[Planned]) -> Option<ItemId> {
    plan.iter().rev().find_map(|planned| match &planned.effect {
        Effect::Promote(_, row) => Some(row.item_id),
        _ => None,
    })
}

/// The view status for `mode` showing `forest` (PX-018): counts and fixed
/// wording only, so no process can write into it.
fn view_status(mode: ViewMode, forest: Option<&ForestSummary>) -> String {
    let (ViewMode::Tree, Some(forest)) = (mode, forest) else {
        return TABLE_VIEW_STATUS.to_string();
    };
    let processes = forest.rows - forest.threads;
    // Threads are counted apart from processes, never as processes (PX-019).
    let threads = match forest.threads {
        0 => String::new(),
        1 => " and 1 thread".to_string(),
        count => format!(" and {count} threads"),
    };
    let mut clauses = vec![format!(
        "View: process tree · {} {}{threads} under {} {}",
        processes,
        if processes == 1 {
            "process"
        } else {
            "processes"
        },
        forest.roots,
        if forest.roots == 1 { "root" } else { "roots" },
    )];
    if forest.orphans > 0 {
        let mut why = Vec::new();
        for (count, text) in [
            (forest.absent, "parent not in this scan or unread"),
            (forest.reused, "parent PID reused"),
            (forest.hidden, "parent hidden by the filters"),
            (forest.malformed, "cycle or depth limit"),
        ] {
            if count > 0 {
                why.push(format!("{count} {text}"));
            }
        }
        clauses.push(format!(
            "{} without a shown parent ({}); the Parent column says why",
            forest.orphans,
            why.join(", ")
        ));
    }
    clauses.push("expand and collapse are local; sorting orders each parent's children".into());
    bounded(&clauses.join(" · "), MAX_VIEW_STATUS_BYTES)
}

/// Follow's hold on the collection `node` (PX-017), from what it holds now:
/// `hinted`, its `keep_visible` hint, and `promoted`, its promoted `value`.
///
/// - While follow is on, the hint names `followed`: set when it names
///   anything else (a turn-on, a retarget, or the repair of a set that did
///   not commit), never again for the same item, so a sample never re-sets
///   it. A promoted `value` naming another process is withdrawn in the same
///   commit, so a client that attaches later restores no selection of a
///   process follow is not on; a live client keeps its own later selection
///   (PX-011-G01).
/// - While follow is off, no hint is held.
///
/// Nothing here ever promotes.
fn follow_table_effects(
    node: NodeId,
    followed: Option<&Row>,
    hinted: Option<ItemId>,
    promoted: Option<ItemId>,
) -> Vec<Planned> {
    let mut plan = Vec::new();
    match followed {
        Some(row) => {
            if hinted != Some(row.item_id) {
                plan.push(Planned::new(Effect::KeepVisible(
                    node,
                    Box::new(row.clone()),
                )));
            }
            if promoted.is_some_and(|item| item != row.item_id) {
                plan.push(Planned::new(Effect::Withdraw(node)));
            }
        }
        None => {
            if hinted.is_some() {
                plan.push(Planned::new(Effect::ClearKeepVisible(node)));
            }
        }
    }
    // The hint and the withdrawal commit together, so no client ever holds
    // the new hint beside a promotion of another process.
    if let [first, _] = plan.as_mut_slice() {
        first.joins_next = true;
    }
    plan
}

/// The follow controls' changes from `published` to `target` (PX-017).
fn follow_view_effects(target: &FollowView, published: &FollowView) -> Vec<Planned> {
    let mut plan = Vec::new();
    if target.checked != published.checked {
        plan.push(Planned::new(Effect::FollowValue(target.checked)));
    }
    if target.status != published.status {
        plan.push(Planned::new(Effect::FollowStatus(target.status.clone())));
    }
    plan
}

/// Starts the inspector's detail worker over `details` and installs it in
/// `view` (PX-013). The worker holds the view and the session only weakly: it
/// publishes while both exist, and ends once the view is dropped and its
/// current read returns. `None` if no thread could be started; the inspector
/// then shows selected processes without details.
pub fn start_inspector(
    session: &Arc<Session>,
    view: &SharedView,
    details: Arc<dyn DetailSource>,
) -> Option<DetailReadsIdle> {
    let weak_view = Arc::downgrade(view);
    let weak_session = Arc::downgrade(session);
    let reads = DetailReads::start(details, move |request, read| {
        let (Some(view), Some(session)) = (weak_view.upgrade(), weak_session.upgrade()) else {
            return;
        };
        let published = lock_view(&view).details_read(&session, &request, read);
        if let Err(error) = published {
            eprintln!("srtop: inspector details not published: {error}");
        }
    })?;
    let idle = reads.idle();
    lock_view(view).inspector.install(reads);
    Some(idle)
}

/// The string `node` holds as its `VALUE`, or the empty string.
fn input_value(session: &Session, node: NodeId) -> String {
    session.with_store(|store| {
        store
            .get_node(node)
            .and_then(|n| n.get_property(VALUE))
            .and_then(Value::as_string)
            .unwrap_or("")
            .to_string()
    })
}

/// The text a `TEXT_EDIT` event on `node` carries, or else the value the store
/// holds for it.
fn edited_text(session: &Session, event: &srui_protocol::Event, node: NodeId) -> String {
    srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|e| e.text_arg().map(|s| s.to_string()))
        .unwrap_or_else(|| input_value(session, node))
}

/// Dispatches one Pause view/Resume view click to the shared view (PX-015).
pub fn pause_toggled(view: &std::sync::Mutex<ProcessView>, session: &Session) {
    if let Err(error) = lock_view(view).toggle_pause(session) {
        eprintln!("srtop: pause state not published: {error}");
    }
}

/// Dispatches one Refresh now click to the shared view (PX-015).
pub fn refresh_requested(view: &std::sync::Mutex<ProcessView>, _session: &Session) {
    lock_view(view).refresh_now();
}

/// Dispatches a `TEXT_EDIT` event on the interval field to the shared view
/// (PX-015).
pub fn interval_edited(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let text = edited_text(session, event, INTERVAL_INPUT);
    if let Err(error) = lock_view(view).set_interval_input(session, &text) {
        eprintln!("srtop: interval field not published: {error}");
    }
}

/// Dispatches one Apply interval click to the shared view (PX-015). A refused
/// interval is explained on the sampling status, not here.
pub fn interval_requested(view: &std::sync::Mutex<ProcessView>, session: &Session) {
    if let Err(error) = lock_view(view).apply_interval(session) {
        eprintln!("srtop: interval not published: {error}");
    }
}

/// Dispatches a `TEXT_EDIT` event on the filter input to the shared view (PX-010).
pub fn filter_edited(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let text = edited_text(session, event, FILTER_INPUT);
    if let Err(error) = lock_view(view).handle_client_text_edit(session, &text) {
        eprintln!("srtop: filter not published: {error}");
    }
}

/// Dispatches a `TEXT_EDIT` event on the search input to the shared view (PX-011).
pub fn search_edited(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let text = edited_text(session, event, SEARCH_INPUT);
    // The match it promotes is the typing client's selection (PX-018).
    if let Err(error) = lock_view(view).set_search_from(session, &event.client_instance_id, &text) {
        eprintln!("srtop: search not published: {error}");
    }
}

/// Dispatches a `TEXT_EDIT` event on the PID field to the shared view (PX-011).
pub fn pid_edited(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let text = edited_text(session, event, PID_INPUT);
    if let Err(error) = lock_view(view).set_pid_input(session, &text) {
        eprintln!("srtop: PID field not published: {error}");
    }
}

/// Dispatches one user-filter button click to the shared view (PX-012).
pub fn owner_chosen(view: &std::sync::Mutex<ProcessView>, session: &Session, choice: OwnerChoice) {
    if let Err(error) = lock_view(view).choose_owner(session, choice) {
        eprintln!("srtop: user filter not published: {error}");
    }
}

/// Dispatches a `TEXT_EDIT` event on the user field to the shared view (PX-012).
pub fn owner_edited(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let text = edited_text(session, event, OWNER_INPUT);
    if let Err(error) = lock_view(view).set_owner_input(session, &text) {
        eprintln!("srtop: user filter not published: {error}");
    }
}

/// Dispatches a `TEXT_EDIT` event on the PID-set field to the shared view (PX-012).
pub fn pid_set_edited(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let text = edited_text(session, event, PID_SET_INPUT);
    if let Err(error) = lock_view(view).set_pid_set(session, &text) {
        eprintln!("srtop: PID set not published: {error}");
    }
}

/// Dispatches one Next or Previous click to the shared view (PX-011). Only
/// the clicking client's identity is read from the event: the match it
/// promotes is that client's selection (PX-018).
pub fn search_stepped(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
    step: SearchStep,
) {
    let stepped = lock_view(view).step_search_from(session, &event.client_instance_id, step);
    if let Err(error) = stepped {
        eprintln!("srtop: search step not published: {error}");
    }
}

/// Dispatches one Go to PID click to the shared view (PX-011). Only the
/// clicking client's identity is read from the event (PX-018).
pub fn pid_requested(
    view: &std::sync::Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    if let Err(error) = lock_view(view).go_to_pid_from(session, &event.client_instance_id) {
        eprintln!("srtop: PID search not published: {error}");
    }
}

/// This store's bound on the items of one model operation, clamped to the wire
/// default every conforming decoder enforces, and its bound on the operations of
/// one transaction (§26).
fn mutation_limits(session: &Session) -> (usize, usize) {
    session.with_store(|store| {
        let limits = store.limits();
        (
            // Both bounds apply: this store's own limit, and the wire default
            // every conforming decoder enforces (§26).
            limits
                .max_items_per_model_operation
                .clamp(1, DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION),
            limits.max_transaction_operations.max(1),
        )
    })
}

/// Adds what `plan` publishes to `result`'s counts. The operations of a move
/// count once, as moved rows, never as a deletion and an insertion.
fn count(plan: &[Planned], result: &mut Refreshed) {
    for planned in plan {
        match &planned.effect {
            Effect::Status(_) => result.status_changed = true,
            Effect::Summary(_) => result.summary += 1,
            Effect::SortLabel { .. } => result.controls += 1,
            Effect::FilterStatus(_) | Effect::FilterValue(_) => result.controls += 1,
            Effect::SearchStatus(_)
            | Effect::SearchEnabled { .. }
            | Effect::SearchValue { .. }
            | Effect::Promote(..)
            | Effect::InspectorText { .. }
            | Effect::ActionDisabled(_)
            | Effect::PrepareDescription(_) => result.controls += 1,
            Effect::KeepVisible(..) | Effect::ClearKeepVisible(_) | Effect::Withdraw(_) => {
                result.controls += 1
            }
            Effect::TreeColumns(..)
            | Effect::Visibility { .. }
            | Effect::Shortcut { .. }
            | Effect::ViewMode(_)
            | Effect::ViewStatus(_) => result.controls += 1,
            Effect::DeleteRange { count, .. } => result.deleted += *count as usize,
            Effect::TreeInsert(_, rows) => result.inserted += rows.len(),
            Effect::TreeUpdate(_, rows) => result.updated += rows.len(),
            Effect::OwnerStatus(_) | Effect::OwnerEnabled { .. } | Effect::OwnerValue { .. } => {
                result.controls += 1
            }
            Effect::Columns(..) | Effect::ChooserLabel { .. } | Effect::ChooserEnabled { .. } => {
                result.controls += 1
            }
            Effect::SamplingStatus(_)
            | Effect::SamplingLabel(_)
            | Effect::SamplingEnabled(_)
            | Effect::SamplingValue(_) => result.controls += 1,
            Effect::FollowValue(_) | Effect::FollowStatus(_) => result.controls += 1,
            Effect::ThreadsStatus(_) | Effect::ThreadToggle { .. } => result.controls += 1,
            Effect::TagsStatus { .. } => result.controls += 1,
            Effect::Delete(_) if planned.moving => {}
            Effect::Insert(_, rows) if planned.moving => result.moved += rows.len(),
            Effect::Delete(ids) => result.deleted += ids.len(),
            Effect::Insert(_, rows) => result.inserted += rows.len(),
            Effect::Update(rows) => result.updated += rows.len(),
        }
    }
}

/// Commits a plan as consecutive transactions of at most `max_ops` operations
/// and at most `max_bytes` of operation payload.
///
/// §26 bounds both the operations one transaction may carry and the size of the
/// frame it travels in, and a refresh of a large collection can exceed either
/// one without exceeding the other: tens of thousands of long names need only a
/// handful of operations and still will not fit in one frame. Exceeding the
/// frame bound is the worse failure, because the store commits the transaction
/// and the codec then refuses to write it, so the client is detached from a
/// server whose revision already moved on. Each transaction is still atomic, and
/// each is recorded into `published` as it commits, so a plan that stops
/// partway leaves this app's idea of what the client holds equal to what the
/// store holds. Returns how many transactions committed and the first failure.
///
/// A transaction never ends inside a unit of operations the planner joined
/// ([`Planned::joins_next`]): a move's deletion and its reinsertion always
/// travel together (PX-009), so no client ever holds a revision in which a
/// moved row is missing. The planner sizes each unit to fit one transaction on
/// its own.
fn commit(
    session: &Session,
    plan: &[Planned],
    max_ops: usize,
    max_bytes: usize,
    published: &mut Published<'_>,
) -> (usize, Result<(), SessionError>) {
    let (transactions, _, outcome) = commit_reaching(session, plan, max_ops, max_bytes, published);
    (transactions, outcome)
}

/// [`commit`], also returning how many of `plan`'s entries committed: every
/// entry before that index reached the store and every later one did not
/// (PX-018). A caller that changed server-side state ahead of a plan entry
/// keeps the change exactly when that entry committed.
fn commit_reaching(
    session: &Session,
    plan: &[Planned],
    max_ops: usize,
    max_bytes: usize,
    published: &mut Published<'_>,
) -> (usize, usize, Result<(), SessionError>) {
    let mut committed = 0;
    let mut start = 0;
    while start < plan.len() {
        let mut end = start;
        let mut bytes = 0;
        let mut ops = 0;
        // At least one operation always travels, so a plan always makes
        // progress; the planner keeps any single operation inside `max_bytes`.
        // A promotion records two operations (PX-011-G01), and so does a
        // `keep_visible` hint (PX-017-G01).
        while end < plan.len() {
            let cost = plan[end].bytes;
            let weight = plan[end].operations();
            if end > start && (ops + weight > max_ops || bytes + cost > max_bytes) {
                break;
            }
            bytes += cost;
            ops += weight;
            end += 1;
        }
        // Never end a transaction inside a joined unit: end before it instead,
        // unless it is the first thing in this transaction — then it travels
        // whole, which the planner's sizing makes a transaction it fits.
        if end < plan.len() && plan[end - 1].joins_next {
            let mut cut = end;
            while cut > start && plan[cut - 1].joins_next {
                cut -= 1;
            }
            debug_assert!(cut > start, "a joined unit larger than one transaction");
            if cut > start {
                end = cut;
            } else {
                while end < plan.len() && plan[end - 1].joins_next {
                    end += 1;
                }
            }
        }
        #[cfg(test)]
        if let Some(split) = commit_fault::split_at() {
            if start < split && split < end {
                end = split;
            }
        }
        let chunk = &plan[start..end];
        // Test-only: whatever another thread does between this plan's
        // planning and its commit, outside the session's transaction.
        #[cfg(test)]
        commit_fault::before_commit();
        match session.transaction_with_result(|ui, _| {
            // Test-only: a failed session commit, injected here so tests can
            // exercise what a plan that stops partway leaves behind. A
            // property of a node that cannot exist is refused and the whole
            // transaction rolls back, exactly as any refused operation does.
            #[cfg(test)]
            if commit_fault::fires() {
                ui.apply_op(&Operation::clear_property(NodeId::new(u64::MAX), TEXT))?;
            }
            for planned in chunk {
                match &planned.effect {
                    // Through the SDK, which sends the item with the promotion
                    // and refuses an item the model does not hold (PX-011-G01).
                    Effect::Promote(node, row) => ui.promote_selection(*node, row.item_id)?,
                    // Likewise for the hint (PX-017-G01).
                    Effect::KeepVisible(node, row) => ui.set_keep_visible(*node, row.item_id)?,
                    // A clear that settlement already made earlier in this
                    // plan records nothing.
                    Effect::ClearKeepVisible(node) => {
                        ui.clear_keep_visible(*node)?;
                    }
                    Effect::Withdraw(node) => {
                        ui.clear_promoted_selection(*node)?;
                    }
                    _ => ui.apply_op(&planned.op)?,
                }
            }
            Ok(())
        }) {
            Ok(result) => {
                let revision = result.transaction.new_revision;
                let listed = *published.mode;
                record_committed(chunk, published);
                // Settlement may have cleared the promotion or the hint in this
                // commit, when its row left the model: the store is the record
                // (PX-011, PX-017). They are the shown collection's (PX-018).
                let shown = published.mode.node();
                let (promoted, keep_visible) = session.with_store(|store| {
                    store.get_node(shown).map_or((None, None), |node| {
                        (node.promoted_selection(), node.keep_visible())
                    })
                });
                *published.promoted = promoted;
                *published.keep_visible = keep_visible;
                if promoted.is_none() {
                    published.selections.withdrawn(revision);
                }
                for planned in chunk {
                    if let Effect::Promote(_, row) = &planned.effect {
                        published.selections.promoted(revision, picked(row));
                    }
                }
                let deletes = |planned: &Planned| {
                    let deletes = matches!(
                        planned.effect,
                        Effect::Delete(_) | Effect::DeleteRange { .. }
                    );
                    deletes && !planned.moving
                };
                if *published.mode != listed {
                    // The other collection: no client has selected in it yet.
                    published.selections.rows_left(|_| true);
                } else if published.selections.any_reported() && chunk.iter().any(deletes) {
                    let held: HashSet<ItemId> =
                        published.rows.iter().map(|row| row.item_id).collect();
                    published.selections.rows_left(|item| !held.contains(&item));
                }
                committed += 1;
            }
            Err(error) => return (committed, start, Err(error)),
        }
        start = end;
    }
    (committed, start, Ok(()))
}

/// Test-only fault injection into [`commit_reaching`] (PX-018), on the
/// pattern of `procfs`'s: an armed counter fails one later transaction of
/// this thread, through a refused operation, until the guard is dropped.
/// Every caller that commits a plan does so on its own thread, so a
/// thread-local reaches exactly the plan one test publishes. Compiled only
/// under `cfg(test)`: no release or integration-test build contains it.
#[cfg(test)]
mod commit_fault {
    use std::cell::Cell;

    thread_local! {
        static FAIL_IN: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Disarms the fault when dropped, even when the test panics.
    #[must_use = "the fault is disarmed as soon as this guard is dropped"]
    pub(super) struct Armed;

    impl Drop for Armed {
        fn drop(&mut self) {
            FAIL_IN.with(|slot| slot.set(None));
        }
    }

    /// Fails the transaction attempted `after` attempts from now: 0 fails the
    /// next one.
    pub(super) fn arm(after: usize) -> Armed {
        FAIL_IN.with(|slot| slot.set(Some(after)));
        Armed
    }

    thread_local! {
        static SPLIT_ARMED: Cell<bool> = const { Cell::new(false) };
        static SPLIT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Splits the next plan's commit at its rows' end, so its rows commit in
    /// one transaction and what follows in another (a test of a commit that
    /// reaches the rows and not the tags status).
    pub(super) fn arm_split_at_rows_end() {
        SPLIT_ARMED.with(|armed| armed.set(true));
    }

    pub(super) fn disarm_split() {
        SPLIT_ARMED.with(|armed| armed.set(false));
        SPLIT.with(|split| split.set(None));
    }

    pub(super) fn note_rows_end(rows_end: usize) {
        if SPLIT_ARMED.with(|armed| armed.get()) {
            SPLIT.with(|split| split.set(Some(rows_end)));
        }
    }

    pub(super) fn split_at() -> Option<usize> {
        SPLIT.with(|split| split.get())
    }

    /// Whether this transaction attempt must fail.
    pub(super) fn fires() -> bool {
        FAIL_IN.with(|slot| match slot.get() {
            Some(0) => {
                slot.set(None);
                true
            }
            Some(left) => {
                slot.set(Some(left - 1));
                false
            }
            None => false,
        })
    }

    thread_local! {
        static BEFORE_COMMIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Runs `hook` once, on this thread, just before the next transaction
    /// attempt: after its plan was made, with the view's lock still held.
    pub(super) fn arm_before_commit(hook: impl FnOnce() + 'static) {
        BEFORE_COMMIT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    /// Runs the armed hook, if any.
    pub(super) fn before_commit() {
        if let Some(hook) = BEFORE_COMMIT.with(|slot| slot.borrow_mut().take()) {
            hook();
        }
    }
}

/// The published status: what the source says it read, what the scan could not
/// see, how many rows on screen the scan did not confirm, and how many rows
/// this app declined to publish because they would not fit one snapshot frame.
///
/// Every clause is derived from counts and from fixed wording. No record's own
/// text ever reaches the status line, so a process cannot write into it.
///
/// The truncation clause names its own cause and is deliberately distinct from
/// every other shortfall: rows beyond the publishable size were read perfectly
/// well, so calling them unreadable would report a failure that never happened,
/// and they are not the entries the collector's own record bound left unread
/// (`beyond the record limit`) either — this bound belongs to the wire, not to
/// the scan.
///
/// The eviction clause is distinct again, and from the truncation clause too: an
/// evicted row is one this app *had* published and stopped carrying because no
/// scan has confirmed it since and the collection may not grow without bound. It
/// is not a process that ended — those leave no clause, because their rows are
/// simply deleted — not a record that could not be read, not an entry beyond the
/// collector's record bound, and not a row of this snapshot that did not fit.
pub fn refresh_status(
    source_status: &str,
    snapshot: &ProcessSnapshot,
    counts: &RefreshCounts,
) -> String {
    refresh_status_from(source_status, &ScanReport::of(snapshot), counts)
}

/// What one refresh adds to the status its scan already reported.
///
/// Grouped so the reserve [`refresh`](ProcessView::refresh) charges the frame
/// can be measured against this builder with every count at its widest, rather
/// than against the counts a test can arrange.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RefreshCounts {
    /// Rows the scan did not confirm and that were kept.
    pub retained: usize,
    /// Why this snapshot was refused whole, when it was.
    pub rejected: Option<String>,
    /// Unconfirmed rows dropped to stay inside the published-row ceiling.
    pub evicted: usize,
    /// Rows left unpublished because the collection would not fit.
    pub truncated: usize,
}

/// The same status, from a scan's report rather than from the scan itself.
pub(crate) fn refresh_status_from(
    source_status: &str,
    scan: &ScanReport,
    counts: &RefreshCounts,
) -> String {
    let mut status = published_status_from(source_status, scan);
    if let Some(reason) = &counts.rejected {
        let _ = write!(
            status,
            " · snapshot rejected: {}",
            bounded(reason, MAX_REJECTION_BYTES)
        );
    }
    if counts.retained > 0 {
        let _ = write!(
            status,
            " · {} {} retained from an earlier scan",
            counts.retained,
            rows_word(counts.retained)
        );
    }
    if counts.evicted > 0 {
        let _ = write!(
            status,
            " · {} unconfirmed {} dropped to stay inside the published row limit",
            counts.evicted,
            rows_word(counts.evicted)
        );
    }
    if counts.truncated > 0 {
        let _ = write!(
            status,
            " · {} {} beyond the publishable size limit",
            counts.truncated,
            rows_word(counts.truncated)
        );
    }
    status
}

fn rows_word(count: usize) -> &'static str {
    if count == 1 {
        "row"
    } else {
        "rows"
    }
}

/// Drops the trailing rows this app cannot publish — those a catch-up snapshot
/// of the resulting model could not carry, and those beyond `limit` — and
/// returns how many were dropped (§18, §26).
///
/// `sessiond` exports a snapshot as one transaction holding every cached range
/// of every model, and checks only its operation count, so a model larger than
/// one frame is one no client can be sent — not on attach and not on resync.
/// Every quantity charged here is the same upper bound the refresh planner
/// charges, computed on the values actually being published, plus the
/// `MODEL_RESET_RANGE` operation the snapshot opens per
/// [`DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION`] rows and a fixed allowance for the
/// shell that travels with them.
///
/// The frame bounds bytes and `limit` bounds rows, and neither implies the
/// other: tens of thousands of long names overflow a frame, while short rows fit
/// one frame in numbers a model may not cache. Both are applied here, where the
/// rows are chosen.
///
/// The status is charged [`STATUS_RESERVE_BYTES`] rather than its own length,
/// the system summary [`SUMMARY_RESERVE_BYTES`] rather than its own (PX-007), and
/// the command filter controls [`FILTER_RESERVE_BYTES`] rather than their own (PX-010), and
/// the search controls [`SEARCH_RESERVE_BYTES`] rather than their own (PX-011),
/// and the user filter [`OWNER_RESERVE_BYTES`] rather than its own (PX-012),
/// and the inspector [`INSPECTOR_RESERVE_BYTES`] rather than its own (PX-013),
/// and its command-line view [`COMMAND_RESERVE_BYTES`] rather than its own (PX-014),
/// and the sampling controls [`SAMPLING_RESERVE_BYTES`] rather than their own (PX-015),
/// and the follow controls [`FOLLOW_RESERVE_BYTES`] rather than their own (PX-017), so
/// the rows that fit are a function of the rows alone. A status or summary that
/// grew because a scan or a collector failed therefore cannot shrink the row
/// budget and delete a row no scan said had ended.
///
/// The rows kept are the *leading* ones, in the order the collection is
/// published in — initially ascending PID, then whatever the active sort says
/// — so the published window is a deterministic function of the snapshot and
/// the active order alone. An unchanged host keeps exactly the rows it kept
/// last tick: no row churns in and out, and an identical tick still publishes
/// nothing.
fn bound_to_publishable_collection(
    rows: &mut Vec<Row>,
    limit: usize,
    dashboard_reserve: usize,
) -> usize {
    let budget = MAX_TRANSACTION_PAYLOAD_BYTES.saturating_sub(
        SNAPSHOT_SHELL_BYTES
            + STATUS_RESERVE_BYTES
            + SUMMARY_RESERVE_BYTES
            + FILTER_RESERVE_BYTES
            + SEARCH_RESERVE_BYTES
            + OWNER_RESERVE_BYTES
            + INSPECTOR_RESERVE_BYTES
            + COMMAND_RESERVE_BYTES
            + SAMPLING_RESERVE_BYTES
            + FOLLOW_RESERVE_BYTES
            + VIEW_RESERVE_BYTES
            + THREADS_RESERVE_BYTES
            + TAGS_RESERVE_BYTES
            + TAG_CELLS_RESERVE_BYTES
            + ACTIONS_RESERVE_BYTES
            + SAVED_VIEWS_RESERVE_BYTES
            + METERS_RESERVE_BYTES
            + MEMORY_DETAIL_RESERVE_BYTES
            + crate::disks::DISKS_RESERVE_BYTES
            + crate::network::NETWORK_RESERVE_BYTES
            + dashboard_reserve,
    );
    let mut spent = 0usize;
    let mut kept = 0usize;
    for row in rows.iter() {
        if kept == limit {
            break;
        }
        // Reserve every catalogued cell, including hidden columns. Otherwise
        // hiding a wide field admits extra rows that cannot fit when restored,
        // and the following refresh evicts them despite an unchanged source.
        // A tree row also carries its parent cell and its two item
        // properties (PX-018). Every row carries its tag cell, charged empty
        // whether it is tagged or not; the tagged cells' extra bytes are one
        // fixed reserve (PX-020).
        let mut cost = MODEL_ITEM_FRAMING_BYTES
            + VALUE_FRAMING_BYTES
            + row.cells.iter().map(value_wire_bytes).sum::<usize>()
            + TAG_CELL_BYTES
            // And its recording mark, where it has one, likewise charged
            // empty (PX-073-G20).
            + row.recorded.map_or(0, |_| VALUE_FRAMING_BYTES)
            + row.tree.as_ref().map_or(0, |place| {
                value_wire_bytes(&place.parent_cell()) + TREE_ITEM_PROPERTIES_BYTES
            });
        if kept.is_multiple_of(DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION) {
            // This row opens another operation of the exported snapshot.
            cost += SNAPSHOT_RANGE_BYTES;
        }
        if spent + cost > budget {
            break;
        }
        spent += cost;
        kept += 1;
    }
    let dropped = rows.len() - kept;
    rows.truncate(kept);
    dropped
}

/// Drops the unconfirmed rows a collection bounded to `limit` has no room for,
/// and returns how many were dropped (PX-004 review round 7).
///
/// Retention keeps a row whose absence a scan could not account for, and a scan
/// that cannot enumerate its uncertainty at all — a ledger that overflowed, an
/// entry it could not examine — accounts for nothing, so on such a host every
/// absent row would be kept for ever and ordinary churn would grow the
/// collection until the model's own §26 item limit refused the next insert. This
/// is the bound that cannot happen under: it is applied to every refresh, under
/// every kind of retention, and depends on no property of the scan.
///
/// Which rows go is a function of the published order alone: the rows kept are
/// the leading unconfirmed ones, the same deterministic window the snapshot
/// ceiling keeps, so two runs of the same ticks publish the same rows. That
/// window is also the useful one, because [`retain_unconfirmed`] anchors a row
/// the current scan did not confirm behind the rows it did: a row drifts towards
/// the end for as long as it goes unconfirmed, so the trailing rows evicted here
/// are the stalest ones. A row a scan did confirm is never evicted, an evicted
/// row is never re-admitted from history — it has left the published collection
/// — and nothing here depends on iteration order or on a clock.
fn evict_unconfirmed_beyond(
    rows: &mut Vec<Row>,
    confirmed: &HashSet<ItemId>,
    limit: usize,
) -> HashSet<ItemId> {
    if rows.len() <= limit {
        return HashSet::new();
    }
    let mut excess = rows.len() - limit;
    let mut evicted: HashSet<ItemId> = HashSet::new();
    for row in rows.iter().rev() {
        if excess == 0 {
            break;
        }
        if !confirmed.contains(&row.item_id) {
            evicted.insert(row.item_id);
            excess -= 1;
        }
    }
    if !evicted.is_empty() {
        rows.retain(|row| !evicted.contains(&row.item_id));
    }
    evicted
}

/// [`retain_unconfirmed_by`] under a record [`Retention`] alone.
#[cfg(test)]
fn retain_unconfirmed(published: &[Row], confirmed: Vec<Row>, retention: &Retention) -> Vec<Row> {
    retain_unconfirmed_by(published, confirmed, |row| retention.keeps(&row.key))
}

/// Keeps rows the scan did not confirm and could not account for, in the
/// position they already hold relative to the rows it did confirm.
///
/// `keeps` decides which unconfirmed rows those are: a scan that named the
/// records it skipped keeps only those, so an unrelated process that really
/// ended is still deleted while one denied record is unreadable. Only a scan
/// whose uncertainty cannot be enumerated at all keeps every absent row. A
/// thread row is also kept beside the process instance this scan confirmed
/// when the scan could not read that process's threads (PX-019).
///
/// A retained row is anchored to the confirmed row that followed it, so a
/// scan that misses a record for one tick does not move that row to the end of
/// the table and back again on the next.
fn retain_unconfirmed_by(
    published: &[Row],
    confirmed: Vec<Row>,
    keeps: impl Fn(&Row) -> bool,
) -> Vec<Row> {
    let position: HashMap<ItemId, usize> = confirmed
        .iter()
        .enumerate()
        .map(|(index, row)| (row.item_id, index))
        .collect();
    let uncertain = |row: &Row| !position.contains_key(&row.item_id) && keeps(row);
    if !published.iter().any(uncertain) {
        return confirmed;
    }
    let mut before: HashMap<usize, Vec<Row>> = HashMap::new();
    let mut tail: Vec<Row> = Vec::new();
    let mut anchor: Option<usize> = None;
    for row in published.iter().rev() {
        match position.get(&row.item_id) {
            Some(&index) => anchor = Some(index),
            // An absent row this scan accounted for really ended: it is left out
            // of the target, which deletes it.
            None if !keeps(row) => {}
            None => match anchor {
                Some(index) => before.entry(index).or_default().push(row.clone()),
                None => tail.push(row.clone()),
            },
        }
    }
    let mut merged = Vec::with_capacity(confirmed.len() + before.len() + tail.len());
    for (index, row) in confirmed.into_iter().enumerate() {
        if let Some(mut unconfirmed) = before.remove(&index) {
            unconfirmed.reverse();
            merged.append(&mut unconfirmed);
        }
        merged.push(row);
    }
    tail.reverse();
    merged.append(&mut tail);
    merged
}
/// One planned mutation: the wire operation, the effect it has on the published
/// rows — derived from one description so the two cannot disagree — and an upper
/// bound on the bytes the operation adds to an encoded transaction.
struct Planned {
    op: Operation,
    effect: Effect,
    bytes: usize,
    /// The next operation belongs to the same unit, which [`commit`] never
    /// splits across transactions: a move's deletion and reinsertion (PX-009).
    joins_next: bool,
    /// This operation is part of a move ([`plan_moves`]), counted as moved
    /// rows rather than as a deletion or an insertion.
    moving: bool,
}

enum Effect {
    Status(String),
    /// One summary property set, or cleared (PX-007).
    Summary(summary::Change),
    /// One sort button's label set, and — when the label names the column that
    /// just became the active order — the order it activates (PX-009). The
    /// order is recorded as this effect's transaction commits, so a request
    /// that stops partway leaves the view holding exactly the order its labels
    /// announced.
    SortLabel {
        node: NodeId,
        label: String,
        activates: Option<SortOrder>,
    },
    /// The command filter status text set (PX-010).
    FilterStatus(String),
    /// The command filter text input value set (PX-010).
    FilterValue(String),
    /// The table's headings set to a layout's, which becomes the published
    /// layout as this effect commits (PX-068).
    /// With whether the published cells hold the recording mark.
    /// With the dashboard window's own words for them, if it is shown.
    Columns(ColumnLayout, bool, Option<Vec<Value>>),
    /// One column chooser button's label set (PX-068).
    ChooserLabel {
        node: NodeId,
        label: String,
    },
    /// One column chooser button enabled or disabled (PX-068).
    ChooserEnabled {
        node: NodeId,
        enabled: bool,
    },
    /// The search status text set (PX-011).
    SearchStatus(String),
    /// One search button enabled or disabled (PX-011).
    SearchEnabled {
        node: NodeId,
        enabled: bool,
    },
    /// A search text field's value set to what the server keeps (PX-011).
    SearchValue {
        node: NodeId,
        value: String,
    },
    /// The collection's semantic selection promoted to this row's item ID
    /// (PX-011, PX-011-G01): committed through
    /// `UiTransaction::promote_selection`, which records a one-item
    /// `MODEL_RESET_RANGE` carrying the row and `SET_PROPERTY(value = ItemId)`.
    /// The node is the table or the tree, whichever is shown (PX-018).
    Promote(NodeId, Box<Row>),
    /// The collection's `keep_visible` hint set to this row's item ID (PX-017,
    /// PX-017-G01): committed through `UiTransaction::set_keep_visible`, which
    /// records a one-item `MODEL_RESET_RANGE` carrying the row and
    /// `SET_PROPERTY(keep_visible = ItemId)`. It never touches the selection.
    KeepVisible(NodeId, Box<Row>),
    /// The collection's `keep_visible` hint cleared (PX-017).
    ClearKeepVisible(NodeId),
    /// The collection's promoted selection withdrawn (PX-017, PX-011-G01): a
    /// `CLEAR_PROPERTY(value)`, which keeps a client's later local selection.
    Withdraw(NodeId),
    /// The tree's headings set to a layout's, with the parent column last
    /// (PX-018). The layout itself is recorded by [`Effect::Columns`].
    TreeColumns(ColumnLayout, bool, Option<Vec<Value>>),
    /// A collection shown or collapsed out of the layout (PX-018).
    Visibility {
        node: NodeId,
        shown: bool,
    },
    /// The list-focus shortcut set on, or cleared from, a collection (PX-018):
    /// it moves with the shown one, so it is never bound twice.
    Shortcut {
        node: NodeId,
        set: bool,
    },
    /// The view switch's value set, and the view it shows recorded (PX-018).
    ViewMode(ViewMode),
    /// The view status text set (PX-018).
    ViewStatus(String),
    /// One index range of a model deleted (PX-018): the tree's edits, which
    /// a sparse replica can apply without caching the deleted items, and the
    /// emptying of the collection a view switch hides.
    DeleteRange {
        model: ModelId,
        index: u64,
        count: u64,
    },
    /// Tree rows inserted at a preorder index (PX-018).
    TreeInsert(u64, Vec<Row>),
    /// Tree rows replaced in place from a preorder index (PX-018).
    TreeUpdate(u64, Vec<Row>),
    /// The user-filter status text set (PX-012).
    OwnerStatus(String),
    /// One user-filter button enabled or disabled (PX-012).
    OwnerEnabled {
        node: NodeId,
        enabled: bool,
    },
    /// The user or PID-set field's value set to what the server keeps (PX-012).
    OwnerValue {
        node: NodeId,
        value: String,
    },
    /// One inspector line's text set (PX-013).
    InspectorText {
        node: NodeId,
        text: String,
    },
    /// Prepare or a shown Confirm disabled, with the inspector's line for a
    /// target no action applies to (PX-031-G01).
    ActionDisabled(NodeId),
    /// Prepare's accessible description set to say why no action applies
    /// to the inspector's target (PX-031-G01).
    PrepareDescription(String),
    /// The sampling status text set (PX-015).
    SamplingStatus(String),
    /// The Pause view/Resume view button's label set (PX-015).
    SamplingLabel(String),
    /// The Refresh now button enabled or disabled (PX-015).
    SamplingEnabled(bool),
    /// The interval field's value set to what the server keeps (PX-015).
    SamplingValue(String),
    /// The follow toggle's value set to what the server holds (PX-017).
    FollowValue(bool),
    /// The follow status text set (PX-017).
    FollowStatus(String),
    /// The threads status text set (PX-019).
    ThreadsStatus(String),
    /// One thread checkbox's value set to what the server holds (PX-019).
    ThreadToggle {
        node: NodeId,
        on: bool,
    },
    /// The tags status text set, and the tag set's generation it states
    /// recorded as it commits (PX-020).
    TagsStatus {
        text: String,
        generation: u64,
    },
    Delete(Vec<ItemId>),
    Insert(u64, Vec<Row>),
    Update(Vec<Row>),
}

/// What this view has published, as one committed transaction updates it.
struct Published<'a> {
    rows: &'a mut Vec<Row>,
    status: &'a mut String,
    summary: &'a mut summary::Properties,
    /// The order the labels have announced (PX-009).
    sort: &'a mut Option<SortOrder>,
    /// The filter status text announced (PX-010).
    filter_status: &'a mut String,
    /// The column layout the headings announce (PX-068).
    columns: &'a mut ColumnLayout,
    /// The search controls as announced (PX-011).
    search: &'a mut SearchView,
    /// The table's promoted selection as the store holds it (PX-011).
    promoted: &'a mut Option<ItemId>,
    /// What each client shows selected, as far as commits change it
    /// (PX-073-G21).
    selections: &'a mut Selections,
    /// The table's `keep_visible` hint as the store holds it (PX-017).
    keep_visible: &'a mut Option<ItemId>,
    /// The user-filter controls as announced (PX-012).
    owner: &'a mut OwnerView,
    /// The inspector's lines as announced (PX-013).
    inspector: &'a mut InspectorView,
    /// The sampling controls as announced (PX-015).
    sampling: &'a mut SamplingView,
    /// The follow controls as announced (PX-017).
    follow: &'a mut FollowView,
    /// The view the switch announced (PX-018).
    mode: &'a mut ViewMode,
    /// The view status as announced (PX-018).
    view_status: &'a mut String,
    /// The thread controls as announced (PX-019).
    threads: &'a mut ThreadsView,
    /// The tags status as announced, and its generation (PX-020).
    tags: &'a mut TagsView,
}

/// The planned operations that turn the `published` summary into `target`:
/// one per property a client would see change, and nothing for the rest.
fn summary_effects(
    published: &summary::Properties,
    target: &summary::Properties,
) -> impl Iterator<Item = Planned> {
    summary::changes(published, target)
        .into_iter()
        .map(|change| Planned::new(Effect::Summary(change)))
}

impl Planned {
    fn new(effect: Effect) -> Self {
        let op = match &effect {
            Effect::Status(text) => {
                Operation::set_property(STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::Summary(change) => match &change.value {
                Some(value) => Operation::set_property(change.node, change.property, value.clone()),
                None => Operation::clear_property(change.node, change.property),
            },
            Effect::SortLabel { node, label, .. } => {
                Operation::set_property(*node, LABEL, Value::String(label.clone()))
            }
            Effect::FilterStatus(text) => {
                Operation::set_property(FILTER_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::FilterValue(val) => {
                Operation::set_property(FILTER_INPUT, VALUE, Value::String(val.clone()))
            }
            // PX-094: one batch sets the headings and restates both declarations,
            // so a reorder moves each column's unit and sensitivity with its
            // heading in the same commit (PX-094-G01's restate rule).
            Effect::Columns(layout, marks, headings) => Operation::batch_property_set(
                TABLE,
                worded(table_column_properties(layout, *marks), headings),
            ),
            Effect::ChooserLabel { node, label } => {
                Operation::set_property(*node, LABEL, Value::String(label.clone()))
            }
            Effect::ChooserEnabled { node, enabled } => {
                Operation::set_property(*node, ENABLED, Value::Bool(*enabled))
            }
            Effect::SearchStatus(text) => {
                Operation::set_property(SEARCH_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::SearchEnabled { node, enabled } => {
                Operation::set_property(*node, ENABLED, Value::Bool(*enabled))
            }
            Effect::SearchValue { node, value } => {
                Operation::set_property(*node, VALUE, Value::String(value.clone()))
            }
            // What the promotion sets; `commit` records it through the SDK.
            Effect::Promote(node, row) => {
                Operation::set_property(*node, VALUE, Value::ItemId(row.item_id))
            }
            // What the hint sets and the clears clear; `commit` records them
            // through the SDK.
            Effect::KeepVisible(node, row) => {
                Operation::set_property(*node, KEEP_VISIBLE, Value::ItemId(row.item_id))
            }
            Effect::ClearKeepVisible(node) => Operation::clear_property(*node, KEEP_VISIBLE),
            Effect::Withdraw(node) => Operation::clear_property(*node, VALUE),
            Effect::TreeColumns(layout, marks, headings) => Operation::batch_property_set(
                TREE,
                worded(tree_column_properties(layout, *marks), headings),
            ),
            Effect::Visibility { node, shown } => Tree::op_set_visibility_for(
                *node,
                if *shown {
                    Visibility::Visible
                } else {
                    Visibility::Collapsed
                },
            ),
            Effect::Shortcut { node, set: true } => {
                Operation::set_property(*node, PropertyRef::SHORTCUT, LIST_SHORTCUT)
            }
            Effect::Shortcut { node, set: false } => {
                Operation::clear_property(*node, PropertyRef::SHORTCUT)
            }
            Effect::ViewMode(mode) => {
                Operation::set_property(VIEW_TOGGLE, VALUE, *mode == ViewMode::Tree)
            }
            Effect::ViewStatus(text) => {
                Operation::set_property(VIEW_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::DeleteRange {
                model,
                index,
                count,
            } => Operation::model_delete_range(*model, *index, *count),
            Effect::TreeInsert(index, rows) => {
                Operation::model_insert(TREE_MODEL, *index, rows.iter().map(Row::to_model_item))
            }
            Effect::TreeUpdate(index, rows) => Operation::model_update(
                TREE_MODEL,
                Some(*index),
                rows.iter().map(Row::to_model_item),
            ),
            Effect::OwnerStatus(text) => {
                Operation::set_property(OWNER_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::OwnerEnabled { node, enabled } => {
                Operation::set_property(*node, ENABLED, Value::Bool(*enabled))
            }
            Effect::OwnerValue { node, value } => {
                Operation::set_property(*node, VALUE, Value::String(value.clone()))
            }
            Effect::InspectorText { node, text } => {
                Operation::set_property(*node, TEXT, Value::String(text.clone()))
            }
            Effect::ActionDisabled(node) => {
                Operation::set_property(*node, ENABLED, Value::Bool(false))
            }
            Effect::PrepareDescription(text) => Operation::set_property(
                crate::ACTION_PREPARE,
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                Value::String(text.clone()),
            ),
            Effect::SamplingStatus(text) => {
                Operation::set_property(SAMPLING_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::SamplingLabel(label) => {
                Operation::set_property(SAMPLING_PAUSE, LABEL, Value::String(label.clone()))
            }
            Effect::SamplingEnabled(enabled) => {
                Operation::set_property(SAMPLING_REFRESH, ENABLED, Value::Bool(*enabled))
            }
            Effect::SamplingValue(value) => {
                Operation::set_property(INTERVAL_INPUT, VALUE, Value::String(value.clone()))
            }
            Effect::FollowValue(on) => {
                Operation::set_property(FOLLOW_TOGGLE, VALUE, Value::Bool(*on))
            }
            Effect::FollowStatus(text) => {
                Operation::set_property(FOLLOW_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::ThreadsStatus(text) => {
                Operation::set_property(THREADS_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::ThreadToggle { node, on } => {
                Operation::set_property(*node, VALUE, Value::Bool(*on))
            }
            Effect::TagsStatus { text, .. } => {
                Operation::set_property(TAGS_STATUS, TEXT, Value::String(text.clone()))
            }
            Effect::Delete(ids) => Operation::model_delete_items(MODEL, ids.iter().copied()),
            Effect::Insert(index, rows) => {
                Operation::model_insert(MODEL, *index, rows.iter().map(Row::to_model_item))
            }
            Effect::Update(rows) => {
                Operation::model_update(MODEL, None, rows.iter().map(Row::to_model_item))
            }
        };
        let bytes = OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES + effect.payload_bytes();
        Self {
            op,
            effect,
            bytes,
            joins_next: false,
            moving: false,
        }
    }

    /// How many operations this entry records: two for a promotion or a
    /// `keep_visible` hint (its item's one-item `MODEL_RESET_RANGE` and the
    /// `SET_PROPERTY`), one otherwise.
    fn operations(&self) -> usize {
        if matches!(self.effect, Effect::Promote(..) | Effect::KeepVisible(..)) {
            2
        } else {
            1
        }
    }

    /// The same operation as part of a move.
    fn in_move(effect: Effect) -> Self {
        Self {
            moving: true,
            ..Self::new(effect)
        }
    }
}

impl Effect {
    /// An upper bound on the bytes this effect's operation body carries beyond
    /// its fixed header.
    fn payload_bytes(&self) -> usize {
        match self {
            Self::Status(text) => VALUE_FRAMING_BYTES + text.len(),
            // The node and property are in the fixed header; a clear carries no
            // value at all.
            Self::Summary(change) => change.value.as_ref().map_or(0, value_wire_bytes),
            Self::SortLabel { label, .. } => VALUE_FRAMING_BYTES + label.len(),
            Self::FilterStatus(text) => VALUE_FRAMING_BYTES + text.len(),
            Self::FilterValue(val) => VALUE_FRAMING_BYTES + val.len(),
            Self::Columns(layout, marks, headings) => {
                column_properties_bytes(&worded(table_column_properties(layout, *marks), headings))
            }
            Self::ChooserLabel { label, .. } => VALUE_FRAMING_BYTES + label.len(),
            Self::ChooserEnabled { .. }
            | Self::SearchEnabled { .. }
            | Self::OwnerEnabled { .. } => VALUE_FRAMING_BYTES + SCALAR_VALUE_BYTES,
            Self::OwnerStatus(text) => VALUE_FRAMING_BYTES + text.len(),
            Self::OwnerValue { value, .. } => VALUE_FRAMING_BYTES + value.len(),
            Self::InspectorText { text, .. } => VALUE_FRAMING_BYTES + text.len(),
            Self::ActionDisabled(_) => VALUE_FRAMING_BYTES + SCALAR_VALUE_BYTES,
            Self::PrepareDescription(text) => VALUE_FRAMING_BYTES + text.len(),
            Self::SamplingStatus(text) | Self::SamplingLabel(text) | Self::SamplingValue(text) => {
                VALUE_FRAMING_BYTES + text.len()
            }
            Self::SamplingEnabled(_) | Self::FollowValue(_) => {
                VALUE_FRAMING_BYTES + SCALAR_VALUE_BYTES
            }
            Self::FollowStatus(text) | Self::ThreadsStatus(text) => {
                VALUE_FRAMING_BYTES + text.len()
            }
            Self::ThreadToggle { .. } => VALUE_FRAMING_BYTES + SCALAR_VALUE_BYTES,
            Self::TagsStatus { text, .. } => VALUE_FRAMING_BYTES + text.len(),
            Self::SearchStatus(text) => VALUE_FRAMING_BYTES + text.len(),
            Self::SearchValue { value, .. } => VALUE_FRAMING_BYTES + value.len(),
            // The `SET_PROPERTY` of the item ID, and a whole second operation:
            // the one-item `MODEL_RESET_RANGE` carrying the row.
            Self::Promote(_, row) | Self::KeepVisible(_, row) => {
                VALUE_FRAMING_BYTES
                    + SCALAR_VALUE_BYTES
                    + OPERATION_FRAMING_BYTES
                    + OPERATION_HEADER_BYTES
                    + row_wire_bytes(row)
            }
            // A clear carries no value.
            Self::ClearKeepVisible(_) | Self::Withdraw(_) => 0,
            Self::TreeColumns(layout, marks, headings) => {
                column_properties_bytes(&worded(tree_column_properties(layout, *marks), headings))
            }
            Self::Visibility { .. } | Self::ViewMode(_) => VALUE_FRAMING_BYTES + SCALAR_VALUE_BYTES,
            Self::Shortcut { .. } => VALUE_FRAMING_BYTES + LIST_SHORTCUT.len(),
            Self::ViewStatus(text) => VALUE_FRAMING_BYTES + text.len(),
            // An index range is the header's two integers.
            Self::DeleteRange { .. } => 0,
            Self::TreeInsert(_, rows) | Self::TreeUpdate(_, rows) => {
                rows.iter().map(row_wire_bytes).sum()
            }
            Self::Delete(ids) => ids.len() * ITEM_ID_BYTES,
            Self::Insert(_, rows) | Self::Update(rows) => rows.iter().map(row_wire_bytes).sum(),
        }
    }

    /// Applies this effect to the view's record of what the client holds. Called
    /// only after the transaction carrying the matching operation committed.
    fn record(&self, published: &mut Published<'_>) {
        let Published {
            rows,
            status,
            summary,
            sort,
            filter_status,
            columns,
            search,
            promoted,
            keep_visible,
            owner,
            inspector,
            sampling,
            follow,
            mode,
            view_status,
            threads,
            tags,
            // Recorded with the commit, above.
            selections: _,
        } = published;
        match self {
            Self::ViewMode(shown) => **mode = *shown,
            Self::ViewStatus(text) => view_status.clone_from(text),
            Self::TreeColumns(..) | Self::Visibility { .. } | Self::Shortcut { .. } => {}
            Self::DeleteRange { index, count, .. } => {
                let start = (*index as usize).min(rows.len());
                let end = start.saturating_add(*count as usize).min(rows.len());
                rows.drain(start..end);
            }
            Self::TreeInsert(index, inserted) => {
                let at = (*index as usize).min(rows.len());
                rows.splice(at..at, inserted.iter().cloned());
            }
            Self::TreeUpdate(index, updated) => {
                let start = (*index as usize).min(rows.len());
                for (slot, row) in rows[start..].iter_mut().zip(updated) {
                    *slot = row.clone();
                }
            }
            Self::InspectorText { node, text } => {
                let line = if *node == INSPECTOR_STATUS {
                    &mut inspector.status
                } else if *node == INSPECTOR_PROCESS {
                    &mut inspector.process
                } else if *node == INSPECTOR_DETAILS {
                    &mut inspector.details
                } else if *node == INSPECTOR_COMMAND {
                    &mut inspector.command
                } else if *node == INSPECTOR_HISTORY {
                    &mut inspector.history
                } else {
                    &mut inspector.metrics
                };
                line.clone_from(text);
            }
            Self::OwnerStatus(text) => owner.status.clone_from(text),
            Self::OwnerEnabled { node, enabled } => {
                if *node == OWNER_MINE {
                    owner.mine = *enabled;
                } else if *node == OWNER_ALL {
                    owner.all = *enabled;
                }
            }
            Self::OwnerValue { .. } | Self::SamplingValue(_) => {}
            // The action gate reads what the store holds when it next
            // publishes (PX-031-G01): nothing of this view records them.
            Self::ActionDisabled(_) | Self::PrepareDescription(_) => {}
            Self::SamplingStatus(text) => sampling.status.clone_from(text),
            Self::SamplingLabel(label) => sampling.pause_label.clone_from(label),
            Self::SamplingEnabled(enabled) => sampling.refresh_enabled = *enabled,
            Self::FollowValue(checked) => follow.checked = *checked,
            Self::FollowStatus(text) => follow.status.clone_from(text),
            Self::ThreadsStatus(text) => threads.status.clone_from(text),
            Self::TagsStatus { text, generation } => {
                tags.status.clone_from(text);
                tags.generation = *generation;
            }
            Self::ThreadToggle { node, on } => {
                if *node == USER_THREADS_TOGGLE {
                    threads.user = *on;
                } else {
                    threads.kernel = *on;
                }
            }
            Self::Promote(_, row) => **promoted = Some(row.item_id),
            Self::KeepVisible(_, row) => **keep_visible = Some(row.item_id),
            Self::ClearKeepVisible(_) => **keep_visible = None,
            Self::Withdraw(_) => **promoted = None,
            Self::Status(text) => status.clone_from(text),
            Self::FilterStatus(text) => filter_status.clone_from(text),
            Self::FilterValue(_)
            | Self::ChooserLabel { .. }
            | Self::ChooserEnabled { .. }
            | Self::SearchValue { .. } => {}
            Self::SearchStatus(text) => search.status.clone_from(text),
            Self::SearchEnabled { node, enabled } => {
                if *node == SEARCH_PREVIOUS {
                    search.previous = *enabled;
                } else if *node == SEARCH_NEXT {
                    search.next = *enabled;
                } else if *node == PID_GO {
                    search.go = *enabled;
                }
            }
            Self::Columns(layout, ..) => columns.clone_from(layout),
            Self::Summary(change) => {
                let key = (change.node, change.property);
                match &change.value {
                    Some(value) => {
                        summary.insert(key, value.clone());
                    }
                    None => {
                        summary.remove(&key);
                    }
                }
            }
            Self::SortLabel { activates, .. } => {
                if let Some(order) = activates {
                    **sort = Some(*order);
                }
            }
            Self::Delete(ids) => {
                let gone: HashSet<ItemId> = ids.iter().copied().collect();
                rows.retain(|row| !gone.contains(&row.item_id));
            }
            Self::Insert(index, inserted) => {
                let at = (*index as usize).min(rows.len());
                rows.splice(at..at, inserted.iter().cloned());
            }
            Self::Update(updated) => {
                let values: HashMap<ItemId, &Row> =
                    updated.iter().map(|row| (row.item_id, row)).collect();
                for row in rows.iter_mut() {
                    if let Some(update) = values.get(&row.item_id) {
                        row.value = update.value.clone();
                        row.adopt_sample(update);
                        // The tag cell is in the value; the flag says so (PX-020),
                        // for a later re-layout of this row. `adopt_sample` leaves it:
                        // it describes the published value, not the sample.
                        // So is the recording mark (PX-073-G20).
                        row.tagged = update.tagged;
                        row.recorded = update.recorded;
                    }
                }
            }
        }
    }
}

/// Records everything one committed transaction did to the published rows.
///
/// Consecutive insertions are merged in a single pass: a refresh of a large
/// collection can carry thousands of them, and splicing each one separately
/// would cost a full copy of the row list per insertion.
fn record_committed(chunk: &[Planned], published: &mut Published<'_>) {
    let mut index = 0;
    while index < chunk.len() {
        if matches!(chunk[index].effect, Effect::Insert(..)) {
            // Merge only a run whose indices ascend past the rows inserted
            // before them, which is what `insert_run` assumes. A move's
            // reinsertion can be followed by an arrival at a lower index
            // (PX-009); that one opens a new run, applied after the first,
            // exactly as the store applied it.
            let start = index;
            let mut floor = 0u64;
            while let Some(Effect::Insert(at, rows)) =
                chunk.get(index).map(|planned| &planned.effect)
            {
                if index > start && *at < floor {
                    break;
                }
                floor = *at + rows.len() as u64;
                index += 1;
            }
            insert_run(published.rows, &chunk[start..index]);
            continue;
        }
        chunk[index].effect.record(published);
        index += 1;
    }
}

/// Applies a run of insertions whose indices ascend, each already counting the
/// rows inserted before it.
fn insert_run(rows: &mut Vec<Row>, inserts: &[Planned]) {
    let added: usize = inserts
        .iter()
        .map(|planned| match &planned.effect {
            Effect::Insert(_, inserted) => inserted.len(),
            _ => 0,
        })
        .sum();
    let mut remaining = std::mem::take(rows).into_iter();
    let mut merged = Vec::with_capacity(remaining.len() + added);
    for planned in inserts {
        let Effect::Insert(index, inserted) = &planned.effect else {
            continue;
        };
        while merged.len() < *index as usize {
            match remaining.next() {
                Some(row) => merged.push(row),
                None => break,
            }
        }
        merged.extend(inserted.iter().cloned());
    }
    merged.extend(remaining);
    *rows = merged;
}

/// The bounded operations that turn `published` into `target`.
///
/// Deletions are emitted first, so an insertion index is the row's final index.
/// A retained row is re-sent only when its displayed value changed; a retained
/// row that moved backwards relative to its neighbours is deleted and reinserted
/// rather than left in an inconsistent position. The shape of this algorithm
/// follows the collection diff already proven in `examples/process-monitor`.
///
/// Every operation carries at most `batch` items and at most `max_bytes` of
/// encoded transaction payload. The byte bound is applied here, not only when
/// the plan is chunked into transactions, because a transaction must hold at
/// least one operation: an operation that alone exceeded the frame bound could
/// not be rescued by any later split.
fn diff(published: &[Row], target: &[Row], batch: usize, max_bytes: usize) -> Vec<Planned> {
    let target_positions: HashMap<ItemId, usize> = target
        .iter()
        .enumerate()
        .map(|(index, row)| (row.item_id, index))
        .collect();

    let mut deleted: Vec<ItemId> = Vec::new();
    let mut retained: HashSet<ItemId> = HashSet::new();
    let mut highest_kept: Option<usize> = None;
    for row in published {
        match target_positions.get(&row.item_id) {
            None => deleted.push(row.item_id),
            Some(&position) => {
                if highest_kept.is_some_and(|kept| position < kept) {
                    deleted.push(row.item_id);
                } else {
                    highest_kept = Some(position);
                    retained.insert(row.item_id);
                }
            }
        }
    }

    // What one operation may spend on items once its own framing and header are
    // paid for.
    let budget = max_bytes
        .saturating_sub(OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES)
        .max(1);

    let mut plan = Vec::new();
    // Every deleted row costs the same fixed number of bytes, so the byte bound
    // is a second cap on the chunk length rather than a running total.
    let deleted_batch = batch.min(budget / ITEM_ID_BYTES).max(1);
    for chunk in deleted.chunks(deleted_batch) {
        plan.push(Planned::new(Effect::Delete(chunk.to_vec())));
    }

    let mut run_start: u64 = 0;
    let mut run: Vec<Row> = Vec::new();
    let mut run_bytes: usize = 0;
    for (index, row) in target.iter().enumerate() {
        if retained.contains(&row.item_id) {
            flush_insert(&mut plan, run_start, &mut run, &mut run_bytes);
            continue;
        }
        let cost = row_wire_bytes(row);
        if !run.is_empty() && (run.len() == batch || run_bytes + cost > budget) {
            flush_insert(&mut plan, run_start, &mut run, &mut run_bytes);
        }
        if run.is_empty() {
            run_start = index as u64;
        }
        run.push(row.clone());
        run_bytes += cost;
    }
    flush_insert(&mut plan, run_start, &mut run, &mut run_bytes);

    let previous: HashMap<ItemId, &Value> = published
        .iter()
        .map(|row| (row.item_id, &row.value))
        .collect();
    let changed: Vec<Row> = target
        .iter()
        .filter(|row| retained.contains(&row.item_id))
        .filter(|row| {
            previous
                .get(&row.item_id)
                .is_some_and(|old| **old != row.value)
        })
        .cloned()
        .collect();
    let mut updates: Vec<Row> = Vec::new();
    let mut update_bytes: usize = 0;
    for row in changed {
        let cost = row_wire_bytes(&row);
        if !updates.is_empty() && (updates.len() == batch || update_bytes + cost > budget) {
            plan.push(Planned::new(Effect::Update(std::mem::take(&mut updates))));
            update_bytes = 0;
        }
        updates.push(row);
        update_bytes += cost;
    }
    if !updates.is_empty() {
        plan.push(Planned::new(Effect::Update(updates)));
    }
    plan
}

/// The tree's headings for `layout` (PX-018): the table's, in the same order
/// — the first is the outline column — and the parent column last.
pub fn tree_headings(layout: &ColumnLayout) -> Vec<Value> {
    let mut headings = column_headings(layout);
    headings.push(Value::String(tree::PARENT_HEADING.into()));
    headings
}

/// The table's `column_units` for `layout` (PX-094): each chosen column's
/// catalogued unit in the layout's order, then the tag column's `none`.
pub fn column_units(layout: &ColumnLayout) -> Vec<ColumnUnit> {
    layout
        .fields()
        .iter()
        .map(|field| field.column_unit())
        .chain(std::iter::once(TAG_COLUMN_UNIT))
        .collect()
}

/// The table's `column_sensitivities` for `layout` (PX-094): each chosen
/// column's catalogued sensitivity in the layout's order, then the tag
/// column's.
pub fn column_sensitivities(layout: &ColumnLayout) -> Vec<ColumnSensitivity> {
    layout
        .fields()
        .iter()
        .map(|field| field.column_sensitivity())
        .chain(std::iter::once(TAG_COLUMN_SENSITIVITY))
        .collect()
}

/// The tree's `column_units`: the table's, then the parent column's `none`.
pub fn tree_column_units(layout: &ColumnLayout) -> Vec<ColumnUnit> {
    let mut units = column_units(layout);
    units.push(PARENT_COLUMN_UNIT);
    units
}

/// The tree's `column_sensitivities`: the table's, then the parent column's.
pub fn tree_column_sensitivities(layout: &ColumnLayout) -> Vec<ColumnSensitivity> {
    let mut sensitivities = column_sensitivities(layout);
    sensitivities.push(PARENT_COLUMN_SENSITIVITY);
    sensitivities
}

/// The tag column (PX-020) holds only this app's own marker, `tagged` or
/// nothing: text, and public.
const TAG_COLUMN_UNIT: ColumnUnit = ColumnUnit::None;
const TAG_COLUMN_SENSITIVITY: ColumnSensitivity = ColumnSensitivity::Public;
/// The tree's parent column (PX-018) states a parent PID or why a row is a
/// root: process metadata any procfs reader sees, so text and public.
const PARENT_COLUMN_UNIT: ColumnUnit = ColumnUnit::None;
const PARENT_COLUMN_SENSITIVITY: ColumnSensitivity = ColumnSensitivity::Public;

/// `column_units` as its wire value.
pub fn column_units_value(units: &[ColumnUnit]) -> Value {
    Value::List(units.iter().copied().map(Value::from).collect())
}

/// `column_sensitivities` as its wire value.
pub fn column_sensitivities_value(sensitivities: &[ColumnSensitivity]) -> Value {
    Value::List(
        sensitivities
            .iter()
            .map(|sensitivity| Value::EnumToken(EnumToken::from(*sensitivity)))
            .collect(),
    )
}

/// The table's `columns`, `column_units` and `column_sensitivities` for
/// `layout`, set together by one `BATCH_PROPERTY_SET` (PX-094). With `marks`
/// the recording mark's column is among them (PX-073-G20).
pub fn table_column_properties(layout: &ColumnLayout, marks: bool) -> Vec<(PropertyRef, Value)> {
    column_properties(
        layout,
        marks,
        column_headings(layout),
        column_units(layout),
        column_sensitivities(layout),
    )
}

/// The tree's three column lists for `layout`, set together (PX-094).
pub fn tree_column_properties(layout: &ColumnLayout, marks: bool) -> Vec<(PropertyRef, Value)> {
    column_properties(
        layout,
        marks,
        tree_headings(layout),
        tree_column_units(layout),
        tree_column_sensitivities(layout),
    )
}

/// The three lists as properties, each with the recording mark's entry where
/// the rows have one: unnamed, this app's own text, and public.
fn column_properties(
    layout: &ColumnLayout,
    marks: bool,
    mut headings: Vec<Value>,
    mut units: Vec<ColumnUnit>,
    mut sensitivities: Vec<ColumnSensitivity>,
) -> Vec<(PropertyRef, Value)> {
    if marks {
        let at = crate::projection::mark_position(layout);
        headings.insert(at, Value::from(""));
        units.insert(at, ColumnUnit::None);
        sensitivities.insert(at, ColumnSensitivity::Public);
    }
    vec![
        (COLUMNS, Value::List(headings)),
        (COLUMN_UNITS, column_units_value(&units)),
        (
            COLUMN_SENSITIVITIES,
            column_sensitivities_value(&sensitivities),
        ),
    ]
}

/// `properties` with `headings` in place of the shell's, if there are any.
fn worded(
    mut properties: Vec<(PropertyRef, Value)>,
    headings: &Option<Vec<Value>>,
) -> Vec<(PropertyRef, Value)> {
    if let Some(headings) = headings {
        for (property, value) in &mut properties {
            if *property == COLUMNS {
                *value = Value::List(headings.clone());
            }
        }
    }
    properties
}

/// An upper bound on a `BATCH_PROPERTY_SET` body's entries: each entry's
/// framing and `PropertyRef` (as a record property's), and its value.
fn column_properties_bytes(properties: &[(PropertyRef, Value)]) -> usize {
    properties
        .iter()
        .map(|(_, value)| RECORD_PROPERTY_BYTES + value_wire_bytes(value))
        .sum()
}

/// Rows inserted into `mode`'s model from `start`, in operations of at most
/// `batch` items and `max_bytes` (PX-018).
fn push_inserts(
    plan: &mut Vec<Planned>,
    mode: ViewMode,
    start: usize,
    rows: &[Row],
    batch: usize,
    max_bytes: usize,
) {
    let budget = max_bytes
        .saturating_sub(OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES)
        .max(1);
    let mut at = start;
    let mut run: Vec<Row> = Vec::new();
    let mut run_bytes = 0usize;
    let flush = |plan: &mut Vec<Planned>, at: &mut usize, run: &mut Vec<Row>| {
        if run.is_empty() {
            return;
        }
        let rows = std::mem::take(run);
        let count = rows.len();
        plan.push(Planned::new(match mode {
            ViewMode::Table => Effect::Insert(*at as u64, rows),
            ViewMode::Tree => Effect::TreeInsert(*at as u64, rows),
        }));
        *at += count;
    };
    for row in rows {
        let cost = row_wire_bytes(row);
        if !run.is_empty() && (run.len() == batch || run_bytes + cost > budget) {
            flush(plan, &mut at, &mut run);
            run_bytes = 0;
        }
        run.push(row.clone());
        run_bytes += cost;
    }
    flush(plan, &mut at, &mut run);
}

/// In-place replacements of the tree rows at `indices` (ascending) by
/// `target`'s, one operation per consecutive run of at most `batch` items
/// and `max_bytes` (PX-018).
fn push_tree_updates(
    plan: &mut Vec<Planned>,
    indices: impl IntoIterator<Item = usize>,
    target: &[Row],
    batch: usize,
    max_bytes: usize,
) {
    let budget = max_bytes
        .saturating_sub(OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES)
        .max(1);
    let mut run_start = 0usize;
    let mut run: Vec<Row> = Vec::new();
    let mut run_bytes = 0usize;
    for index in indices {
        let row = &target[index];
        let cost = row_wire_bytes(row);
        let contiguous = run_start + run.len() == index;
        if !run.is_empty() && (!contiguous || run.len() == batch || run_bytes + cost > budget) {
            plan.push(Planned::new(Effect::TreeUpdate(
                run_start as u64,
                std::mem::take(&mut run),
            )));
            run_bytes = 0;
        }
        if run.is_empty() {
            run_start = index;
        }
        run.push(row.clone());
        run_bytes += cost;
    }
    if !run.is_empty() {
        plan.push(Planned::new(Effect::TreeUpdate(run_start as u64, run)));
    }
}

/// The operations that turn the published preorder `published` into `target`
/// on the tree's model (PX-018), as one unit [`commit`] never splits.
///
/// A hierarchical model is edited by index, never by item identity: a sparse
/// replica cannot shift the indices it caches for an identity delete of an
/// item it does not cache (PX-018-G01). And the store judges the shape once,
/// after a transaction's last operation on the model, so an edit and the
/// ancestors' `descendant_count` updates it implies must commit together: a
/// tree edit is therefore one joined unit, which the row ceiling sizes to fit
/// one transaction (a full replacement is no larger than a catch-up snapshot).
///
/// The rows `published` and `target` share as a leading run and a trailing
/// run stay in place, updated where their cells or place changed; the middle
/// between them is deleted as one range and reinserted from `target`, under
/// the same item IDs where the rows are the same processes. Every row keeps
/// its item identity, so a client's selection and collapsed set, both
/// anchored to item IDs, survive the transaction (PX-018-G01). When even that
/// does not fit `max_ops` and `max_bytes`, the whole preorder is replaced.
///
/// lc-debt: a reorder in the middle of a large tree resends every row between
/// the first and the last that moved; an upgrade path is a subtree-move planner
/// that deletes and reinserts only the moved subtrees, in index ranges.
fn plan_tree(
    published: &[Row],
    target: &[Row],
    batch: usize,
    max_ops: usize,
    max_bytes: usize,
) -> Vec<Planned> {
    let prefix = published
        .iter()
        .zip(target)
        .take_while(|(old, new)| old.item_id == new.item_id)
        .count();
    let suffix = published[prefix..]
        .iter()
        .rev()
        .zip(target[prefix..].iter().rev())
        .take_while(|(old, new)| old.item_id == new.item_id)
        .count();
    let old_middle = published.len() - prefix - suffix;
    let new_middle = target.len() - prefix - suffix;
    let changed = |old: &Row, new: &Row| old.value != new.value || old.tree != new.tree;
    let mut plan = Vec::new();
    if old_middle > 0 {
        plan.push(Planned::new(Effect::DeleteRange {
            model: TREE_MODEL,
            index: prefix as u64,
            count: old_middle as u64,
        }));
    }
    push_inserts(
        &mut plan,
        ViewMode::Tree,
        prefix,
        &target[prefix..prefix + new_middle],
        batch,
        max_bytes,
    );
    let kept_before = (0..prefix).filter(|&index| changed(&published[index], &target[index]));
    let kept_after = (0..suffix)
        .map(|offset| {
            (
                published.len() - suffix + offset,
                target.len() - suffix + offset,
            )
        })
        .filter(|&(old, new)| changed(&published[old], &target[new]))
        .map(|(_, new)| new);
    push_tree_updates(
        &mut plan,
        kept_before.chain(kept_after),
        target,
        batch,
        max_bytes,
    );
    let ops: usize = plan.iter().map(Planned::operations).sum();
    let bytes: usize = plan.iter().map(|planned| planned.bytes).sum();
    if ops > max_ops || bytes > max_bytes {
        plan.clear();
        if !published.is_empty() {
            plan.push(Planned::new(Effect::DeleteRange {
                model: TREE_MODEL,
                index: 0,
                count: published.len() as u64,
            }));
        }
        push_inserts(&mut plan, ViewMode::Tree, 0, target, batch, max_bytes);
    }
    if let Some(last) = plan.len().checked_sub(1) {
        for planned in &mut plan[..last] {
            planned.joins_next = true;
        }
    }
    plan
}

fn flush_insert(plan: &mut Vec<Planned>, start: u64, rows: &mut Vec<Row>, bytes: &mut usize) {
    *bytes = 0;
    if rows.is_empty() {
        return;
    }
    plan.push(Planned::new(Effect::Insert(start, std::mem::take(rows))));
}

/// Gives every published row the order values `target` holds for it: those of
/// the latest sample, or the ones a retained row was last published with.
///
/// Order values are server-side only and are not compared when a refresh
/// decides what to send, so a value that changed without changing its cell —
/// bytes inside one displayed unit — would otherwise never reach the view, and
/// a later click would sort by it (PX-009).
///
/// The catalogued cells of hidden columns are server-side in the same way: a
/// hidden cell that changed leaves the published value as it was, so it is
/// brought up to `target` here too, and showing the column again publishes the
/// latest sample rather than the one the column was hidden under (PX-068).
///
/// The display name and command text the filter and search match against are
/// server-side too (PX-010, PX-011): a command-only change alters no cell and
/// publishes nothing, and a rename's `MODEL_UPDATE` carries only cells. They
/// are brought up to `target` here, so search counts, steps, selects and
/// resolves PIDs against the same, current metadata as the collection it
/// counts over.
fn refresh_sort_values(rows: &mut [Row], target: &[Row]) {
    let current: HashMap<ItemId, &Row> = target.iter().map(|row| (row.item_id, row)).collect();
    for row in rows.iter_mut() {
        if let Some(latest) = current.get(&row.item_id) {
            row.adopt_sample(latest);
        }
    }
}

/// A move plan, and the rows a client holds once all of it committed.
struct Moves {
    plan: Vec<Planned>,
    /// `published`, with every moved row in its new place and carrying the
    /// value `target` gives it.
    rows: Vec<Row>,
}

/// The moves that put the rows `published` and `target` share into `target`'s
/// order, every row keeping its item ID (§6.2, §8; PX-009).
///
/// The standard model operations have no move (§13: insert, delete, update and
/// reset a range), and §8 offers insert and delete *by item identity*. A row
/// therefore changes place by being deleted and reinserted under its own item
/// ID; no new row ever stands in for it. Three properties make that a move
/// rather than a replacement:
///
/// * Only the rows that must move do. The rows left in place are a longest
///   increasing subsequence of the published rows' ranks in `target`, so a
///   process that climbed the CPU ranking moves alone, not with every row it
///   passed.
/// * No revision a client can hold is missing a moved row. A row's deletion and
///   its reinsertion are one unit that [`commit`] never splits
///   ([`Planned::joins_next`]), and each unit is sized to fit one transaction by
///   itself, by operations (`max_ops`), items per operation (`batch`) and bytes
///   (`max_bytes`). A client applies a transaction whole, so a selection it
///   anchors to item IDs is restored onto the same item after each one.
/// * Units are planned in `target` order, and each moved row is reinserted
///   right after the row that precedes it in `target`, which is already in its
///   final relative place. A reorder too large for one transaction therefore
///   passes through revisions that hold every row, with the rows placed so far
///   already in their final order.
///
/// A store whose transactions hold a single operation cannot carry a move at
/// all; there each operation travels alone, as every other plan's does.
///
/// Rows only in `published` — about to be deleted — stay where they are, and rows
/// only in `target` — about to be inserted — are not this function's. A moved row
/// is reinserted with `target`'s value, so a row that moved and changed is sent
/// once.
fn plan_moves(
    published: &[Row],
    target: &[Row],
    batch: usize,
    max_ops: usize,
    max_bytes: usize,
) -> Moves {
    let in_published: HashSet<ItemId> = published.iter().map(|row| row.item_id).collect();
    // The shared rows, in their target order; a row's rank is its place there.
    let order: Vec<&Row> = target
        .iter()
        .filter(|row| in_published.contains(&row.item_id))
        .collect();
    let rank: HashMap<ItemId, usize> = order
        .iter()
        .enumerate()
        .map(|(index, row)| (row.item_id, index))
        .collect();
    let ranks: Vec<usize> = published
        .iter()
        .filter_map(|row| rank.get(&row.item_id).copied())
        .collect();
    let kept = longest_increasing(&ranks, order.len());
    let mut rows = published.to_vec();
    let mut plan = Vec::new();
    if kept.iter().all(|&kept| kept) {
        return Moves { plan, rows };
    }

    let joined = max_ops >= 2;
    let operation = OPERATION_FRAMING_BYTES + OPERATION_HEADER_BYTES;
    // What one operation may spend on items once its framing and header are
    // paid for, exactly as `diff` charges it.
    let budget = max_bytes.saturating_sub(operation).max(1);
    let deleted_batch = batch.min(budget / ITEM_ID_BYTES).max(1);
    let mut unit = MoveUnit::default();
    for (index, row) in order.iter().enumerate() {
        if kept[index] {
            continue;
        }
        let cost = row_wire_bytes(row);
        // A row continues the last run when the row before it in `target` is
        // that run's last row, and the run has room for it.
        let mut extends = index > 0
            && unit.runs.last().is_some_and(|run| {
                run.last_rank == index - 1 && run.rows.len() < batch && run.bytes + cost <= budget
            });
        let runs = unit.runs.len() + usize::from(!extends);
        let moved = unit.moved + 1;
        let deletions = moved.div_ceil(deleted_batch);
        let ops = deletions + runs;
        let bytes = deletions * operation
            + moved * ITEM_ID_BYTES
            + runs * operation
            + unit.row_bytes
            + cost;
        if unit.moved > 0 && joined && (ops > max_ops || bytes > max_bytes) {
            // This row would not fit the unit's transaction: the unit is
            // complete, and the row opens the next one.
            flush_moves(
                std::mem::take(&mut unit),
                &mut rows,
                &mut plan,
                deleted_batch,
                joined,
            );
            extends = false;
        }
        if extends {
            let run = unit.runs.last_mut().expect("a run continues");
            run.rows.push((*row).clone());
            run.bytes += cost;
            run.last_rank = index;
        } else {
            unit.runs.push(MoveRun {
                anchor: index.checked_sub(1).map(|previous| order[previous].item_id),
                rows: vec![(*row).clone()],
                bytes: cost,
                last_rank: index,
            });
        }
        unit.moved += 1;
        unit.row_bytes += cost;
    }
    if unit.moved > 0 {
        flush_moves(unit, &mut rows, &mut plan, deleted_batch, joined);
    }
    Moves { plan, rows }
}

/// The rows of one transaction-sized group of moves.
#[derive(Default)]
struct MoveUnit {
    runs: Vec<MoveRun>,
    moved: usize,
    row_bytes: usize,
}

/// Rows consecutive in the target order, reinserted by one `MODEL_INSERT`
/// right after `anchor`: the row before the first of them in the target order,
/// or the front of the collection when there is none.
struct MoveRun {
    anchor: Option<ItemId>,
    rows: Vec<Row>,
    bytes: usize,
    last_rank: usize,
}

/// Plans one unit of moves — its deletions, then its reinsertions in ascending
/// order, each at its final index — and applies it to `rows`.
fn flush_moves(
    unit: MoveUnit,
    rows: &mut Vec<Row>,
    plan: &mut Vec<Planned>,
    deleted_batch: usize,
    joined: bool,
) {
    let first = plan.len();
    let ids: Vec<ItemId> = unit
        .runs
        .iter()
        .flat_map(|run| run.rows.iter().map(|row| row.item_id))
        .collect();
    for chunk in ids.chunks(deleted_batch) {
        plan.push(Planned::in_move(Effect::Delete(chunk.to_vec())));
    }
    let moving: HashSet<ItemId> = ids.into_iter().collect();
    let mut runs: HashMap<Option<ItemId>, Vec<Row>> = unit
        .runs
        .into_iter()
        .map(|run| (run.anchor, run.rows))
        .collect();
    let mut placed: Vec<Row> = Vec::with_capacity(rows.len());
    let mut inserts: Vec<(u64, Vec<Row>)> = Vec::new();
    place_runs(None, &mut runs, &mut placed, &mut inserts);
    for row in std::mem::take(rows) {
        if moving.contains(&row.item_id) {
            continue;
        }
        let id = row.item_id;
        placed.push(row);
        place_runs(Some(id), &mut runs, &mut placed, &mut inserts);
    }
    debug_assert!(runs.is_empty(), "every run's anchor is placed");
    *rows = placed;
    for (index, inserted) in inserts {
        plan.push(Planned::in_move(Effect::Insert(index, inserted)));
    }
    if joined {
        let last = plan.len() - 1;
        for planned in &mut plan[first..last] {
            planned.joins_next = true;
        }
    }
}

/// Places the run anchored after `anchor`, then any run anchored after that
/// run's last row, recording where each one starts.
fn place_runs(
    anchor: Option<ItemId>,
    runs: &mut HashMap<Option<ItemId>, Vec<Row>>,
    placed: &mut Vec<Row>,
    inserts: &mut Vec<(u64, Vec<Row>)>,
) {
    let mut anchor = anchor;
    while let Some(run) = runs.remove(&anchor) {
        anchor = run.last().map(|row| row.item_id);
        inserts.push((placed.len() as u64, run.clone()));
        placed.extend(run);
    }
}

/// Which of `0..len` lie on one longest strictly increasing subsequence of
/// `sequence`, a permutation of them: patience sorting, O(n log n), and the
/// same answer for the same input every time.
fn longest_increasing(sequence: &[usize], len: usize) -> Vec<bool> {
    // `tails[k]` is the position of the smallest last value of any increasing
    // subsequence of length `k + 1` found so far.
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; sequence.len()];
    for (position, &value) in sequence.iter().enumerate() {
        let length = tails.partition_point(|&tail| sequence[tail] < value);
        if length > 0 {
            previous[position] = Some(tails[length - 1]);
        }
        if length == tails.len() {
            tails.push(position);
        } else {
            tails[length] = position;
        }
    }
    let mut kept = vec![false; len];
    let mut cursor = tails.last().copied();
    while let Some(position) = cursor {
        kept[sequence[position]] = true;
        cursor = previous[position];
    }
    kept
}

/// A view shared between the poll loop that refreshes it and the sort buttons'
/// handlers that reorder it (PX-009). Each holds the lock only while it
/// publishes, never while the source is sampled, so a click is applied while a
/// slow scan is still running.
pub type SharedView = Arc<Mutex<ProcessView>>;

/// Locks a shared view. A panic while publishing leaves the view recording what
/// committed, as every publish records each transaction as it commits, so a
/// poisoned lock is taken over rather than ending the session.
pub fn lock_view(view: &Mutex<ProcessView>) -> std::sync::MutexGuard<'_, ProcessView> {
    view.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The longest the refresh loop waits before re-checking a watched action
/// request's deadline (PX-031): its timer runs on a clock that stops while
/// the host sleeps, the deadline on one that does not.
pub const OBSERVATION_RECHECK: Duration = Duration::from_secs(1);

/// Completes when the refresh loop should observe a watched action request
/// (PX-031): at its deadline, and at least every [`OBSERVATION_RECHECK`]
/// before it; never while nothing is watched.
async fn observation_timer(due: Option<Duration>) {
    match due {
        Some(due) => tokio::time::sleep(due.min(OBSERVATION_RECHECK)).await,
        None => std::future::pending().await,
    }
}

/// The loop's one ticker: its first tick one `interval` from now, never at
/// once, so a new interval neither fires a burst nor keeps the old phase.
fn ticker_every(interval: Duration) -> tokio::time::Interval {
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    // A slow scan must not make the next ticks fire back to back.
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker
}

/// Polls `source` until `shutdown` is cancelled, publishing each difference.
///
/// A failed sample never ends the loop and never empties the table: the error is
/// published over the last-known rows and the next successful scan converges.
///
/// The view is locked only to publish, after the sample is taken, and is
/// published in the order it holds at that moment (PX-009): a sort request
/// applied while a scan was running is never overwritten by that scan's
/// result, which is published in the newer order.
///
/// Since PX-015 the loop follows the view's sampling controls
/// ([`crate::sampling`]). It owns the only sampling timer: one ticker,
/// replaced — never joined by a second — when the interval changes or the
/// view resumes, and not polled at all while the view is paused, when no
/// sample is taken. Besides it, only the deadline of a watched action
/// request (PX-031) wakes the loop, to settle that request's observed
/// outcome on time, paused or not; it takes no sample. The start of a watch
/// wakes it through a notify of its own to arm that timer, also while a scan
/// is in flight; nothing arms it while nothing is watched. The dashboard's own
/// deadlines ([`ProcessView::dashboard_stale_due`]) have a timer like it, and
/// every command that makes one wakes the loop through the same notify. A
/// Refresh now press, a Resume view or a change of "Show user threads"
/// (PX-019) wakes it through the view's one
/// [`tokio::sync::Notify`] for one sample through this same path. A sample is
/// published only if the view's epoch is still the one it was taken under.
/// The ticker and the wake belong to this future, so cancelling `shutdown`
/// ends them with it; nothing is left running.
pub async fn poll<S>(
    view: SharedView,
    mut source: S,
    session: Arc<Session>,
    interval: Duration,
    shutdown: CancellationToken,
) where
    S: ProcessSource + Send + 'static,
{
    let (wake, watch_started) = {
        let mut held = lock_view(&view);
        if let Err(error) = held.adopt_interval(&session, interval) {
            eprintln!("srtop: interval not published: {error}");
        }
        (
            held.sampling.wake_handle(),
            Arc::clone(&held.observation_wake),
        )
    };
    let mut interval = lock_view(&view).sampling.interval();
    let mut ticker = ticker_every(interval);
    let mut paused = false;
    loop {
        // The first snapshot is already published, so the first periodic
        // sample is one interval from now. `biased`, so a ready shutdown always
        // wins; which of the wake and the tick is taken when both are ready
        // decides nothing, because the request read below does: a tick of a
        // ticker the request retires is ignored either way (PR #95 review, F2).
        // A watched action request's deadline (PX-031) is the one other
        // timer: it samples nothing, and also fires while paused. The
        // deadline is on the gate's suspend-aware clock and this timer's is
        // not, so it re-checks at least every OBSERVATION_RECHECK: after the
        // host sleeps past a deadline, it settles within that much of waking
        // (verification round 1, W3).
        let deadline = observation_timer(lock_view(&view).action_observation_due());
        // The dashboard's stale deadline (PX-073-G01): its own timer, which
        // samples nothing and marks the series that had no successful read
        // for three intervals.
        let stale = observation_timer(lock_view(&view).dashboard_stale_due());
        let mut ticked = tokio::select! {
            biased;
            _ = shutdown.cancelled() => return,
            _ = wake.notified() => false,
            _ = ticker.tick(), if !paused => true,
            () = deadline => {
                lock_view(&view).observe_actions(&session);
                continue;
            }
            () = stale => {
                lock_view(&view).dashboard_timer_fired(&session);
                continue;
            }
            // A watch started: re-read its deadline.
            () = watch_started.notified() => continue,
        };
        // The request's epoch and the thread setting are read together, so a
        // sample is always taken under the setting of the epoch it is
        // applied under (PX-019).
        let (request, threads) = {
            let mut held = lock_view(&view);
            (held.sampling.take_request(), held.threads_requested())
        };
        paused = request.paused;
        if request.retime || request.interval != interval {
            interval = request.interval;
            ticker = ticker_every(interval);
            // That tick belonged to the ticker just retired. Only an explicit
            // request (Resume view) samples now; a new interval waits one new
            // interval, however long the scan before it ran.
            ticked = false;
        }
        if paused || !(ticked || request.sample_now) {
            continue;
        }
        if request.sample_now && !request.retime {
            // The next periodic sample is one interval after this one.
            ticker = ticker_every(interval);
        }
        // User threads are read only while they are shown (PX-019).
        // Reading a host's process filesystem blocks; keep it off the runtime.
        let mut scan = tokio::task::spawn_blocking(move || {
            source.collect_threads(threads);
            let snapshot = source.snapshot();
            (source, snapshot)
        });
        // A watched request's deadline stays armed while the scan runs
        // (PX-031, Codex review round 1): a slow or stalled scan, or a pause
        // while it runs, cannot hold a watch past its deadline. The scan's
        // own result is applied afterwards like any other; a watch already
        // settled ignores it. The view is locked only to read the due time
        // and to observe, never while the scan runs. A watch started during
        // the scan re-arms the timer (verification round 3, F1), so the due
        // time is re-read whenever one starts, not only once per scan.
        let sampled = loop {
            let deadline = observation_timer(lock_view(&view).action_observation_due());
            // A stalled scan is exactly when a series goes stale.
            let stale = observation_timer(lock_view(&view).dashboard_stale_due());
            tokio::select! {
                biased;
                sampled = &mut scan => break sampled,
                () = deadline => lock_view(&view).observe_actions(&session),
                () = stale => lock_view(&view).dashboard_timer_fired(&session),
                () = watch_started.notified() => {}
            }
        };
        let (returned, snapshot) = match sampled {
            Ok(sampled) => sampled,
            Err(error) => {
                eprintln!("srtop: process sampling stopped: {error}");
                return;
            }
        };
        source = returned;
        let status = source.status_text().to_string();
        let published = lock_view(&view).apply_sampled(&session, request.epoch, &status, &snapshot);
        if let Err(error) = published {
            // The store is unchanged by a failed transaction and the view still
            // holds what the client holds, so the next tick simply tries again.
            eprintln!("srtop: refresh not published: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{
        CappedRecords, Completeness, CreationToken, DisplayName, EnumerationIssue,
        FakeProcessSource, IssueScope, LoadAverages, MemoryFigures, MissingReason, Observed,
        ProcessKey, ProcessRecord, ScriptedFakeSource, SkippedRecords, SwapFigures, SystemCpu,
        SystemCpuInterval, SystemSample, FAKE_STATUS_TEXT, MAX_DISPLAY_NAME_CHARS,
    };
    use crate::MAX_SOURCE_STATUS_BYTES;
    use std::collections::BTreeSet;

    /// Retention that keeps every row a scan did not confirm.
    fn everything() -> Retention {
        Retention::Unenumerable
    }

    /// Retention that keeps exactly the rows of `rows`, matched by their PIDs.
    fn only(rows: &[Row]) -> Retention {
        Retention::Skipped(
            rows.iter()
                .filter_map(|row| match row.key.pid {
                    Observed::Known(pid) => Some(pid),
                    Observed::Missing(_) => None,
                })
                .collect::<BTreeSet<u32>>(),
        )
    }

    fn rows_of(view: &ProcessView) -> Vec<(u64, Value)> {
        view.rows
            .iter()
            .map(|row| (row.item_id.get(), row.value.clone()))
            .collect()
    }

    fn keyed(rows: &[Row]) -> Vec<ProcessKey> {
        rows.iter().map(|row| row.key.clone()).collect()
    }

    #[test]
    fn an_unconfirmed_row_keeps_the_place_it_already_holds() {
        let mut ids = SessionItemIds::default();
        let mut source = ScriptedFakeSource::default();
        let first = ids
            .project(&source.snapshot(), &ColumnLayout::default())
            .unwrap();
        assert_eq!(first.len(), 3);
        // The middle row is not confirmed by this scan.
        let confirmed = vec![first[0].clone(), first[2].clone()];
        let merged = retain_unconfirmed(&first, confirmed, &everything());
        assert_eq!(keyed(&merged), keyed(&first), "order must not churn");
        // A scan that named the record it skipped keeps exactly that row.
        let confirmed = vec![first[0].clone(), first[2].clone()];
        let scoped = retain_unconfirmed(&first, confirmed.clone(), &only(&first[1..2]));
        assert_eq!(keyed(&scoped), keyed(&first));
        // The same scan, having accounted for that absence, deletes it instead.
        let believed = retain_unconfirmed(&first, confirmed.clone(), &only(&[]));
        assert_eq!(keyed(&believed), keyed(&confirmed));
    }

    /// A display name of the longest kind this app can publish: every character
    /// four UTF-8 bytes, none of them one the sanitizer replaces or trims.
    fn widest_display_name() -> DisplayName {
        let name = DisplayName::from("\u{20000}".repeat(MAX_DISPLAY_NAME_CHARS).as_str());
        assert_eq!(
            name.as_str().chars().count(),
            MAX_DISPLAY_NAME_CHARS,
            "the sanitizer must keep this name whole"
        );
        assert_eq!(
            name.as_str().len(),
            MAX_DISPLAY_NAME_CHARS * 4,
            "every character must cost four encoded bytes"
        );
        name
    }

    /// The longest text a metric cell can carry. Asserted against the metric
    /// module's own reserved bound, so a later metric that publishes something
    /// wider cannot quietly leave this fixture — and the frame ceiling it proves
    /// — measuring a row narrower than the real one.
    fn widest_metric_cell() -> String {
        let cell = crate::metric::missing_text(MissingReason::Unavailable).to_string();
        assert_eq!(cell.len(), crate::metric::MAX_CELL_BYTES);
        cell
    }

    /// `rows` rows carrying the widest name this app can publish, with item IDs
    /// no fixture in this module has already published.
    fn widest_rows(rows: u64) -> Vec<Row> {
        let name = widest_display_name();
        let template = crate::source::FakeProcessSource.snapshot().records[0]
            .key
            .clone();
        (0..rows)
            .map(|index| {
                let key = ProcessKey {
                    pid: Observed::Known(index as u32 + 1),
                    creation: crate::source::CreationToken::Opaque(format!("widest-{index}")),
                    thread: None,
                    ..template.clone()
                };
                // The cells are the widest missing words, so the order values
                // are missing in both metric columns (PX-009).
                let record = ProcessRecord {
                    state: crate::source::STATE_NOT_COLLECTED,
                    kind: crate::source::KIND_NOT_COLLECTED,
                    lineage: crate::source::Lineage::NOT_COLLECTED,
                    owner: crate::source::OWNER_NOT_COLLECTED,
                    key: key.clone(),
                    display_name: name.clone(),
                    resident: Observed::Missing(MissingReason::Unavailable),
                    cpu: crate::source::CpuUsage::Missing(MissingReason::Unavailable),
                };
                Row {
                    owner: crate::source::OWNER_NOT_COLLECTED,
                    lineage: crate::source::Lineage::NOT_COLLECTED,
                    kind: crate::source::KIND_NOT_COLLECTED,
                    tree: None,
                    sort: crate::sort::SortValues::of_record(&key, &record),
                    display_name: name.clone(),
                    item_id: ItemId::new(1_000 + index),
                    cells: crate::catalogue::PROCESS_LIST
                        .iter()
                        .map(|field| field.cell(&key, &record))
                        .collect(),
                    key,
                    value: Value::List(vec![
                        Value::UnsignedInt(index + 1),
                        Value::String(name.as_str().to_string()),
                        // The widest metric cell this app can publish, so the
                        // ceiling this fixture proves covers every real row
                        // (PX-005), in both metric columns (PX-006).
                        Value::String(widest_metric_cell()),
                        Value::String(widest_metric_cell()),
                        // Tagged, the wider tag cell (PX-020).
                        Value::String(crate::tags::TAGGED_CELL.into()),
                    ]),
                    tagged: true,
                    recorded: None,
                }
            })
            .collect()
    }

    /// The bytes a transaction carrying `plan` really occupies, measured by the
    /// protocol's own encoder exactly as `SruiCodec` measures a frame (§26).
    fn encoded_frame_bytes(plan: &[Planned]) -> usize {
        let transaction = srui_protocol::Transaction {
            // The widest revisions and priority any transaction could carry, so
            // the measurement never flatters the envelope allowance.
            base_revision: u64::MAX,
            new_revision: u64::MAX,
            priority: u32::MAX,
            operations: plan.iter().map(|planned| planned.op.to_wire()).collect(),
        };
        srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(transaction)),
        })
    }

    /// The planned size of an operation is a bound the encoder cannot exceed,
    /// not an average: every string is charged its encoded UTF-8 length, so the
    /// widest name this app publishes is counted at four bytes a character.
    #[test]
    fn a_planned_operation_is_never_smaller_than_what_the_encoder_emits() {
        let rows = widest_rows(64);
        let plan = vec![
            Planned::new(Effect::Status("x".repeat(4096))),
            // A summary line at its widest, a bar value, and a cleared one
            // (PX-007).
            Planned::new(Effect::Summary(summary::Change {
                node: summary::FRESHNESS_TEXT,
                property: TEXT,
                value: Some(Value::String(
                    "\u{20000}".repeat(summary::MAX_SUMMARY_TEXT_BYTES / 4),
                )),
            })),
            Planned::new(Effect::Summary(summary::Change {
                node: summary::CPU_BAR,
                property: srui_sdk::VALUE,
                value: Some(Value::Float64(0.999)),
            })),
            Planned::new(Effect::Summary(summary::Change {
                node: summary::CPU_BAR,
                property: srui_sdk::VALUE,
                value: None,
            })),
            Planned::new(Effect::Delete(
                rows.iter().map(|row| row.item_id).collect::<Vec<ItemId>>(),
            )),
            Planned::new(Effect::Insert(0, rows.clone())),
            Planned::new(Effect::Update(rows)),
        ];
        for planned in &plan {
            let alone = std::slice::from_ref(planned);
            assert!(
                encoded_frame_bytes(alone) <= planned.bytes + TRANSACTION_ENVELOPE_BYTES,
                "planned {} bytes but the encoder emitted {}",
                planned.bytes,
                encoded_frame_bytes(alone)
            );
        }
        let planned_total: usize = plan.iter().map(|planned| planned.bytes).sum();
        assert!(
            encoded_frame_bytes(&plan) <= planned_total + TRANSACTION_ENVELOPE_BYTES,
            "a whole transaction must also stay inside the sum of its planned bytes"
        );
    }

    /// A plan no single frame can carry commits as consecutive transactions,
    /// each one inside the byte ceiling it was given, with the deletion still
    /// ahead of the insertions.
    #[test]
    fn a_plan_too_large_for_one_frame_commits_as_several() {
        let session = srui_sessiond::Session::mint();
        let mut source = ScriptedFakeSource::default();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        let rows = widest_rows(8);
        let plan = vec![
            Planned::new(Effect::Delete(vec![view.rows[0].item_id])),
            Planned::new(Effect::Insert(2, rows[..4].to_vec())),
            Planned::new(Effect::Insert(6, rows[4..].to_vec())),
        ];
        // Above any one operation and below the first two together, so only the
        // byte bound can split this plan: three operations are far inside the
        // operation bound it is also given.
        let ceiling = plan[0].bytes + plan[1].bytes;
        let (transactions, outcome) =
            commit(&session, &plan, 1_000, ceiling, &mut view.published());
        assert!(outcome.is_ok());
        assert_eq!(transactions, 2, "three operations, two frames");
        assert_eq!(session.current_revision(), 3);
        assert_eq!(view.row_count(), 10);
        assert_eq!(rows_of(&view), store_rows(&session));

        // Measured on the real encoder, not on the planner's own arithmetic.
        let frames: Vec<usize> = session
            .collect_replayed_transactions(1)
            .expect("the journal holds this run")
            .into_iter()
            .map(|transaction| {
                srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                    msg: Some(srui_protocol::srui_message::Msg::Transaction(transaction)),
                })
            })
            .collect();
        assert_eq!(frames.len(), 2);
        for frame in frames {
            assert!(
                frame <= ceiling + TRANSACTION_ENVELOPE_BYTES,
                "a committed frame of {frame} bytes exceeded the {ceiling}-byte ceiling"
            );
        }
        let committed = session
            .collect_replayed_transactions(1)
            .expect("the journal holds this run");
        let ops: Vec<Operation> = committed
            .into_iter()
            .flat_map(|transaction| transaction.operations)
            .map(|op| Operation::try_from(op).expect("a committed operation decodes"))
            .collect();
        assert!(matches!(ops[0], Operation::ModelDelete { .. }));
        assert!(ops[1..]
            .iter()
            .all(|op| matches!(op, Operation::ModelInsert { .. })));
    }

    #[test]
    fn an_unconfirmed_leading_row_stays_ahead_of_the_rows_that_followed_it() {
        let mut ids = SessionItemIds::default();
        let mut source = ScriptedFakeSource::default();
        let first = ids
            .project(&source.snapshot(), &ColumnLayout::default())
            .unwrap();
        let merged = retain_unconfirmed(&first, vec![first[1].clone()], &everything());
        assert_eq!(keyed(&merged), keyed(&first));
        let merged = retain_unconfirmed(&first, Vec::new(), &everything());
        assert_eq!(
            keyed(&merged),
            keyed(&first),
            "a scan that saw nothing changes nothing"
        );
    }

    /// A refresh's counts, with everything the caller did not name left at zero.
    fn counted(retained: usize, rejected: Option<&str>, truncated: usize) -> RefreshCounts {
        RefreshCounts {
            retained,
            rejected: rejected.map(str::to_string),
            truncated,
            ..RefreshCounts::default()
        }
    }

    #[test]
    fn a_status_clause_is_added_only_for_what_actually_happened() {
        let mut source = ScriptedFakeSource::default();
        let snapshot = source.snapshot();
        let label = ScriptedFakeSource::STATUS_TEXT;
        assert_eq!(
            refresh_status(label, &snapshot, &RefreshCounts::default()),
            label
        );
        assert_eq!(
            refresh_status(label, &snapshot, &counted(1, None, 0)),
            format!("{label} · 1 row retained from an earlier scan")
        );
        assert_eq!(
            refresh_status(
                label,
                &snapshot,
                &counted(2, Some("duplicate process instance identity"), 0)
            ),
            format!(
                "{label} · snapshot rejected: duplicate process instance identity · \
                 2 rows retained from an earlier scan"
            )
        );
        // Rows left unpublished for size are their own clause: they were read,
        // so they are never "unreadable", and they are not the entries the
        // collector's record bound never read either.
        assert_eq!(
            refresh_status(label, &snapshot, &counted(0, None, 1)),
            format!("{label} · 1 row beyond the publishable size limit")
        );
        let truncated = refresh_status(label, &snapshot, &counted(2, None, 7));
        assert_eq!(
            truncated,
            format!(
                "{label} · 2 rows retained from an earlier scan · \
                 7 rows beyond the publishable size limit"
            )
        );
        assert!(!truncated.contains("unreadable"), "{truncated}");
        assert!(!truncated.contains("record limit"), "{truncated}");
        // A row dropped because the collection may not grow says exactly that,
        // and is never confused with a row that would not fit, with a record
        // that could not be read, or with an entry beyond the record bound.
        let evicted = refresh_status(
            label,
            &snapshot,
            &RefreshCounts {
                retained: 4,
                evicted: 1,
                ..RefreshCounts::default()
            },
        );
        assert_eq!(
            evicted,
            format!(
                "{label} · 4 rows retained from an earlier scan · \
                 1 unconfirmed row dropped to stay inside the published row limit"
            )
        );
        assert!(!evicted.contains("unreadable"), "{evicted}");
        assert!(!evicted.contains("record limit"), "{evicted}");
        assert!(!evicted.contains("publishable size"), "{evicted}");
        assert_eq!(
            refresh_status(
                label,
                &snapshot,
                &RefreshCounts {
                    evicted: 2,
                    ..RefreshCounts::default()
                }
            ),
            format!("{label} · 2 unconfirmed rows dropped to stay inside the published row limit")
        );
        let mut failed = snapshot.clone();
        failed.records.clear();
        failed.completeness = Completeness::from_scan(
            SkippedRecords::unenumerable(),
            vec![EnumerationIssue {
                scope: IssueScope::Root,
                reason: MissingReason::Denied,
                detail: "scripted failure".into(),
            }],
        );
        assert_eq!(
            refresh_status(label, &failed, &counted(3, None, 0)),
            format!(
                "{label} · incomplete scan · process list unavailable: permission denied · \
                 3 rows retained from an earlier scan"
            )
        );
    }

    /// The status is charged a fixed allowance before the rows are budgeted, so
    /// that allowance must cover the longest status the builder can produce —
    /// otherwise the status could outgrow the frame the rows were chosen to fit.
    ///
    /// Measured against the builder itself, on every clause it can emit with
    /// every count at `usize::MAX`, rather than against a status a fixture
    /// happens to be able to construct: a count is a number, and no ledger bound
    /// limits how large a number a host can produce.
    #[test]
    fn the_reserved_status_allowance_covers_the_longest_status_the_builder_can_emit() {
        // A label longer than any source may publish, in four-byte characters so
        // the cut lands mid-character if it is done by bytes alone.
        let label = "\u{20000}".repeat(MAX_SOURCE_STATUS_BYTES);
        let widest_scan = |root| ScanReport {
            degraded: true,
            root,
            listed: usize::MAX,
            unreadable: usize::MAX,
            capped: usize::MAX,
            identity_incomplete: true,
        };
        let widest_counts = RefreshCounts {
            retained: usize::MAX,
            rejected: Some("\u{20000}".repeat(MAX_REJECTION_BYTES)),
            evicted: usize::MAX,
            truncated: usize::MAX,
        };
        // Both branches of the scan clause: a root that could not be listed
        // publishes its reason, any other degradation publishes its counts.
        for root in [
            None,
            Some(MissingReason::Denied),
            Some(MissingReason::Unavailable),
        ] {
            let status = refresh_status_from(&label, &widest_scan(root), &widest_counts);
            assert!(
                status.len() <= STATUS_RESERVE_BYTES,
                "the widest status is {} bytes, above the {STATUS_RESERVE_BYTES} reserved for \
                 it: {status}",
                status.len()
            );
            assert!(
                status.len() > STATUS_RESERVE_BYTES / 2,
                "the reserve must be measured against a status that really is wide; this one \
                 was {} bytes",
                status.len()
            );
        }
        // The label is cut, marked, and never cut through a character.
        let cut = published_status_from(&label, &ScanReport::default());
        assert!(cut.len() <= MAX_PUBLISHED_LABEL_BYTES);
        assert!(cut.ends_with('…'), "{cut}");
        assert!(label.starts_with(cut.trim_end_matches('…')));
        // A label that fits is published exactly as the source wrote it.
        assert_eq!(
            published_status_from(ScriptedFakeSource::STATUS_TEXT, &ScanReport::default()),
            ScriptedFakeSource::STATUS_TEXT
        );
    }

    /// A host large enough to sit at the snapshot ceiling, whose rows are narrow
    /// enough that the longest status this app can publish costs more than one
    /// of them — so a row budget charged the live status could not pass
    /// [`the_row_budget_never_shrinks_when_the_status_lengthens`] by luck.
    struct Host {
        rows: u32,
        name: DisplayName,
    }

    impl Host {
        fn new(rows: u32, name_chars: usize) -> Self {
            let name = DisplayName::from("\u{20000}".repeat(name_chars).as_str());
            assert_eq!(
                name.as_str().len(),
                name_chars * 4,
                "every character must cost four encoded bytes"
            );
            Self { rows, name }
        }

        /// A complete scan of every process from `first` on, in publishing order.
        fn scan(&self, first: u32) -> ProcessSnapshot {
            let template = FakeProcessSource.snapshot().records[0].key.clone();
            let mut snapshot = FakeProcessSource.snapshot();
            snapshot.records = (first..self.rows)
                .map(|index| ProcessRecord {
                    state: crate::source::STATE_NOT_COLLECTED,
                    kind: crate::source::KIND_NOT_COLLECTED,
                    lineage: crate::source::Lineage::NOT_COLLECTED,
                    owner: crate::source::OWNER_NOT_COLLECTED,
                    key: ProcessKey {
                        pid: Observed::Known(index + 1),
                        creation: CreationToken::Opaque(format!("host-{index}")),
                        thread: None,
                        ..template.clone()
                    },
                    display_name: self.name.clone(),
                    // Unread, which is the widest cell a metric publishes: this
                    // host exists to measure the largest collection that fits.
                    resident: Observed::Missing(MissingReason::Unavailable),
                    cpu: crate::source::CpuUsage::Missing(MissingReason::Unavailable),
                })
                .collect();
            snapshot
        }

        /// The same scan, degraded in every way its own status can report: an
        /// entry it could not examine at all, a global identity file it could
        /// not read, and a million entries listed past its record bound.
        fn degraded(&self, first: u32) -> ProcessSnapshot {
            let mut snapshot = self.scan(first);
            let mut skipped = SkippedRecords::with_limit(0);
            skipped.unnamed();
            let mut capped = CappedRecords::with_limit(0);
            for _ in 0..1_000_000u32 {
                capped.record(0);
            }
            snapshot.capped = capped;
            snapshot.completeness = Completeness::from_scan(
                skipped,
                vec![
                    EnumerationIssue {
                        scope: IssueScope::Entry,
                        reason: MissingReason::Unavailable,
                        detail: "directory entry: Input/output error (os error 5)".into(),
                    },
                    EnumerationIssue {
                        scope: IssueScope::BootIdentity,
                        reason: MissingReason::Denied,
                        detail: "sys/kernel/random/boot_id: Permission denied".into(),
                    },
                ],
            );
            snapshot
        }
    }

    /// A [`Host`] whose every scan states `.1` as its system-wide figures.
    struct HostWith(Host, SystemSample);

    impl ProcessSource for HostWith {
        fn status_text(&self) -> &str {
            FAKE_STATUS_TEXT
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let mut snapshot = self.0.scan(0);
            snapshot.system = self.1.clone();
            snapshot
        }
    }

    /// Review round 1 (F1): the rows that fit at the snapshot ceiling are the
    /// frame less its fixed allowances — the shell's, the status's and the
    /// summary's 8 KiB — and so the same number of rows whatever the summary
    /// says, from a summary with no figure at all to the widest one. Charging
    /// the summary nothing, or its current length, publishes another number of
    /// rows here. The snapshot a fresh client is sent still fits one frame.
    #[test]
    fn the_rows_at_the_ceiling_are_the_frame_less_the_fixed_allowances_whatever_the_summary() {
        let widest = SystemSample {
            cpu: SystemCpu::Measured(SystemCpuInterval {
                busy: u64::MAX,
                total: u64::MAX,
                cpus: Some(u32::MAX),
            }),
            memory: Ok(MemoryFigures {
                total: u64::MAX,
                available: 1,
            }),
            swap: Ok(SwapFigures {
                total: u64::MAX,
                free: 1,
            }),
            uptime: Ok(u64::MAX),
            load: Ok(LoadAverages {
                one: u64::MAX,
                five: u64::MAX,
                fifteen: u64::MAX,
            }),
            // PX-054: the widest memory detail a sample can state, with
            // every optional field and the most huge-page pools, each of the
            // widest counts.
            memory_detail: Ok(crate::source::MemoryDetail {
                total: u64::MAX,
                free: 1,
                available: Some(1),
                buffers: 1,
                cached: 2,
                shared: Some(1),
                reclaimable_slab: Some(1),
                swap_cached: Some(u64::MAX),
            }),
            disks: Err(crate::source::FigureGap::NotProvided.into()),
            network: Err(crate::source::FigureGap::NotProvided.into()),
            huge_pages: Ok(crate::source::HugePages::new(
                (0..=crate::source::MAX_HUGE_PAGE_SIZES as u64)
                    .map(|size| crate::source::HugePagePool {
                        page_bytes: (1 << 40) + size,
                        total: u64::MAX,
                        free: u64::MAX - 1,
                        reserved: u64::MAX,
                        surplus: u64::MAX,
                    })
                    .collect(),
                false,
            )),
        };
        let budget = MAX_TRANSACTION_PAYLOAD_BYTES
            - (SNAPSHOT_SHELL_BYTES
                + STATUS_RESERVE_BYTES
                + SUMMARY_RESERVE_BYTES
                + FILTER_RESERVE_BYTES
                + SEARCH_RESERVE_BYTES
                + OWNER_RESERVE_BYTES
                + INSPECTOR_RESERVE_BYTES
                + COMMAND_RESERVE_BYTES
                + SAMPLING_RESERVE_BYTES
                + FOLLOW_RESERVE_BYTES
                + VIEW_RESERVE_BYTES
                + THREADS_RESERVE_BYTES
                + TAGS_RESERVE_BYTES
                + TAG_CELLS_RESERVE_BYTES
                + ACTIONS_RESERVE_BYTES
                + SAVED_VIEWS_RESERVE_BYTES
                + METERS_RESERVE_BYTES
                + MEMORY_DETAIL_RESERVE_BYTES
                + crate::disks::DISKS_RESERVE_BYTES
                + crate::network::NETWORK_RESERVE_BYTES);
        let mut published = Vec::new();
        for system in [
            SystemSample::not_provided(),
            FakeProcessSource::system(),
            widest.clone(),
        ] {
            let session = srui_sessiond::Session::mint();
            let mut source = HostWith(Host::new(58_000, 48), system.clone());
            let (mut view, snapshot) = ProcessView::start(&session, &mut source).unwrap();
            // Every row of this host costs the same, so the rows that fit are a
            // function of the budget alone.
            let cost = row_wire_bytes(&view.rows[0]);
            assert!(view.rows.iter().all(|row| row_wire_bytes(row) == cost));
            let (mut spent, mut fits) = (0usize, 0usize);
            loop {
                let opens = if fits.is_multiple_of(DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION) {
                    SNAPSHOT_RANGE_BYTES
                } else {
                    0
                };
                if spent + cost + opens > budget {
                    break;
                }
                spent += cost + opens;
                fits += 1;
            }
            assert!(fits < snapshot.records.len(), "the ceiling must bind here");
            assert_eq!(
                view.row_count(),
                fits,
                "{system:?}: the rows that fit are the frame less the fixed allowances"
            );
            published.push(view.row_count());
            if system == widest {
                // PX-011: the table's promoted selection travels in the same
                // snapshot and is covered by the search reserve.
                let Observed::Known(pid) = view.rows[view.rows.len() - 1].key.pid else {
                    panic!("the host's rows have PIDs")
                };
                view.jump_to_pid(&session, &pid.to_string()).unwrap();
                assert!(view.promoted.is_some());
                let hello = srui_protocol::ClientHello {
                    core_version: "0.5.0".to_string(),
                    profiles: vec!["org.srui.standard-widgets/1".to_string()],
                    limits: None,
                    client_instance_id: vec![1, 2, 3],
                    client_metadata: Default::default(),
                    known_resource_hashes: vec![],
                };
                let snapshot = session
                    .bootstrap_fresh_client(&hello)
                    .expect("a fresh client attaches")
                    .snapshot
                    .expect("a populated session sends a catch-up snapshot");
                let frame = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                    msg: Some(srui_protocol::srui_message::Msg::Transaction(snapshot)),
                });
                assert!(frame <= DEFAULT_MAX_FRAME_SIZE, "{frame}");
            }
        }
        assert!(
            published.windows(2).all(|pair| pair[0] == pair[1]),
            "{published:?}: the summary's length moved the row budget"
        );
    }

    /// PX-020: tagging never changes which rows fit, and the most tagged
    /// rows a view can hold add exactly their tagged cells' bytes to the
    /// catch-up snapshot, inside the one reserve the row ceiling sets aside
    /// for them. Every row's tag cell is charged empty in the ceiling.
    #[test]
    fn tagging_the_most_rows_at_the_ceiling_keeps_every_row_inside_its_reserve() {
        let session = srui_sessiond::Session::mint();
        let mut source = Host::new(58_000, 48);
        let (mut view, snapshot) = ProcessView::start(&session, &mut source).unwrap();
        let before = view.item_ids();
        assert!(
            before.len() < snapshot.records.len(),
            "the ceiling must bind here"
        );
        let hello = srui_protocol::ClientHello {
            core_version: "0.5.0".to_string(),
            profiles: vec!["org.srui.standard-widgets/1".to_string()],
            limits: None,
            client_instance_id: vec![1, 2, 3],
            client_metadata: Default::default(),
            known_resource_hashes: vec![],
        };
        let frame = |session: &srui_sessiond::Session| {
            let snapshot = session
                .bootstrap_fresh_client(&hello)
                .expect("a fresh client attaches")
                .snapshot
                .expect("a populated session sends a catch-up snapshot");
            srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                msg: Some(srui_protocol::srui_message::Msg::Transaction(snapshot)),
            })
        };
        let untagged = frame(&session);
        let status_before = view.tags_status().len();
        // The last rows the ceiling keeps, as many as may be tagged.
        let keys: Vec<ProcessKey> = view.rows[view.rows.len() - crate::tags::MAX_TAGGED..]
            .iter()
            .map(|row| row.key.clone())
            .collect();
        view.tags.tag_for_test(keys);
        view.republish(&session, Vec::new()).unwrap();
        assert_eq!(view.item_ids(), before, "tagging moved the row ceiling");
        assert_eq!(
            view.rows.iter().filter(|row| row.tagged).count(),
            crate::tags::MAX_TAGGED
        );
        // A sample keeps the same rows and their tags.
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.item_ids(), before, "a sample moved the row ceiling");
        assert_eq!(
            view.rows.iter().filter(|row| row.tagged).count(),
            crate::tags::MAX_TAGGED
        );
        let tagged = frame(&session);
        // The tags status changed length too; its bytes are the tag
        // controls' reserve, not the cells'.
        let cells = (tagged as isize
            - untagged as isize
            - (view.tags_status().len() as isize - status_before as isize))
            as usize;
        assert!(
            cells >= crate::tags::MAX_TAGGED * crate::tags::TAGGED_CELL.len(),
            "{cells} bytes for {} tagged cells",
            crate::tags::MAX_TAGGED
        );
        // A tagged row's list value and model item are each one cell longer,
        // so either length prefix can grow by a byte. Every row is charged
        // its prefixes at their widest varint already
        // (`VALUE_FRAMING_BYTES`, `MODEL_ITEM_FRAMING_BYTES`), so those bytes
        // are inside the row's own charge, not the cells' reserve. Which rows
        // cross a prefix boundary depends on which rows the ceiling keeps
        // (PX-055's disk reserve moved it).
        let prefix_growth = 2 * crate::tags::MAX_TAGGED;
        assert!(
            cells <= TAG_CELLS_RESERVE_BYTES + prefix_growth,
            "the tagged cells take {cells} bytes, above their {TAG_CELLS_RESERVE_BYTES} byte \
             reserve and {prefix_growth} bytes of prefix growth"
        );
        assert!(tagged <= DEFAULT_MAX_FRAME_SIZE, "{tagged}");
        println!(
            "PX-020 tagged cells at the ceiling: {} rows, {cells} bytes, reserve {TAG_CELLS_RESERVE_BYTES}",
            view.rows.len()
        );
    }

    impl ProcessSource for Host {
        fn status_text(&self) -> &str {
            FAKE_STATUS_TEXT
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            self.scan(0)
        }
    }

    /// The regression the fixed reserve exists for. A collection sitting at the
    /// snapshot ceiling is published; the next scan is degraded in every way it
    /// can report, under the longest label a source may publish, so its status
    /// is far longer than the one the rows were chosen under. Charging that text
    /// against the frame would shrink the row budget and delete trailing rows
    /// the scan never said had ended.
    #[test]
    fn the_row_budget_never_shrinks_when_the_status_lengthens() {
        let session = srui_sessiond::Session::mint();
        let mut source = Host::new(58_000, 48);
        let (mut view, snapshot) = ProcessView::start(&session, &mut source).unwrap();
        let published = view.row_count();
        let truncated = snapshot.records.len() - published;
        assert!(
            truncated > 0,
            "this collection must really sit at the ceiling: all {published} rows fit"
        );
        let before: Vec<ItemId> = view.rows.iter().map(|row| row.item_id).collect();
        let short = view.status().to_string();

        // The same host, degraded, missing its three leading records — so the
        // status carries the retained clause too — under a label at this app's
        // own label bound.
        let label = "\u{20000}".repeat(MAX_SOURCE_STATUS_BYTES);
        let outcome = view.apply(&session, &label, &source.degraded(3)).unwrap();
        let long = view.status().to_string();
        assert!(
            long.len() - short.len() > row_wire_bytes(&view.rows[0]),
            "this status must cost more than one row — {} bytes against a {}-byte row — or a \
             budget charged the live status could pass this test by luck",
            long.len() - short.len(),
            row_wire_bytes(&view.rows[0])
        );
        assert_eq!(
            (outcome.deleted, outcome.evicted),
            (0, 0),
            "a longer status must not cost the collection a row"
        );
        assert_eq!(outcome.retained, 3);
        assert_eq!(view.row_count(), published);
        assert_eq!(
            view.rows
                .iter()
                .map(|row| row.item_id)
                .collect::<Vec<ItemId>>(),
            before,
            "every row keeps the identity and the place it already had"
        );
    }

    /// An upper bound on the bytes one `CREATE_NODE` occupies, on the same
    /// accounting the planner uses for every other operation.
    fn create_node_bytes(operation: &Operation) -> usize {
        let Operation::CreateNode { properties, .. } = operation else {
            panic!("not a node creation: {operation:?}")
        };
        OPERATION_FRAMING_BYTES
            + OPERATION_HEADER_BYTES
            + properties
                .iter()
                .map(|(_, value)| RECORD_PROPERTY_BYTES + value_wire_bytes(value))
                .sum::<usize>()
    }

    /// The widest summary the publication path can emit: every line at the
    /// summary's own text bound and every bar shown, with a value and a
    /// description at its bound. [`summary::properties`] cuts every line and
    /// description to those bounds, so no summary is wider than this one.
    fn widest_summary() -> summary::Properties {
        let mut widest = summary::properties(&summary::summarize(&summary::State::NotStarted));
        let text = Value::String("\u{20000}".repeat(summary::MAX_SUMMARY_TEXT_BYTES / 4));
        let description = Value::String("\u{20000}".repeat(summary::MAX_BAR_DESCRIPTION_BYTES / 4));
        for (&(_, property), value) in widest.iter_mut() {
            if property == TEXT {
                *value = text.clone();
            } else if property == srui_sdk::VALUE_DESCRIPTION {
                *value = description.clone();
            }
        }
        for bar in [summary::CPU_BAR, summary::MEMORY_BAR, summary::SWAP_BAR] {
            widest.insert((bar, srui_sdk::VALUE), Value::Float64(1.0));
            widest.insert(
                (bar, srui_sdk::VISIBILITY),
                Value::from(srui_sdk::EnumToken::from(srui_sdk::Visibility::Visible)),
            );
        }
        // In the default meter layout (PX-070), which shows every meter and
        // bar: no layout publishes more of the summary.
        crate::meters::MeterLayout::default().properties(&widest, &summary::Properties::new())
    }

    /// PX-007: the summary is charged a fixed reserve against the catch-up
    /// snapshot, so that reserve must cover the widest summary this app can
    /// publish — on the planner's own accounting, which must in turn cover what
    /// the protocol's encoder really emits for those nodes.
    #[test]
    fn the_summary_reserve_covers_the_widest_summary_on_the_real_encoder() {
        let widest = widest_summary();
        for (node, property) in widest.keys() {
            if *property == TEXT {
                let Some(Value::String(text)) = widest.get(&(*node, *property)) else {
                    unreachable!()
                };
                assert_eq!(text.len(), summary::MAX_SUMMARY_TEXT_BYTES);
            }
        }
        let operations =
            crate::meters::create_operations(&crate::meters::MeterLayout::default(), &widest);
        let planned: usize = operations.iter().map(create_node_bytes).sum();
        assert!(
            planned <= SUMMARY_RESERVE_BYTES,
            "the widest summary is planned at {planned} bytes, above the \
             {SUMMARY_RESERVE_BYTES} reserved for it"
        );
        assert!(
            planned > SUMMARY_RESERVE_BYTES / 2,
            "the reserve must be measured against a summary that really is wide: {planned}"
        );
        let transaction = srui_protocol::Transaction {
            base_revision: u64::MAX,
            new_revision: u64::MAX,
            priority: u32::MAX,
            operations: operations.iter().map(Operation::to_wire).collect(),
        };
        let encoded = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(transaction)),
        });
        assert!(
            encoded <= planned + TRANSACTION_ENVELOPE_BYTES,
            "planned {planned} bytes but the encoder emitted {encoded}"
        );
        println!(
            "PX-007 summary reserve: widest summary planned={planned} encoded={encoded} \
             reserve={SUMMARY_RESERVE_BYTES}"
        );
    }

    /// PX-007: everything in a catch-up snapshot that is not a row — the shell,
    /// the widest status and the widest summary — fits the fixed allowances the
    /// row budget is charged before any row, measured on the snapshot a fresh
    /// client is really sent.
    #[test]
    fn the_shell_status_and_summary_fit_their_snapshot_allowances() {
        let session = srui_sessiond::Session::mint();
        let status = "\u{20000}".repeat(STATUS_RESERVE_BYTES / 4);
        // PX-012: the user-filter status at its widest, ellipsis included.
        let owner = OwnerView {
            status: crate::bounded(
                &"\u{20000}".repeat(crate::owner::MAX_OWNER_STATUS_BYTES / 4 + 1),
                crate::owner::MAX_OWNER_STATUS_BYTES,
            ),
            mine: true,
            all: true,
        };
        // PX-015: the sampling controls of a collecting view.
        let sampling = crate::sampling::Sampling::new(MAX_REFRESH_INTERVAL);
        crate::initialize_rows(
            &session,
            Vec::new(),
            0,
            &status,
            &widest_summary(),
            &owner,
            false,
            Some(&sampling),
            &"t".repeat(crate::threads::MAX_THREADS_STATUS_BYTES),
            // PX-020: the tags status at its widest, cut mark included.
            &crate::bounded(
                &"\u{20000}".repeat(crate::tags::MAX_TAGS_STATUS_BYTES),
                crate::tags::MAX_TAGS_STATUS_BYTES,
            ),
            // PX-055, PX-056: the disk and network sections' own reserves
            // are measured on their widest tables by `disks::tests` and
            // `network::tests`; here they are created empty.
            (
                &[
                    crate::disks::DiskView::start(crate::disks::unsampled(), 1).1,
                    crate::network::NetworkView::start(crate::network::unsampled(), 1).1,
                ]
                .concat(),
                &[
                    crate::disks::DiskView::start(crate::disks::unsampled(), 1).2,
                    crate::network::NetworkView::start(crate::network::unsampled(), 1).2,
                ]
                .concat(),
            ),
        )
        .unwrap();
        // PX-011: every search value at its widest — the status at its bound,
        // the query at the filter's cap and the PID field at its own.
        session
            .transaction(|ui| {
                ui.set(
                    SEARCH_STATUS,
                    TEXT,
                    "\u{20000}".repeat(crate::search::MAX_SEARCH_STATUS_BYTES / 4),
                )?;
                ui.set(
                    SEARCH_INPUT,
                    VALUE,
                    "\u{20000}".repeat(crate::filter::MAX_FILTER_QUERY_BYTES / 4),
                )?;
                ui.set(
                    PID_INPUT,
                    VALUE,
                    "9".repeat(crate::search::MAX_PID_INPUT_BYTES),
                )?;
                // PX-012: the user and PID-set fields at their caps.
                ui.set(
                    OWNER_INPUT,
                    VALUE,
                    "\u{20000}".repeat(crate::owner::MAX_OWNER_INPUT_BYTES / 4),
                )?;
                ui.set(
                    PID_SET_INPUT,
                    VALUE,
                    "9".repeat(crate::owner::MAX_PID_SET_INPUT_BYTES),
                )?;
                // PX-013: every inspector line at its widest, cut mark
                // included.
                let widest = crate::bounded(
                    &"\u{20000}".repeat(crate::inspector::MAX_INSPECTOR_LINE_BYTES / 4 + 1),
                    crate::inspector::MAX_INSPECTOR_LINE_BYTES,
                );
                for node in [
                    INSPECTOR_STATUS,
                    INSPECTOR_PROCESS,
                    INSPECTOR_DETAILS,
                    INSPECTOR_METRICS,
                ] {
                    ui.set(node, TEXT, widest.as_str())?;
                }
                // PX-090: the history line at its widest, cut mark included.
                ui.set(
                    INSPECTOR_HISTORY,
                    TEXT,
                    "\u{20000}".repeat(crate::history::MAX_HISTORY_LINE_BYTES / 4),
                )?;
                // PX-014: the command-line view at its widest.
                let widest_command = crate::bounded(
                    &"\u{20000}".repeat(crate::command::MAX_COMMAND_TEXT_BYTES / 4 + 1),
                    crate::command::MAX_COMMAND_TEXT_BYTES,
                );
                ui.set(INSPECTOR_COMMAND, TEXT, widest_command.as_str())?;
                // PX-015: the sampling status and the interval field at
                // their widest, cut mark included.
                ui.set(
                    SAMPLING_STATUS,
                    TEXT,
                    crate::bounded(
                        &"\u{20000}".repeat(crate::sampling::MAX_SAMPLING_STATUS_BYTES / 4 + 1),
                        crate::sampling::MAX_SAMPLING_STATUS_BYTES,
                    ),
                )?;
                ui.set(
                    INTERVAL_INPUT,
                    VALUE,
                    "\u{20000}".repeat(crate::sampling::MAX_INTERVAL_INPUT_BYTES / 4),
                )?;
                ui.set(SAMPLING_PAUSE, LABEL, crate::sampling::RESUME_LABEL)?;
                // PX-017: the follow status at its widest, cut mark
                // included, with follow on.
                ui.set(
                    crate::FOLLOW_STATUS,
                    TEXT,
                    crate::bounded(
                        &"\u{20000}".repeat(crate::follow::MAX_FOLLOW_STATUS_BYTES / 4 + 1),
                        crate::follow::MAX_FOLLOW_STATUS_BYTES,
                    ),
                )?;
                ui.set(crate::FOLLOW_TOGGLE, VALUE, true)?;
                // PX-018: the view status at its widest, cut mark included,
                // with the tree shown.
                ui.set(
                    VIEW_STATUS,
                    TEXT,
                    crate::bounded(
                        &"\u{20000}".repeat(MAX_VIEW_STATUS_BYTES / 4 + 1),
                        MAX_VIEW_STATUS_BYTES,
                    ),
                )?;
                ui.set(VIEW_TOGGLE, VALUE, true)?;
                // PX-016: the filter field at its cap, so the filter group
                // below is measured with its value at its widest.
                ui.set(
                    crate::FILTER_INPUT,
                    VALUE,
                    "\u{20000}".repeat(crate::filter::MAX_FILTER_QUERY_BYTES / 4),
                )?;
                // PX-070: every meter layout button at its widest label, and
                // the layout status at its bound, cut mark included.
                let default = MeterLayout::default();
                let layouts = [
                    default.clone(),
                    default.toggling_header(),
                    crate::meters::METERS
                        .into_iter()
                        .fold(default.clone(), |layout, meter| layout.toggling(meter)),
                    crate::meters::METERS
                        .into_iter()
                        .fold(default, |layout, meter| layout.switching(meter)),
                ];
                for (button, action) in crate::meters::METER_BUTTONS {
                    let widest = layouts
                        .iter()
                        .map(|layout| action.label(layout))
                        .max_by_key(String::len)
                        .unwrap();
                    ui.set(button, LABEL, widest)?;
                    ui.set(button, ENABLED, true)?;
                }
                ui.set(
                    crate::METERS_STATUS,
                    TEXT,
                    crate::bounded(
                        &"\u{20000}".repeat(crate::meters::MAX_METERS_STATUS_BYTES / 4 + 1),
                        crate::meters::MAX_METERS_STATUS_BYTES,
                    ),
                )?;
                Ok(())
            })
            .unwrap();
        // PX-013: the inspector alone, measured on the encoder against its
        // own reserve.
        let encoded = |ids: &[NodeId]| {
            session.with_store(|store| {
                ids.iter()
                    .map(|id| {
                        let node = store.get_node(*id).unwrap();
                        let operation = Operation::create_node(
                            *id,
                            node.node_type,
                            node.parent_id,
                            None,
                            node.properties
                                .iter()
                                .map(|(property, value)| (*property, value.clone())),
                        );
                        srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                                srui_protocol::Transaction {
                                    base_revision: 0,
                                    new_revision: 0,
                                    priority: 0,
                                    operations: vec![operation.to_wire()],
                                },
                            )),
                        })
                    })
                    .sum::<usize>()
            })
        };
        // PX-070: the meter layout controls at their widest, against their
        // own reserve.
        let mut meter_controls = vec![crate::METER_CONTROLS_ROW];
        meter_controls.extend(crate::meters::METER_BUTTONS.map(|(button, _)| button));
        meter_controls.push(crate::METERS_STATUS);
        let meter_controls = encoded(&meter_controls);
        assert!(
            meter_controls <= METERS_RESERVE_BYTES,
            "the widest meter controls encode to {meter_controls} bytes, above their \
             {METERS_RESERVE_BYTES} byte reserve"
        );
        assert!(
            meter_controls > METERS_RESERVE_BYTES / 2,
            "the reserve must be measured against meter controls that really are wide: \
             {meter_controls}"
        );
        println!(
            "PX-070 meter controls at their widest: encoded={meter_controls} \
             reserve={METERS_RESERVE_BYTES}"
        );
        // PX-054: the memory detail with every line at the summary's text
        // bound, against its own reserve.
        let mut memory_detail = vec![summary::MEMORY_DETAIL];
        memory_detail.extend(summary::MEMORY_DETAIL_LINES);
        session.with_store(|store| {
            for line in summary::MEMORY_DETAIL_LINES {
                let Some(Value::String(text)) = store.get_node(line).unwrap().get_property(TEXT)
                else {
                    panic!("memory detail line {line:?} carries no text")
                };
                assert_eq!(text.len(), summary::MAX_SUMMARY_TEXT_BYTES);
            }
        });
        let memory_detail = encoded(&memory_detail);
        assert!(
            memory_detail <= MEMORY_DETAIL_RESERVE_BYTES,
            "the widest memory detail encodes to {memory_detail} bytes, above its \
             {MEMORY_DETAIL_RESERVE_BYTES} byte reserve"
        );
        assert!(
            memory_detail > MEMORY_DETAIL_RESERVE_BYTES / 2,
            "the reserve must be measured against a memory detail that really is wide: \
             {memory_detail}"
        );
        println!(
            "PX-054 memory detail at its widest: encoded={memory_detail} \
             reserve={MEMORY_DETAIL_RESERVE_BYTES}"
        );
        let inspector = encoded(&[
            crate::INSPECTOR,
            INSPECTOR_STATUS,
            INSPECTOR_PROCESS,
            INSPECTOR_DETAILS,
            INSPECTOR_METRICS,
            INSPECTOR_HISTORY,
        ]);
        let command = encoded(&[INSPECTOR_COMMAND]);
        // PX-017: the follow group, and the table's `keep_visible` hint at
        // its widest item ID, which the follow reserve also covers.
        let hint = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                srui_protocol::Transaction {
                    base_revision: 0,
                    new_revision: 0,
                    priority: 0,
                    operations: vec![Operation::set_property(
                        TABLE,
                        KEEP_VISIBLE,
                        Value::ItemId(ItemId::new(u64::MAX)),
                    )
                    .to_wire()],
                },
            )),
        });
        let follow = encoded(&[
            crate::FOLLOW_ROW,
            crate::FOLLOW_TOGGLE,
            crate::FOLLOW_STATUS,
        ]) + hint;
        // PX-018: the view group, the tree with its headings, its model, and
        // its promoted selection and hint at their widest item IDs, which the
        // view reserve covers.
        let tree_extras = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                srui_protocol::Transaction {
                    base_revision: 0,
                    new_revision: 0,
                    priority: 0,
                    operations: vec![
                        Operation::create_model(TREE_MODEL, srui_sdk::TypeRef::TREE, u64::MAX)
                            .to_wire(),
                        Operation::set_property(TREE, VALUE, Value::ItemId(ItemId::new(u64::MAX)))
                            .to_wire(),
                        Operation::set_property(
                            TREE,
                            KEEP_VISIBLE,
                            Value::ItemId(ItemId::new(u64::MAX)),
                        )
                        .to_wire(),
                    ],
                },
            )),
        });
        let view = encoded(&[crate::VIEW_ROW, VIEW_TOGGLE, VIEW_STATUS, TREE]) + tree_extras;
        // PX-019: the thread controls, their status at its bound.
        let threads = encoded(&[
            crate::THREADS_ROW,
            USER_THREADS_TOGGLE,
            KERNEL_THREADS_TOGGLE,
            THREADS_STATUS,
        ]);
        assert!(
            threads <= THREADS_RESERVE_BYTES,
            "the widest thread controls encode to {threads} bytes, above their {THREADS_RESERVE_BYTES} byte reserve"
        );
        assert!(
            threads > THREADS_RESERVE_BYTES / 4,
            "the reserve must be measured against thread controls that really are wide: {threads}"
        );
        // PX-020: the tag controls, their status at its bound.
        let tags = encoded(&[
            crate::TAGS_ROW,
            crate::TAG_TOGGLE,
            crate::TAG_DESCENDANTS,
            crate::TAGS_CLEAR,
            crate::TAGS_STATUS,
        ]);
        assert!(
            tags <= TAGS_RESERVE_BYTES,
            "the widest tag controls encode to {tags} bytes, above their {TAGS_RESERVE_BYTES} byte reserve"
        );
        assert!(
            tags > TAGS_RESERVE_BYTES / 4,
            "the reserve must be measured against tag controls that really are wide: {tags}"
        );
        let sampling = encoded(&[
            crate::SAMPLING_ROW,
            SAMPLING_PAUSE,
            SAMPLING_REFRESH,
            INTERVAL_INPUT,
            crate::INTERVAL_APPLY,
            SAMPLING_STATUS,
        ]);
        // PX-016: the keyboard shortcuts travel on controls in five of the
        // charged groups. Each group is measured with its shortcuts against
        // its reserve, and the shortcuts' own cost is stated.
        let without_shortcuts = |ids: &[NodeId]| {
            session.with_store(|store| {
                ids.iter()
                    .map(|id| {
                        let node = store.get_node(*id).unwrap();
                        let operation = Operation::create_node(
                            *id,
                            node.node_type,
                            node.parent_id,
                            None,
                            node.properties
                                .iter()
                                .filter(|(property, _)| {
                                    **property != srui_semantic_tree::PropertyRef::SHORTCUT
                                })
                                .map(|(property, value)| (*property, value.clone())),
                        );
                        srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                                srui_protocol::Transaction {
                                    base_revision: 0,
                                    new_revision: 0,
                                    priority: 0,
                                    operations: vec![operation.to_wire()],
                                },
                            )),
                        })
                    })
                    .sum::<usize>()
            })
        };
        let bound: Vec<NodeId> = crate::KEYBOARD_SHORTCUTS
            .iter()
            .map(|(node, _)| *node)
            .collect();
        let shortcut_bytes = encoded(&bound) - without_shortcuts(&bound);
        assert!(
            shortcut_bytes > 0 && shortcut_bytes <= 32 * crate::KEYBOARD_SHORTCUTS.len(),
            "{} shortcuts cost {shortcut_bytes} bytes",
            crate::KEYBOARD_SHORTCUTS.len()
        );
        let filter = encoded(&[crate::FILTER_ROW, crate::FILTER_INPUT, crate::FILTER_STATUS]);
        let search = encoded(&[
            crate::SEARCH_ROW,
            SEARCH_INPUT,
            crate::SEARCH_PREVIOUS,
            crate::SEARCH_NEXT,
            PID_INPUT,
            crate::PID_GO,
            SEARCH_STATUS,
        ]);
        let owner = encoded(&[
            crate::OWNER_ROW,
            crate::OWNER_MINE,
            crate::OWNER_ALL,
            OWNER_INPUT,
            PID_SET_INPUT,
            crate::OWNER_STATUS,
        ]);
        let mut structure = vec![
            crate::SURFACE,
            crate::COLUMN,
            crate::HEADING,
            crate::TABLE,
            crate::SORT_ROW,
            crate::COLUMN_CHOOSER_ROW,
        ];
        structure.extend(crate::SORT_BUTTONS.map(|(button, _)| button));
        structure.extend(crate::COLUMN_CHOOSER_BUTTONS.map(|(button, _)| button));
        let structure = encoded(&structure);
        for (group, size, reserve) in [
            ("filter controls", filter, FILTER_RESERVE_BYTES),
            ("search controls", search, SEARCH_RESERVE_BYTES),
            ("user filter", owner, OWNER_RESERVE_BYTES),
            ("shell structure", structure, SNAPSHOT_SHELL_BYTES),
        ] {
            assert!(
                size <= reserve,
                "the widest {group} encode to {size} bytes, above their {reserve} byte reserve"
            );
        }
        assert!(
            sampling <= SAMPLING_RESERVE_BYTES,
            "the widest sampling controls encode to {sampling} bytes, above their {SAMPLING_RESERVE_BYTES} byte reserve"
        );
        assert!(
            sampling > SAMPLING_RESERVE_BYTES / 2,
            "the reserve must be measured against sampling controls that really are wide: {sampling}"
        );
        assert!(
            follow <= FOLLOW_RESERVE_BYTES,
            "the widest follow controls encode to {follow} bytes, above their {FOLLOW_RESERVE_BYTES} byte reserve"
        );
        assert!(
            follow > FOLLOW_RESERVE_BYTES / 2,
            "the reserve must be measured against follow controls that really are wide: {follow}"
        );
        assert!(
            view <= VIEW_RESERVE_BYTES,
            "the widest view switch and tree encode to {view} bytes, above their {VIEW_RESERVE_BYTES} byte reserve"
        );
        assert!(
            view > VIEW_RESERVE_BYTES / 4,
            "the reserve must be measured against a view group that really is wide: {view}"
        );
        assert!(
            command <= COMMAND_RESERVE_BYTES,
            "the widest command line encodes to {command} bytes, above its {COMMAND_RESERVE_BYTES} byte reserve"
        );
        assert!(
            command > COMMAND_RESERVE_BYTES / 2,
            "the reserve must be measured against a command line that really is wide: {command}"
        );
        assert!(
            inspector <= INSPECTOR_RESERVE_BYTES,
            "the widest inspector encodes to {inspector} bytes, above its {INSPECTOR_RESERVE_BYTES} byte reserve"
        );
        assert!(
            inspector > INSPECTOR_RESERVE_BYTES / 2,
            "the reserve must be measured against an inspector that really is wide: {inspector}"
        );
        let hello = srui_protocol::ClientHello {
            core_version: "0.5.0".to_string(),
            profiles: vec!["org.srui.standard-widgets/1".to_string()],
            limits: None,
            client_instance_id: vec![1, 2, 3],
            client_metadata: Default::default(),
            known_resource_hashes: vec![],
        };
        let snapshot = session
            .bootstrap_fresh_client(&hello)
            .expect("a fresh client attaches")
            .snapshot
            .expect("a populated session sends a catch-up snapshot");
        let frame = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(snapshot)),
        });
        assert!(
            frame
                <= SNAPSHOT_SHELL_BYTES
                    + STATUS_RESERVE_BYTES
                    + SUMMARY_RESERVE_BYTES
                    + FILTER_RESERVE_BYTES
                    + SEARCH_RESERVE_BYTES
                    + OWNER_RESERVE_BYTES
                    + INSPECTOR_RESERVE_BYTES
                    + COMMAND_RESERVE_BYTES
                    + SAMPLING_RESERVE_BYTES
                    + FOLLOW_RESERVE_BYTES
                    + VIEW_RESERVE_BYTES
                    + THREADS_RESERVE_BYTES
                    + TAGS_RESERVE_BYTES
                    + METERS_RESERVE_BYTES
                    + MEMORY_DETAIL_RESERVE_BYTES
                    + crate::disks::DISKS_RESERVE_BYTES
                    + crate::network::NETWORK_RESERVE_BYTES
                    + TRANSACTION_ENVELOPE_BYTES,
            "a snapshot with no row is {frame} bytes, above the allowances the row budget \
             leaves for it"
        );
        println!(
            "PX-007 snapshot without rows: frame={frame} allowances={}",
            SNAPSHOT_SHELL_BYTES
                + STATUS_RESERVE_BYTES
                + SUMMARY_RESERVE_BYTES
                + FILTER_RESERVE_BYTES
                + SEARCH_RESERVE_BYTES
                + OWNER_RESERVE_BYTES
                + INSPECTOR_RESERVE_BYTES
                + COMMAND_RESERVE_BYTES
                + SAMPLING_RESERVE_BYTES
                + FOLLOW_RESERVE_BYTES
                + VIEW_RESERVE_BYTES
                + THREADS_RESERVE_BYTES
                + TAGS_RESERVE_BYTES
                + METERS_RESERVE_BYTES
                + MEMORY_DETAIL_RESERVE_BYTES
                + crate::disks::DISKS_RESERVE_BYTES
                + crate::network::NETWORK_RESERVE_BYTES
        );
        println!(
            "PX-018 view switch and tree at their widest: encoded={view} reserve={VIEW_RESERVE_BYTES}"
        );
        println!(
            "PX-019 thread controls at their widest: encoded={threads} reserve={THREADS_RESERVE_BYTES}"
        );
        println!(
            "PX-020 tag controls at their widest: encoded={tags} reserve={TAGS_RESERVE_BYTES}"
        );
        println!(
            "PX-013 inspector at its widest: encoded={inspector} reserve={INSPECTOR_RESERVE_BYTES}"
        );
        println!(
            "PX-014 command line at its widest: encoded={command} reserve={COMMAND_RESERVE_BYTES}"
        );
        println!(
            "PX-015 sampling controls at their widest: encoded={sampling} reserve={SAMPLING_RESERVE_BYTES}"
        );
        println!(
            "PX-017 follow controls at their widest: encoded={follow} reserve={FOLLOW_RESERVE_BYTES}"
        );
        println!(
            "PX-016 shortcuts: {} bound, {shortcut_bytes} bytes; filter={filter}/{FILTER_RESERVE_BYTES} \
             search={search}/{SEARCH_RESERVE_BYTES} owner={owner}/{OWNER_RESERVE_BYTES} \
             structure={structure}/{SNAPSHOT_SHELL_BYTES}",
            crate::KEYBOARD_SHORTCUTS.len()
        );
    }

    /// The published-row ceiling is declared, not negotiated: a caller may lower
    /// it, and nothing can raise it above the model's own §26 item bound.
    #[test]
    fn the_published_row_ceiling_is_declared_and_can_only_be_lowered() {
        let session = srui_sessiond::Session::mint();
        let store_limit = session.with_store(|store| store.limits().max_cached_items_per_model);
        let (view, _) = ProcessView::start(&session, &mut ScriptedFakeSource::default()).unwrap();
        assert_eq!(view.published_limit(), MAX_PUBLISHED_ROWS);
        assert_eq!(
            MAX_PUBLISHED_ROWS, store_limit,
            "the ceiling is the model's own cached-item bound"
        );
        let raised = view.with_published_limit(usize::MAX);
        assert_eq!(
            raised.published_limit(),
            MAX_PUBLISHED_ROWS,
            "no caller may raise the ceiling"
        );
        let lowered = raised.with_published_limit(7);
        assert_eq!(lowered.published_limit(), 7);
        assert_eq!(
            lowered.with_published_limit(0).published_limit(),
            1,
            "a view always publishes at least one row"
        );
    }

    /// Eviction is a function of the published order alone: the unconfirmed rows
    /// kept are the leading ones, a confirmed row is never evicted, and a
    /// collection inside the bound loses nothing.
    #[test]
    fn eviction_keeps_the_leading_unconfirmed_rows_and_never_a_confirmed_one() {
        let rows = widest_rows(10);
        let ids = |rows: &[Row]| rows.iter().map(|row| row.item_id).collect::<Vec<ItemId>>();
        let confirmed: HashSet<ItemId> = [rows[1].item_id, rows[8].item_id].into_iter().collect();

        let mut inside = rows.clone();
        assert_eq!(
            evict_unconfirmed_beyond(&mut inside, &confirmed, 10).len(),
            0
        );
        assert_eq!(
            ids(&inside),
            ids(&rows),
            "nothing is evicted to meet a bound"
        );

        let mut bounded_rows = rows.clone();
        assert_eq!(
            evict_unconfirmed_beyond(&mut bounded_rows, &confirmed, 6).len(),
            4
        );
        assert_eq!(
            ids(&bounded_rows),
            vec![
                rows[0].item_id,
                rows[1].item_id,
                rows[2].item_id,
                rows[3].item_id,
                rows[4].item_id,
                rows[8].item_id,
            ],
            "the rows kept are the leading unconfirmed ones and every confirmed one"
        );
        // Repeating the same eviction is the same eviction: nothing here depends
        // on iteration order or on when a row was last seen.
        let mut again = rows.clone();
        assert_eq!(evict_unconfirmed_beyond(&mut again, &confirmed, 6).len(), 4);
        assert_eq!(ids(&again), ids(&bounded_rows));

        let every: HashSet<ItemId> = rows.iter().map(|row| row.item_id).collect();
        let mut confirmed_only = rows.clone();
        assert_eq!(
            evict_unconfirmed_beyond(&mut confirmed_only, &every, 3).len(),
            0,
            "a row this scan confirmed is never evicted"
        );
        assert_eq!(ids(&confirmed_only), ids(&rows));
    }

    /// A plan that does not fit in one transaction commits as several, and a
    /// plan that stops partway leaves the view holding exactly what the store
    /// holds — never a row it failed to publish.
    /// PX-011: while the table holds a promoted selection, a plan that may
    /// remove rows leaves one operation and its bytes free for the
    /// `CLEAR_PROPERTY` the SDK's settlement adds, a promotion weighs its two
    /// operations in chunking, and its planned bytes cover what is encoded.
    #[test]
    fn a_promotion_is_budgeted_as_what_it_records_and_what_settlement_adds() {
        let session = srui_sessiond::Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut FakeProcessSource).unwrap();
        let (_, max_ops) = mutation_limits(&session);
        let (_, ops, bytes) = view.planning_limits(&session);
        assert_eq!((ops, bytes), (max_ops, MAX_TRANSACTION_PAYLOAD_BYTES));
        view.jump_to_pid(&session, "4102").unwrap();
        assert_eq!(view.promoted, Some(view.rows[1].item_id));
        let (_, ops, bytes) = view.planning_limits(&session);
        assert_eq!(ops, max_ops - 1);
        assert_eq!(bytes, MAX_TRANSACTION_PAYLOAD_BYTES - PROMOTION_CLEAR_BYTES);

        let promote = Planned::new(Effect::Promote(TABLE, Box::new(view.rows[0].clone())));
        assert_eq!(promote.operations(), 2);
        let planned = promote.bytes;
        let revision = session.current_revision();
        let plan = vec![promote, Planned::new(Effect::SearchStatus("x".into()))];
        let (transactions, outcome) = commit(
            &session,
            &plan,
            2,
            MAX_TRANSACTION_PAYLOAD_BYTES,
            &mut view.published(),
        );
        assert!(outcome.is_ok());
        assert_eq!(
            transactions, 2,
            "a promotion fills a two-operation transaction"
        );
        assert_eq!(view.promoted, Some(view.rows[0].item_id));
        let committed = session.collect_replayed_transactions(revision).unwrap();
        assert_eq!(committed[0].operations.len(), 2);
        let encoded = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                committed[0].clone(),
            )),
        });
        assert!(
            encoded <= planned + TRANSACTION_ENVELOPE_BYTES,
            "planned {planned} bytes but the encoder emitted {encoded}"
        );
    }

    #[test]
    fn a_plan_is_committed_in_bounded_transactions_and_recorded_as_it_commits() {
        let session = srui_sessiond::Session::mint();
        let mut source = ScriptedFakeSource::default();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        let template = view.rows[0].clone();
        let appended = |offset: u64| {
            Planned::new(Effect::Insert(
                3 + offset,
                vec![Row {
                    owner: crate::source::OWNER_NOT_COLLECTED,
                    lineage: crate::source::Lineage::NOT_COLLECTED,
                    kind: crate::source::KIND_NOT_COLLECTED,
                    tree: None,
                    key: template.key.clone(),
                    display_name: template.display_name.clone(),
                    item_id: ItemId::new(100 + offset),
                    cells: Vec::new(),
                    value: Value::List(vec![
                        Value::UnsignedInt(9000 + offset),
                        Value::String("appended".into()),
                        Value::String("0 B".into()),
                    ]),
                    sort: template.sort.clone(),
                    tagged: false,
                    recorded: None,
                }],
            ))
        };

        let plan: Vec<Planned> = (0..4).map(appended).collect();
        let (transactions, outcome) = commit(
            &session,
            &plan,
            2,
            MAX_TRANSACTION_PAYLOAD_BYTES,
            &mut view.published(),
        );
        assert!(outcome.is_ok());
        assert_eq!(transactions, 2, "four operations, two per transaction");
        assert_eq!(session.current_revision(), 3);
        assert_eq!(view.row_count(), 7);
        assert_eq!(rows_of(&view), store_rows(&session));

        // The second chunk reuses an item ID the model already holds, so its
        // transaction is refused whole.
        let mut plan: Vec<Planned> = (4..8).map(appended).collect();
        plan[2] = Planned::new(Effect::Insert(
            9,
            vec![Row {
                owner: crate::source::OWNER_NOT_COLLECTED,
                lineage: crate::source::Lineage::NOT_COLLECTED,
                tree: None,
                item_id: ItemId::new(100),
                ..template.clone()
            }],
        ));
        let (transactions, outcome) = commit(
            &session,
            &plan,
            2,
            MAX_TRANSACTION_PAYLOAD_BYTES,
            &mut view.published(),
        );
        assert!(outcome.is_err(), "a duplicate item ID must be refused");
        assert_eq!(transactions, 1);
        assert_eq!(view.row_count(), 9, "only the committed chunk is recorded");
        assert_eq!(rows_of(&view), store_rows(&session));
        assert_eq!(session.current_revision(), 4);
    }

    fn store_rows(session: &srui_sessiond::Session) -> Vec<(u64, Value)> {
        session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .map(|item| (item.item_id.get(), item.value.clone()))
                .collect()
        })
    }

    #[test]
    fn every_planned_operation_matches_the_effect_it_records() {
        let session = srui_sessiond::Session::mint();
        let mut source = ScriptedFakeSource::default();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        let published = rows_of(&view);
        for _ in 0..ScriptedFakeSource::STEPS * 3 {
            view.refresh(&session, &mut source).unwrap();
            // The view's record of the published rows is the store's own model.
            let model = session.with_store(|store| store.get_model(MODEL).cloned().unwrap());
            let held: Vec<(u64, Value)> = model
                .items
                .values()
                .map(|item| (item.item_id.get(), item.value.clone()))
                .collect();
            assert_eq!(rows_of(&view), held);
            assert_eq!(model.item_count, view.row_count() as u64);
            assert_eq!(
                view.status(),
                session.with_store(|store| {
                    let Some(Value::String(text)) =
                        store.get_node(STATUS).unwrap().get_property(TEXT).cloned()
                    else {
                        panic!("the status node must carry text")
                    };
                    text
                })
            );
            // And its record of the summary is the store's own (PX-007): every
            // property a refresh may set or clear, present or absent alike.
            session.with_store(|store| {
                for (id, _, _) in summary::LAYOUT {
                    let node = store.get_node(id).unwrap();
                    for property in [
                        TEXT,
                        srui_sdk::ROLE,
                        srui_sdk::VALUE,
                        srui_sdk::VALUE_DESCRIPTION,
                        srui_sdk::VISIBILITY,
                    ] {
                        assert_eq!(
                            node.get_property(property),
                            view.summary.get(&(id, property)),
                            "{id:?} {property:?}"
                        );
                    }
                }
            });
        }
        assert_ne!(rows_of(&view), published, "the script must move the rows");
    }

    #[test]
    fn the_rows_kept_in_place_are_one_longest_increasing_run() {
        let kept = |sequence: &[usize]| -> Vec<usize> {
            longest_increasing(sequence, sequence.len())
                .iter()
                .enumerate()
                .filter_map(|(rank, kept)| kept.then_some(rank))
                .collect()
        };
        assert_eq!(kept(&[0, 1, 2, 3]), [0, 1, 2, 3]);
        assert_eq!(kept(&[3, 2, 1, 0]).len(), 1);
        // One row that sank to the end moves alone, not the rows it passed.
        assert_eq!(kept(&[1, 2, 3, 0]), [1, 2, 3]);
        assert_eq!(kept(&[3, 0, 1, 2]), [0, 1, 2]);
        assert_eq!(kept(&[5, 0, 4, 1, 2, 3]), [0, 1, 2, 3]);
        assert_eq!(kept(&[]), Vec::<usize>::new());
    }

    /// `count` consecutive processes, PIDs 1 to `count`, as one snapshot.
    struct Numbered(u32);

    impl ProcessSource for Numbered {
        fn status_text(&self) -> &str {
            FAKE_STATUS_TEXT
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let mut snapshot = FakeProcessSource.snapshot();
            let template = snapshot.records[0].clone();
            snapshot.records = (1..=self.0)
                .map(|pid| ProcessRecord {
                    state: crate::source::STATE_NOT_COLLECTED,
                    kind: crate::source::KIND_NOT_COLLECTED,
                    lineage: crate::source::Lineage::NOT_COLLECTED,
                    key: ProcessKey {
                        pid: Observed::Known(pid),
                        creation: CreationToken::Opaque(format!("numbered-{pid}")),
                        thread: None,
                        ..template.key.clone()
                    },
                    ..template.clone()
                })
                .collect();
            snapshot
        }
    }

    /// The item IDs each committed transaction since `revision` deleted and
    /// inserted, and its operation count.
    fn committed_moves(
        session: &srui_sessiond::Session,
        revision: u64,
    ) -> Vec<(Vec<u64>, Vec<u64>, usize)> {
        use srui_protocol::operation::Op;
        session
            .collect_replayed_transactions(revision)
            .expect("the journal holds this run")
            .into_iter()
            .map(|transaction| {
                let mut deleted = Vec::new();
                let mut inserted = Vec::new();
                for operation in &transaction.operations {
                    match &operation.op {
                        Some(Op::ModelDelete(delete)) => deleted.extend(delete.item_ids.clone()),
                        Some(Op::ModelInsert(insert)) => {
                            inserted.extend(insert.items.iter().map(|item| item.item_id))
                        }
                        _ => {}
                    }
                }
                deleted.sort_unstable();
                inserted.sort_unstable();
                (deleted, inserted, transaction.operations.len())
            })
            .collect()
    }

    /// PX-009: a reorder larger than one transaction commits as several, each a
    /// complete set of moves — no revision a client can hold lacks a row — and
    /// the rows placed so far are already in their final order.
    #[test]
    fn a_reorder_larger_than_one_transaction_never_drops_a_row() {
        let session = srui_sessiond::Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut Numbered(40)).unwrap();
        let revision = session.current_revision();
        let mut target = view.rows.clone();
        target.reverse();
        // At most three items an operation and four operations a transaction:
        // a unit moves at most six rows (two deletions, two insertions).
        let moves = plan_moves(&view.rows, &target, 3, 4, MAX_TRANSACTION_PAYLOAD_BYTES);
        assert_eq!(
            moves.rows.iter().map(|row| row.item_id).collect::<Vec<_>>(),
            target.iter().map(|row| row.item_id).collect::<Vec<_>>()
        );
        // A reversal keeps exactly one row in place.
        let moved: usize = moves
            .plan
            .iter()
            .map(|planned| match &planned.effect {
                Effect::Insert(_, rows) => rows.len(),
                _ => 0,
            })
            .sum();
        assert_eq!(moved, 39);
        assert!(moves.plan.iter().all(|planned| planned.moving));
        // A status change ahead of the moves: it may not share a transaction
        // with a unit it would split.
        let mut plan = vec![Planned::new(Effect::Status("reordering".into()))];
        plan.extend(moves.plan);
        let (transactions, outcome) = commit(
            &session,
            &plan,
            4,
            MAX_TRANSACTION_PAYLOAD_BYTES,
            &mut view.published(),
        );
        assert!(outcome.is_ok());
        let committed = committed_moves(&session, revision);
        assert_eq!(committed.len(), transactions);
        assert_eq!(transactions, 1 + 39_usize.div_ceil(6));
        assert_eq!(
            committed[0],
            (vec![], vec![], 1),
            "the status travels alone"
        );
        for (deleted, inserted, operations) in &committed[1..] {
            assert!(*operations <= 4);
            assert!(!deleted.is_empty());
            assert_eq!(
                deleted, inserted,
                "a transaction put back every row it removed"
            );
        }
        assert_eq!(rows_of(&view), store_rows(&session));
        assert_eq!(
            view.item_ids(),
            target.iter().map(|row| row.item_id).collect::<Vec<_>>()
        );
    }

    /// PX-073-G20: a large reorder at the moment the last recording ends. The
    /// headings take their room from the unit they travel with, whatever a
    /// transaction holds, and the mark that leaves travels with them.
    #[test]
    fn the_headings_fit_beside_the_rows_they_are_of() {
        let limit = MAX_TRANSACTION_PAYLOAD_BYTES;
        for (mode, most) in (1..=12)
            .map(|most| (ViewMode::Table, most))
            .chain((1..=24).map(|most| (ViewMode::Tree, most)))
        {
            let session = srui_sessiond::Session::mint();
            let (mut view, _) = ProcessView::start(&session, &mut Numbered(40)).unwrap();
            let window = HistoryConfig::new(Duration::from_secs(900)).unwrap();
            view.enable_history(&session, window).unwrap();
            view.install_dashboard(&session).unwrap();
            view.set_view(&session, Some(mode == ViewMode::Tree))
                .unwrap();
            let (item, key) = (view.rows[7].item_id, view.rows[7].key.clone());
            view.select_item(&session, b"client", Some(item)).unwrap();
            let now = session.current_revision();
            let at = CommandOf::Inspector;
            assert!(view
                .request_recording(&session, b"client", now, at)
                .unwrap());
            let held = |session: &srui_sessiond::Session| {
                session.with_store(|store| {
                    let columns = store
                        .get_node(mode.node())
                        .unwrap()
                        .get_property(COLUMNS)
                        .cloned();
                    let Some(Value::List(columns)) = columns else {
                        panic!("no headings")
                    };
                    columns.contains(&Value::from(crate::recorded::MARK_HEADING))
                })
            };
            assert!(held(&session), "Rec");
            let history = view.history.as_mut().unwrap();
            assert!(history.stop(Duration::from_secs(1), &key, true));
            let mut target = view.rows.clone();
            target.reverse();
            for row in &mut target {
                row.set_recorded(false, &view.columns);
            }
            let plan = view.plan_headed_rows(&session, view.sort, &target, 3, most, limit);
            let rows = view.plan_rows(&view.rows, &target, 3, most, limit);
            let units = |plan: &[Planned]| -> Vec<usize> {
                plan.split_inclusive(|planned| !planned.joins_next)
                    .map(|unit| unit.iter().map(Planned::operations).sum())
                    .collect()
            };
            // A tree is one unit, and with less than that it cannot be changed.
            let least = units(&rows).into_iter().max().unwrap();
            if mode == ViewMode::Tree && least > most {
                continue;
            }
            let what = format!("{mode:?} in {most} operations: {:?}", units(&plan));
            assert!(units(&plan).iter().all(|unit| *unit <= most), "{what}");
            // The two headings and the cell, and in a tree everything.
            let headed = plan
                .split_inclusive(|planned| !planned.joins_next)
                .next()
                .unwrap();
            let clears = |planned: &Planned| {
                let rows = match &planned.effect {
                    Effect::Update(rows) | Effect::TreeInsert(_, rows) => rows,
                    _ => return false,
                };
                rows.iter().any(|row| row.key == key)
            };
            let room = if mode == ViewMode::Table {
                3
            } else {
                least + 2
            };
            assert_eq!(headed.iter().any(clears), most >= room, "{what}");
            if mode == ViewMode::Table {
                // And the first move, which is two more.
                let moves = headed.iter().any(|planned| planned.moving);
                assert_eq!(moves, most >= room + 2, "{what}");
            }
            let (_, outcome) = commit(&session, &plan, most, limit, &mut view.published());
            outcome.unwrap();
            assert!(!held(&session));
            let order = |rows: &[Row]| rows.iter().map(|row| row.item_id).collect::<Vec<_>>();
            assert_eq!(order(&view.rows), order(&target), "{what}");
            assert!(view.rows.iter().all(|row| row.recorded == Some(false)));
        }
    }

    /// PX-009: one row that changes place moves alone, inside one transaction,
    /// carrying its new value; the rows it passed are not touched.
    #[test]
    fn one_row_that_changes_place_moves_alone() {
        let session = srui_sessiond::Session::mint();
        let (view, _) = ProcessView::start(&session, &mut Numbered(6)).unwrap();
        let mut target = view.rows.clone();
        let mut last = target.remove(5);
        last.value = Value::String("changed".into());
        target.insert(1, last.clone());
        let moves = plan_moves(
            &view.rows,
            &target,
            1_000,
            1_000,
            MAX_TRANSACTION_PAYLOAD_BYTES,
        );
        assert_eq!(moves.plan.len(), 2);
        assert!(moves.plan[0].joins_next && !moves.plan[1].joins_next);
        assert!(matches!(&moves.plan[0].effect, Effect::Delete(ids) if ids == &[last.item_id]));
        assert!(
            matches!(&moves.plan[1].effect, Effect::Insert(1, rows) if rows == &[last.clone()])
        );
        assert_eq!(moves.rows, target);
        // Nothing left for the refresh diff to send: the move carried the value.
        assert!(diff(&moves.rows, &target, 1_000, MAX_TRANSACTION_PAYLOAD_BYTES).is_empty());
        // And rows that need no move plan nothing at all.
        assert!(plan_moves(
            &view.rows,
            &view.rows,
            1_000,
            1_000,
            MAX_TRANSACTION_PAYLOAD_BYTES
        )
        .plan
        .is_empty());
    }
}

/// PX-018, verification of Codex review round 1: what a plan that does not
/// commit leaves of the server's disclosure mirror and inspector, through
/// the test-only [`commit_fault`] seam, and the reveal rule's exact scope.
#[cfg(test)]
mod disclosure_commit_tests {
    use super::*;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuInterval, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };

    /// The one client these tests report from.
    const CLIENT: &[u8] = b"disclosure-client";

    struct Family(Vec<ProcessRecord>);

    impl Family {
        fn new(records: &[(u32, &str, u32, u64)]) -> Self {
            Self(
                records
                    .iter()
                    .map(|&(pid, name, parent, started)| ProcessRecord {
                        state: crate::source::STATE_NOT_COLLECTED,
                        lineage: Lineage::new(parent, started),
                        owner: OWNER_NOT_COLLECTED,
                        key: ProcessKey {
                            source: SourceId("disclosure-fixture".into()),
                            host: Observed::Known(HostId("h".into())),
                            boot: Observed::Known(BootId("b".into())),
                            pid_namespace: Observed::Known(PidNamespaceId(1)),
                            pid: Observed::Known(pid),
                            creation: CreationToken::Opaque(format!("{name}-{pid}")),
                            thread: None,
                        },
                        kind: crate::source::KIND_NOT_COLLECTED,
                        display_name: DisplayName::from(name),
                        resident: Observed::Known(4096),
                        cpu: CpuUsage::Measured(CpuInterval {
                            ticks: u64::from(pid),
                            ticks_per_second: 100,
                            elapsed: Duration::from_secs(1),
                        }),
                    })
                    .collect(),
            )
        }

        fn reparent(&mut self, pid: u32, parent: u32) {
            for record in &mut self.0 {
                if record.key.pid == Observed::Known(pid) {
                    if let Observed::Known(started) = record.lineage.started {
                        record.lineage = Lineage::new(parent, started);
                    }
                }
            }
        }
    }

    impl ProcessSource for Family {
        fn status_text(&self) -> &str {
            "Read-only · Disclosure fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            ProcessSnapshot {
                source: SourceId("disclosure-fixture".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records: self.0.clone(),
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    fn tree(source: &mut Family) -> (Session, ProcessView) {
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, source).unwrap();
        view.set_view(&session, Some(true)).unwrap();
        (session, view)
    }

    fn item(view: &ProcessView, pid: u32) -> ItemId {
        view.rows
            .iter()
            .find(|row| row.key.pid == Observed::Known(pid))
            .map(|row| row.item_id)
            .unwrap_or_else(|| panic!("PID {pid} is shown"))
    }

    fn collapse(session: &Session, view: &mut ProcessView, pid: u32) {
        let item = item(view, pid);
        view.expansion_changed(session, CLIENT, TREE, item, false)
            .unwrap();
        assert!(
            view.collapsed_by(CLIENT).contains(&item),
            "PID {pid} collapsed"
        );
    }

    #[test]
    fn the_fault_seam_fails_exactly_the_armed_transaction() {
        let mut source = Family::new(&[(10, "alpha", 0, 10), (11, "beta", 10, 11)]);
        let (session, mut view) = tree(&mut source);
        let revision = session.current_revision();
        let armed = commit_fault::arm(0);
        assert!(view.set_view(&session, Some(false)).is_err());
        assert_eq!(session.current_revision(), revision, "nothing committed");
        assert_eq!(view.view_mode(), ViewMode::Tree);
        drop(armed);
        view.set_view(&session, Some(false)).unwrap();
        assert_eq!(view.view_mode(), ViewMode::Table);
    }

    /// F1: a reparent that keeps the preorder's item IDs in place
    /// (`[alpha, beta, xray]` both before and after `xray` moves under the
    /// collapsed `alpha`) and does not commit leaves the mirror and the
    /// inspector as they were: the client still shows `xray` selected.
    #[test]
    fn a_failed_reparent_that_keeps_the_preorder_ids_restores_the_inspector() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (30, "xray", 0, 60),
        ]);
        let (session, mut view) = tree(&mut source);
        let xray = item(&view, 30);
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TREE,
            Some(xray),
        )
        .unwrap();
        collapse(&session, &mut view, 10);
        assert_eq!(view.inspector().selected(), Some(xray));
        let before: Vec<ItemId> = view.item_ids();
        source.reparent(30, 10);
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.item_ids(), before, "the preorder's IDs are the same");
        assert_eq!(
            view.inspector().selected(),
            Some(xray),
            "the client still shows xray selected"
        );
        assert!(view.collapsed_by(CLIENT).contains(&item(&view, 10)));
        // The next sample commits, and hides xray then.
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.inspector().selected(), None);
    }

    /// F2: re-promoting the match already promoted (Go to PID again, after
    /// the user collapsed its parent) that does not commit leaves the parent
    /// collapsed in the mirror, as on the client.
    #[test]
    fn a_failed_repromotion_of_the_same_match_keeps_its_parent_collapsed() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (30, "xray", 0, 60),
        ]);
        let (session, mut view) = tree(&mut source);
        let alpha = item(&view, 10);
        let beta = item(&view, 11);
        view.jump_to_pid(&session, "11").unwrap();
        assert_eq!(view.promoted_selection(), Some(beta));
        collapse(&session, &mut view, 10);
        {
            let _armed = commit_fault::arm(0);
            assert!(view.go_to_pid(&session).is_err());
        }
        assert_eq!(
            view.promoted_selection(),
            Some(beta),
            "still the old promotion"
        );
        assert!(
            view.collapsed_by(CLIENT).contains(&alpha),
            "the client keeps alpha collapsed"
        );
        // When the promotion commits, alpha is revealed.
        view.go_to_pid(&session).unwrap();
        assert!(!view.collapsed_by(CLIENT).contains(&alpha));
    }

    /// A view switch that does not commit (`republish_in`, with no entry
    /// before the switch's rows) leaves the mirror and the inspector as they
    /// were: the client still shows the tree, `alpha` collapsed and `xray`
    /// selected.
    #[test]
    fn a_failed_switch_away_from_the_tree_keeps_the_mirror_and_the_inspector() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (30, "xray", 0, 60),
        ]);
        let (session, mut view) = tree(&mut source);
        let alpha = item(&view, 10);
        let xray = item(&view, 30);
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TREE,
            Some(xray),
        )
        .unwrap();
        collapse(&session, &mut view, 10);
        {
            let _armed = commit_fault::arm(0);
            assert!(view.set_view(&session, Some(false)).is_err());
        }
        assert_eq!(view.view_mode(), ViewMode::Tree);
        assert!(
            view.collapsed_by(CLIENT).contains(&alpha),
            "the client keeps alpha collapsed"
        );
        assert_eq!(view.inspector().selected(), Some(xray));
        // The switch that commits starts the table with nothing collapsed.
        view.set_view(&session, Some(false)).unwrap();
        assert!(view.collapsed_by(CLIENT).is_empty());
        assert_eq!(view.inspector().selected(), Some(xray));
    }

    /// A filter republish that does not commit leaves the mirror and the
    /// inspector as they were, although it would have pruned the collapsed
    /// `rho` it hides and cleared the inspector for the `xray` it moves
    /// under the collapsed `alpha`.
    #[test]
    fn a_failed_filter_republish_keeps_the_mirror_and_the_inspector() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (12, "mid", 10, 12),
            (13, "xray", 12, 13),
            (20, "rho", 0, 20),
            (21, "sigma", 20, 21),
        ]);
        let (session, mut view) = tree(&mut source);
        view.set_filter(&session, "alpha | beta | xray | rho | sigma")
            .unwrap();
        let alpha = item(&view, 10);
        let rho = item(&view, 20);
        let xray = item(&view, 13);
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TREE,
            Some(xray),
        )
        .unwrap();
        collapse(&session, &mut view, 10);
        collapse(&session, &mut view, 20);
        let both: HashSet<ItemId> = [alpha, rho].into_iter().collect();
        assert_eq!(
            view.inspector().selected(),
            Some(xray),
            "xray is a shown root"
        );
        {
            // The filter's pending status commits first; its republish fails.
            let _armed = commit_fault::arm(1);
            assert!(view
                .set_filter(&session, "alpha | beta | mid | xray")
                .is_err());
        }
        assert_eq!(view.collapsed_by(CLIENT), both, "nothing pruned");
        assert_eq!(view.inspector().selected(), Some(xray), "nothing cleared");
        // The filter that commits hides rho and puts xray under alpha.
        view.set_filter(&session, "alpha | beta | mid | xray")
            .unwrap();
        assert_eq!(view.collapsed_by(CLIENT), [alpha].into_iter().collect());
        assert_eq!(view.inspector().selected(), None);
    }

    /// The reveal opens exactly the collapsed items whose subtree holds the
    /// match, at every level, and no collapsed sibling or other root.
    #[test]
    fn a_reveal_opens_only_the_collapsed_ancestors_of_its_match() {
        let mut source = Family::new(&[
            (1, "a", 0, 1),
            (2, "b", 1, 2),
            (3, "c", 2, 3),
            (4, "match", 3, 4),
            (5, "s", 1, 5),
            (6, "t", 5, 6),
            (7, "r", 0, 7),
            (8, "u", 7, 8),
        ]);
        let (session, mut view) = tree(&mut source);
        for pid in [3, 2, 5, 1, 7] {
            collapse(&session, &mut view, pid);
        }
        view.jump_to_pid(&session, "4").unwrap();
        let open: HashSet<ItemId> = [item(&view, 5), item(&view, 7)].into_iter().collect();
        assert_eq!(
            view.collapsed_by(CLIENT),
            open,
            "only the match's ancestors opened"
        );
    }

    /// Verification note V5-I1: a promotion that does not commit leaves the
    /// inspector on the selection the clients still show, not on the match
    /// its requester's restored mirror hides.
    #[test]
    fn a_failed_promotion_keeps_the_inspector_on_the_shown_selection() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (30, "xray", 0, 60),
        ]);
        let (session, mut view) = tree(&mut source);
        let alpha = item(&view, 10);
        let xray = item(&view, 30);
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TREE,
            Some(xray),
        )
        .unwrap();
        collapse(&session, &mut view, 10);
        view.set_pid_input(&session, "11").unwrap();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.go_to_pid_from(&session, CLIENT).is_err());
        }
        assert!(view.collapsed_by(CLIENT).contains(&alpha));
        assert_eq!(view.inspector().selected(), Some(xray), "still xray");
        // The promotion that commits selects beta and reveals it.
        view.go_to_pid_from(&session, CLIENT).unwrap();
        assert_eq!(view.inspector().selected(), Some(item(&view, 11)));
        assert!(view.collapsed_by(CLIENT).is_empty());
    }

    /// Another client instance, for the tests that need two.
    const OTHER: &[u8] = b"disclosure-other-client";

    /// Verification V6-L1 (N9): a promotion that does not commit records no
    /// reveal, so a delayed collapse above its match, which the client keeps
    /// because it never received the promotion, is mirrored.
    #[test]
    fn a_failed_promotion_records_no_reveal() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (30, "xray", 0, 60),
        ]);
        let (session, mut view) = tree(&mut source);
        let alpha = item(&view, 10);
        let xray = item(&view, 30);
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TREE,
            Some(xray),
        )
        .unwrap();
        view.set_pid_input(&session, "11").unwrap();
        let before = session.current_revision();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.go_to_pid_from(&session, CLIENT).is_err());
        }
        view.expansion_changed_at(&session, CLIENT, TREE, alpha, false, before)
            .unwrap();
        assert!(
            view.collapsed_by(CLIENT).contains(&alpha),
            "the client keeps alpha collapsed"
        );
    }

    /// Verification V6-L1 (N12): a promotion that does not commit puts back
    /// the selection's holder too, so the requester's collapse cannot hide
    /// the other client's selection the inspector still describes.
    #[test]
    fn a_failed_promotion_restores_the_holder() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (12, "gamma", 10, 12),
        ]);
        let (session, mut view) = tree(&mut source);
        let gamma = item(&view, 12);
        view.select_item_in(
            &session,
            OTHER,
            session.current_revision(),
            TREE,
            Some(gamma),
        )
        .unwrap();
        view.set_pid_input(&session, "11").unwrap();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.go_to_pid_from(&session, CLIENT).is_err());
        }
        assert_eq!(view.inspector().selected(), Some(gamma));
        collapse(&session, &mut view, 10);
        assert_eq!(
            view.inspector().selected(),
            Some(gamma),
            "this client's collapse never hides the other client's selection"
        );
    }

    /// Verification V6-L1 (N14): only an item whose subtree holds the match
    /// is undone; a delayed collapse of an unrelated parent that comes before
    /// the match in preorder is mirrored.
    #[test]
    fn a_delayed_collapse_of_a_parent_before_the_match_is_mirrored() {
        let mut source = Family::new(&[
            (10, "alpha", 0, 10),
            (11, "beta", 10, 11),
            (20, "delta", 0, 20),
            (21, "echo", 20, 21),
        ]);
        let (session, mut view) = tree(&mut source);
        let alpha = item(&view, 10);
        view.set_pid_input(&session, "21").unwrap();
        let before = session.current_revision();
        view.go_to_pid_from(&session, CLIENT).unwrap();
        view.expansion_changed_at(&session, CLIENT, TREE, alpha, false, before)
            .unwrap();
        assert!(
            view.collapsed_by(CLIENT).contains(&alpha),
            "alpha does not hold echo"
        );
    }

    /// Codex review round 4: the per-client mirror is bounded. A client with
    /// nothing collapsed holds no entry; past [`MAX_DISCLOSURE_CLIENTS`] the
    /// least recently reporting client is evicted (and mirrored all
    /// expanded); leaving the tree forgets every client.
    #[test]
    fn the_per_client_mirror_is_bounded_and_closed() {
        let mut source = Family::new(&[(10, "alpha", 0, 10), (11, "beta", 10, 11)]);
        let (session, mut view) = tree(&mut source);
        let alpha = item(&view, 10);
        let beta = item(&view, 11);
        let client = |index: usize| format!("client-{index}").into_bytes();
        for index in 0..MAX_DISCLOSURE_CLIENTS {
            view.expansion_changed(&session, &client(index), TREE, alpha, false)
                .unwrap();
        }
        assert_eq!(
            view.disclosure_clients(),
            MAX_DISCLOSURE_CLIENTS,
            "none evicted at the bound"
        );
        // The first client reports again, so the second is now the least
        // recently reporting one, and the next new client evicts it.
        view.expansion_changed(&session, &client(0), TREE, beta, false)
            .unwrap();
        view.expansion_changed(
            &session,
            &client(MAX_DISCLOSURE_CLIENTS),
            TREE,
            alpha,
            false,
        )
        .unwrap();
        assert_eq!(view.disclosure_clients(), MAX_DISCLOSURE_CLIENTS);
        assert!(
            view.collapsed_by(&client(1)).is_empty(),
            "the least recently reporting evicted"
        );
        assert_eq!(
            view.collapsed_by(&client(0)),
            HashSet::from([alpha, beta]),
            "a client that reported again is kept"
        );
        assert!(view.collapsed_by(&client(2)).contains(&alpha));
        let last = client(MAX_DISCLOSURE_CLIENTS);
        assert!(view.collapsed_by(&last).contains(&alpha));
        // Expanding its last collapsed item drops the client's entry.
        view.expansion_changed(&session, &last, TREE, alpha, true)
            .unwrap();
        assert_eq!(view.disclosure_clients(), MAX_DISCLOSURE_CLIENTS - 1);
        // An expansion from a client never mirrored adds nothing.
        view.expansion_changed(&session, b"never-collapsed", TREE, alpha, true)
            .unwrap();
        assert_eq!(view.disclosure_clients(), MAX_DISCLOSURE_CLIENTS - 1);
        view.set_view(&session, Some(false)).unwrap();
        assert_eq!(view.disclosure_clients(), 0);
    }
}

/// PX-019 on PX-018's disclosure mirror: what a thread request, or a sample
/// that hides a selected thread, leaves behind when its plan does not
/// commit, through the test-only [`commit_fault`] seam.
#[cfg(test)]
mod thread_commit_tests {
    use super::*;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SnapshotTime, SourceId, TaskKind, ThreadIdentity, ThreadRecords, ThreadScan, ThreadsSource,
        OWNER_NOT_COLLECTED,
    };

    /// The one client these tests report from (PX-018's per-client mirror).
    const CLIENT: &[u8] = b"thread-client";

    fn item(view: &ProcessView, pid: u32, tid: Option<u32>) -> ItemId {
        view.rows
            .iter()
            .find(|row| {
                row.key.pid == Observed::Known(pid)
                    && row.key.thread.as_ref().map(|thread| thread.tid) == tid
            })
            .map(|row| row.item_id)
            .unwrap_or_else(|| panic!("{pid}/{tid:?} is shown"))
    }

    fn threads_shown() -> (Session, ThreadsSource, ProcessView) {
        let session = Session::mint();
        let mut source = ThreadsSource::default();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        view.set_user_threads(&session, Some(true)).unwrap();
        view.refresh(&session, &mut source).unwrap();
        (session, source, view)
    }

    #[test]
    fn a_failed_hide_of_user_threads_keeps_the_setting_and_the_inspector() {
        let (session, _source, mut view) = threads_shown();
        let worker = item(&view, 200, Some(201));
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TABLE,
            Some(worker),
        )
        .unwrap();
        assert_eq!(view.inspector().selected(), Some(worker));
        {
            let _armed = commit_fault::arm(0);
            assert!(view.set_user_threads(&session, Some(false)).is_err());
        }
        assert!(
            view.threads_requested(),
            "the checkbox never changed on the client"
        );
        assert_eq!(
            view.inspector().selected(),
            Some(worker),
            "still selected there"
        );
        assert!(view.rows.iter().any(|row| row.item_id == worker));
        view.set_user_threads(&session, Some(false)).unwrap();
        assert!(!view.threads_requested());
        assert_eq!(view.inspector().selected(), None);
        assert!(view.rows.iter().all(|row| !row.key.is_thread()));
    }

    #[test]
    fn a_failed_hide_of_kernel_threads_keeps_the_setting() {
        let (session, _source, mut view) = threads_shown();
        let shown = view.item_ids();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.set_kernel_threads(&session, Some(false)).is_err());
        }
        assert!(view.thread_settings().kernel);
        assert_eq!(view.item_ids(), shown);
        view.set_kernel_threads(&session, Some(false)).unwrap();
        assert!(!view.thread_settings().kernel);
        assert_eq!(view.item_ids().len(), shown.len() - 2);
    }

    /// `p` with two threads, which a later sample moves under `q`.
    struct Movable {
        moved: bool,
    }

    impl Movable {
        fn process(pid: u32, name: &str, parent: u32) -> ProcessRecord {
            ProcessRecord {
                state: crate::source::STATE_NOT_COLLECTED,
                lineage: Lineage::new(parent, u64::from(pid)),
                owner: OWNER_NOT_COLLECTED,
                key: ProcessKey {
                    source: SourceId("movable-threads".into()),
                    host: Observed::Known(HostId("h".into())),
                    boot: Observed::Known(BootId("b".into())),
                    pid_namespace: Observed::Known(PidNamespaceId(1)),
                    pid: Observed::Known(pid),
                    creation: CreationToken::Opaque(format!("{name}-{pid}")),
                    thread: None,
                },
                display_name: DisplayName::from(name),
                resident: Observed::Known(4096),
                cpu: CpuUsage::WarmingUp,
                kind: Observed::Known(TaskKind::Process {
                    threads: Observed::Known(2),
                }),
            }
        }
    }

    impl ProcessSource for Movable {
        fn status_text(&self) -> &str {
            "Read-only · Movable thread fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let p = Self::process(20, "p", if self.moved { 10 } else { 1 });
            let mut read = ThreadRecords::with_limit(16);
            read.records = [(20, "p"), (21, "p-worker")]
                .into_iter()
                .map(|(tid, name)| ProcessRecord {
                    state: crate::source::STATE_NOT_COLLECTED,
                    key: ProcessKey {
                        thread: Some(ThreadIdentity {
                            tid,
                            creation: CreationToken::Opaque(format!("t{tid}")),
                        }),
                        ..p.key.clone()
                    },
                    display_name: DisplayName::from(name),
                    resident: Observed::Missing(crate::source::MissingReason::Unavailable),
                    kind: Observed::Known(TaskKind::Thread),
                    ..p.clone()
                })
                .collect();
            ProcessSnapshot {
                source: SourceId("movable-threads".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records: vec![
                    Self::process(1, "init", 0),
                    Self::process(10, "q", 1),
                    Self::process(11, "q-child", 10),
                    p,
                ],
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: ThreadScan::Read(read),
            }
        }
    }

    /// A sample that would move a selected thread, with its process, under a
    /// parent the client keeps collapsed and does not commit leaves the
    /// mirror and the inspector as they were; the one that commits clears
    /// the inspector. The thread rows are part of the rows the plan's
    /// `rows_end` waits for.
    #[test]
    fn a_failed_sample_that_would_hide_a_selected_thread_restores_the_inspector() {
        let session = Session::mint();
        let mut source = Movable { moved: false };
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        view.set_user_threads(&session, Some(true)).unwrap();
        view.refresh(&session, &mut source).unwrap();
        view.set_view(&session, Some(true)).unwrap();
        let worker = item(&view, 20, Some(21));
        let q = item(&view, 10, None);
        view.select_item_in(
            &session,
            CLIENT,
            session.current_revision(),
            TREE,
            Some(worker),
        )
        .unwrap();
        view.expansion_changed(&session, CLIENT, TREE, q, false)
            .unwrap();
        assert_eq!(view.inspector().selected(), Some(worker));
        source.moved = true;
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(
            view.inspector().selected(),
            Some(worker),
            "still shown there"
        );
        assert!(view.collapsed_by(CLIENT).contains(&q));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.inspector().selected(), None, "hidden under q now");
        assert!(view.collapsed_by(CLIENT).contains(&q));
        let depth = |row_item: ItemId| {
            view.rows
                .iter()
                .find(|row| row.item_id == row_item)
                .and_then(|row| row.tree.as_ref())
                .map(|place| place.depth)
        };
        assert_eq!(depth(worker), Some(3), "under p, under q");
    }
}

/// PX-020: the tag set never runs ahead of a commit. A tag request or a
/// sample whose tags status did not commit puts the set before back, through
/// the test-only [`commit_fault`] seam.
#[cfg(test)]
mod tag_commit_tests {
    use super::*;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuInterval, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };

    /// Records of (PID, name, parent PID, start tick); a name is part of the
    /// creation token, so a new name under an old PID is a new instance.
    struct Family(Vec<ProcessRecord>);

    impl Family {
        fn new(records: &[(u32, &str, u32, u64)]) -> Self {
            Self(
                records
                    .iter()
                    .map(|&(pid, name, parent, started)| ProcessRecord {
                        state: crate::source::STATE_NOT_COLLECTED,
                        lineage: Lineage::new(parent, started),
                        owner: OWNER_NOT_COLLECTED,
                        key: ProcessKey {
                            source: SourceId("tag-fixture".into()),
                            host: Observed::Known(HostId("h".into())),
                            boot: Observed::Known(BootId("b".into())),
                            pid_namespace: Observed::Known(PidNamespaceId(1)),
                            pid: Observed::Known(pid),
                            creation: CreationToken::Opaque(format!("{name}-{started}")),
                            thread: None,
                        },
                        kind: crate::source::KIND_NOT_COLLECTED,
                        display_name: DisplayName::from(name),
                        resident: Observed::Known(4096),
                        cpu: CpuUsage::Measured(CpuInterval {
                            ticks: u64::from(pid),
                            ticks_per_second: 100,
                            elapsed: Duration::from_secs(1),
                        }),
                    })
                    .collect(),
            )
        }
    }

    impl ProcessSource for Family {
        fn status_text(&self) -> &str {
            "Read-only · Tag fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            ProcessSnapshot {
                source: SourceId("tag-fixture".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records: self.0.clone(),
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    fn item(view: &ProcessView, pid: u32) -> ItemId {
        view.rows
            .iter()
            .find(|row| row.key.pid == Observed::Known(pid))
            .map(|row| row.item_id)
            .unwrap_or_else(|| panic!("PID {pid} is shown"))
    }

    fn select(session: &Session, view: &mut ProcessView, pid: u32) {
        let item = item(view, pid);
        view.select_item(session, b"tag-commit-client", Some(item))
            .unwrap();
    }

    fn tagged_pids(view: &ProcessView) -> Vec<u32> {
        let mut pids: Vec<u32> = view
            .rows
            .iter()
            .filter(|row| row.tagged)
            .filter_map(|row| match row.key.pid {
                Observed::Known(pid) => Some(pid),
                Observed::Missing(_) => None,
            })
            .collect();
        pids.sort_unstable();
        pids
    }

    fn family() -> Family {
        Family::new(&[(1, "init", 0, 1), (10, "build", 1, 10), (11, "cc", 10, 11)])
    }

    #[test]
    fn a_failed_tag_request_keeps_the_set_and_the_status() {
        let mut source = family();
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        select(&session, &mut view, 10);
        let status = view.tags_status().to_string();
        let revision = session.current_revision();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.request_tags(&session, TagRequest::Toggle).is_err());
        }
        assert_eq!(session.current_revision(), revision, "nothing committed");
        assert_eq!(view.tags().tagged(), 0, "the set did not run ahead");
        assert_eq!(view.tags_status(), status);
        assert!(tagged_pids(&view).is_empty());
        // The same request, committed, tags; a failed descendants request
        // then leaves exactly that.
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        assert_eq!(tagged_pids(&view), [10]);
        let generation = view.tags().generation();
        {
            let _armed = commit_fault::arm(0);
            assert!(view
                .request_tags(&session, TagRequest::Descendants)
                .is_err());
        }
        assert_eq!(view.tags().tagged(), 1);
        assert_eq!(view.tags().generation(), generation);
        assert_eq!(tagged_pids(&view), [10]);
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        assert_eq!(tagged_pids(&view), [10, 11]);
    }

    #[test]
    fn a_failed_clear_keeps_every_tag() {
        let mut source = family();
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        select(&session, &mut view, 1);
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        assert_eq!(tagged_pids(&view), [1, 10, 11]);
        {
            let _armed = commit_fault::arm(0);
            assert!(view.request_tags(&session, TagRequest::Clear).is_err());
        }
        assert_eq!(view.tags().tagged(), 3);
        assert_eq!(tagged_pids(&view), [1, 10, 11]);
        assert!(view.tags_status().starts_with("Tags: 3 tagged"));
        view.request_tags(&session, TagRequest::Clear).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert!(tagged_pids(&view).is_empty());
    }

    /// PX-021: a sample in which the selected process exited records its
    /// tombstone even when nothing commits, since that is what the server
    /// knows; the client keeps the lines it holds, and the next publication
    /// shows the tombstone, with the last-observed time of the scan that last
    /// listed it.
    #[test]
    fn a_failed_sample_records_the_tombstone_and_the_next_publication_shows_it() {
        let mut source = family();
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        select(&session, &mut view, 11);
        let live = view.inspector_view().status.clone();
        source
            .0
            .retain(|record| record.key.pid != Observed::Known(11));
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.last_seen().len(), 1);
        assert_eq!(
            view.inspector_view().status,
            live,
            "nothing reached the client"
        );
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(
            view.inspector_view().status,
            "Selected process: PID 11 · cc · exited: a scan that accounts for its PID no longer lists it · last observed 1970-01-01 00:00:00 UTC; a historical record: no action applies to it"
        );
        assert_eq!(view.last_seen().len(), 1);
    }

    /// PX-021: a Clear tags that did not commit keeps the historical tags,
    /// which are tombstones, as well as the live ones.
    #[test]
    fn a_failed_clear_keeps_the_historical_tags() {
        let mut source = family();
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        select(&session, &mut view, 11);
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        select(&session, &mut view, 1);
        source
            .0
            .retain(|record| record.key.pid != Observed::Known(11));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.historical_tags(), ["PID 11 · cc"]);
        let status = view.tags_status().to_string();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.request_tags(&session, TagRequest::Clear).is_err());
        }
        assert_eq!(view.historical_tags(), ["PID 11 · cc"]);
        assert_eq!(view.tags_status(), status);
        view.request_tags(&session, TagRequest::Clear).unwrap();
        assert!(view.historical_tags().is_empty());
        assert!(view
            .tags_status()
            .ends_with("Cleared 0 tags and 1 historical; the selection is unchanged"));
        // No longer tagged, selected or followed: the next sample drops it.
        view.refresh(&session, &mut source).unwrap();
        assert!(view.last_seen().is_empty());
    }

    /// A sample in which a tagged process ended and that did not commit
    /// leaves the tag live: the client still shows the row, tagged. The next
    /// sample that commits makes it historical.
    #[test]
    fn a_failed_sample_keeps_an_ended_process_tagged_until_one_commits() {
        let mut source = family();
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        select(&session, &mut view, 11);
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        let status = view.tags_status().to_string();
        source
            .0
            .retain(|record| record.key.pid != Observed::Known(11));
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.tags().tagged(), 1, "the set did not run ahead");
        assert_eq!(view.historical_tags().len(), 0);
        assert_eq!(view.tags_status(), status);
        assert_eq!(tagged_pids(&view), [11], "the client still shows it tagged");
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert_eq!(view.historical_tags(), ["PID 11 · cc"]);
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 1 historical: PID 11 · cc exited, last observed 1970-01-01 00:00:00 UTC"),
            "{}",
            view.tags_status()
        );
        assert!(tagged_pids(&view).is_empty());
    }
}

/// PX-021 correction round 2: a historical tag made live again by a sample
/// that never committed its tags status is historical again, and the next
/// committed sample makes it live.
#[cfg(test)]
mod retag_commit_tests {
    use super::*;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SkippedRecords, SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };

    const CLIENT: &[u8] = b"retag-client";

    fn record(pid: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(if pid == 1 { 0 } else { 1 }, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("retag-fixture".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    /// Steps of (records, unenumerable), the last repeated.
    struct Steps(Vec<(Vec<ProcessRecord>, bool)>, usize);

    impl ProcessSource for Steps {
        fn status_text(&self) -> &str {
            "Read-only · Retag fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let (records, unenumerable) = self.0[self.1.min(self.0.len() - 1)].clone();
            self.1 += 1;
            ProcessSnapshot {
                source: SourceId("retag-fixture".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records,
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: if unenumerable {
                    Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new())
                } else {
                    Completeness::Complete
                },
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    #[test]
    fn a_failed_sample_that_would_retag_keeps_the_tag_historical_until_one_commits() {
        let all = || {
            vec![
                record(1, "init"),
                record(300, "worker"),
                record(301, "other"),
            ]
        };
        let mut source = Steps(
            vec![
                (all(), false),
                (
                    vec![record(1, "init"), record(400, "new"), record(401, "newer")],
                    true,
                ),
                (all(), false),
            ],
            0,
        );
        let session = Session::mint();
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_published_limit(3);
        let item = |view: &ProcessView, pid: u32| {
            view.rows
                .iter()
                .find(|row| row.key.pid == Observed::Known(pid))
                .map(|row| row.item_id)
        };
        view.select_item(&session, CLIENT, item(&view, 300))
            .unwrap();
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        view.select_item(&session, CLIENT, item(&view, 1)).unwrap();
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.historical_tags(), ["PID 300 · worker"]);
        let status = view.tags_status().to_string();
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.tags().tagged(), 0, "the set did not run ahead");
        assert_eq!(
            view.historical_tags(),
            ["PID 300 · worker"],
            "historical again"
        );
        assert_eq!(view.tags_status(), status);
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 1);
        assert!(view.historical_tags().is_empty());
        assert!(view
            .rows
            .iter()
            .any(|row| row.tagged && row.key.pid == Observed::Known(300)));
        assert!(view
            .tags_status()
            .starts_with("Tags: 1 tagged · Tagged again: PID 300 · worker"));
    }
}

/// PX-021 correction round 3 (G2): follow watches a record. Turned on for a
/// row a failed commit left on the client after its process left, it stays
/// on it when a collapse clears the inspector; the next sample keeps the
/// record, and follow stops saying the process exited.
#[cfg(test)]
mod follow_watch_tests {
    use super::*;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };

    const CLIENT: &[u8] = b"follow-watch-client";

    fn record(pid: u32, parent: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(parent, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("follow-watch".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    struct Steps(Vec<Vec<ProcessRecord>>, usize);

    impl ProcessSource for Steps {
        fn status_text(&self) -> &str {
            "Read-only · Follow-watch fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let records = self.0[self.1.min(self.0.len() - 1)].clone();
            self.1 += 1;
            ProcessSnapshot {
                source: SourceId("follow-watch".into()),
                sampled_at: SnapshotTime(
                    SystemTime::UNIX_EPOCH + Duration::from_secs(self.1 as u64),
                ),
                records,
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    #[test]
    fn a_record_only_follow_watches_survives_the_next_sample() {
        let all = vec![
            record(1, 0, "init"),
            record(200, 1, "parent"),
            record(300, 200, "worker"),
        ];
        let after = vec![record(1, 0, "init"), record(200, 1, "parent")];
        let mut source = Steps(vec![all, after], 0);
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        view.set_view(&session, Some(true)).unwrap();
        let item = |view: &ProcessView, pid: u32| {
            view.rows
                .iter()
                .find(|row| row.key.pid == Observed::Known(pid))
                .map(|row| row.item_id)
        };
        let worker = item(&view, 300).unwrap();
        let parent = item(&view, 200).unwrap();
        view.select_item(&session, CLIENT, Some(worker)).unwrap();
        // The sample in which 300 exits never reaches the client.
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(item(&view, 300), Some(worker), "the client still shows it");
        assert_eq!(view.last_seen().len(), 1);
        view.select_item(&session, CLIENT, Some(worker)).unwrap();
        view.set_follow(&session, Some(true)).unwrap();
        assert_eq!(view.follow().following(), Some(worker));
        // A collapse hides it: the inspector is cleared, follow stays on it.
        view.expansion_changed(&session, CLIENT, TREE, parent, false)
            .unwrap();
        assert!(view.inspector().selected().is_none());
        assert_eq!(view.follow().following(), Some(worker));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.last_seen().len(), 1, "follow watched the record");
        assert!(
            view.follow_view()
                .status
                .starts_with("Follow stopped: PID 300 · worker exited · "),
            "{}",
            view.follow_view().status
        );
    }

    /// Merge with main (PX-017-G02): a user deselect is not a collapse. It
    /// stops follow, so the record follow alone watched goes at the next
    /// sample.
    #[test]
    fn a_user_deselect_releases_a_record_only_follow_watches() {
        let all = vec![
            record(1, 0, "init"),
            record(200, 1, "parent"),
            record(300, 200, "worker"),
        ];
        let after = vec![record(1, 0, "init"), record(200, 1, "parent")];
        let mut source = Steps(vec![all, after], 0);
        let session = Session::mint();
        let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
        let worker = view
            .rows
            .iter()
            .find(|row| row.key.pid == Observed::Known(300))
            .map(|row| row.item_id)
            .unwrap();
        view.select_item(&session, CLIENT, Some(worker)).unwrap();
        // The sample in which 300 exits never reaches the client.
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.last_seen().len(), 1);
        view.select_item(&session, CLIENT, Some(worker)).unwrap();
        view.set_follow(&session, Some(true)).unwrap();
        assert_eq!(view.follow().following(), Some(worker));
        view.clear_selection_in(&session, CLIENT, session.current_revision(), crate::TABLE)
            .unwrap();
        assert!(view.inspector().selected().is_none());
        assert_eq!(view.follow().following(), None);
        assert_eq!(
            view.follow_view().status,
            crate::follow::SELECTION_CLEARED_FOLLOW_STATUS
        );
        view.refresh(&session, &mut source).unwrap();
        assert!(view.last_seen().is_empty(), "nothing watches the record");
    }
}

/// Codex review round (PR #107), `PRRT_kwDOUG_6uM62qN_6`: a tags status that
/// an unreadable scan could not publish after a historical tag aged out is
/// published by the next unreadable scan, not left naming a record the
/// server no longer keeps.
#[cfg(test)]
mod expiry_publish_tests {
    use super::*;
    use crate::lastseen::MAX_TOMBSTONE_AGE;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SkippedRecords, SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };
    use std::sync::Mutex;

    const CLIENT: &[u8] = b"expiry-publish-client";

    fn record(pid: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(if pid == 1 { 0 } else { 1 }, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("expiry-publish".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    /// Steps of records, the last repeated; an empty step is a scan that
    /// could not read the process list.
    struct Steps(Vec<Vec<ProcessRecord>>, usize);

    impl ProcessSource for Steps {
        fn status_text(&self) -> &str {
            "Read-only · Expiry-publish fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let records = self.0[self.1.min(self.0.len() - 1)].clone();
            self.1 += 1;
            let unreadable = records.is_empty();
            ProcessSnapshot {
                source: SourceId("expiry-publish".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records,
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: if unreadable {
                    Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new())
                } else {
                    Completeness::Complete
                },
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    #[derive(Debug, Default)]
    struct Clock(Mutex<Duration>);

    impl MonotonicClock for Clock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }

    #[test]
    fn an_unpublished_tag_expiry_is_published_by_the_next_unreadable_scan() {
        let clock = Arc::new(Clock::default());
        let mut source = Steps(
            vec![
                vec![record(1, "init"), record(300, "worker")],
                vec![record(1, "init")],
                Vec::new(),
            ],
            0,
        );
        let session = Session::mint();
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(clock.clone());
        let item = |view: &ProcessView, pid: u32| {
            view.rows
                .iter()
                .find(|row| row.key.pid == Observed::Known(pid))
                .map(|row| row.item_id)
        };
        view.select_item(&session, CLIENT, item(&view, 300))
            .unwrap();
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        view.select_item(&session, CLIENT, item(&view, 1)).unwrap();
        view.refresh(&session, &mut source).unwrap();
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 1 historical: PID 300 · worker exited"),
            "{}",
            view.tags_status()
        );
        *clock.0.lock().unwrap() = MAX_TOMBSTONE_AGE;
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert!(view.last_seen().is_empty(), "the record aged out");
        assert!(
            view.tags_status().contains("PID 300 · worker exited"),
            "the client still holds the old status: {}",
            view.tags_status()
        );
        view.refresh(&session, &mut source).unwrap();
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 1 historical, forgotten"),
            "{}",
            view.tags_status()
        );
    }
}

/// Verification of the Codex review round (PR #107), G1 and G2: the tag
/// counts a change that republishes no row states the tags status with are
/// those of the rows the client holds. They follow a sample or a republish
/// whose rows reached the client, and never one whose commit failed.
#[cfg(test)]
mod tag_counts_commit_tests {
    use super::*;
    use crate::catalogue::ProcessField;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SkippedRecords, SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };

    const CLIENT: &[u8] = b"tag-counts-client";
    const BEYOND: &str = "1 beyond the publishable size limit";

    fn record(pid: u32, parent: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(parent, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("tag-counts".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    fn usual() -> Vec<ProcessRecord> {
        vec![
            record(1, 0, "init"),
            record(10, 1, "a"),
            record(20, 1, "b"),
            record(30, 10, "c"),
            record(40, 0, "solo"),
            record(50, 0, "solo2"),
        ]
    }

    /// `records` while readable; an unreadable scan reads no process list.
    struct Source {
        records: Vec<ProcessRecord>,
        unreadable: bool,
        scans: u64,
    }

    impl ProcessSource for Source {
        fn status_text(&self) -> &str {
            "Read-only · Tag-counts fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            self.scans += 1;
            ProcessSnapshot {
                source: SourceId("tag-counts".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(self.scans)),
                records: if self.unreadable {
                    Vec::new()
                } else {
                    self.records.clone()
                },
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: if self.unreadable {
                    Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new())
                } else {
                    Completeness::Complete
                },
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    fn pids(view: &ProcessView) -> Vec<u32> {
        view.rows
            .iter()
            .filter_map(|row| match row.key.pid {
                Observed::Known(pid) => Some(pid),
                Observed::Missing(_) => None,
            })
            .collect()
    }

    /// A view at row limit 3 over `usual()`, with PID 20 tagged.
    fn start() -> (Session, ProcessView, Source) {
        let session = Session::mint();
        let mut source = Source {
            records: usual(),
            unreadable: false,
            scans: 0,
        };
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_published_limit(3);
        view.refresh(&session, &mut source).unwrap();
        let item = view
            .rows
            .iter()
            .find(|row| row.key.pid == Observed::Known(20))
            .map(|row| row.item_id);
        assert!(item.is_some(), "20 is shown in {:?}", pids(&view));
        view.select_item(&session, CLIENT, item).unwrap();
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        assert_eq!(view.tags().tagged(), 1);
        (session, view, source)
    }

    /// An unreadable scan, then the tags status the client holds.
    fn unreadable_scan(session: &Session, view: &mut ProcessView, source: &mut Source) -> String {
        source.unreadable = true;
        view.refresh(session, source).unwrap();
        source.unreadable = false;
        view.tags_status().to_string()
    }

    /// Sorts by PID descending, so 20 is beyond the limit of 3.
    fn sort_20_out(session: &Session, view: &mut ProcessView) {
        view.click_sort(session, ProcessField::Pid).unwrap();
        if pids(view).contains(&20) {
            view.click_sort(session, ProcessField::Pid).unwrap();
        }
        assert!(!pids(view).contains(&20), "{:?}", pids(view));
    }

    /// G1 (a): a Clear whose commit fails puts the set back, and the client
    /// keeps its rows and status; the next unreadable scan states that status.
    #[test]
    fn a_failed_clear_leaves_the_counts_of_the_rows_the_client_holds() {
        let (session, mut view, mut source) = start();
        sort_20_out(&session, &mut view);
        let before = view.tags_status().to_string();
        assert!(before.contains(BEYOND), "{before}");
        {
            let _armed = commit_fault::arm(0);
            assert!(view.request_tags(&session, TagRequest::Clear).is_err());
        }
        assert_eq!(view.tags().tagged(), 1, "the set was put back");
        assert_eq!(view.tags_status(), before);
        assert_eq!(unreadable_scan(&session, &mut view, &mut source), before);
    }

    /// G1 (b): a switch to the tree whose commit fails leaves the table
    /// shown; the next unreadable scan states the table's tags status.
    #[test]
    fn a_failed_view_switch_leaves_the_counts_of_the_rows_the_client_holds() {
        let (session, mut view, mut source) = start();
        let rows = pids(&view);
        let before = view.tags_status().to_string();
        assert!(!before.contains(BEYOND), "{before}");
        {
            let _armed = commit_fault::arm(0);
            assert!(view.set_view(&session, Some(true)).is_err());
        }
        assert_eq!(view.mode, ViewMode::Table);
        assert_eq!(pids(&view), rows);
        assert_eq!(unreadable_scan(&session, &mut view, &mut source), before);
    }

    /// G2 (the sample's write): a readable scan in which a newcomer pushes
    /// the tagged row beyond the limit; the next unreadable scan keeps saying
    /// so.
    #[test]
    fn a_sample_that_moves_a_tag_beyond_the_limit_sets_the_counts() {
        let (session, mut view, mut source) = start();
        assert!(!view.tags_status().contains(BEYOND));
        source.records.insert(1, record(5, 1, "newcomer"));
        view.refresh(&session, &mut source).unwrap();
        assert!(!pids(&view).contains(&20), "{:?}", pids(&view));
        let status = view.tags_status().to_string();
        assert!(status.contains(BEYOND), "{status}");
        assert_eq!(unreadable_scan(&session, &mut view, &mut source), status);
    }

    /// H1: a readable sample whose commit fails leaves the client with its
    /// rows and status; the next unreadable scan states that status, not the
    /// failed sample's counts.
    #[test]
    fn a_failed_sample_leaves_the_counts_of_the_rows_the_client_holds() {
        let (session, mut view, mut source) = start();
        let rows = pids(&view);
        let before = view.tags_status().to_string();
        assert!(!before.contains(BEYOND), "{before}");
        source.records.insert(1, record(5, 1, "newcomer"));
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.tags_status(), before);
        assert_eq!(pids(&view), rows, "the client still shows 20");
        assert_eq!(unreadable_scan(&session, &mut view, &mut source), before);
    }

    /// H2: with nothing selected, a sort's plan ends with the tags status, so
    /// the counts follow a plan that committed exactly through its last
    /// entry.
    #[test]
    fn a_sort_whose_plan_ends_at_the_tags_status_sets_the_counts() {
        let (session, mut view, mut source) = start();
        view.clear_selection(&session).unwrap();
        assert!(view.inspector().selected().is_none());
        sort_20_out(&session, &mut view);
        let status = view.tags_status().to_string();
        assert!(status.contains(BEYOND), "{status}");
        assert_eq!(unreadable_scan(&session, &mut view, &mut source), status);
    }

    /// G2 (the republish's write): a sort that moves the tagged row beyond
    /// the limit; the next unreadable scan keeps saying so.
    #[test]
    fn a_sort_that_moves_a_tag_beyond_the_limit_sets_the_counts() {
        let (session, mut view, mut source) = start();
        assert!(!view.tags_status().contains(BEYOND));
        sort_20_out(&session, &mut view);
        let status = view.tags_status().to_string();
        assert!(status.contains(BEYOND), "{status}");
        assert_eq!(unreadable_scan(&session, &mut view, &mut source), status);
    }
}

/// Codex review of PR #107, `PRRT_kwDOUG_6uM620bez`: a tagged process that
/// is neither selected nor followed leaves in a sample whose tags status never
/// commits. The tag is put back live and its record is no longer a
/// historical tag, but the live tag still watches that record until a
/// committed sample retires it; the retry then keeps the historical tag. If
/// a bound dropped the record meanwhile, the retired tag is counted
/// forgotten, never silently lost.
#[cfg(test)]
mod failed_retire_tests {
    use super::*;
    use crate::lastseen::MAX_TOMBSTONE_AGE;
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };
    use std::sync::Mutex;

    const CLIENT: &[u8] = b"failed-retire-client";

    fn record(pid: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(if pid == 1 { 0 } else { 1 }, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("failed-retire".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    struct Steps(Vec<Vec<ProcessRecord>>, usize);

    impl ProcessSource for Steps {
        fn status_text(&self) -> &str {
            "Read-only · Failed-retire fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let records = self.0[self.1.min(self.0.len() - 1)].clone();
            self.1 += 1;
            ProcessSnapshot {
                source: SourceId("failed-retire".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records,
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    #[derive(Debug, Default)]
    struct Clock(Mutex<Duration>);

    impl MonotonicClock for Clock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }

    /// `worker` (300) tagged, `init` selected, follow off; then a sample in
    /// which 300 exited fails before its tags status commits.
    fn failed_retirement(clock: Arc<Clock>) -> (Session, ProcessView, Steps) {
        let mut source = Steps(
            vec![
                vec![record(1, "init"), record(300, "worker")],
                vec![record(1, "init")],
            ],
            0,
        );
        let session = Session::mint();
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(clock);
        let item = |view: &ProcessView, pid: u32| {
            view.rows
                .iter()
                .find(|row| row.key.pid == Observed::Known(pid))
                .map(|row| row.item_id)
        };
        view.select_item(&session, CLIENT, item(&view, 300))
            .unwrap();
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        view.select_item(&session, CLIENT, item(&view, 1)).unwrap();
        assert!(view.follow().following().is_none());
        {
            let _armed = commit_fault::arm(0);
            assert!(view.refresh(&session, &mut source).is_err());
        }
        assert_eq!(view.tags().tagged(), 1, "the live tag was put back");
        assert!(view.historical_tags().is_empty());
        (session, view, source)
    }

    #[test]
    fn a_failed_retirement_of_an_unwatched_tag_keeps_its_record_for_the_retry() {
        let (session, mut view, mut source) = failed_retirement(Arc::new(Clock::default()));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert_eq!(view.historical_tags(), ["PID 300 · worker"]);
        assert_eq!(view.last_seen().forgotten_tags(), 0);
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 1 historical: PID 300 · worker exited"),
            "{}",
            view.tags_status()
        );
    }

    /// Bounded: a restored live tag that is cleared watches nothing, so its
    /// record goes at the next sample, and nothing is historical.
    #[test]
    fn a_cleared_restored_tag_releases_its_record() {
        let (session, mut view, mut source) = failed_retirement(Arc::new(Clock::default()));
        assert_eq!(view.last_seen().len(), 1);
        view.request_tags(&session, TagRequest::Clear).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        view.refresh(&session, &mut source).unwrap();
        assert!(view.last_seen().is_empty(), "nothing watches the record");
        assert!(view.historical_tags().is_empty());
        assert_eq!(view.last_seen().forgotten_tags(), 0);
    }

    #[test]
    fn a_record_that_ages_out_before_its_retirement_commits_counts_the_tag_forgotten() {
        let clock = Arc::new(Clock::default());
        let (session, mut view, mut source) = failed_retirement(clock.clone());
        *clock.0.lock().unwrap() = MAX_TOMBSTONE_AGE;
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert!(view.last_seen().is_empty(), "the age bound still applies");
        assert_eq!(view.last_seen().forgotten_tags(), 1);
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 1 historical, forgotten"),
            "{}",
            view.tags_status()
        );
    }
}

/// Verification of `PRRT_kwDOUG_6uM620bez`'s fix (codex4, F1 and F2): every
/// historical tag is counted exactly once, kept or forgotten, across any
/// sequence of failed and committed samples. A forgotten count made in a
/// sample whose tags status never commits is undone with the tag set it
/// belonged to, so the committed retry counts it once.
#[cfg(test)]
mod forgotten_once_tests {
    use super::*;
    use crate::lastseen::{MAX_TOMBSTONES, MAX_TOMBSTONE_AGE};
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };
    use std::sync::Mutex;

    const CLIENT: &[u8] = b"forgotten-once-client";

    fn record(pid: u32, parent: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(parent, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("forgotten-once".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    struct Source {
        records: Vec<ProcessRecord>,
        scans: u64,
    }

    impl ProcessSource for Source {
        fn status_text(&self) -> &str {
            "Read-only · Forgotten-once fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            self.scans += 1;
            ProcessSnapshot {
                source: SourceId("forgotten-once".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(self.scans)),
                records: self.records.clone(),
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    #[derive(Debug, Default)]
    struct Clock(Mutex<Duration>);

    impl MonotonicClock for Clock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }

    impl Clock {
        fn set(&self, at: Duration) {
            *self.0.lock().unwrap() = at;
        }
    }

    fn start(records: Vec<ProcessRecord>) -> (Session, ProcessView, Source, Arc<Clock>) {
        let session = Session::mint();
        let mut source = Source { records, scans: 0 };
        let clock = Arc::new(Clock::default());
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_published_limit(200).with_clock(clock.clone());
        view.refresh(&session, &mut source).unwrap();
        (session, view, source, clock)
    }

    fn select(view: &mut ProcessView, session: &Session, pid: u32) {
        let item = view
            .rows
            .iter()
            .find(|row| row.key.pid == Observed::Known(pid))
            .map(|row| row.item_id);
        assert!(item.is_some(), "{pid} is shown");
        view.select_item(session, CLIENT, item).unwrap();
    }

    /// Every tag made and not removed, counted once: live, kept historical
    /// or forgotten.
    fn total(view: &ProcessView) -> u64 {
        view.tags().tagged() as u64
            + view.last_seen().tagged().count() as u64
            + view.last_seen().forgotten_tags()
    }

    fn state(view: &ProcessView) -> String {
        format!(
            "live={} kept={} forgotten={} records={} status={:?}",
            view.tags().tagged(),
            view.last_seen().tagged().count(),
            view.last_seen().forgotten_tags(),
            view.last_seen().len(),
            view.tags_status()
        )
    }

    fn failing(view: &mut ProcessView, session: &Session, source: &mut Source) {
        let _armed = commit_fault::arm(0);
        assert!(
            view.refresh(session, source).is_err(),
            "the sample was to fail"
        );
    }

    /// `workers` tagged (300, 301, …), `init` selected, follow off; then all
    /// of them leave.
    fn tagged_workers(workers: u32) -> (Session, ProcessView, Source, Arc<Clock>) {
        let mut records = vec![record(1, 0, "init")];
        records.extend((0..workers).map(|n| record(300 + n, 1, &format!("worker{n}"))));
        let (session, mut view, mut source, clock) = start(records);
        for n in 0..workers {
            select(&mut view, &session, 300 + n);
            view.request_tags(&session, TagRequest::Toggle).unwrap();
        }
        select(&mut view, &session, 1);
        source.records.truncate(1);
        (session, view, source, clock)
    }

    /// Two failed samples straddle the age bound, then one commits: the tag
    /// is lost to the age bound once and counted once.
    #[test]
    fn a_record_aged_out_across_two_failed_samples_is_counted_once() {
        let (session, mut view, mut source, clock) = tagged_workers(1);
        failing(&mut view, &session, &mut source);
        assert_eq!(total(&view), 1, "{}", state(&view));
        clock.set(MAX_TOMBSTONE_AGE);
        failing(&mut view, &session, &mut source);
        assert_eq!(total(&view), 1, "{}", state(&view));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert_eq!(view.last_seen().forgotten_tags(), 1, "{}", state(&view));
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 1 historical, forgotten"),
            "{}",
            view.tags_status()
        );
    }

    /// 65 tags leave in one failed sample, and the count bound drops one
    /// record at once; the committed retry keeps 64 and counts one forgotten.
    #[test]
    fn a_record_the_count_bound_drops_in_a_failed_sample_is_counted_once() {
        let mut records = vec![record(1, 0, "init"), record(10, 1, "p")];
        records.extend((0..64).map(|n| record(1000 + n, 10, &format!("k{n}"))));
        let (session, mut view, mut source, _) = start(records);
        select(&mut view, &session, 10);
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        assert_eq!(view.tags().tagged(), 65);
        select(&mut view, &session, 1);
        source.records.truncate(1);
        failing(&mut view, &session, &mut source);
        assert_eq!(total(&view), 65, "{}", state(&view));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert_eq!(view.last_seen().tagged().count(), MAX_TOMBSTONES);
        assert_eq!(view.last_seen().forgotten_tags(), 1, "{}", state(&view));
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 65 historical: "),
            "{}",
            view.tags_status()
        );
        assert!(
            view.tags_status().contains("(1 forgotten)"),
            "{}",
            view.tags_status()
        );
    }

    /// A tag already historical that a failed sample forgets (the age
    /// bound) stays counted when that sample's live tags are put back; a
    /// tag still live whose record is missing is counted once however many
    /// samples fail before one commits.
    #[test]
    fn only_tags_put_back_live_lose_a_forgotten_count_and_only_once() {
        let (session, mut view, mut source, clock) = tagged_workers(2);
        // Only worker0 (300) leaves at first, in a committed sample.
        source.records = vec![record(1, 0, "init"), record(301, 1, "worker1")];
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.historical_tags(), ["PID 300 · worker0"]);
        source.records.truncate(1);
        // worker0's record ages out in a sample in which worker1 leaves and
        // that never commits: worker0 stays forgotten, worker1 is live.
        clock.set(MAX_TOMBSTONE_AGE);
        failing(&mut view, &session, &mut source);
        assert_eq!(view.tags().tagged(), 1, "{}", state(&view));
        assert_eq!(view.last_seen().forgotten_tags(), 1, "{}", state(&view));
        assert_eq!(total(&view), 2, "{}", state(&view));
        // worker1's record ages out too, across three more failed samples.
        clock.set(MAX_TOMBSTONE_AGE * 2);
        for failed in 0..3 {
            failing(&mut view, &session, &mut source);
            assert_eq!(
                view.last_seen().forgotten_tags(),
                1,
                "{failed}: {}",
                state(&view)
            );
            assert_eq!(total(&view), 2, "{failed}: {}", state(&view));
        }
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert_eq!(view.last_seen().forgotten_tags(), 2, "{}", state(&view));
        assert!(
            view.tags_status()
                .starts_with("Tags: 0 tagged · 2 historical, all forgotten"),
            "{}",
            view.tags_status()
        );
    }

    /// The count bound pushes out a tag that was already historical when a
    /// tag still live leaves in a sample that never commits: the historical
    /// one stays counted forgotten, and the live one is put back.
    #[test]
    fn a_historical_tag_the_count_bound_pushes_out_in_a_failed_sample_stays_counted() {
        let mut records = vec![record(1, 0, "init"), record(10, 1, "p")];
        records.extend((0..63).map(|n| record(1000 + n, 10, &format!("k{n}"))));
        records.push(record(900, 1, "later"));
        let (session, mut view, mut source, _) = start(records);
        select(&mut view, &session, 10);
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        select(&mut view, &session, 900);
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        assert_eq!(view.tags().tagged(), 65);
        select(&mut view, &session, 1);
        source
            .records
            .retain(|record| matches!(record.key.pid, Observed::Known(1) | Observed::Known(900)));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.last_seen().tagged().count(), MAX_TOMBSTONES);
        assert_eq!(total(&view), 65, "{}", state(&view));
        source.records.truncate(1);
        failing(&mut view, &session, &mut source);
        assert_eq!(view.tags().tagged(), 1, "{}", state(&view));
        assert_eq!(view.last_seen().forgotten_tags(), 1, "{}", state(&view));
        assert_eq!(total(&view), 65, "{}", state(&view));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.tags().tagged(), 0);
        assert_eq!(total(&view), 65, "{}", state(&view));
    }

    /// Exactly once over every pattern of four samples, each failed or
    /// committed, with the clock passing the age bound before any one of
    /// them or never: after every sample each of three tags is counted once,
    /// and after a final committed sample none is live.
    #[test]
    fn every_historical_tag_is_counted_once_across_failed_and_committed_samples() {
        for failures in 0u32..16 {
            for aged_at in 0..5 {
                let (session, mut view, mut source, clock) = tagged_workers(3);
                for sample in 0..4 {
                    if sample == aged_at {
                        clock.set(MAX_TOMBSTONE_AGE);
                    }
                    if failures & (1 << sample) != 0 {
                        failing(&mut view, &session, &mut source);
                    } else {
                        view.refresh(&session, &mut source).unwrap();
                    }
                    assert_eq!(
                        total(&view),
                        3,
                        "failures={failures:04b} aged_at={aged_at} sample={sample}: {}",
                        state(&view)
                    );
                }
                view.refresh(&session, &mut source).unwrap();
                assert_eq!(view.tags().tagged(), 0, "{}", state(&view));
                assert_eq!(
                    total(&view),
                    3,
                    "failures={failures:04b} aged_at={aged_at}: {}",
                    state(&view)
                );
            }
        }
    }

    /// F2 (kills W5): a record released between samples (the selection was
    /// cleared) takes no slot under the count bound when the next sample
    /// records: 63 historical tags and the inspector's record are kept; the
    /// selection is cleared; a 64th tagged process leaves. All 64 historical
    /// tags are kept and none is forgotten.
    #[test]
    fn a_released_record_takes_no_slot_under_the_count_bound() {
        let mut records = vec![record(1, 0, "init"), record(10, 1, "p")];
        records.extend((0..62).map(|n| record(1000 + n, 10, &format!("k{n}"))));
        records.push(record(900, 1, "inspected"));
        records.push(record(901, 1, "later"));
        let (session, mut view, mut source, _) = start(records);
        select(&mut view, &session, 10);
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        select(&mut view, &session, 901);
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        assert_eq!(view.tags().tagged(), 64);
        select(&mut view, &session, 900);
        source
            .records
            .retain(|record| matches!(record.key.pid, Observed::Known(1) | Observed::Known(901)));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.last_seen().len(), 64, "{}", state(&view));
        view.clear_selection(&session).unwrap();
        source.records.truncate(1);
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(view.last_seen().tagged().count(), 64, "{}", state(&view));
        assert_eq!(view.last_seen().forgotten_tags(), 0, "{}", state(&view));
    }
}

/// The tag accounting invariant (PX-021, verification of PR #107's review,
/// codex5): every tagged process instance is exactly one of live (in the tag
/// set; any record of it is not a historical tag), historical (a record that
/// is a historical tag, not in the tag set) or forgotten (counted once).
/// Adapted from the verifier's probes; the randomized test runs `C5_SEEDS`
/// seeds of `C5_STEPS` steps (120 × 80 by default), and two seeds that
/// found a loss.
#[cfg(test)]
mod tag_accounting_tests {
    use super::*;
    use crate::lastseen::{MAX_TOMBSTONES, MAX_TOMBSTONE_AGE};
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
        SkippedRecords, SnapshotTime, SourceId, OWNER_NOT_COLLECTED,
    };
    use std::sync::Mutex;

    const CLIENT: &[u8] = b"tag-accounting-client";

    fn rec(pid: u32, parent: u32, token: &str, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(parent, u64::from(pid)),
            owner: OWNER_NOT_COLLECTED,
            key: ProcessKey {
                source: SourceId("tag-accounting".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(token.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    fn r(pid: u32, parent: u32, name: &str) -> ProcessRecord {
        rec(pid, parent, name, name)
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Mode {
        Complete,
        /// The records given, but the scan says it could not enumerate:
        /// every absent row is retained unconfirmed (then evicted beyond the
        /// row limit, "no longer observed").
        Partial,
        /// No records, unenumerable.
        Unreadable,
    }

    struct Src {
        records: Vec<ProcessRecord>,
        mode: Mode,
        n: u64,
    }

    impl ProcessSource for Src {
        fn status_text(&self) -> &str {
            "Read-only · Tag-accounting fixture"
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            self.n += 1;
            ProcessSnapshot {
                source: SourceId("tag-accounting".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(self.n)),
                records: if self.mode == Mode::Unreadable {
                    Vec::new()
                } else {
                    self.records.clone()
                },
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: if self.mode == Mode::Complete {
                    Completeness::Complete
                } else {
                    Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new())
                },
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    #[derive(Debug, Default)]
    struct Clock(Mutex<Duration>);

    impl MonotonicClock for Clock {
        fn now(&self) -> Duration {
            *self.0.lock().unwrap()
        }
    }

    impl Clock {
        fn set(&self, at: Duration) {
            *self.0.lock().unwrap() = at;
        }
        fn add(&self, by: Duration) {
            *self.0.lock().unwrap() += by;
        }
    }

    fn start(records: Vec<ProcessRecord>, limit: usize) -> (Session, ProcessView, Src, Arc<Clock>) {
        let session = Session::mint();
        let mut src = Src {
            records,
            mode: Mode::Complete,
            n: 0,
        };
        let clock = Arc::new(Clock::default());
        let (view, _) = ProcessView::start(&session, &mut src).unwrap();
        let mut view = view.with_published_limit(limit).with_clock(clock.clone());
        view.refresh(&session, &mut src).unwrap();
        (session, view, src, clock)
    }

    fn item(view: &ProcessView, pid: u32) -> Option<ItemId> {
        view.rows
            .iter()
            .find(|row| row.key.pid == Observed::Known(pid))
            .map(|row| row.item_id)
    }

    fn select(view: &mut ProcessView, session: &Session, pid: u32) -> bool {
        let Some(it) = item(view, pid) else {
            return false;
        };
        view.select_item(session, CLIENT, Some(it)).is_ok()
    }

    fn pids(view: &ProcessView) -> Vec<u32> {
        view.rows
            .iter()
            .filter_map(|row| match row.key.pid {
                Observed::Known(pid) => Some(pid),
                _ => None,
            })
            .collect()
    }

    fn total(view: &ProcessView) -> u64 {
        view.tags().tagged() as u64
            + view.last_seen().tagged().count() as u64
            + view.last_seen().forgotten_tags()
    }

    /// Keys that are a live tag and a historical tag at once (one instance
    /// counted twice).
    fn both(view: &ProcessView) -> usize {
        view.last_seen()
            .tagged()
            .filter(|t| view.tags().is_tagged(t.key()))
            .count()
    }

    /// Live tags, from every key ever seen.
    fn live_keys(view: &ProcessView, seen: &HashSet<ProcessKey>) -> HashSet<ProcessKey> {
        seen.iter()
            .filter(|k| view.tags().is_tagged(k))
            .cloned()
            .collect()
    }

    /// Each instance counted once: live, or historical and not live, or
    /// forgotten.
    fn dedup(view: &ProcessView) -> u64 {
        total(view) - both(view) as u64
    }

    fn state(view: &ProcessView) -> String {
        format!(
            "live={} kept={} forgotten={} both={} records={} hist={:?} watched={:?} status={:?}",
            view.tags().tagged(),
            view.last_seen().tagged().count(),
            view.last_seen().forgotten_tags(),
            both(view),
            view.last_seen().len(),
            view.historical_tags(),
            {
                let (i, f) = view.watched_keys();
                (i.map(|k| k.pid), f.map(|k| k.pid))
            },
            view.tags_status()
        )
    }

    fn sample(view: &mut ProcessView, session: &Session, src: &mut Src, mode: Mode) -> bool {
        src.mode = mode;
        let ok = view.refresh(session, src).is_ok();
        src.mode = Mode::Complete;
        ok
    }

    fn failing(view: &mut ProcessView, session: &Session, src: &mut Src, mode: Mode) {
        let _armed = commit_fault::arm(0);
        assert!(!sample(view, session, src, mode), "the sample was to fail");
    }

    /// init(1), p(10, under 1), K(300, under 10), row limit 3. 300 is tagged,
    /// then a partial scan listing [1, 10, 400] evicts 300 at the row limit:
    /// a committed retire, so 300 is a historical tag "no longer observed".
    fn evicted_historical(select_k: bool) -> (Session, ProcessView, Src, Arc<Clock>) {
        let (session, mut view, mut src, clock) = start(
            vec![r(1, 0, "init"), r(10, 1, "p"), r(300, 10, "worker")],
            3,
        );
        assert!(select(&mut view, &session, 300));
        view.request_tags(&session, TagRequest::Toggle).unwrap();
        if !select_k {
            assert!(select(&mut view, &session, 1));
        }
        let all = src.records.clone();
        src.records = vec![r(1, 0, "init"), r(10, 1, "p"), r(400, 1, "new")];
        assert!(sample(&mut view, &session, &mut src, Mode::Partial));
        eprintln!("PROBE C5 setup after eviction: {}", state(&view));
        assert_eq!(
            view.historical_tags(),
            ["PID 300 · worker"],
            "{}",
            state(&view)
        );
        assert_eq!(total(&view), 1);
        src.records = all;
        (session, view, src, clock)
    }

    /// X4: a failed sample relists 300 (a retag put back: its record is a
    /// historical tag again while 300 is in the collection); the inspector
    /// still watches 300; the next committed sample no longer lists it.
    #[test]
    fn a_watched_instance_leaving_after_a_failed_retag_keeps_its_historical_tag() {
        let mut lost = Vec::new();
        for watch in ["none", "inspector", "follow"] {
            let (session, mut view, mut src, _) = evicted_historical(watch == "inspector");
            if watch == "follow" {
                assert!(select(&mut view, &session, 10));
            }
            failing(&mut view, &session, &mut src, Mode::Complete);
            eprintln!("PROBE X4 {watch} after the failed retag: {}", state(&view));
            assert_eq!(total(&view), 1, "X4 {watch}: {}", state(&view));
            if watch == "follow" {
                // the row of 300 is not on the client (the sample failed);
                // follow is turned on for the selected row instead
                let _ = view.set_follow(&session, Some(true));
            }
            src.records.retain(|x| x.key.pid != Observed::Known(300));
            assert!(sample(&mut view, &session, &mut src, Mode::Complete));
            eprintln!("PROBE X4 {watch} after 300 left again: {}", state(&view));
            if total(&view) != 1 {
                lost.push(watch);
            }
        }
        assert!(
            lost.is_empty(),
            "X4: the historical tag of 300 was lost with watch {lost:?}"
        );
    }

    /// X4b: the same with the failed sample committing its rows but not its
    /// tags status (300's row reaches the client), then 300 selected.
    #[test]
    fn an_instance_selected_after_a_failed_retag_reached_its_row_keeps_its_historical_tag() {
        let (session, mut view, mut src, _) = evicted_historical(false);
        {
            let _armed = commit_fault::arm(1);
            commit_fault::arm_split_at_rows_end();
            let ok = sample(&mut view, &session, &mut src, Mode::Complete);
            commit_fault::disarm_split();
            assert!(!ok);
        }
        eprintln!(
            "PROBE X4b after rows reached, status not: rows={:?} {}",
            pids(&view),
            state(&view)
        );
        assert_eq!(total(&view), 1, "{}", state(&view));
        let selected = select(&mut view, &session, 300);
        eprintln!("PROBE X4b selected 300: {selected}");
        src.records.retain(|x| x.key.pid != Observed::Known(300));
        assert!(sample(&mut view, &session, &mut src, Mode::Complete));
        eprintln!("PROBE X4b after 300 left again: {}", state(&view));
        assert_eq!(
            total(&view),
            1,
            "X4b: the historical tag of 300 was lost: {}",
            state(&view)
        );
    }

    /// X1: after a failed retag, Descendants on p(10) tags 300 live while its
    /// record is still a historical tag: one instance counted twice.
    #[test]
    fn descendants_after_a_failed_retag_count_the_instance_once() {
        let mut bad = Vec::new();
        for aged in [false, true] {
            let (session, mut view, mut src, clock) = evicted_historical(false);
            failing(&mut view, &session, &mut src, Mode::Complete);
            assert!(select(&mut view, &session, 10), "p is shown");
            view.request_tags(&session, TagRequest::Descendants)
                .unwrap();
            eprintln!("PROBE X1 aged={aged} after Descendants: {}", state(&view));
            let both_after_request = both(&view);
            if aged {
                clock.set(MAX_TOMBSTONE_AGE);
            }
            assert!(sample(&mut view, &session, &mut src, Mode::Complete));
            eprintln!(
                "PROBE X1 aged={aged} after a committed sample: {}",
                state(&view)
            );
            if both_after_request != 0 || total(&view) != 2 {
                bad.push(format!("aged={aged}: both after request={both_after_request}, final total={} for 2 tags", total(&view)));
            }
        }
        assert!(bad.is_empty(), "X1: {bad:?}");
    }

    /// X1-R5: the same, and the age bound drops 300's historical record at the
    /// start of a sample that also retires another tag and never commits:
    /// a record tagged at the start of a sample whose key the put-back set
    /// holds live. Prints the counts so the candidate and mutant R5 can be
    /// compared.
    #[test]
    fn an_age_drop_after_a_failed_retag_and_descendants_counts_each_tag_once() {
        let (session, mut view, mut src, clock) = {
            let (session, mut view, mut src, clock) = start(
                vec![
                    r(1, 0, "init"),
                    r(10, 1, "p"),
                    r(300, 10, "worker"),
                    r(500, 1, "j"),
                ],
                4,
            );
            assert!(select(&mut view, &session, 300));
            view.request_tags(&session, TagRequest::Toggle).unwrap();
            assert!(select(&mut view, &session, 500));
            view.request_tags(&session, TagRequest::Toggle).unwrap();
            assert!(select(&mut view, &session, 1));
            let all = src.records.clone();
            src.records = vec![
                r(1, 0, "init"),
                r(10, 1, "p"),
                r(500, 1, "j"),
                r(400, 1, "new"),
            ];
            assert!(sample(&mut view, &session, &mut src, Mode::Partial));
            assert_eq!(
                view.historical_tags(),
                ["PID 300 · worker"],
                "{}",
                state(&view)
            );
            src.records = all;
            (session, view, src, clock)
        };
        failing(&mut view, &session, &mut src, Mode::Complete);
        assert!(select(&mut view, &session, 10));
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        eprintln!("PROBE X1R5 after Descendants: {}", state(&view));
        clock.set(MAX_TOMBSTONE_AGE);
        src.records.retain(|x| x.key.pid != Observed::Known(500));
        failing(&mut view, &session, &mut src, Mode::Complete);
        eprintln!(
            "PROBE X1R5 after the aged failed sample retiring 500: {}",
            state(&view)
        );
        assert!(sample(&mut view, &session, &mut src, Mode::Complete));
        eprintln!("PROBE X1R5 after the committed retry: {}", state(&view));
        assert_eq!(
            total(&view),
            3,
            "X1R5: 3 tags (10, 300 live; 500 historical): {}",
            state(&view)
        );
    }

    /// X5: relisting beyond the tag limit, in a failed sample and a sample
    /// committing rows but not the tags status, then a committed one.
    #[test]
    fn relisting_beyond_the_tag_limit_in_a_failed_sample_counts_once() {
        for split in [false, true] {
            let mut records = vec![
                r(1, 0, "init"),
                r(300, 1, "ka"),
                r(301, 1, "kb"),
                r(10, 1, "p"),
            ];
            for i in 0..(crate::tags::MAX_TAGGED as u32 - 2) {
                records.push(r(10_000 + i, 10, &format!("c{i}")));
            }
            let (session, mut view, mut src, _) = start(records, 6);
            assert!(select(&mut view, &session, 300));
            view.request_tags(&session, TagRequest::Toggle).unwrap();
            assert!(select(&mut view, &session, 301));
            view.request_tags(&session, TagRequest::Toggle).unwrap();
            assert!(select(&mut view, &session, 1));
            let all = src.records.clone();
            // 300 and 301 evicted at the row limit by a partial scan.
            src.records
                .retain(|x| !matches!(x.key.pid, Observed::Known(300) | Observed::Known(301)));
            assert!(sample(&mut view, &session, &mut src, Mode::Partial));
            assert_eq!(view.last_seen().tagged().count(), 2, "{}", state(&view));
            assert!(select(&mut view, &session, 10), "{:?}", pids(&view));
            view.request_tags(&session, TagRequest::Descendants)
                .unwrap();
            assert_eq!(
                view.tags().tagged(),
                crate::tags::MAX_TAGGED - 1,
                "{}",
                view.tags_status()
            );
            assert_eq!(total(&view), crate::tags::MAX_TAGGED as u64 + 1);
            assert!(select(&mut view, &session, 1));
            src.records = all;
            {
                let _armed = commit_fault::arm(if split { 1 } else { 0 });
                if split {
                    commit_fault::arm_split_at_rows_end();
                }
                let ok = sample(&mut view, &session, &mut src, Mode::Complete);
                commit_fault::disarm_split();
                assert!(!ok);
            }
            eprintln!(
                "PROBE X5 split={split} after the failed relisting: {}",
                state(&view)
            );
            assert_eq!(
                total(&view),
                crate::tags::MAX_TAGGED as u64 + 1,
                "X5 split={split} failed"
            );
            assert_eq!(both(&view), 0);
            assert!(sample(&mut view, &session, &mut src, Mode::Complete));
            eprintln!(
                "PROBE X5 split={split} after the committed retry: {}",
                state(&view)
            );
            assert_eq!(
                total(&view),
                crate::tags::MAX_TAGGED as u64 + 1,
                "X5 split={split} committed"
            );
            assert_eq!(view.tags().tagged(), crate::tags::MAX_TAGGED);
            assert_eq!(view.last_seen().forgotten_tags(), 1);
        }
    }

    /// Randomized, with relisting: partial scans that evict at the row
    /// limit (records "no longer observed") and later list them again,
    /// complete and unreadable scans, PID reuse, tags, descendants, clear,
    /// selection, follow, pause/resume, clock steps across the age bound,
    /// faults on the first or second transaction and at the rows/tags-status
    /// split. Invariants: (I1) no sample, failed or committed, changes
    /// live + kept + forgotten, classed loss / over-count; a failed request
    /// never changes it; (I4) no instance is a live and a historical tag at
    /// once; (I5) a committed Toggle or Descendants changes the total by the
    /// live delta, a committed Clear leaves 0; (I3) bounds.
    #[test]
    fn randomized_tags_relisting_faults_and_bounds_count_each_tag_once() {
        let seeds: u64 = std::env::var("C5_SEEDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(120);
        let steps: usize = std::env::var("C5_STEPS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(80);
        let mut classes = [0usize; 3];
        let mut firsts: [Option<String>; 3] = [None, None, None];
        let (mut i1_req, mut i4, mut i5, mut i3) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut samples, mut failed, mut retags, mut relisted_seen) =
            (0usize, 0usize, 0usize, 0usize);
        let mut after_i4 = [0usize; 3];
        let mut replaced: Vec<String> = Vec::new();
        // Seeds 2197 and 2737 lost a historical tag before the codex5 fix
        // (with 80 steps); they always run.
        for seed in (0..seeds).chain([2197, 2737]) {
            let mut rng: u64 = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xC5C5_5EED_D1B5_4A32;
            let mut next = move |m: u64| {
                rng = rng
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((rng >> 33) % m.max(1)) as usize
            };
            let big = next(4) == 0;
            let mut universe = vec![
                r(1, 0, "init"),
                r(10, 1, "a"),
                r(20, 1, "b"),
                r(30, 10, "c"),
                r(40, 1, "d"),
            ];
            let kids = if big { 70 } else { 5 };
            for i in 0..kids {
                universe.push(r(
                    2000 + i,
                    if i % 2 == 0 { 20 } else { 10 },
                    &format!("k{i}"),
                ));
            }
            let limit = if next(3) == 0 { 300 } else { 3 + next(6) };
            let (session, mut view, mut src, clock) = start(universe.clone(), limit);
            let mut log: Vec<String> = vec![format!("big={big} limit={limit}")];
            let mut gen = 0u32;
            let mut seen: HashSet<ProcessKey> = HashSet::new();
            let mut i4_in_seed = false;
            for _ in 0..steps {
                let action = next(18);
                let fault = next(3) == 0;
                let fault_kind = next(3); // 0: first txn, 1: second txn, 2: split at rows end
                for x in &src.records {
                    seen.insert(x.key.clone());
                }
                for row in &view.unfiltered_rows {
                    seen.insert(row.key.clone());
                }
                let before = dedup(&view);
                let live_set_before = live_keys(&view, &seen);
                let hist_before: HashSet<ProcessKey> =
                    view.last_seen().tagged().map(|t| t.key().clone()).collect();
                let mut is_sample = false;
                let mut request: Option<TagRequest> = None;
                let res: Result<(), String> = {
                    let _armed =
                        fault.then(|| commit_fault::arm(if fault_kind == 0 { 0 } else { 1 }));
                    if fault && fault_kind == 2 {
                        commit_fault::arm_split_at_rows_end();
                    }
                    let f = if fault {
                        ["!0", "!1", "!s"][fault_kind]
                    } else {
                        ""
                    };
                    let res = match action {
                        0 | 1 => {
                            let rows = pids(&view);
                            if !rows.is_empty() {
                                let p = rows[next(rows.len() as u64)];
                                log.push(format!("sel {p}"));
                                select(&mut view, &session, p);
                            }
                            Ok(())
                        }
                        2 | 3 => {
                            let req = if action == 3 {
                                TagRequest::Descendants
                            } else {
                                TagRequest::Toggle
                            };
                            log.push(format!("{req:?}{f}"));
                            request = Some(req);
                            view.request_tags(&session, req)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        }
                        4 => {
                            if next(3) == 0 {
                                log.push(format!("clear{f}"));
                                request = Some(TagRequest::Clear);
                                view.request_tags(&session, TagRequest::Clear)
                                    .map(|_| ())
                                    .map_err(|e| e.to_string())
                            } else {
                                Ok(())
                            }
                        }
                        5 => {
                            let on = next(2) == 0;
                            log.push(format!("follow={on}{f}"));
                            view.set_follow(&session, Some(on))
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        }
                        6 => {
                            log.push("clearsel".into());
                            view.clear_selection(&session)
                                .map(|_| ())
                                .map_err(|e| e.to_string())
                        }
                        7..=9 => {
                            is_sample = true;
                            log.push(format!("complete{f}"));
                            let ok = sample(&mut view, &session, &mut src, Mode::Complete);
                            if ok {
                                Ok(())
                            } else {
                                Err("failed".into())
                            }
                        }
                        10 | 11 => {
                            // a partial scan listing a random subset: what it
                            // does not list is retained, then evicted
                            is_sample = true;
                            let full = src.records.clone();
                            let keep: Vec<ProcessRecord> = full
                                .iter()
                                .filter(|x| x.key.pid == Observed::Known(1) || next(3) != 0)
                                .cloned()
                                .collect();
                            src.records = keep;
                            log.push(format!("partial{f}"));
                            let ok = sample(&mut view, &session, &mut src, Mode::Partial);
                            src.records = full;
                            if ok {
                                Ok(())
                            } else {
                                Err("failed".into())
                            }
                        }
                        12 => {
                            is_sample = true;
                            log.push(format!("unreadable{f}"));
                            let ok = sample(&mut view, &session, &mut src, Mode::Unreadable);
                            if ok {
                                Ok(())
                            } else {
                                Err("failed".into())
                            }
                        }
                        13 | 14 => {
                            let k = next(5);
                            if k == 0 && src.records.len() > 1 {
                                let at = 1 + next(src.records.len() as u64 - 1);
                                let gone = src.records.remove(at);
                                log.push(format!("-{:?}", gone.key.pid));
                            } else if k == 1 {
                                let p = if next(2) == 0 { 20 } else { 10 };
                                src.records
                                    .retain(|x| x.lineage.parent != Observed::Known(p));
                                log.push(format!("-subtree{p}"));
                            } else if k == 2 && src.records.len() > 1 {
                                let at = 1 + next(src.records.len() as u64 - 1);
                                gen += 1;
                                let old = src.records[at].clone();
                                let pid = match old.key.pid {
                                    Observed::Known(p) => p,
                                    _ => 0,
                                };
                                let parent = match old.lineage.parent {
                                    Observed::Known(p) => p,
                                    _ => 0,
                                };
                                src.records[at] =
                                    rec(pid, parent, &format!("reuse{gen}"), "reused");
                                log.push(format!("reuse {pid}"));
                            } else if k == 3 {
                                // every original PID that left is used again,
                                // by a new instance (a source never lists an
                                // instance that left a complete scan again)
                                gen += 1;
                                for u in &universe {
                                    if !src.records.iter().any(|x| x.key.pid == u.key.pid) {
                                        let pid = match u.key.pid {
                                            Observed::Known(p) => p,
                                            _ => 0,
                                        };
                                        let parent = match u.lineage.parent {
                                            Observed::Known(p) => p,
                                            _ => 0,
                                        };
                                        src.records.push(rec(
                                            pid,
                                            parent,
                                            &format!("back{gen}"),
                                            "back",
                                        ));
                                    }
                                }
                                log.push("+back".into());
                            } else {
                                gen += 1;
                                let n = 1 + next(3) as u32;
                                for i in 0..n {
                                    src.records.push(rec(
                                        3000 + gen * 100 + i,
                                        20,
                                        &format!("g{gen}-{i}"),
                                        &format!("n{i}"),
                                    ));
                                }
                                log.push(format!("+{n}"));
                            }
                            Ok(())
                        }
                        15 => {
                            let step = [1u64, 60, 300, 599, 600][next(5)];
                            clock.add(Duration::from_secs(step));
                            log.push(format!("t+{step}"));
                            Ok(())
                        }
                        16 => {
                            let paused = view.frozen().is_some();
                            log.push(format!("{}{f}", if paused { "resume" } else { "pause" }));
                            if paused {
                                view.resume_view(&session)
                            } else {
                                view.pause_view(&session)
                            }
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                        }
                        _ => {
                            is_sample = true;
                            log.push(format!("complete{f}"));
                            let ok = sample(&mut view, &session, &mut src, Mode::Complete);
                            if ok {
                                Ok(())
                            } else {
                                Err("failed".into())
                            }
                        }
                    };
                    commit_fault::disarm_split();
                    res
                };
                let now = dedup(&view);
                for row in &view.unfiltered_rows {
                    seen.insert(row.key.clone());
                }
                // A historical tag whose record is still kept but is no
                // longer a tag, and is not live (replaced by an untagged
                // record of the same instance).
                if is_sample {
                    for t in view.last_seen().iter() {
                        if hist_before.contains(t.key())
                            && !t.is_tagged()
                            && !view.tags().is_tagged(t.key())
                            && replaced.len() < 50
                        {
                            let s = format!("seed={seed} {}", log.join(","));
                            let tl: String = s
                                .chars()
                                .rev()
                                .take(900)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect();
                            replaced.push(format!("{tl}: {:?} {}", t.subject(), state(&view)));
                        }
                    }
                }
                if view.tags_status().contains("Tagged again") {
                    retags += 1;
                }
                let tag = || {
                    let s = format!("seed={seed} {}", log.join(","));
                    let t: String = s
                        .chars()
                        .rev()
                        .take(1400)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    format!(
                        "{t}: total {before} -> {now} res_ok={} {}",
                        res.is_ok(),
                        state(&view)
                    )
                };
                if is_sample {
                    samples += 1;
                    if res.is_err() {
                        failed += 1;
                    }
                    if now != before {
                        let class = match (now > before, res.is_ok()) {
                            (false, _) => 0,
                            (true, false) => 1,
                            (true, true) => 2,
                        };
                        if i4_in_seed {
                            after_i4[class] += 1;
                        } else {
                            classes[class] += 1;
                            if firsts[class].is_none() {
                                firsts[class] = Some(tag());
                            }
                        }
                    }
                } else if let Some(req) = request {
                    if res.is_err() {
                        if now != before {
                            i1_req.push(tag());
                        }
                    } else {
                        let live_after = live_keys(&view, &seen);
                        let added: Vec<&ProcessKey> =
                            live_after.difference(&live_set_before).collect();
                        let removed = live_set_before.difference(&live_after).count() as i64;
                        let made_live =
                            added.iter().filter(|k| hist_before.contains(**k)).count() as i64;
                        let expected = added.len() as i64 - made_live - removed;
                        let ok = match req {
                            TagRequest::Clear => now == 0,
                            _ => now as i64 - before as i64 == expected,
                        };
                        if !ok {
                            i5.push(tag());
                        }
                    }
                }
                if both(&view) > 0 {
                    i4_in_seed = true;
                    relisted_seen += 1;
                    if i4.len() < 50 {
                        i4.push(tag());
                    }
                }
                if view.last_seen().len() > MAX_TOMBSTONES
                    || view.last_seen().bytes() > crate::lastseen::MAX_TOMBSTONE_BYTES
                {
                    i3.push(tag());
                }
            }
        }
        eprintln!(
            "PROBE C5 randomized seeds={seeds} steps={steps} samples={samples} failed-samples={failed} tagged-again-states={retags} I1-loss={} I1-overcount-failed={} I1-overcount-committed={} I1-failed-request={} I4-steps={relisted_seen} I5={} I3={}",
            classes[0], classes[1], classes[2], i1_req.len(), i5.len(), i3.len()
        );
        eprintln!(
            "PROBE C5 dedup I1 in seeds with no I4 state yet: loss={} overcount-failed={} overcount-committed={}; after an I4 state in the seed: {after_i4:?}; historical tags replaced by an untagged record={}",
            classes[0], classes[1], classes[2], replaced.len()
        );
        for (i, f) in firsts.iter().enumerate() {
            if let Some(f) = f {
                eprintln!("PROBE C5 first of I1 class {i}: {f}");
            }
        }
        for v in replaced.iter().take(2) {
            eprintln!("PROBE C5 replaced: {v}");
        }
        for v in i4
            .iter()
            .take(2)
            .chain(i5.iter().take(2))
            .chain(i1_req.iter().take(2))
            .chain(i3.iter().take(2))
        {
            eprintln!("PROBE C5 {v}");
        }
        assert!(
            classes.iter().all(|c| *c == 0)
                && after_i4.iter().all(|c| *c == 0)
                && replaced.is_empty()
                && i1_req.is_empty()
                && i4.is_empty()
                && i5.is_empty()
                && i3.is_empty(),
            "C5 violations: I1 {classes:?} req={} I4={relisted_seen} I5={} I3={}",
            i1_req.len(),
            i5.len(),
            i3.len()
        );
    }
}

/// PX-031-G01 (Codex review of PR #153): a Cancel that arrives while a view
/// is publishing a plan that disables the shown panel's Confirm waits for
/// that commit, so it can neither delete the panel under the plan nor roll
/// back the inspector line committed with it.
#[cfg(test)]
mod cancel_publication_tests {
    use super::*;
    use crate::actions::{lock_actions, ActionGate, ActionMode, DryRunExecutor, SharedActions};
    use crate::inspector::{DetailRead, DetailRequest};
    use crate::source::{
        BootId, CappedRecords, Completeness, CpuUsage, CreationToken, DisplayName,
        FakeProcessSource, HostId, Lineage, Observed, PidNamespaceId, ProcessRecord, SnapshotTime,
        SourceId,
    };
    use std::sync::mpsc;

    const CLIENT: &[u8] = b"cancel-publication-client";
    const ME: u32 = 1000;

    fn record(pid: u32, name: &str) -> ProcessRecord {
        ProcessRecord {
            state: crate::source::STATE_NOT_COLLECTED,
            lineage: Lineage::new(if pid == 1 { 0 } else { 1 }, u64::from(pid)),
            owner: Observed::Known(ME),
            key: ProcessKey {
                source: SourceId("cancel-publication".into()),
                host: Observed::Known(HostId("h".into())),
                boot: Observed::Known(BootId("b".into())),
                pid_namespace: Observed::Known(PidNamespaceId(1)),
                pid: Observed::Known(pid),
                creation: CreationToken::Opaque(name.into()),
                thread: None,
            },
            kind: crate::source::KIND_NOT_COLLECTED,
            display_name: DisplayName::from(name),
            resident: Observed::Known(4096),
            cpu: CpuUsage::WarmingUp,
        }
    }

    struct Host;

    impl ProcessSource for Host {
        fn status_text(&self) -> &str {
            "Read-only · Cancel-publication fixture"
        }

        fn accounts(&self) -> crate::owner::Accounts {
            crate::owner::Accounts::fixed(ME, &[(ME, "alice")])
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            ProcessSnapshot {
                source: SourceId("cancel-publication".into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH),
                records: vec![record(1, "init"), record(4101, "worker")],
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: FakeProcessSource::system(),
                threads: crate::source::ThreadScan::NotProvided,
            }
        }
    }

    fn text(session: &Session, node: NodeId) -> Option<String> {
        session.with_store(|store| match store.get_node(node)?.get_property(TEXT) {
            Some(Value::String(text)) => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn a_cancel_during_a_confirm_disabling_commit_waits_for_it() {
        let session = Arc::new(Session::mint());
        let (view, _) = crate::start_from_source(&session, &mut Host).unwrap();
        let view: SharedView = Arc::new(Mutex::new(view));
        crate::install_inspector(&session, &view, None);
        let gate: SharedActions = Arc::new(Mutex::new(ActionGate::new(
            ActionMode::DryRun,
            Arc::new(DryRunExecutor::default()),
        )));
        crate::install_actions(&session, &view, &gate).unwrap();
        let (item, key) = {
            let view = lock_view(&view);
            let row = view
                .rows
                .iter()
                .find(|row| row.key.pid == Observed::Known(4101))
                .unwrap();
            (row.item_id, row.key.clone())
        };
        lock_view(&view)
            .select_item(&session, CLIENT, Some(item))
            .unwrap();
        let event = srui_protocol::Event {
            client_instance_id: CLIENT.to_vec(),
            ..Default::default()
        };
        crate::actions::prepare_requested(&gate, &view, &session, &event);
        let panel = lock_actions(&gate).pending_panel().expect("prepared");

        // Between the detail read's plan, which disables the panel's
        // Confirm, and its commit, a Cancel arrives on another thread. The
        // window is left open long enough for a Cancel that does not wait
        // for the view to delete the panel; one that waits finishes after
        // the commit, whatever the window.
        let cancel: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::default();
        let (hook_gate, hook_view, hook_session, hook_cancel) = (
            Arc::clone(&gate),
            Arc::clone(&view),
            Arc::clone(&session),
            Arc::clone(&cancel),
        );
        commit_fault::arm_before_commit(move || {
            let (started, has_started) = mpsc::channel();
            let (done, is_done) = mpsc::channel();
            let thread = std::thread::spawn(move || {
                started.send(()).unwrap();
                crate::actions::cancel_requested(&hook_gate, &hook_view, &hook_session);
                let _ = done.send(());
            });
            has_started.recv().unwrap();
            let _ = is_done.recv_timeout(Duration::from_secs(1));
            *hook_cancel.lock().unwrap() = Some(thread);
        });
        let request = DetailRequest {
            key,
            generation: lock_view(&view).inspector().generation(),
        };
        let read = lock_view(&view).details_read(&session, &request, DetailRead::Ended);
        let thread = cancel.lock().unwrap().take().expect("the hook ran");
        thread.join().unwrap();

        read.expect("the detail read's commit is not rolled back");
        let status = text(&session, INSPECTOR_STATUS).unwrap();
        assert!(
            status.ends_with("a historical record: no action applies to it"),
            "{status}"
        );
        assert!(
            session.with_store(|store| store.get_node(panel.row).is_none()),
            "the Cancel deleted the panel, after the commit"
        );
        assert!(lock_actions(&gate).pending().is_none(), "cancelled");
    }
}

/// The status line's bounds ([`status_line`]).
#[cfg(test)]
mod status_line_tests {
    use super::*;

    #[test]
    fn every_restriction_and_the_mode_stay_whatever_is_too_long() {
        let lead = |threads: &str| {
            format!("65536 of 65536 processes{threads} · incomplete scan · none selected")
        };
        let forms = [
            (lead(", 65536 threads"), " · showing recorded history"),
            (lead(""), " · showing recorded history"),
            (lead(""), " · recorded history"),
        ];
        let restrictions = |filter: &str, user: &str, pids: &str| {
            vec![
                (" · filter \"", filter.to_string(), "\""),
                (" · user: ", user.to_string(), ""),
                (" · PIDs: ", pids.to_string(), ""),
            ]
        };
        let long = "é".repeat(512);
        for parts in [
            restrictions(&long, "UID 4294967295", &long),
            restrictions(&long, "ab", "1"),
            restrictions("a", &long, "1"),
        ] {
            let line = status_line(&forms, &parts);
            assert!(
                line.chars().count() <= crate::window::MAX_VISIBLE_TEXT_CHARS,
                "{line}"
            );
            for (before, text, after) in &parts {
                let start: String = text.chars().take(MIN_RESTRICTION_CHARS - 1).collect();
                assert!(line.contains(&format!("{before}{start}")), "{line}");
                assert!(line.contains(after), "{line}");
            }
            assert!(line.ends_with(" · recorded history"), "{line}");
        }
        // What fits is neither cut nor reworded.
        assert_eq!(
            status_line(
                &[("1 process".to_string(), " · showing recorded history")],
                &restrictions("worker", "root", "1 2")
            ),
            "1 process · filter \"worker\" · user: root · PIDs: 1 2 · showing recorded history"
        );
    }
}
