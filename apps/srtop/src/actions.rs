//! Process action authorization, the dry-run action contract, confirmed
//! graceful termination and the observed outcome of a sent request (D1 §6.2
//! node identity, §7.7 semantic input routing, §18.2 event deduplication and
//! Appendix B settlement, §27 server security controls; D2 T24, T32; PX-028,
//! PX-030, PX-031).
//!
//! Everything that decides whether a process may be acted on lives here, on
//! the server:
//!
//! * [`ActionIntent`] is the immutable record of one prepared action: an
//!   intent ID minted by the server, the exact [`ProcessKey`]s it targets, the
//!   operation, its parameters, the account and client instance it was
//!   prepared for, and when it was created and expires. Its fields are
//!   private and it has no setter: confirming acts on what was prepared, never
//!   on the selection the client holds when it confirms.
//! * [`ProcessActions`] is the server-only interface an authorized intent
//!   reaches. It is handed an [`Authorized`], which only [`ActionGate`] can
//!   construct, after it re-checked every target against the latest scan.
//!   Production has exactly two implementations, which PX-008's audit pins:
//!   [`DryRunExecutor`], which sends nothing, and
//!   [`crate::terminate::PidfdTerminator`] (PX-030), which sends SIGTERM
//!   through an identity-checked PID file descriptor ([`crate::handle`]) and
//!   never by PID.
//! * [`ActionOutcome`] keeps the six results apart: refused, unsupported,
//!   requested, observed complete, failed and outcome unknown. An executor
//!   reports only what it did ([`Execution`]); it cannot report an observed
//!   completion, which only a later observation of the process can establish
//!   (PX-031). A sent SIGTERM is *requested*: the process may handle or ignore
//!   it, and whether it exited is not observed here.
//! * Read-only mode is enforced here, at both entry points, not only by the
//!   disabled buttons: a click that reaches a handler in read-only mode is
//!   refused whatever the store says about the button.
//!
//! **The confirmation panel (PX-030).** Prepare ("Terminate…") builds the
//! intent, and the gate publishes an inline confirmation for it from standard
//! widgets: a `Row` holding a `Text` that names the exact process and its
//! owner, and a `Button` that confirms exactly that intent. The three nodes
//! are fresh for every intent and never reused (§6.2): the `n`-th intent of a
//! run (from 0) takes [`PanelIds::at`]`(base, n)`, IDs `base + 3n` to
//! `base + 3n + 2`, and a run shows at most [`DEFAULT_CONFIRMATION_PANELS`]
//! of them; past that Prepare is refused until srtop restarts. `base` is
//! drawn afresh for every run ([`random_panel_base`], PX-031 verification
//! round 1): a Confirm click from an earlier run of srtop names a node of
//! that run's range, which a restarted instance does not hold, so event
//! validation rejects it even after the new run has shown a panel in the
//! same slot. Revisions restart with the session, so the intent's freshness
//! check alone could not tell the two runs' clicks apart. The runtime has no
//! way to remove an event handler, so the panel handlers are all registered
//! once, before the socket is served ([`crate::install_actions`]), each
//! bound to its slot: a click on slot `n` can confirm only the intent shown
//! in slot `n`, never a later one. A withdrawn panel is deleted in the commit that withdraws it, so a click
//! still in flight names a node that no longer exists and event validation
//! rejects it (§7.4). Repeated prepare/cancel cycles leave the live node
//! count, the handler table and the handle table as they were.
//!
//! **What withdraws an intent (PX-030).** Cancel; expiry; navigation — the
//! server's resolved selection no longer naming the intent's process
//! instance (another row selected, the selection cleared, or a filter,
//! search or view switch that moves it); read-only mode; and the target no
//! longer being the latest scan's eligible instance (it exited, another
//! process took its PID, its owner changed, it became protected). Confirm
//! checks every one of them itself; the view also asks the gate to
//! [`ActionGate::revalidate`] on a selection change and on every sample, so
//! the panel is withdrawn as soon as it is stale. A paused or resuming view
//! holds the intent, its Confirm disabled, rather than withdrawing it; expiry
//! and navigation still withdraw it.
//!
//! **A target no action applies to (PX-031-G01).** While the inspector's
//! target is not the latest scan's own listed instance — a historical
//! record, an instance whose PID another process now holds, a row the
//! latest scan did not confirm, one the server no longer knows, or a listed
//! row a detail read found exited — Prepare and any shown Confirm are
//! published disabled, and Prepare's accessible description says why
//! ([`target_of`]). The view plans that with the inspector's lines
//! ([`ActionGate::ineligible_target_controls`]), so no revision shows such a
//! target with an action enabled; only the gate's own publication enables
//! them again, for a live target. Prepare and Confirm still refuse such a
//! target themselves ([`Refusal::Historical`] and the rest, unchanged).
//!
//! **Protected targets.** PID 1, the namespace's init; any PID configured
//! with `--protect-pid`; and, for this host's live processes, the support
//! chain the server derives from its own process tree ([`SupportChain`],
//! [`crate::support`]): srtop itself and its ancestors, and each connected
//! client's transport (the socket peer, the SSH bridge) and its ancestors
//! (the SSH session serving it). None of this is the only boundary: the
//! owner, identity and freshness checks apply to every target first.
//!
//! Freshness is the intent's own, never the session's revision. A confirm
//! click is accepted when it was observed at or after the revision that
//! published this intent's confirmation (§7.7 `observed_revision`), by the
//! client instance that prepared it, before its expiry, while the selection
//! still names it and every target is still the instance the latest scan
//! confirmed, owned by the account and not protected. Telemetry commits
//! between the two clicks advance the revision and change nothing here. A
//! confirm is single-use: the intent is consumed whatever the result, its
//! panel deleted, and redelivery of the same event is answered from the
//! runtime's dedupe cache without re-running this handler (§18.2).
//!
//! The handlers read no event argument. A click names only its button; the
//! target is the process the server resolved as selected when Prepare was
//! clicked, so no argument a client attaches can widen, narrow or change the
//! target set.
//!
//! **One question in the dashboard's window (PX-073-G21).** A gate placed in
//! the window's Terminate sheet ([`ActionGate::place_in_sheet`]) has no
//! Prepare button: opening the sheet prepares ([`question_requested`]), so
//! the intent, its immutability, its expiry, its panel of fresh nodes and
//! every check of it are the ones above, and the sheet shows the question
//! that intent's own Terminate button answers. The question, its reasons and
//! the line that later says what became of the process are
//! [`crate::question`]'s, published by this gate in the transaction that
//! creates or deletes the button. The process is the one the command is about
//! for the client that gave it, or none where that is not certain
//! ([`ProcessView::aim`]). Every event of the sheet counts for
//! the question it was made on: it is accepted only while that question's
//! sheet is presented and only when observed at or after the commit that
//! presented it ([`of_presented_question`]), and the question is withdrawn
//! with its sheet, whatever dismissed it. An expired question offers Ask Again, which asks anew for the
//! same instance and nothing else ([`ActionGate::ask_again`]); the refresh
//! loop's timer withdraws it on time whatever the sampling interval, paused
//! or not ([`ActionGate::observation_due`]).
//!
//! **Request and observed outcome are published apart (PX-031).** The
//! actions status ([`crate::ACTIONS_STATUS`]) says what the server did with
//! the request: `Requested` means the kernel accepted SIGTERM for that
//! instance, nothing more. What was seen of the process afterwards is a
//! separate line ([`crate::ACTIONS_OBSERVED`]), driven by the server's own
//! scans, never by the executor:
//!
//! * a sent request is **watched** for [`DEFAULT_OBSERVATION_WINDOW`] on
//!   the gate's suspend-aware clock, by the exact [`ProcessKey`] it was sent
//!   to; nothing is sent again, and nothing else is sent, whatever is seen;
//! * **exited after the request** only when a scan *sampled after the
//!   settlement* (the second scan the view applies after it; the first may
//!   have been taken before the signal) establishes, before the deadline,
//!   that this instance is gone: another instance holds its PID, or its
//!   last-observed record says it exited ([`crate::lastseen`]: a positive
//!   absence, never an unreadable, capped or evicted row). It is never
//!   called terminated by srtop: a process that was exiting anyway, or a
//!   zombie (which accepts the signal), is reported the same way, and the
//!   line says the cause is not known. An exit *and reap* seen before the
//!   settlement is never attributed: the request then fails or is refused
//!   ("nothing was sent"), and no watch starts. A process already exited
//!   but not yet reaped when Confirm arrives still accepts the signal, so it
//!   is watched and, once reaped, reported exited after the request: true
//!   of the instance, though its exit came first;
//! * **still running** when, at the deadline, the latest such scan still
//!   lists the instance. A zombie stays listed until it is reaped and the
//!   scan does not read its state, so the line says that too rather than
//!   calling it exited;
//! * **outcome unknown** when, at the deadline, no such scan was applied,
//!   the view is paused or resuming, or the latest scan neither lists the
//!   instance nor establishes an exit.
//!
//! The deadline is enforced by the refresh loop's timer
//! ([`crate::refresh::poll`]) as well as by every sample, so it fires while
//! the view is paused too. One request is watched at a time; a newer sent
//! request replaces the watch. The watch lives only in this process: a
//! restarted srtop holds no intent and no watch, so nothing from an earlier
//! run can be confirmed, retried or reported against a replacement.
//!
//! **Settlement.** Every refusal, failure or unsupported result of a handler
//! is a reported action result: the handler commits the status and returns,
//! so the runtime settles the event `PROCESSED` and its result cache answers
//! a redelivery `DUPLICATE` at the same `revision_after_effect`, whose
//! committed state carries the result (§18.2, Appendix B). `REJECTED` comes
//! only from event validation (unknown or disabled node, a future
//! `observed_revision`, a client binding mismatch), never from a handler.
//!
//! **Log.** Each prepared intent and its settlement — prepared, refused,
//! requested, failed, cancelled, withdrawn, watched and observed — is one
//! bounded stderr line of fixed words and numbers ([`ActionLog`]): the
//! intent number, the operation, PID and owner UID. No process name, command
//! line, environment, path or error text is logged.

use crate::chrome::{self, Sheet};
use crate::dashboard::WindowChange;
use crate::on_demand::{MonotonicClock, SuspendAwareClock};
use crate::question::{self, Aftermath, SheetView, Subject};
use crate::refresh::{lock_view, CommandOf, ProcessView};
use crate::source::{Observed, ProcessKey};
use crate::window;
use crate::{
    bounded, ACTIONS_OBSERVED, ACTIONS_ROW, ACTIONS_STATUS, ACTION_CANCEL, ACTION_PREPARE,
};
use srui_sdk::{
    Button, NodeId, Row, SpacingRole, Text, TextRole, ACCESSIBLE_DESCRIPTION, ENABLED, LABEL, TEXT,
    VISIBILITY,
};
use srui_sessiond::{Session, SessionError};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a prepared intent can be confirmed (PX-028): long enough to read
/// the confirmation, short enough that a forgotten one does not linger.
pub const DEFAULT_INTENT_LIFETIME: Duration = Duration::from_secs(30);
/// The longest actions status, before the cut mark.
pub const MAX_ACTIONS_STATUS_BYTES: usize = 1024;
/// The longest Confirm label, before the cut mark.
pub const MAX_CONFIRM_LABEL_BYTES: usize = 512;
/// The longest confirmation question, before the cut mark (PX-030).
pub const MAX_PANEL_TEXT_BYTES: usize = 512;
/// The longest accessible description of Prepare, which names why no action
/// applies to the selected target (PX-031-G01), before the cut mark.
pub const MAX_PREPARE_DESCRIPTION_BYTES: usize = 512;
/// The longest process description an intent carries.
const MAX_WHO_BYTES: usize = 256;
/// The PIDs no intent may target, whatever the source: PID 1, the
/// namespace's init. `--protect-pid` adds to it, and the live support chain
/// is checked besides (PX-030); this set is never the only authorization
/// boundary.
pub const DEFAULT_PROTECTED_PIDS: [u32; 1] = [1];
/// The most PIDs `--protect-pid` may name (PX-030).
pub const MAX_CONFIGURED_PROTECTED_PIDS: usize = 64;

/// The nodes one confirmation panel takes: its row, question and Confirm.
pub const PANEL_IDS: u64 = 3;
/// How many confirmation panels one run of srtop shows at most (PX-030):
/// every intent takes fresh node IDs, which the session never reuses (§6.2),
/// and every panel's Confirm handler is registered at start. Past this many
/// prepared intents, Prepare is refused until srtop restarts.
pub const DEFAULT_CONFIRMATION_PANELS: u32 = 4096;
/// The first node ID any confirmation panel can take (PX-030, PX-031):
/// 2^32, far above every fixed node (at most 103, the saved views' status,
/// PX-069).
pub const PANEL_RANGE_START: u64 = 1 << 32;
/// The node IDs one run's panels span: [`DEFAULT_CONFIRMATION_PANELS`]
/// panels of [`PANEL_IDS`] nodes (PX-031).
pub const PANEL_RUN_SPAN: u64 = PANEL_IDS * DEFAULT_CONFIRMATION_PANELS as u64;
/// How many disjoint run ranges a run's base is drawn from (PX-031): 2^39.
/// Two runs collide only if they draw the same range, with probability
/// 2^-39 (about 1.8 × 10^-12) per pair of runs. The highest panel node ID,
/// `PANEL_RANGE_START + PANEL_RUN_BASES × PANEL_RUN_SPAN - 1`, is about
/// 6.8 × 10^15, below 2^53, so no client that holds node IDs as doubles
/// loses one.
pub const PANEL_RUN_BASES: u64 = 1 << 39;

/// A fresh base for this run's confirmation panels (PX-031):
/// `PANEL_RANGE_START + k · PANEL_RUN_SPAN` for `k` drawn uniformly from
/// `[0, PANEL_RUN_BASES)`. The draw hashes this process's ID and the wall
/// clock with the standard library's randomly keyed SipHash
/// (`RandomState`, seeded from the operating system's random source), so it
/// needs no new dependency; `2^64` is a multiple of `PANEL_RUN_BASES`, so the
/// reduction is unbiased.
pub fn random_panel_base() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos()),
    );
    PANEL_RANGE_START + (hasher.finish() % PANEL_RUN_BASES) * PANEL_RUN_SPAN
}

pub const PREPARE_LABEL: &str = "Prepare dry run: terminate selected";
pub const PREPARE_DESCRIPTION: &str =
    "Checks the process selected in the table on the server and prepares a dry-run request for it alone. Nothing is sent to any process.";
/// The prepare button of `--actions terminate` (PX-030).
pub const TERMINATE_LABEL: &str = "Terminate…";
pub const TERMINATE_DESCRIPTION: &str =
    "Checks the process selected in the table on the server and asks you to confirm it by name below. Nothing is sent until you confirm.";
pub const CONFIRM_DESCRIPTION: &str =
    "Confirms the prepared request for the process it names, which the server checks again first.";
pub const CANCEL_LABEL: &str = "Cancel";
/// A confirmation's Confirm button in a sheet's button row, where the
/// question above it names the process (PX-073-G15), a dry run's too
/// (PX-073-G21).
pub const SHEET_CONFIRM_TERMINATE: &str = "Terminate";
pub const CANCEL_DESCRIPTION: &str = "Discards the prepared request without acting on it.";
pub const READ_ONLY_STATUS: &str =
    "Read-only: this server refuses every process action; nothing can be prepared or sent";
pub const DRY_RUN_STATUS: &str =
    "Dry run: Prepare checks the selected process and Confirm records the request; nothing is ever sent to a process";
/// The idle status of `--actions terminate` (PX-030).
pub const TERMINATE_STATUS: &str =
    "Terminate… checks the selected process and asks you to confirm it by name; Confirm sends it SIGTERM, a request it may handle or ignore";
/// The fixed action controls' nodes: the row, Prepare, Cancel, the status
/// and the observed outcome (PX-031). A pending intent adds its panel's
/// [`PANEL_IDS`] nodes.
pub const ACTIONS_NODE_COUNT: usize = 5;

/// How long, after the kernel accepted SIGTERM for a process, srtop watches
/// whether that instance exits (PX-031). Long enough for several scans at
/// the devbox's 1 s interval and for a cooperative process to clean up;
/// after it the watch settles as still running or outcome unknown, and
/// nothing is ever sent again.
pub const DEFAULT_OBSERVATION_WINDOW: Duration = Duration::from_secs(10);
/// The longest observed-outcome line, before the cut mark (PX-031).
pub const MAX_OBSERVED_BYTES: usize = 512;
/// The longest action log line, before the cut mark (PX-031).
pub const MAX_ACTION_LOG_BYTES: usize = 160;
/// The observed-outcome line while no sent request was watched (PX-031).
pub const OBSERVED_IDLE: &str = "Observed outcome: no sent request is being watched";

/// Whether this server may act on processes at all (PX-028, PX-030).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionMode {
    /// Every action is refused on the server; the controls are disabled.
    ReadOnly,
    /// Actions are authorized exactly as a real one would be and handed to
    /// the dry-run executor, which sends nothing.
    DryRun,
    /// Actions are authorized and a confirmed one is handed to the real
    /// executor, which sends SIGTERM through a process handle (PX-030).
    Terminate,
}

impl ActionMode {
    /// The `--actions` argument: `read-only`, `dry-run` or `terminate`.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "read-only" => Some(Self::ReadOnly),
            "dry-run" => Some(Self::DryRun),
            "terminate" => Some(Self::Terminate),
            _ => None,
        }
    }
}

/// The three nodes of one confirmation panel (PX-030): slot `n` of a run
/// whose base is `base` is `base + 3n` (the row), `+ 1` (the question) and
/// `+ 2` (Confirm).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelIds {
    pub row: NodeId,
    pub question: NodeId,
    pub confirm: NodeId,
}

impl PanelIds {
    pub fn at(base: u64, slot: u32) -> Self {
        let row = base + PANEL_IDS * u64::from(slot);
        Self {
            row: NodeId::new(row),
            question: NodeId::new(row + 1),
            confirm: NodeId::new(row + 2),
        }
    }

    /// The panel `node` belongs to, and its slot, when `node` is in the
    /// panels' range: what a client replica can tell from a node ID alone.
    pub fn containing(node: NodeId) -> Option<(Self, u32)> {
        let offset = node.get().checked_sub(PANEL_RANGE_START)?;
        if offset >= PANEL_RUN_BASES * PANEL_RUN_SPAN {
            return None;
        }
        let within = offset % PANEL_RUN_SPAN;
        let slot = u32::try_from(within / PANEL_IDS).ok()?;
        Some((Self::at(node.get() - within, slot), slot))
    }
}

/// What an intent asks for. The only operation is a graceful termination
/// request (SIGTERM); further families are later tickets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionOperation {
    Terminate,
}

impl ActionOperation {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Terminate => "terminate",
        }
    }

    /// "Terminate".
    fn title(self) -> &'static str {
        match self {
            Self::Terminate => "Terminate",
        }
    }
}

/// Which processes an intent's targets were chosen from. Fixed by the
/// button on the server; never read from a client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetScope {
    /// The one process the server resolved as selected.
    SelectedProcess,
}

/// An intent's parameters, chosen by the server for the button clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionParameters {
    scope: TargetScope,
}

impl ActionParameters {
    pub fn scope(&self) -> TargetScope {
        self.scope
    }
}

/// An intent's identity, minted by the server, increasing within one gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IntentId(u64);

impl IntentId {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Who an intent was prepared for: the account the server acts as (the
/// daemon's own, which §27 binds to the authenticated SSH user) and the
/// client instance whose click prepared it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionContext {
    account: u32,
    client_instance_id: Vec<u8>,
}

impl ActionContext {
    pub fn account(&self) -> u32 {
        self.account
    }

    pub fn client_instance_id(&self) -> &[u8] {
        &self.client_instance_id
    }
}

/// One process instance an intent targets, as the server admitted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionTarget {
    key: ProcessKey,
    pid: u32,
    owner: u32,
    who: String,
    /// The owner as the sheet's question states it: `alex (UID 1001)`.
    owned_by: String,
}

impl ActionTarget {
    pub fn key(&self) -> &ProcessKey {
        &self.key
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn owner(&self) -> u32 {
        self.owner
    }

    /// "PID 4101 · worker".
    pub fn who(&self) -> &str {
        &self.who
    }
}

/// One prepared action (PX-028). Immutable: built once by
/// [`ActionGate::prepare`], read through getters, consumed by
/// [`ActionGate::confirm`], [`ActionGate::cancel`] or a withdrawal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionIntent {
    id: IntentId,
    targets: Vec<ActionTarget>,
    operation: ActionOperation,
    parameters: ActionParameters,
    context: ActionContext,
    created_at: Duration,
    expires_at: Duration,
}

impl ActionIntent {
    pub fn id(&self) -> IntentId {
        self.id
    }

    pub fn targets(&self) -> &[ActionTarget] {
        &self.targets
    }

    pub fn operation(&self) -> ActionOperation {
        self.operation
    }

    pub fn parameters(&self) -> ActionParameters {
        self.parameters
    }

    pub fn context(&self) -> &ActionContext {
        &self.context
    }

    /// When it was prepared, on the gate's monotonic clock.
    pub fn created_at(&self) -> Duration {
        self.created_at
    }

    /// The first instant, on the gate's monotonic clock, at which it can no
    /// longer be confirmed.
    pub fn expires_at(&self) -> Duration {
        self.expires_at
    }

    /// "terminate PID 4101 · worker".
    fn subject(&self) -> String {
        format!("{} {}", self.operation.verb(), self.whom())
    }

    /// "PID 4101 · worker".
    fn whom(&self) -> String {
        let whom: Vec<&str> = self.targets.iter().map(|target| target.who()).collect();
        whom.join(", ")
    }

    /// Whether the server's resolved selection still names this intent's
    /// process (PX-030): navigating away withdraws it.
    fn still_selected(&self, targets: &dyn ActionTargets) -> bool {
        match self.parameters.scope {
            TargetScope::SelectedProcess => {
                let selected = targets.selected();
                self.targets
                    .iter()
                    .all(|target| selected.as_ref() == Some(&target.key))
            }
        }
    }
}

/// What the latest scan says about one process instance (PX-028).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetState {
    /// The latest scan listed exactly this instance.
    Current {
        pid: Observed<u32>,
        owner: Observed<u32>,
        thread: bool,
        who: String,
    },
    /// A row kept from an earlier scan: the latest one did not confirm it.
    Unconfirmed,
    /// Only a last-observed record is left of it, which says that it exited
    /// (PX-021).
    Historical,
    /// Only a last-observed record is left of it, and nothing established
    /// that it exited: a scan that could not list it all, or a record evicted
    /// at a limit (PX-021, PX-073-G21).
    Unobserved,
    /// The latest scan lists another instance under its PID.
    Replaced,
    /// The server knows nothing of it.
    Unknown,
}

/// What the gate asks of the server's process view: never of the client.
pub trait ActionTargets {
    /// The account the server acts as, as the source states it.
    fn account(&self) -> Observed<u32>;
    /// Whether the view is paused, so its rows are not the latest scan.
    fn paused(&self) -> bool;
    /// Whether the view shows the recorded history (PX-091): every process
    /// action is refused and published disabled, and a pending intent is
    /// withdrawn, until the user chooses Live again. The rows stay the
    /// latest scan, so a watched request is still observed.
    fn inspecting_history(&self) -> bool;
    /// Whether the view was resumed and has not yet published a sample, so
    /// its rows are still the frozen ones, not the latest scan.
    fn resuming(&self) -> bool;
    /// Whether the view's rows are out of date, by the rule that marks the
    /// window's figures `stale` (PX-073-G21): three intervals without a
    /// sample, so never for one late scan. A view that marks none has none.
    fn stale(&self) -> bool {
        false
    }
    /// The process instance the server resolved as selected.
    fn selected(&self) -> Option<ProcessKey>;
    /// Whether that instance has a row published now: a filtered process, or
    /// the record of one that left, has none, and no command names it.
    fn selection_published(&self) -> bool {
        self.selected().is_some()
    }
    /// Which process that is, in the words of its row (`PID 4410 · name`), kept after the row has
    /// left the list (PX-073-G21).
    fn selected_who(&self) -> Option<String> {
        None
    }
    /// The account name of `uid`, where the server knows it.
    fn account_name(&self, _uid: u32) -> Option<String> {
        None
    }
    /// What the latest scan says about `key`.
    fn state_of(&self, key: &ProcessKey) -> TargetState;
    /// How many samples the view has applied (PX-031): strictly increasing,
    /// so the gate can tell a scan sampled after a request from one that may
    /// have been taken before it.
    fn scans(&self) -> u64;
    /// Whether the scans so far *established* that `key` exited (PX-031):
    /// another instance holds its PID, or its last-observed record says it
    /// exited. A row that is merely absent, unreadable, capped or evicted is
    /// not an exit.
    fn exited(&self, key: &ProcessKey) -> bool;
    /// Whether the view established that `key`, though its row is still
    /// listed, exited (PX-021, PX-031-G01): a detail read found it gone, and
    /// the inspector calls it a historical record until the next sample
    /// takes its row out. Only what the controls are published as asks this.
    fn departed(&self, key: &ProcessKey) -> bool;
}

/// Which part of the chain that serves this session a process is (PX-030).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportRole {
    /// srtop itself: the daemon that holds the session.
    ThisServer,
    /// A process srtop descends from.
    ServerAncestor,
    /// A connected client's transport: the process at the other end of its
    /// socket (the SSH bridge).
    ClientTransport,
    /// A process a client's transport descends from (its SSH session).
    TransportAncestor,
}

impl SupportRole {
    fn describe(self) -> &'static str {
        match self {
            Self::ThisServer => "this server (srtop) itself",
            Self::ServerAncestor => "an ancestor of this server",
            Self::ClientTransport => "a connected client's transport (its SSH bridge)",
            Self::TransportAncestor => {
                "an ancestor of a connected client's transport (its SSH session)"
            }
        }
    }
}

/// The processes that serve this session, which no action may target
/// (PX-030). Derived on the server from its own process tree and its own
/// connections, never from anything a client names.
pub trait SupportChain: Send + Sync {
    /// `Err` when `key`, PID `pid`, is part of the chain, or when the chain
    /// cannot be established for the processes `key` belongs to.
    fn protects(&self, key: &ProcessKey, pid: u32) -> Result<(), Refusal>;
}

/// Why an action was refused (PX-028, PX-030).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The server is read-only.
    ReadOnly,
    /// The source does not state the account the server acts as.
    AccountUnknown,
    /// The view is paused, so its rows are not the latest scan.
    Paused,
    /// The view was resumed and waits for its first sample: its rows, and
    /// what they confirm, are still those of before the pause.
    Resuming,
    /// The view shows the recorded history (PX-091): no action applies to a
    /// recorded sample, and none is taken while History is shown.
    History,
    /// The view's rows are out of date ([`ActionTargets::stale`]): a request
    /// waits for the next sample (PX-073-G21).
    Stale,
    /// The selected process is not the one the requesting client chose or was
    /// shown as selected (PX-073-G21).
    SelectedElsewhere,
    /// No process row is selected.
    NothingSelected,
    /// A thread row is selected; actions target processes.
    NotAProcess,
    /// The scan could not read the process's PID.
    PidUnknown,
    /// The latest scan did not confirm the process: its row is kept from an
    /// earlier one.
    Unconfirmed,
    /// The process exited; only its last-observed record remains.
    Historical,
    /// Only its last-observed record remains, and whether it exited is not
    /// known (PX-073-G21).
    Unobserved,
    /// Another process now holds its PID.
    Replaced,
    /// The server knows nothing of the process.
    Unknown,
    /// The process is not the account's own: another owner, or one the scan
    /// could not read.
    NotOwned { owner: Observed<u32>, account: u32 },
    /// The process is protected: PID 1 or a configured PID.
    Protected(u32),
    /// The process serves this session (PX-030).
    SupportChain { pid: u32, role: SupportRole },
    /// The chain that serves this session could not be established, so no
    /// process of this host may be acted on (PX-030).
    SupportChainUnknown(String),
    /// Confirm or Cancel with no prepared intent.
    NoPendingIntent,
    /// A click on a confirmation that is no longer the one shown (PX-030).
    Withdrawn,
    /// Another client instance prepared the intent.
    OtherClient,
    /// The click was observed before the confirmation it would confirm was
    /// published.
    StaleConfirmation {
        observed: u64,
        confirmable_from: Option<u64>,
    },
    /// The intent expired.
    Expired,
    /// The account the server acts as is not the one it was prepared for.
    AccountChanged,
    /// The server's resolved selection no longer names the intent's process
    /// (PX-030).
    Navigated,
    /// This run has shown every confirmation panel it may (PX-030).
    PanelsExhausted { limit: u32 },
    /// The executor could not hold the process for signalling, so nothing was
    /// sent (PX-030).
    NotHeld(String),
}

impl Refusal {
    pub fn describe(&self) -> String {
        match self {
            Self::ReadOnly => "this server is read-only and refuses every process action".into(),
            Self::AccountUnknown => "the account this server acts as is not known".into(),
            Self::Paused => {
                "the view is paused, so its rows are not the latest scan; resume it first".into()
            }
            Self::Resuming => {
                "the view is resuming: waiting for a fresh sample; its rows are still those of before the pause"
                    .into()
            }
            Self::History => {
                "the view shows recorded history, to which no action applies; choose Live first"
                    .into()
            }
            Self::Stale => {
                "no sample arrived for three intervals, so the rows are out of date".into()
            }
            Self::SelectedElsewhere => {
                "the selected process was changed by another client or a search".into()
            }
            Self::NothingSelected => "select a process row first".into(),
            Self::NotAProcess => "a thread is selected; actions target processes".into(),
            Self::PidUnknown => "the scan could not read the process's PID".into(),
            Self::Unconfirmed => {
                "the latest scan did not confirm the process; its row is kept from an earlier scan"
                    .into()
            }
            Self::Historical | Self::Unobserved => {
                "the process left; only its last-observed record remains".into()
            }
            Self::Replaced => "another process now holds its PID".into(),
            Self::Unknown => "the server does not know the process".into(),
            Self::NotOwned {
                owner: Observed::Known(owner),
                account,
            } => format!("the process is owned by UID {owner}, not this account (UID {account})"),
            Self::NotOwned {
                owner: Observed::Missing(reason),
                account,
            } => format!(
                "the process's owner is {}, so it is not known to be this account's (UID {account})",
                reason.describe()
            ),
            Self::Protected(pid) => format!("PID {pid} is protected"),
            Self::SupportChain { pid, role } => {
                format!("PID {pid} is {}, which serves this session", role.describe())
            }
            Self::SupportChainUnknown(why) => format!(
                "the processes serving this session could not be established ({why}), so no process of this host can be acted on"
            ),
            Self::NoPendingIntent => "nothing is prepared".into(),
            Self::Withdrawn => "this confirmation was withdrawn".into(),
            Self::OtherClient => "another client prepared this request".into(),
            Self::StaleConfirmation { .. } => {
                "the click was made before this request's confirmation was shown".into()
            }
            Self::Expired => "the prepared request expired".into(),
            Self::AccountChanged => "the account changed since the request was prepared".into(),
            Self::Navigated => "the selection moved off the process this request names".into(),
            Self::PanelsExhausted { limit } => format!(
                "this server has shown the {limit} confirmations it allows in one run; restart srtop to prepare more"
            ),
            Self::NotHeld(why) => format!("the process could not be held for signalling: {why}"),
        }
    }
}

/// Why no action can be prepared or confirmed on `targets` now, whatever the
/// target (PX-028): the view is paused, or resumed and still showing the
/// frozen rows until its first sample is applied. `None` when its rows are
/// the latest scan. The one rule the gate checks at Prepare and Confirm and
/// publishes its controls' enabled state by.
pub fn hold_of(targets: &dyn ActionTargets) -> Option<Refusal> {
    if targets.paused() {
        Some(Refusal::Paused)
    } else if targets.resuming() {
        Some(Refusal::Resuming)
    } else {
        None
    }
}

/// Why no action can be prepared or confirmed on `targets` now, whatever the
/// target: the view shows the recorded history (PX-091), or its rows are
/// not the latest scan ([`hold_of`]) or out of date
/// ([`ActionTargets::stale`], PX-073-G21). What Prepare and Confirm check and
/// what the controls' enabled state is published by. Observation of a sent
/// request asks [`hold_of`] alone: in History the rows are still current.
pub fn gate_of(targets: &dyn ActionTargets) -> Option<Refusal> {
    if targets.inspecting_history() {
        Some(Refusal::History)
    } else {
        hold_of(targets).or_else(|| targets.stale().then_some(Refusal::Stale))
    }
}

/// Why no action applies to a target in `state` (PX-031-G01): it is not the
/// latest scan's own listed instance, or (`departed`) a detail read found
/// the listed instance exited. `None` for a listed, confirmed instance,
/// whatever its owner or protection: those are Prepare's to refuse. The
/// reason is the one Prepare refuses the target with, and an exit a detail
/// read found is the historical record the next sample leaves.
pub fn ineligible(state: &TargetState, departed: bool) -> Option<Refusal> {
    match state {
        TargetState::Current { .. } if departed => Some(Refusal::Historical),
        TargetState::Current { .. } => None,
        TargetState::Unconfirmed => Some(Refusal::Unconfirmed),
        TargetState::Historical => Some(Refusal::Historical),
        TargetState::Unobserved => Some(Refusal::Unobserved),
        TargetState::Replaced => Some(Refusal::Replaced),
        TargetState::Unknown => Some(Refusal::Unknown),
    }
}

/// Why no action applies to the process the server resolved as selected
/// (PX-031-G01), by its full [`ProcessKey`]: another instance under its PID
/// is never it. `None` when nothing is selected or it is the latest scan's
/// own listed instance. What Prepare and Confirm are published disabled by,
/// beside [`gate_of`]; never what they check, which [`ActionGate::prepare`]
/// and [`ActionGate::confirm`] do in full.
pub fn target_of(targets: &dyn ActionTargets) -> Option<Refusal> {
    let key = targets.selected()?;
    ineligible(&targets.state_of(&key), targets.departed(&key))
}

/// What an executor did with an authorized intent. It has no way to say that
/// a process was observed to end: only observation can say that (PX-031).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Execution {
    Requested,
    Unsupported,
    /// The executor refused before sending anything (PX-030): the process
    /// could not be held, or is not the instance confirmed.
    Refused(Refusal),
    Failed(String),
    OutcomeUnknown(String),
}

/// The typed result of one action (PX-028). The six never collapse into one
/// another: a request is not a completion, and a refusal is not a failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    /// The server refused it; nothing was sent.
    Refused {
        intent: Option<IntentId>,
        reason: Refusal,
    },
    /// The operation is not available here.
    Unsupported {
        intent: Option<IntentId>,
        operation: ActionOperation,
    },
    /// The executor accepted the request. `dry_run`: it sent nothing.
    Requested { intent: IntentId, dry_run: bool },
    /// A later observation established the requested effect (PX-031).
    ObservedComplete { intent: IntentId },
    /// The executor reported that the request failed.
    Failed { intent: IntentId, reason: String },
    /// The executor cannot say whether the request took effect.
    OutcomeUnknown { intent: IntentId, reason: String },
}

impl ActionOutcome {
    /// The outcome of handing intent `intent` to an executor.
    fn of_execution(
        intent: IntentId,
        operation: ActionOperation,
        dry_run: bool,
        execution: Execution,
    ) -> Self {
        match execution {
            Execution::Requested => Self::Requested { intent, dry_run },
            Execution::Unsupported => Self::Unsupported {
                intent: Some(intent),
                operation,
            },
            Execution::Refused(reason) => Self::Refused {
                intent: Some(intent),
                reason,
            },
            Execution::Failed(reason) => Self::Failed { intent, reason },
            Execution::OutcomeUnknown(reason) => Self::OutcomeUnknown { intent, reason },
        }
    }

    /// "refused", "unsupported", "requested", "observed complete", "failed"
    /// or "outcome unknown".
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Refused { .. } => "refused",
            Self::Unsupported { .. } => "unsupported",
            Self::Requested { .. } => "requested",
            Self::ObservedComplete { .. } => "observed complete",
            Self::Failed { .. } => "failed",
            Self::OutcomeUnknown { .. } => "outcome unknown",
        }
    }

    /// The status line for this outcome, of the intent described by
    /// `subject` when there was one.
    fn describe(&self, subject: Option<&str>) -> String {
        let numbered = |intent: Option<IntentId>| match intent {
            Some(intent) => format!(" #{}", intent.get()),
            None => String::new(),
        };
        let about = subject.map_or(String::new(), |subject| format!(" ({subject})"));
        match self {
            Self::Refused { intent, reason } => format!(
                "Refused{}{about}: {}; nothing was requested",
                numbered(*intent),
                reason.describe()
            ),
            Self::Unsupported { intent, operation } => format!(
                "Unsupported{}: this server cannot {} a process; nothing was requested",
                numbered(*intent),
                operation.verb()
            ),
            Self::Requested {
                intent,
                dry_run: true,
            } => format!(
                "Dry run #{} requested{about}: nothing was sent to the process, and whether it ends is not observed",
                intent.get()
            ),
            Self::Requested {
                intent,
                dry_run: false,
            } => format!(
                "Requested #{}{about}: SIGTERM was sent; the process may handle or ignore it, and what is observed of it afterwards is reported separately",
                intent.get()
            ),
            Self::ObservedComplete { intent } => {
                format!("Observed complete #{}{about}", intent.get())
            }
            Self::Failed { intent, reason } => {
                format!("Failed #{}{about}: {reason}", intent.get())
            }
            Self::OutcomeUnknown { intent, reason } => {
                format!("Outcome unknown #{}{about}: {reason}", intent.get())
            }
        }
    }
}

/// What srtop's own scans showed of a process after the kernel accepted
/// SIGTERM for it (PX-031). Never an executor's answer, and never a claim
/// about why the process did what it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservedOutcome {
    /// The deadline has not passed and no exit was established.
    Watching,
    /// A scan sampled after the request established, before the deadline,
    /// that this instance is gone; `within` is how long after the request
    /// that was seen. Whether SIGTERM or something else ended it is not
    /// known.
    ExitedAfterRequest { within: Duration },
    /// At the deadline the latest scan sampled after the request still
    /// listed the instance: it handled or ignored the request, or it is a
    /// zombie, which stays listed until reaped.
    StillRunning,
    /// At the deadline nothing established either.
    Unknown(Unobserved),
}

/// Why a watched request's outcome is unknown at its deadline (PX-031).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unobserved {
    /// No scan sampled after the request was applied before the deadline.
    NoScan,
    /// The view was paused or resuming at the deadline, so its rows were
    /// not the latest scan.
    NotCurrent,
    /// The latest scan neither listed the instance nor established that it
    /// exited (an unreadable, capped or evicted row).
    Unaccounted,
}

impl ObservedOutcome {
    /// "watching", "exited after the request", "still running" or "outcome
    /// unknown".
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Watching => "watching",
            Self::ExitedAfterRequest { .. } => "exited after the request",
            Self::StillRunning => "still running",
            Self::Unknown(_) => "outcome unknown",
        }
    }
}

/// What the latest scan sampled after a request said of its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sighting {
    /// No such scan yet.
    None,
    /// It listed the instance as the latest scan's own.
    Listed,
    /// It neither listed it nor established that it exited.
    Unaccounted,
}

/// The one sent request being watched, or the last one settled (PX-031).
#[derive(Debug, Clone)]
struct Watch {
    intent: IntentId,
    subject: String,
    key: ProcessKey,
    pid: u32,
    /// When the kernel accepted the signal, on the gate's clock.
    sent_at: Duration,
    deadline: Duration,
    /// The view's [`ActionTargets::scans`] at the settlement: a scan counts
    /// as sampled after the request from two more on.
    scans_at_send: u64,
    sighting: Sighting,
    outcome: ObservedOutcome,
}

impl Watch {
    /// The observed-outcome line.
    fn describe(&self, window: Duration) -> String {
        let (id, subject, seconds) = (self.intent.get(), &self.subject, window.as_secs());
        match &self.outcome {
            ObservedOutcome::Watching => format!(
                "Watching #{id} ({subject}): SIGTERM was sent; for {seconds} s srtop checks whether this process instance exits, and sends nothing else"
            ),
            ObservedOutcome::ExitedAfterRequest { within } => format!(
                "Exited after the request #{id} ({subject}): within {:.1} s of SIGTERM being sent a scan established that this process instance is gone; whether SIGTERM or something else ended it is not known",
                within.as_secs_f64()
            ),
            ObservedOutcome::StillRunning => format!(
                "Still running #{id} ({subject}): {seconds} s after SIGTERM was sent the latest scan still lists this process instance; it handled or ignored the request, or exited without being reaped (a zombie stays listed). Nothing else was sent"
            ),
            ObservedOutcome::Unknown(why) => format!(
                "Outcome unknown #{id} ({subject}): {}, so whether it exited within {seconds} s of SIGTERM is not known. Nothing else was sent",
                match why {
                    Unobserved::NoScan => "no scan taken after the request was applied before the deadline",
                    Unobserved::NotCurrent => "the view was paused or resuming at the deadline, so its rows were not the latest scan",
                    Unobserved::Unaccounted => "the latest scan neither lists this process instance nor establishes that it exited",
                }
            ),
        }
    }
}

/// Where the gate records each intent and its settlement (PX-031): one
/// bounded line of fixed words and numbers per event, never a process name,
/// command line, environment, path or error text.
pub trait ActionLog: Send + Sync {
    fn record(&self, line: &str);
}

/// The production [`ActionLog`]: srtop's stderr.
#[derive(Debug, Default)]
pub struct StderrActionLog;

impl ActionLog for StderrActionLog {
    fn record(&self, line: &str) {
        eprintln!("{line}");
    }
}

/// An intent the gate has just re-checked in full (PX-028). Only
/// [`ActionGate::confirm`] constructs one, so an executor can be reached by
/// nothing else.
#[derive(Debug)]
pub struct Authorized<'a> {
    intent: &'a ActionIntent,
}

impl Authorized<'_> {
    pub fn intent(&self) -> &ActionIntent {
        self.intent
    }
}

/// The server-only interface an authorized action reaches (PX-028).
pub trait ProcessActions: Send + Sync {
    /// Whether this executor offers `operation` at all.
    fn supports(&self, operation: ActionOperation) -> bool;
    /// Why this executor can act on nothing on this host, when it cannot
    /// (PX-030): the controls are then published disabled with this reason.
    fn unavailable(&self) -> Option<String> {
        None
    }
    /// Acts on `action`, whose every target the gate has just re-checked.
    fn execute(&self, action: &Authorized<'_>) -> Execution;
}

/// The executor that reports each supported request as requested and sends
/// nothing (PX-028). It holds no handle and calls nothing that could reach a
/// process; `--actions dry-run` uses it.
#[derive(Debug, Clone)]
pub struct DryRunExecutor {
    supported: Vec<ActionOperation>,
}

impl Default for DryRunExecutor {
    fn default() -> Self {
        Self::supporting(&[ActionOperation::Terminate])
    }
}

impl DryRunExecutor {
    /// A dry-run executor that offers exactly `operations`.
    pub fn supporting(operations: &[ActionOperation]) -> Self {
        Self {
            supported: operations.to_vec(),
        }
    }
}

impl ProcessActions for DryRunExecutor {
    fn supports(&self, operation: ActionOperation) -> bool {
        self.supported.contains(&operation)
    }

    fn execute(&self, action: &Authorized<'_>) -> Execution {
        if self.supports(action.intent().operation()) {
            Execution::Requested
        } else {
            Execution::Unsupported
        }
    }
}

/// One confirmation panel as the client holds it (PX-030).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelView {
    pub slot: u32,
    pub question: String,
    pub confirm_label: String,
    /// Confirm's accessible description; in a sheet, why it is disabled
    /// while it is (PX-073-G21).
    pub confirm_description: String,
    pub confirm_enabled: bool,
}

/// What the view publishes with the inspector's lines when no action applies
/// to its target (PX-031-G01): the buttons to disable, and Prepare's
/// description when it changes ([`ActionGate::ineligible_target_controls`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TargetControls {
    pub disable: Vec<NodeId>,
    pub prepare_description: Option<String>,
}

impl TargetControls {
    pub fn is_empty(&self) -> bool {
        self.disable.is_empty() && self.prepare_description.is_none()
    }
}

/// The action controls as the client holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionsView {
    pub prepare_enabled: bool,
    /// Prepare's accessible description: what it does, and why no action
    /// applies to the selected target when none does (PX-031-G01).
    pub prepare_description: String,
    pub cancel_enabled: bool,
    pub status: String,
    /// What was observed of the process after the latest sent request
    /// (PX-031).
    pub observed: String,
    /// The pending intent's confirmation panel, when one is pending.
    pub panel: Option<PanelView>,
    /// What the window's Terminate sheet says; `None` in the shell, which
    /// has no sheet (PX-073-G21).
    pub sheet: Option<SheetView>,
}

/// A prepared intent, its panel slot, and the revision that published it.
#[derive(Debug, Clone)]
struct Pending {
    intent: ActionIntent,
    /// The panel this intent alone is confirmed through (PX-030).
    slot: u32,
    /// `None` until the transaction publishing it commits.
    confirmable_from: Option<u64>,
}

/// What the status line reports.
#[derive(Debug, Clone)]
enum Report {
    Idle,
    Prepared,
    Cancelled(IntentId),
    /// Withdrawn before it was confirmed (PX-030).
    Withdrawn {
        intent: IntentId,
        subject: String,
        reason: Refusal,
    },
    Outcome {
        outcome: ActionOutcome,
        subject: Option<String>,
    },
}

/// The server's action authority (PX-028): the mode, the one pending intent,
/// and the executor an authorized intent reaches.
pub struct ActionGate {
    mode: ActionMode,
    executor: Arc<dyn ProcessActions>,
    clock: Arc<dyn MonotonicClock>,
    lifetime: Duration,
    protected: BTreeSet<u32>,
    /// The processes serving this session (PX-030).
    support: Arc<dyn SupportChain>,
    next_intent: u64,
    /// How many confirmation panels this gate may show, and the next unused
    /// one (PX-030). A slot is never used twice.
    panel_slots: u32,
    next_slot: u32,
    /// The first node ID of this run's panels (PX-031): drawn per run, so
    /// no node ID of one run's panels names a panel of another.
    panel_base: u64,
    pending: Option<Pending>,
    report: Report,
    /// Why the view's rows are not the latest scan, as the view last said
    /// ([`Self::hold_for`]): Prepare and Confirm are published disabled while
    /// this is `Some`. The checks themselves always ask the view again.
    hold: Option<Refusal>,
    /// Why no action applies to the inspector's target, as the view last
    /// said ([`target_of`], PX-031-G01): Prepare and Confirm are published
    /// disabled while this is `Some`.
    target: Option<Refusal>,
    /// Whether this gate is in a sheet and no published row is selected, as
    /// last recorded ([`Self::hold_for`]): Prepare is then published disabled.
    unselected: bool,
    /// Where the controls live, once created.
    parent: Option<NodeId>,
    /// The width a confirmation's question wraps at, where the controls
    /// are in a sheet (PX-073-G14): a layout hint (§10).
    question_width: Option<f64>,
    /// Where a confirmation's Confirm button is created when not beside its
    /// question: a sheet's button row (PX-073-G15).
    confirm_parent: Option<NodeId>,
    /// The process the sheet is about: the one selected when it opened
    /// (PX-073-G21).
    subject: Option<Subject>,
    /// Whether the selection still names it, as last recorded
    /// ([`Self::hold_for`]): Ask Again asks for that instance alone.
    subject_selected: bool,
    /// The revision from which an event of the Terminate sheet belongs to
    /// what the sheet presents now: the commit that presented it, or that
    /// replaced an expired question by a new one (Ask Again). `None` while
    /// the sheet is not presented, and then no event of it is accepted
    /// (PX-073-G21).
    presented: Option<u64>,
    /// Whether Ask Again replaced what the sheet presents, by a new question
    /// or by a refusal, and no commit has shown that yet.
    replaced: bool,
    /// The request the sheet sent last, while its line is shown.
    aftermath: Option<Aftermath>,
    published: Option<ActionsView>,
    /// The slot of the panel this gate last committed to the store.
    shown: Option<u32>,
    /// How long a sent request is watched (PX-031).
    observation_window: Duration,
    /// The sent request being watched, or the last one settled (PX-031).
    watch: Option<Watch>,
    /// Where intents and their settlement are recorded (PX-031).
    log: Arc<dyn ActionLog>,
}

impl std::fmt::Debug for ActionGate {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ActionGate")
            .field("mode", &self.mode)
            .field("pending", &self.pending)
            .field("report", &self.report)
            .field("watch", &self.watch)
            .finish_non_exhaustive()
    }
}

/// A gate shared by the action handlers.
pub type SharedActions = Arc<Mutex<ActionGate>>;

/// Locks a shared gate. Every state change is complete before the gate
/// publishes, so a panic while publishing leaves a consistent gate.
pub fn lock_actions(gate: &Mutex<ActionGate>) -> std::sync::MutexGuard<'_, ActionGate> {
    gate.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl ActionGate {
    /// A gate in `mode` over `executor`, on a suspend-aware clock, with the
    /// default lifetime, protected PIDs and panel count, and this process's
    /// own support chain (no connection registered).
    pub fn new(mode: ActionMode, executor: Arc<dyn ProcessActions>) -> Self {
        Self {
            mode,
            executor,
            clock: Arc::new(SuspendAwareClock::new()),
            lifetime: DEFAULT_INTENT_LIFETIME,
            protected: DEFAULT_PROTECTED_PIDS.into_iter().collect(),
            support: Arc::new(crate::support::ServerSupportChain::new()),
            next_intent: 1,
            panel_slots: DEFAULT_CONFIRMATION_PANELS,
            next_slot: 0,
            panel_base: random_panel_base(),
            pending: None,
            report: Report::Idle,
            hold: None,
            target: None,
            unselected: false,
            parent: None,
            question_width: None,
            confirm_parent: None,
            subject: None,
            subject_selected: false,
            presented: None,
            replaced: false,
            aftermath: None,
            published: None,
            shown: None,
            observation_window: DEFAULT_OBSERVATION_WINDOW,
            watch: None,
            log: Arc::new(StderrActionLog),
        }
    }

    /// This gate watching a sent request for `window` (PX-031).
    pub fn with_observation_window(mut self, window: Duration) -> Self {
        self.observation_window = window;
        self
    }

    /// This gate recording intents and their settlement in `log` (PX-031).
    pub fn with_log(mut self, log: Arc<dyn ActionLog>) -> Self {
        self.log = log;
        self
    }

    /// What was observed of the latest sent request, if one was sent
    /// (PX-031).
    pub fn observed(&self) -> Option<&ObservedOutcome> {
        self.watch.as_ref().map(|watch| &watch.outcome)
    }

    /// The process instance being watched, while its deadline has not
    /// passed and no exit was established (PX-031): the view keeps its
    /// last-observed record so an exit can be established.
    pub fn observing(&self) -> Option<&ProcessKey> {
        self.watch
            .as_ref()
            .filter(|watch| watch.outcome == ObservedOutcome::Watching)
            .map(|watch| &watch.key)
    }

    /// How long until the watched request's deadline, while one is watched
    /// (PX-031), or until the sheet's question expires, whichever is first
    /// (PX-073-G21): when the refresh loop's timer has to wake.
    pub fn observation_due(&self) -> Option<Duration> {
        let now = self.clock.now().0;
        let watched = self
            .watch
            .as_ref()
            .filter(|watch| watch.outcome == ObservedOutcome::Watching)
            .map(|watch| watch.deadline);
        let asked = self
            .pending
            .as_ref()
            .filter(|_| self.confirm_parent.is_some())
            .map(|pending| pending.intent.expires_at);
        watched
            .into_iter()
            .chain(asked)
            .min()
            .map(|due| due.saturating_sub(now))
    }

    /// Records one bounded log line (PX-031).
    fn record(&self, line: String) {
        self.log.record(&bounded(&line, MAX_ACTION_LOG_BYTES));
    }

    /// Records how a confirmation of `intent` settled (PX-031): its number,
    /// the outcome's kind, the operation, PID and owner. Never a reason's
    /// text, which can quote a system error.
    fn record_settlement(&self, intent: Option<&ActionIntent>, outcome: &ActionOutcome) {
        let dry_run = matches!(outcome, ActionOutcome::Requested { dry_run: true, .. });
        let line = match intent.and_then(|intent| Some((intent, intent.targets.first()?))) {
            Some((intent, target)) => format!(
                "srtop: action #{} {}{}: {} PID {} (UID {})",
                intent.id.get(),
                outcome.kind(),
                if dry_run { " (dry run)" } else { "" },
                intent.operation.verb(),
                target.pid,
                target.owner
            ),
            None => format!(
                "srtop: action confirm {}: nothing is prepared",
                outcome.kind()
            ),
        };
        self.record(line);
    }

    /// Watches the request the kernel just accepted for `intent`'s target
    /// (PX-031), replacing any earlier watch.
    fn watch_sent(&mut self, intent: &ActionIntent, targets: &dyn ActionTargets) {
        let Some(target) = intent.targets.first() else {
            return;
        };
        if let Some(earlier) = self
            .watch
            .as_ref()
            .filter(|watch| watch.outcome == ObservedOutcome::Watching)
        {
            self.record(format!(
                "srtop: action #{} no longer watched: superseded by #{}",
                earlier.intent.get(),
                intent.id.get()
            ));
        }
        let now = self.clock.now().0;
        self.watch = Some(Watch {
            intent: intent.id,
            subject: intent.subject(),
            key: target.key.clone(),
            pid: target.pid,
            sent_at: now,
            deadline: now.saturating_add(self.observation_window),
            scans_at_send: targets.scans(),
            sighting: Sighting::None,
            outcome: ObservedOutcome::Watching,
        });
        self.record(format!(
            "srtop: action #{} watching PID {} for {} s",
            intent.id.get(),
            target.pid,
            self.observation_window.as_secs()
        ));
    }

    /// Observes the watched request on `targets` (PX-031), after a sample or
    /// at the deadline. Before the deadline, an exit established by a scan
    /// sampled after the request settles it as exited after the request,
    /// and a listing is remembered; at the deadline the last such sighting
    /// settles it as still running or outcome unknown. Sends nothing.
    pub fn observe(&mut self, targets: &dyn ActionTargets) {
        let now = self.clock.now().0;
        let current = hold_of(targets).is_none();
        let Some(watch) = self
            .watch
            .as_mut()
            .filter(|watch| watch.outcome == ObservedOutcome::Watching)
        else {
            return;
        };
        let settled = if now >= watch.deadline {
            Some(match (current, watch.sighting) {
                (false, _) => ObservedOutcome::Unknown(Unobserved::NotCurrent),
                (true, Sighting::Listed) => ObservedOutcome::StillRunning,
                (true, Sighting::Unaccounted) => ObservedOutcome::Unknown(Unobserved::Unaccounted),
                (true, Sighting::None) => ObservedOutcome::Unknown(Unobserved::NoScan),
            })
        } else if current && targets.scans() >= watch.scans_at_send.saturating_add(2) {
            // Sampled after the request: the scan before it may have been
            // taken while the signal was being sent.
            if targets.exited(&watch.key) {
                Some(ObservedOutcome::ExitedAfterRequest {
                    within: now.saturating_sub(watch.sent_at),
                })
            } else {
                watch.sighting = match targets.state_of(&watch.key) {
                    TargetState::Current { .. } => Sighting::Listed,
                    _ => Sighting::Unaccounted,
                };
                None
            }
        } else {
            None
        };
        let Some(outcome) = settled else {
            return;
        };
        watch.outcome = outcome;
        let line = match &watch.outcome {
            ObservedOutcome::ExitedAfterRequest { within } => format!(
                "srtop: action #{} observed: PID {} exited after the request (within {:.1} s)",
                watch.intent.get(),
                watch.pid,
                within.as_secs_f64()
            ),
            other => format!(
                "srtop: action #{} observed: PID {} {} at the deadline; nothing else was sent",
                watch.intent.get(),
                watch.pid,
                other.kind()
            ),
        };
        self.record(line);
        self.follow_aftermath(targets);
    }

    /// Records whether `targets`' rows are the latest scan, and whether any
    /// action applies to its selected target (PX-031-G01), so the controls
    /// are published for it. Changes no intent: Prepare and Confirm check
    /// `targets` again themselves.
    pub fn hold_for(&mut self, targets: &dyn ActionTargets) {
        self.hold = gate_of(targets);
        self.target = target_of(targets);
        // In the dashboard's window (a gate placed in a sheet) Prepare, and
        // with it every Terminate… item, is published disabled while no
        // published row is selected (PX-073-G15, second round). Prepare refuses
        // such a request itself ([`Refusal::NothingSelected`]), here as in
        // the shell, where the button stays enabled as it always was.
        self.unselected = self.confirm_parent.is_some() && !targets.selection_published();
        self.subject_selected = self
            .subject
            .as_ref()
            .is_some_and(|subject| targets.selected().as_ref() == Some(&subject.key));
        self.follow_aftermath(targets);
    }

    /// Drops the line about the last request once it has nothing more to say
    /// ([`Aftermath::keeps`]).
    fn follow_aftermath(&mut self, targets: &dyn ActionTargets) {
        let outcome = self.watch.as_ref().map(|watch| &watch.outcome);
        let kept = self
            .aftermath
            .as_mut()
            .is_none_or(|aftermath| aftermath.keeps(outcome, targets.selected()));
        if !kept {
            self.aftermath = None;
        }
    }

    /// Why the controls are on hold, as last recorded.
    pub fn hold(&self) -> Option<&Refusal> {
        self.hold.as_ref()
    }

    /// Why no action applies to the selected target, as last recorded
    /// (PX-031-G01).
    pub fn target(&self) -> Option<&Refusal> {
        self.target.as_ref()
    }

    /// This gate on `clock`, which intents are created and expire by.
    pub fn with_clock(mut self, clock: Arc<dyn MonotonicClock>) -> Self {
        self.clock = clock;
        self
    }

    /// This gate with intents that expire `lifetime` after preparation.
    pub fn with_lifetime(mut self, lifetime: Duration) -> Self {
        self.lifetime = lifetime;
        self
    }

    /// This gate protecting exactly `pids`.
    pub fn with_protected_pids(mut self, pids: impl IntoIterator<Item = u32>) -> Self {
        self.protected = pids.into_iter().collect();
        self
    }

    /// This gate refusing the processes `support` names (PX-030).
    pub fn with_support_chain(mut self, support: Arc<dyn SupportChain>) -> Self {
        self.support = support;
        self
    }

    /// This gate showing at most `slots` confirmation panels (PX-030).
    pub fn with_panel_slots(mut self, slots: u32) -> Self {
        // A run's range holds DEFAULT_CONFIRMATION_PANELS panels (PX-031).
        self.panel_slots = slots.min(DEFAULT_CONFIRMATION_PANELS);
        self
    }

    /// The first node ID of this run's panels (PX-031).
    pub fn panel_base(&self) -> u64 {
        self.panel_base
    }

    /// The nodes of this run's panel `slot`: what its Confirm handler is
    /// registered for ([`crate::install_actions`]).
    pub fn panel_ids(&self, slot: u32) -> PanelIds {
        PanelIds::at(self.panel_base, slot)
    }

    pub fn mode(&self) -> ActionMode {
        self.mode
    }

    /// How long a prepared intent may be confirmed ([`Self::with_lifetime`];
    /// [`DEFAULT_INTENT_LIFETIME`] unless set).
    pub fn lifetime(&self) -> Duration {
        self.lifetime
    }

    /// How many confirmation panels this gate may show: one Confirm handler
    /// is registered for each (PX-030).
    pub fn panel_slots(&self) -> u32 {
        self.panel_slots
    }

    /// The PIDs this gate protects in every source.
    pub fn protected_pids(&self) -> &BTreeSet<u32> {
        &self.protected
    }

    /// The prepared intent, if any.
    pub fn pending(&self) -> Option<&ActionIntent> {
        self.pending.as_ref().map(|pending| &pending.intent)
    }

    /// The panel the pending intent is confirmed through (PX-030).
    pub fn pending_panel(&self) -> Option<PanelIds> {
        self.pending
            .as_ref()
            .map(|pending| PanelIds::at(self.panel_base, pending.slot))
    }

    /// The revision that published the pending intent's confirmation.
    pub fn confirmable_from(&self) -> Option<u64> {
        self.pending
            .as_ref()
            .and_then(|pending| pending.confirmable_from)
    }

    /// The outcome of the latest prepare or confirm that produced one.
    pub fn outcome(&self) -> Option<&ActionOutcome> {
        match &self.report {
            Report::Outcome { outcome, .. } => Some(outcome),
            _ => None,
        }
    }

    /// Why the latest intent was withdrawn, when it was (PX-030).
    pub fn withdrawn(&self) -> Option<(IntentId, &Refusal)> {
        match &self.report {
            Report::Withdrawn { intent, reason, .. } => Some((*intent, reason)),
            _ => None,
        }
    }

    /// Read-only mode, checked by the server at every entry point.
    fn writable(&self) -> Result<(), Refusal> {
        match self.mode {
            ActionMode::ReadOnly => Err(Refusal::ReadOnly),
            ActionMode::DryRun | ActionMode::Terminate => Ok(()),
        }
    }

    /// Admits `key` as a target for `account`: the latest scan's own
    /// instance, a process, with a known PID, owned by `account`, not
    /// protected and not part of the chain serving this session.
    fn admit(
        &self,
        targets: &dyn ActionTargets,
        key: &ProcessKey,
        account: u32,
    ) -> Result<ActionTarget, Refusal> {
        let (pid, owner, thread, who) = match targets.state_of(key) {
            TargetState::Current {
                pid,
                owner,
                thread,
                who,
            } => (pid, owner, thread, who),
            TargetState::Unconfirmed => return Err(Refusal::Unconfirmed),
            TargetState::Historical => return Err(Refusal::Historical),
            TargetState::Unobserved => return Err(Refusal::Unobserved),
            TargetState::Replaced => return Err(Refusal::Replaced),
            TargetState::Unknown => return Err(Refusal::Unknown),
        };
        if thread || key.is_thread() {
            return Err(Refusal::NotAProcess);
        }
        let Observed::Known(pid) = pid else {
            return Err(Refusal::PidUnknown);
        };
        if owner != Observed::Known(account) {
            return Err(Refusal::NotOwned { owner, account });
        }
        if self.protected.contains(&pid) {
            return Err(Refusal::Protected(pid));
        }
        self.support.protects(key, pid)?;
        Ok(ActionTarget {
            key: key.clone(),
            pid,
            owner: account,
            who: bounded(&who, MAX_WHO_BYTES),
            owned_by: match targets.account_name(account) {
                Some(name) => format!(
                    "{} (UID {account})",
                    bounded(&name, question::MAX_NAME_BYTES)
                ),
                None => format!("UID {account}"),
            },
        })
    }

    /// The account the server acts as, when the source states it.
    fn account(targets: &dyn ActionTargets) -> Result<u32, Refusal> {
        match targets.account() {
            Observed::Known(account) => Ok(account),
            Observed::Missing(_) => Err(Refusal::AccountUnknown),
        }
    }

    /// Prepares `operation` on the process the server resolved as selected,
    /// for the client instance `client`, replacing any pending intent. Nothing
    /// is published: [`Self::publish`] does that, and only a published intent
    /// can be confirmed.
    pub fn prepare(
        &mut self,
        targets: &dyn ActionTargets,
        client: &[u8],
        operation: ActionOperation,
    ) -> Result<IntentId, ActionOutcome> {
        self.prepare_unless(None, targets, client, operation)
    }

    /// [`Self::prepare`], refused for `refusal` if there is one.
    fn prepare_unless(
        &mut self,
        refusal: Option<Refusal>,
        targets: &dyn ActionTargets,
        client: &[u8],
        operation: ActionOperation,
    ) -> Result<IntentId, ActionOutcome> {
        // A new Prepare replaces the old intent whatever its result: a
        // refused one leaves nothing pending, and the old panel goes with the
        // next publication.
        self.pending = None;
        if self.confirm_parent.is_some() {
            self.subject = targets.selected().map(|key| Subject {
                named: match (targets.state_of(&key), targets.selected_who(), &key.pid) {
                    (TargetState::Current { who, .. }, ..) | (_, Some(who), _) => {
                        question::named(&who)
                    }
                    (_, None, Observed::Known(pid)) => format!("PID {pid}"),
                    _ => "this process".into(),
                },
                key,
            });
            // The line about an earlier request has been read by now.
            self.aftermath = self.aftermath.take().filter(|earlier| !earlier.settled());
        }
        let prepared = match refusal {
            Some(reason) => Err(ActionOutcome::Refused {
                intent: None,
                reason,
            }),
            None => self.prepare_intent(targets, client, operation),
        };
        match prepared {
            Ok((intent, slot)) => {
                let id = intent.id;
                if let Some(target) = intent.targets.first() {
                    self.record(format!(
                        "srtop: action #{} prepared: {} PID {} (UID {})",
                        id.get(),
                        intent.operation.verb(),
                        target.pid,
                        target.owner
                    ));
                }
                self.pending = Some(Pending {
                    intent,
                    slot,
                    confirmable_from: None,
                });
                self.report = Report::Prepared;
                Ok(id)
            }
            Err(outcome) => {
                self.record(format!("srtop: action prepare {}", outcome.kind()));
                self.report = Report::Outcome {
                    outcome: outcome.clone(),
                    subject: None,
                };
                Err(outcome)
            }
        }
    }

    fn prepare_intent(
        &mut self,
        targets: &dyn ActionTargets,
        client: &[u8],
        operation: ActionOperation,
    ) -> Result<(ActionIntent, u32), ActionOutcome> {
        let refused = |reason| ActionOutcome::Refused {
            intent: None,
            reason,
        };
        self.writable().map_err(refused)?;
        if !self.executor.supports(operation) {
            return Err(ActionOutcome::Unsupported {
                intent: None,
                operation,
            });
        }
        let account = Self::account(targets).map_err(refused)?;
        if let Some(hold) = gate_of(targets) {
            return Err(refused(hold));
        }
        let key = targets
            .selected()
            .ok_or_else(|| refused(Refusal::NothingSelected))?;
        let target = self.admit(targets, &key, account).map_err(refused)?;
        if self.confirm_parent.is_some() && !targets.selection_published() {
            return Err(refused(Refusal::NothingSelected));
        }
        if self.next_slot >= self.panel_slots {
            return Err(refused(Refusal::PanelsExhausted {
                limit: self.panel_slots,
            }));
        }
        // Fresh node IDs for this intent's panel, never used again (§6.2).
        let slot = self.next_slot;
        self.next_slot += 1;
        let id = IntentId(self.next_intent);
        self.next_intent += 1;
        let created_at = self.clock.now().0;
        Ok((
            ActionIntent {
                id,
                targets: vec![target],
                operation,
                parameters: ActionParameters {
                    scope: TargetScope::SelectedProcess,
                },
                context: ActionContext {
                    account,
                    client_instance_id: client.to_vec(),
                },
                created_at,
                expires_at: created_at.saturating_add(self.lifetime),
            },
            slot,
        ))
    }

    /// Confirms the pending intent for the client instance `client`, whose
    /// click was observed at revision `observed`. The intent is consumed
    /// whatever the result; only a fully re-checked one reaches the executor.
    pub fn confirm(
        &mut self,
        targets: &dyn ActionTargets,
        client: &[u8],
        observed: u64,
    ) -> ActionOutcome {
        let pending = self.pending.take();
        let subject = pending.as_ref().map(|pending| pending.intent.subject());
        let outcome = match self.authorize(pending.as_ref(), targets, client, observed) {
            Ok(intent) => {
                let execution = self.executor.execute(&Authorized { intent });
                ActionOutcome::of_execution(
                    intent.id,
                    intent.operation,
                    self.mode == ActionMode::DryRun,
                    execution,
                )
            }
            Err(reason) => ActionOutcome::Refused {
                intent: pending.as_ref().map(|pending| pending.intent.id),
                reason,
            },
        };
        let intent = pending.as_ref().map(|pending| &pending.intent);
        self.record_settlement(intent, &outcome);
        // Only a signal the kernel accepted is watched (PX-031): a dry run
        // sent nothing, and a refusal or failure says nothing was sent. Only
        // an authorized intent reaches the executor, so `Requested` names it.
        if let (Some(intent), ActionOutcome::Requested { dry_run: false, .. }) = (intent, &outcome)
        {
            self.watch_sent(intent, targets);
        }
        if let ActionOutcome::Requested { dry_run, .. } = outcome {
            self.aftermath = self
                .subject
                .clone()
                .map(|subject| Aftermath::new(subject, dry_run));
        }
        self.report = Report::Outcome {
            outcome: outcome.clone(),
            subject,
        };
        outcome
    }

    /// Whether the sheet may offer Ask Again now (PX-073-G21): its question
    /// expired, and the process it was about can still be asked for.
    fn askable_again(&self, target: Option<&Refusal>) -> bool {
        self.expired() && self.subject_selected && self.unavailable_because(target).is_none()
    }

    /// Whether the last question ended because nobody answered it in time,
    /// the timer or a click that came too late having found that out.
    fn expired(&self) -> bool {
        matches!(
            &self.report,
            Report::Withdrawn {
                reason: Refusal::Expired,
                ..
            } | Report::Outcome {
                outcome: ActionOutcome::Refused {
                    reason: Refusal::Expired,
                    ..
                },
                ..
            }
        )
    }

    /// Asks the expired question again (PX-073-G21): a new intent, prepared
    /// and checked like any other, for the instance the expired one named
    /// and no other. Nothing unless it is offered.
    pub fn ask_again(&mut self, targets: &dyn ActionTargets, client: &[u8]) -> bool {
        self.hold_for(targets);
        if !self.askable_again(self.target.as_ref()) {
            return false;
        }
        // A refusal is the sheet's to say.
        let _ = self.prepare(targets, client, ActionOperation::Terminate);
        self.replaced = true;
        true
    }

    /// A click on the Confirm of panel `slot` (PX-030): it confirms the
    /// pending intent only when that intent is the one shown in `slot`. Any
    /// other click is refused and changes nothing: the pending intent, if
    /// any, is another panel's.
    pub fn confirm_panel(
        &mut self,
        targets: &dyn ActionTargets,
        client: &[u8],
        observed: u64,
        slot: u32,
    ) -> ActionOutcome {
        if self.pending.as_ref().map(|pending| pending.slot) != Some(slot) {
            self.record("srtop: action confirm refused: that confirmation was withdrawn".into());
            return ActionOutcome::Refused {
                intent: None,
                reason: Refusal::Withdrawn,
            };
        }
        self.confirm(targets, client, observed)
    }

    /// Every check a confirmation must pass, in full, at the moment of
    /// confirmation.
    fn authorize<'p>(
        &self,
        pending: Option<&'p Pending>,
        targets: &dyn ActionTargets,
        client: &[u8],
        observed: u64,
    ) -> Result<&'p ActionIntent, Refusal> {
        self.writable()?;
        let pending = pending.ok_or(Refusal::NoPendingIntent)?;
        let intent = &pending.intent;
        if intent.context.client_instance_id != client {
            return Err(Refusal::OtherClient);
        }
        // Intent-specific freshness: the click must have been made on this
        // intent's confirmation. Any later revision — a telemetry commit, a
        // sort — leaves it valid.
        match pending.confirmable_from {
            Some(from) if observed >= from => {}
            confirmable_from => {
                return Err(Refusal::StaleConfirmation {
                    observed,
                    confirmable_from,
                })
            }
        }
        if self.clock.now().0 >= intent.expires_at {
            return Err(Refusal::Expired);
        }
        if Self::account(targets)? != intent.context.account {
            return Err(Refusal::AccountChanged);
        }
        // Navigation withdraws an intent (PX-030): confirming acts only on
        // the process the selection still names.
        self.still_named(intent, targets)?;
        if let Some(hold) = gate_of(targets) {
            return Err(hold);
        }
        for target in &intent.targets {
            self.admit(targets, &target.key, intent.context.account)?;
        }
        Ok(intent)
    }

    /// Withdraws the pending intent when it can no longer be confirmed
    /// (PX-030): expired, navigated away from, the server read-only, or its
    /// target no longer the latest scan's eligible instance. A paused,
    /// resuming or stale view keeps it on hold instead, unless it expired or
    /// the selection moved. The panel goes with the next publication.
    pub fn revalidate(&mut self, targets: &dyn ActionTargets) {
        let Some(pending) = &self.pending else {
            return;
        };
        let Some(reason) = self.withdrawal(&pending.intent, targets) else {
            return;
        };
        if let Some(pending) = self.pending.take() {
            self.record(format!(
                "srtop: action #{} withdrawn",
                pending.intent.id.get()
            ));
            self.report = Report::Withdrawn {
                intent: pending.intent.id,
                subject: pending.intent.subject(),
                reason,
            };
        }
    }

    /// Whether the selection still names `intent`'s process: in the window,
    /// as a row published now, which is what Prepare needed too. A process a
    /// filter has since hidden is no longer the one the user looks at; a row
    /// that left because its process did is refused for that (PX-073-G21).
    fn still_named(
        &self,
        intent: &ActionIntent,
        targets: &dyn ActionTargets,
    ) -> Result<(), Refusal> {
        if !intent.still_selected(targets) {
            return Err(Refusal::Navigated);
        }
        if self.confirm_parent.is_none() || targets.selection_published() {
            return Ok(());
        }
        Err(target_of(targets).unwrap_or(Refusal::Navigated))
    }

    /// Why `intent` can no longer be confirmed, if it cannot.
    fn withdrawal(&self, intent: &ActionIntent, targets: &dyn ActionTargets) -> Option<Refusal> {
        if let Err(reason) = self.writable() {
            return Some(reason);
        }
        if self.clock.now().0 >= intent.expires_at {
            return Some(Refusal::Expired);
        }
        if let Err(reason) = self.still_named(intent, targets) {
            return Some(reason);
        }
        // History is no hold (PX-091): an intent prepared on the live rows
        // is withdrawn, so returning to Live never brings it back.
        if targets.inspecting_history() {
            return Some(Refusal::History);
        }
        if gate_of(targets).is_some() {
            return None;
        }
        match Self::account(targets) {
            Err(reason) => return Some(reason),
            Ok(account) if account != intent.context.account => {
                return Some(Refusal::AccountChanged)
            }
            Ok(_) => {}
        }
        intent.targets.iter().find_map(|target| {
            self.admit(targets, &target.key, intent.context.account)
                .err()
        })
    }

    /// Discards the pending intent. Returns what it discarded.
    pub fn cancel(&mut self) -> Option<IntentId> {
        let cancelled = self.pending.take().map(|pending| pending.intent.id);
        self.report = match cancelled {
            Some(id) => {
                self.record(format!("srtop: action #{} cancelled", id.get()));
                Report::Cancelled(id)
            }
            None => Report::Outcome {
                outcome: ActionOutcome::Refused {
                    intent: None,
                    reason: Refusal::NoPendingIntent,
                },
                subject: None,
            },
        };
        cancelled
    }

    /// Discards the pending intent, if one waits; nothing otherwise, so a
    /// sheet that only says something keeps saying it while it closes.
    fn cancel_pending(&mut self) {
        if self.pending.is_some() {
            self.cancel();
        }
    }

    /// The sheet was left, and its question with it: an expired one too, so a
    /// sheet that could not be dismissed yet offers no Ask Again any more.
    fn leave(&mut self) {
        self.cancel_pending();
        if self.presented.is_some() && self.expired() {
            self.report = Report::Idle;
        }
    }

    /// The sheet was presented, or its expired question replaced, by the
    /// commit of `revision`: what it shows counts from there on.
    fn present(&mut self, revision: u64) {
        self.replaced = false;
        self.presented = Some(revision);
        if let Some(pending) = &mut self.pending {
            pending.confirmable_from = Some(revision);
        }
    }

    /// The Terminate sheet is not presented (any more), whoever dismissed it
    /// (PX-073-G21): a question nobody can see is withdrawn. Returns whether
    /// it was presented.
    pub(crate) fn sheet_gone(&mut self) -> bool {
        let presented = self.presented.take().is_some();
        self.replaced = false;
        if presented {
            self.cancel_pending();
        }
        presented
    }

    /// Whether an event observed at `revision` is one of what the sheet
    /// presents now, and not of an earlier question or of no sheet at all.
    fn presents(&self, revision: u64) -> bool {
        self.presented.is_some_and(|from| revision >= from)
    }

    /// The prepare button's label in this mode.
    pub fn prepare_label(&self) -> &'static str {
        match self.mode {
            ActionMode::Terminate => TERMINATE_LABEL,
            ActionMode::ReadOnly | ActionMode::DryRun => PREPARE_LABEL,
        }
    }

    fn prepare_description(&self) -> &'static str {
        match self.mode {
            // In the window every Terminate… says this (PX-073-G21).
            ActionMode::Terminate if self.confirm_parent.is_some() => question::TERMINATE_HELP,
            _ if self.confirm_parent.is_some() => question::TEST_HELP,
            ActionMode::Terminate => TERMINATE_DESCRIPTION,
            ActionMode::ReadOnly | ActionMode::DryRun => PREPARE_DESCRIPTION,
        }
    }

    /// The question the panel asks about `intent`: the exact process and
    /// its owner, and what Confirm does.
    fn question(&self, intent: &ActionIntent) -> String {
        // In a sheet the title asks and names the process; this is the one
        // line under it (PX-073-G21).
        if self.confirm_parent.is_some() {
            let owned_by: Vec<&str> = intent
                .targets
                .iter()
                .map(|target| target.owned_by.as_str())
                .collect();
            return question::line(&owned_by.join(", "));
        }
        let owner = intent
            .targets
            .first()
            .map_or(String::new(), |target| format!(" (UID {})", target.owner));
        match self.mode {
            ActionMode::DryRun | ActionMode::ReadOnly => format!(
                "Dry run: {} {}{owner}? Confirm records the request; nothing is sent to the process.",
                intent.operation.verb(),
                intent.whom()
            ),
            ActionMode::Terminate => format!(
                "{} {}{owner}? Confirm sends it SIGTERM, which asks it to exit; it may handle or ignore it.",
                intent.operation.title(),
                intent.whom()
            ),
        }
    }

    fn confirm_label(&self, intent: &ActionIntent) -> String {
        // In a sheet's button row the title above it names the process; the
        // button says what it does (PX-073-G15), in a dry run too, whose
        // sheet says it is a test (PX-073-G21).
        if self.confirm_parent.is_some() {
            return SHEET_CONFIRM_TERMINATE.to_string();
        }
        match self.mode {
            ActionMode::DryRun | ActionMode::ReadOnly => {
                format!("Confirm dry run: {}", intent.subject())
            }
            ActionMode::Terminate => format!("Confirm: {}", intent.subject()),
        }
    }

    /// Prepare's accessible description when `target` says why no action
    /// applies to the selected target (PX-031-G01), and its own otherwise.
    fn prepare_description_for(&self, target: Option<&Refusal>) -> String {
        // In the window a disabled Terminate… says why, and nothing else.
        if self.confirm_parent.is_some() {
            return bounded(
                &self
                    .unavailable_because(target)
                    .unwrap_or_else(|| self.prepare_description().to_string()),
                MAX_PREPARE_DESCRIPTION_BYTES,
            );
        }
        match target {
            None => self.prepare_description().to_string(),
            Some(reason) => bounded(
                &format!(
                    "{} Unavailable for the selected process: {}.",
                    self.prepare_description(),
                    reason.describe()
                ),
                MAX_PREPARE_DESCRIPTION_BYTES,
            ),
        }
    }

    /// Why the window's Terminate… is disabled, in its user's words
    /// (PX-073-G21), with `target` as why no action applies to the selected
    /// process; `None` while it is enabled.
    fn unavailable_because(&self, target: Option<&Refusal>) -> Option<String> {
        let reason = |refusal: &Refusal| question::reason(refusal, self.lifetime);
        if let Err(refusal) = self.writable() {
            return Some(reason(&refusal));
        }
        if let Some(why) = self.executor.unavailable() {
            return Some(question::unsupported(&why));
        }
        // With nothing selected that is what the user has to do first.
        if self.unselected && target.is_none() {
            return Some(reason(&Refusal::NothingSelected));
        }
        self.hold.as_ref().or(target).map(reason)
    }

    /// What the window's Terminate sheet says (PX-073-G21); `None` in the
    /// shell.
    fn sheet_view(&self, target: Option<&Refusal>) -> Option<SheetView> {
        self.confirm_parent?;
        let named = self.subject.as_ref().map(|subject| subject.named.as_str());
        let question = named.map_or(String::new(), |named| format!("Terminate {named}?"));
        let impossible = match named {
            Some(named) => format!("Cannot terminate {named}"),
            None => "No process selected".to_string(),
        };
        let stated = |title: String, note: String| SheetView {
            title,
            note: bounded(&note, MAX_PANEL_TEXT_BYTES),
            leave: question::CLOSE.into(),
            ..SheetView::default()
        };
        // A sheet on its way out changes no word.
        let closing = |title: String| SheetView {
            title,
            leave: question::CANCEL.into(),
            ..SheetView::default()
        };
        Some(match (&self.report, &self.pending) {
            (_, Some(_)) => SheetView {
                title: question,
                aside: {
                    let test = (self.mode != ActionMode::Terminate)
                        .then(|| question::TEST_LINE.to_string());
                    let held = self.hold.as_ref().or(target);
                    let held = held.map(|reason| question::reason(reason, self.lifetime));
                    test.into_iter().chain(held).collect::<Vec<_>>().join(" ")
                },
                leave: question::CANCEL.into(),
                asking: true,
                ..SheetView::default()
            },
            (_, None) if self.expired() => {
                let ask_again = self.askable_again(target);
                SheetView {
                    ask_again,
                    leave: if ask_again {
                        question::CANCEL
                    } else {
                        question::CLOSE
                    }
                    .into(),
                    ..stated(question, question::reason(&Refusal::Expired, self.lifetime))
                }
            }
            (Report::Withdrawn { reason, .. }, None)
            | (
                Report::Outcome {
                    outcome: ActionOutcome::Refused { reason, .. },
                    ..
                },
                None,
            ) => stated(impossible, question::reason(reason, self.lifetime)),
            (Report::Outcome { outcome, .. }, None) => match outcome {
                ActionOutcome::Unsupported { .. } => stated(
                    impossible,
                    question::unsupported(&self.executor.unavailable().unwrap_or_default()),
                ),
                ActionOutcome::Failed { reason, .. } => {
                    stated(impossible, format!("It was not asked to quit: {reason}."))
                }
                ActionOutcome::OutcomeUnknown { reason, .. } => stated(
                    question,
                    format!("It is not known whether it was asked to quit: {reason}."),
                ),
                // Sent: the sheet closes, and the inspector's line says the
                // rest ([`Aftermath`]). One that could not be closed says it
                // too, and never asks again what was answered.
                _ => match &self.aftermath {
                    Some(aftermath) if self.presented.is_some() => stated(
                        question,
                        aftermath.text(self.observed(), self.observation_window),
                    ),
                    _ => closing(question),
                },
            },
            (Report::Idle | Report::Prepared | Report::Cancelled(_), None) => {
                if self.presented.is_some() {
                    stated(
                        question,
                        question::reason(&Refusal::Withdrawn, self.lifetime),
                    )
                } else {
                    closing(question)
                }
            }
        })
    }

    /// Whether no process at all can be acted on now, whichever is selected.
    pub(crate) fn acts_on_none(&self) -> bool {
        self.writable().is_err() || self.hold.is_some() || self.executor.unavailable().is_some()
    }

    /// The controls this gate's state calls for.
    pub fn view(&self) -> ActionsView {
        self.view_for(self.target.as_ref())
    }

    /// Records that no action applies to the inspector's target, for
    /// `reason`, and returns what the view must publish with the inspector's
    /// lines for it (PX-031-G01): the Prepare button and the shown panel's
    /// Confirm to disable, and Prepare's description, each only where it
    /// differs from what this gate last published. Recorded here, ahead of
    /// the view's commit, so no later publication of this gate enables them
    /// again; none lands in between, since every publisher of this gate, a
    /// Cancel too, holds the view's lock, which the view keeps until it has
    /// committed what this returns. Nothing is enabled here: only
    /// [`Self::publish`] enables a control, once [`Self::hold_for`] has
    /// recorded a live target. Nothing is returned before the controls are
    /// created.
    pub fn ineligible_target_controls(&mut self, reason: &Refusal) -> TargetControls {
        self.target = Some(reason.clone());
        let mut controls = TargetControls::default();
        let Some(published) = &self.published else {
            return controls;
        };
        let target = self.view_for(Some(reason));
        if published.prepare_enabled && !target.prepare_enabled {
            controls.disable.push(ACTION_PREPARE);
        }
        if published.prepare_description != target.prepare_description {
            controls.prepare_description = Some(target.prepare_description);
        }
        if let (Some(was), Some(now)) = (&published.panel, &target.panel) {
            if was.slot == now.slot
                && self.shown == Some(was.slot)
                && was.confirm_enabled
                && !now.confirm_enabled
            {
                controls
                    .disable
                    .push(PanelIds::at(self.panel_base, was.slot).confirm);
            }
        }
        controls
    }

    /// The controls this gate's state calls for, with `target` as why no
    /// action applies to the selected target.
    fn view_for(&self, target: Option<&Refusal>) -> ActionsView {
        let writable = self.writable().is_ok();
        let unavailable = self.executor.unavailable();
        let pending = self.pending.as_ref();
        let dry_run = if self.mode == ActionMode::DryRun {
            " (dry run)"
        } else {
            ""
        };
        let status = match (&self.report, pending) {
            (Report::Prepared, Some(pending)) if self.hold.is_some() => format!(
                "Prepared #{}: {}{dry_run}, on hold: {}; Confirm is unavailable until it is current, and Cancel discards it",
                pending.intent.id.get(),
                pending.intent.subject(),
                self.hold.as_ref().map(Refusal::describe).unwrap_or_default()
            ),
            (Report::Prepared, Some(pending)) => format!(
                "Prepared #{}: {}{dry_run}. Confirm within {} s or Cancel; only this process can be acted on, and selecting another withdraws it",
                pending.intent.id.get(),
                pending.intent.subject(),
                self.lifetime.as_secs()
            ),
            (Report::Cancelled(id), _) => {
                format!("Cancelled #{}: nothing was requested", id.get())
            }
            (
                Report::Withdrawn {
                    intent,
                    subject,
                    reason,
                },
                _,
            ) => format!(
                "Withdrawn #{} ({subject}): {}; nothing was requested",
                intent.get(),
                reason.describe()
            ),
            (Report::Outcome { outcome, subject }, _) => outcome.describe(subject.as_deref()),
            _ if writable => match (&unavailable, &self.hold, target) {
                (Some(why), _, _) => format!(
                    "{} unavailable: {why}; nothing can be sent to any process",
                    ActionOperation::Terminate.title()
                ),
                (None, Some(hold), _) => format!("Actions on hold: {}", hold.describe()),
                (None, None, Some(target)) => format!(
                    "No action applies to the selected process: {}",
                    target.describe()
                ),
                (None, None, None) if self.mode == ActionMode::Terminate => {
                    TERMINATE_STATUS.to_string()
                }
                (None, None, None) => DRY_RUN_STATUS.to_string(),
            },
            _ => READ_ONLY_STATUS.to_string(),
        };
        // Paused or resuming, nothing can be prepared or confirmed: the rows
        // are not the latest scan. Nor for a target that is not the latest
        // scan's listed instance (PX-031-G01). Cancel only discards, so it
        // stays.
        let actionable =
            writable && self.hold.is_none() && unavailable.is_none() && target.is_none();
        // Prepare alone also waits for a selection in the window; a shown
        // Confirm has its own process and is withdrawn with the selection.
        let preparable = actionable && !self.unselected;
        let observed = match &self.watch {
            // The window's own line, in its user's words; empty, and then
            // not shown, while there is nothing to say (PX-073-G21).
            _ if self.confirm_parent.is_some() => match (&self.aftermath, &unavailable) {
                (Some(aftermath), _) => aftermath.text(self.observed(), self.observation_window),
                (None, Some(why)) => question::unsupported(why),
                (None, None) => String::new(),
            },
            Some(watch) => watch.describe(self.observation_window),
            None => OBSERVED_IDLE.to_string(),
        };
        let sheet = self.sheet_view(target);
        ActionsView {
            prepare_enabled: preparable,
            prepare_description: self.prepare_description_for(target),
            cancel_enabled: writable && pending.is_some(),
            status: bounded(&status, MAX_ACTIONS_STATUS_BYTES),
            observed: bounded(&observed, MAX_OBSERVED_BYTES),
            panel: pending.map(|pending| PanelView {
                slot: pending.slot,
                question: bounded(&self.question(&pending.intent), MAX_PANEL_TEXT_BYTES),
                confirm_label: bounded(
                    &self.confirm_label(&pending.intent),
                    MAX_CONFIRM_LABEL_BYTES,
                ),
                confirm_description: match &sheet {
                    None => CONFIRM_DESCRIPTION.to_string(),
                    // What it does, to the process the title names, or why
                    // it is disabled.
                    Some(_) if actionable && self.mode == ActionMode::Terminate => {
                        question::confirm_help(self.subject.as_ref())
                    }
                    Some(sheet) => sheet.aside.clone(),
                },
                confirm_enabled: actionable,
            }),
            sheet,
        }
    }

    /// Places every confirmation in a sheet (PX-073-G14, PX-073-G15): its
    /// question wraps at `width` points, where a sheet is otherwise as wide
    /// as its longest line, and its Confirm button is created under
    /// `confirm_parent`, the sheet's button row, rather than beside the
    /// question. The button is the panel's own: the same node, bound to the
    /// same slot's handler, created and deleted with its question. Call it
    /// before [`Self::create_controls`].
    pub fn place_in_sheet(&mut self, width: f64, confirm_parent: NodeId) {
        self.question_width = Some(width);
        self.confirm_parent = Some(confirm_parent);
    }

    /// Creates the fixed action controls under `parent`, in one transaction,
    /// as this gate's state calls for. Confirmation panels are created under
    /// the same parent, after them, as intents are prepared.
    pub fn create_controls(
        &mut self,
        session: &Session,
        parent: NodeId,
    ) -> Result<(), SessionError> {
        let view = self.view();
        let base = self.panel_base;
        let width = self.question_width;
        let confirm_parent = self.confirm_parent;
        let prepare_label = self.prepare_label();
        session.transaction(|ui| {
            Row::builder(ACTIONS_ROW)
                .parent(parent)
                .spacing_role(SpacingRole::Normal)
                .create(ui)?;
            for (button, label, description, enabled) in [
                (
                    ACTION_PREPARE,
                    prepare_label,
                    view.prepare_description.as_str(),
                    view.prepare_enabled,
                ),
                (
                    ACTION_CANCEL,
                    CANCEL_LABEL,
                    CANCEL_DESCRIPTION,
                    view.cancel_enabled,
                ),
            ] {
                Button::builder(button)
                    .parent(ACTIONS_ROW)
                    .label(label)
                    .accessible_description(description)
                    .create(ui)?;
                ui.set(button, ENABLED, enabled)?;
            }
            Text::builder(ACTIONS_STATUS)
                .parent(ACTIONS_ROW)
                .text(view.status.as_str())
                .role(TextRole::Status)
                .create(ui)?;
            Text::builder(ACTIONS_OBSERVED)
                .parent(ACTIONS_ROW)
                .text(view.observed.as_str())
                .role(TextRole::Status)
                .create(ui)?;
            if let Some(panel) = &view.panel {
                create_panel(ui, parent, base, panel, width, confirm_parent)?;
            }
            if let Some(sheet) = &view.sheet {
                set_sheet(ui, None, sheet)?;
            }
            Ok(())
        })?;
        self.parent = Some(parent);
        self.shown = view.panel.as_ref().map(|panel| panel.slot);
        self.published = Some(view);
        Ok(())
    }

    /// The pending intent's panel is published at `revision`: it can be
    /// confirmed from there on. In the window only once its sheet is presented
    /// too ([`Self::present`]), which a new question's is not yet. What Ask
    /// Again put in the place of an expired question, a refusal as well,
    /// counts from its own commit.
    fn shown_at(&mut self, revision: u64) {
        if self.confirm_parent.is_some() {
            if self.presented.is_some() && self.replaced {
                self.present(revision);
            }
        } else if let Some(pending) = &mut self.pending {
            pending.confirmable_from.get_or_insert(revision);
        }
    }

    /// Publishes what changed in the controls, in one transaction. A pending
    /// intent becomes confirmable from the revision of the commit that first
    /// shows its panel ([`Self::shown_at`]); one whose panel never committed is
    /// discarded, so a client can confirm only a confirmation it can have seen. A withdrawn,
    /// cancelled or confirmed intent's panel is deleted in the same commit.
    pub fn publish(&mut self, session: &Session) -> Result<(), SessionError> {
        let target = self.view();
        self.publish_view(session, target)
    }

    /// [`Self::publish`], only when the controls this gate's state calls for
    /// differ from the ones it last published, or that publication failed:
    /// what a sample's commit asks for, so an unchanged gate reads nothing.
    pub fn publish_if_changed(&mut self, session: &Session) -> Result<(), SessionError> {
        let target = self.view();
        if self.published.as_ref() == Some(&target) {
            return Ok(());
        }
        self.publish_view(session, target)
    }

    fn publish_view(&mut self, session: &Session, target: ActionsView) -> Result<(), SessionError> {
        let Some(parent) = self.parent else {
            // The controls were never created: nothing can be shown, so
            // nothing may stay confirmable.
            self.pending = None;
            return Ok(());
        };
        let shown = self.shown;
        let base = self.panel_base;
        let in_sheet = self.confirm_parent.is_some();
        // Diffed against what the store holds, not what this gate last
        // wrote, so a control enabled by anything else is put back.
        let published = session.with_store(|store| {
            let property = |node: NodeId, property| {
                store
                    .get_node(node)
                    .and_then(|node| node.get_property(property))
                    .cloned()
            };
            let enabled = |node| property(node, ENABLED) != Some(srui_sdk::Value::Bool(false));
            let text = |node, name| match property(node, name) {
                Some(srui_sdk::Value::String(text)) => text,
                _ => String::new(),
            };
            ActionsView {
                prepare_enabled: enabled(ACTION_PREPARE),
                prepare_description: text(ACTION_PREPARE, ACCESSIBLE_DESCRIPTION),
                cancel_enabled: enabled(ACTION_CANCEL),
                status: text(ACTIONS_STATUS, TEXT),
                observed: text(ACTIONS_OBSERVED, TEXT),
                panel: shown.and_then(|slot| {
                    let ids = PanelIds::at(base, slot);
                    store.get_node(ids.row)?;
                    Some(PanelView {
                        slot,
                        question: text(ids.question, TEXT),
                        confirm_label: text(ids.confirm, LABEL),
                        confirm_description: text(ids.confirm, ACCESSIBLE_DESCRIPTION),
                        confirm_enabled: enabled(ids.confirm),
                    })
                }),
                sheet: in_sheet.then(|| SheetView {
                    title: text(chrome::TERMINATE_TARGET, TEXT),
                    note: text(window::TERMINATE_NOTE, TEXT),
                    aside: text(window::TERMINATE_ASIDE, TEXT),
                    leave: text(chrome::TERMINATE_CANCEL, LABEL),
                    ask_again: property(ACTION_PREPARE, VISIBILITY) == Some(shown_as(true)),
                    asking: property(chrome::TERMINATE_BODY, VISIBILITY) == Some(shown_as(true)),
                }),
            }
        });
        if published == target {
            self.published = Some(target);
            // Already shown, unchanged: confirmable from now on.
            self.shown_at(session.current_revision());
            return Ok(());
        }
        let committed = session.transaction_with_result(|ui, _| {
            for (button, was, now) in [
                (
                    ACTION_PREPARE,
                    published.prepare_enabled,
                    target.prepare_enabled,
                ),
                (
                    ACTION_CANCEL,
                    published.cancel_enabled,
                    target.cancel_enabled,
                ),
            ] {
                if was != now {
                    ui.set(button, ENABLED, now)?;
                }
            }
            if published.prepare_description != target.prepare_description {
                ui.set(
                    ACTION_PREPARE,
                    ACCESSIBLE_DESCRIPTION,
                    target.prepare_description.as_str(),
                )?;
            }
            if published.status != target.status {
                ui.set(ACTIONS_STATUS, TEXT, target.status.as_str())?;
            }
            if published.observed != target.observed {
                ui.set(ACTIONS_OBSERVED, TEXT, target.observed.as_str())?;
            }
            match (&published.panel, &target.panel) {
                (Some(was), Some(now)) if was.slot == now.slot => {
                    let ids = PanelIds::at(base, now.slot);
                    if was.confirm_enabled != now.confirm_enabled {
                        ui.set(ids.confirm, ENABLED, now.confirm_enabled)?;
                    }
                    if was.confirm_label != now.confirm_label {
                        ui.set(ids.confirm, LABEL, now.confirm_label.as_str())?;
                    }
                    if was.confirm_description != now.confirm_description {
                        ui.set(
                            ids.confirm,
                            ACCESSIBLE_DESCRIPTION,
                            now.confirm_description.as_str(),
                        )?;
                    }
                    if was.question != now.question {
                        ui.set(ids.question, TEXT, now.question.as_str())?;
                    }
                }
                (was, now) => {
                    // Another intent, or none: the old panel goes, with its
                    // button, and a new one gets fresh node IDs.
                    if let Some(was) = was {
                        let ids = PanelIds::at(base, was.slot);
                        // A Confirm button placed apart from its question
                        // goes with it.
                        let apart = ui
                            .get_node(ids.confirm)
                            .is_some_and(|confirm| confirm.parent_id != Some(ids.row));
                        if apart {
                            ui.delete(ids.confirm)?;
                        }
                        ui.delete(ids.row)?;
                    }
                    if let Some(now) = now {
                        create_panel(
                            ui,
                            parent,
                            base,
                            now,
                            self.question_width,
                            self.confirm_parent,
                        )?;
                    }
                }
            }
            if let Some(sheet) = &target.sheet {
                set_sheet(ui, published.sheet.as_ref(), sheet)?;
            }
            Ok(())
        });
        match committed {
            Ok(result) => {
                let revision = result.transaction.new_revision;
                self.shown = target.panel.as_ref().map(|panel| panel.slot);
                self.published = Some(target);
                self.shown_at(revision);
                Ok(())
            }
            Err(error) => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.confirmable_from.is_none())
                {
                    self.pending = None;
                }
                Err(error)
            }
        }
    }
}

/// The `visibility` of a node that is shown, or takes no room.
fn shown_as(shown: bool) -> srui_sdk::Value {
    srui_sdk::Value::from(srui_sdk::EnumToken::from(if shown {
        srui_sdk::Visibility::Visible
    } else {
        srui_sdk::Visibility::Collapsed
    }))
}

/// Brings the Terminate sheet's own nodes from `was` to `now` (PX-073-G21),
/// in the transaction that creates or deletes the question's button. A line
/// with nothing to say is collapsed.
fn set_sheet(
    ui: &mut srui_sdk::UiTransaction,
    was: Option<&SheetView>,
    now: &SheetView,
) -> Result<(), srui_semantic_tree::StoreError> {
    let differs = |text: fn(&SheetView) -> &String| was.map(text) != Some(text(now));
    if differs(|sheet| &sheet.title) {
        ui.set(chrome::TERMINATE_TARGET, TEXT, now.title.as_str())?;
    }
    if differs(|sheet| &sheet.note) {
        ui.set(window::TERMINATE_NOTE, TEXT, now.note.as_str())?;
        ui.set(
            window::TERMINATE_NOTE,
            VISIBILITY,
            shown_as(!now.note.is_empty()),
        )?;
    }
    if differs(|sheet| &sheet.aside) {
        ui.set(window::TERMINATE_ASIDE, TEXT, now.aside.as_str())?;
        ui.set(
            window::TERMINATE_ASIDE,
            VISIBILITY,
            shown_as(!now.aside.is_empty()),
        )?;
    }
    if differs(|sheet| &sheet.leave) {
        ui.set(chrome::TERMINATE_CANCEL, LABEL, now.leave.as_str())?;
    }
    if was.map(|sheet| sheet.ask_again) != Some(now.ask_again) {
        ui.set(ACTION_PREPARE, VISIBILITY, shown_as(now.ask_again))?;
    }
    if was.map(|sheet| sheet.asking) != Some(now.asking) {
        ui.set(chrome::TERMINATE_BODY, VISIBILITY, shown_as(now.asking))?;
    }
    Ok(())
}

/// Creates one confirmation panel (PX-030) under `parent`: a `Row` with the
/// question naming the process and the Confirm button bound to its slot.
fn create_panel(
    ui: &mut srui_sdk::UiTransaction,
    parent: NodeId,
    base: u64,
    panel: &PanelView,
    question_width: Option<f64>,
    confirm_parent: Option<NodeId>,
) -> Result<(), srui_semantic_tree::StoreError> {
    let ids = PanelIds::at(base, panel.slot);
    // In a sheet the question is above its Confirm button, so the two never
    // add up to more than the sheet's width.
    if question_width.is_some() {
        srui_sdk::Column::builder(ids.row)
            .parent(parent)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
    } else {
        Row::builder(ids.row)
            .parent(parent)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
    }
    Text::builder(ids.question)
        .parent(ids.row)
        .text(panel.question.as_str())
        // In a sheet the title above it asks (PX-073-G21).
        .role(if confirm_parent.is_some() {
            TextRole::Body
        } else {
            TextRole::Warning
        })
        .create(ui)?;
    if let Some(width) = question_width {
        ui.apply_op(&srui_sdk::Column::op_set_maximum_size_for(
            ids.question,
            srui_sdk::Size::new(width, f64::from(u16::MAX)),
        ))?;
    }
    Button::builder(ids.confirm)
        .parent(confirm_parent.unwrap_or(ids.row))
        .label(panel.confirm_label.as_str())
        .accessible_description(panel.confirm_description.as_str())
        .create(ui)?;
    ui.set(ids.confirm, ENABLED, panel.confirm_enabled)?;
    if confirm_parent.is_some() {
        // Marked as what it is, and no default: Return is nobody's in this
        // sheet, so no key but a deliberate one reaches it (PX-073-G21).
        ui.set(
            ids.confirm,
            srui_sdk::PropertyRef::ROLE,
            srui_sdk::EnumToken::from(srui_sdk::ActionRole::Destructive),
        )?;
    }
    Ok(())
}

/// Dispatches one `ACTIVATE` on Prepare (PX-028). Only the event's
/// `client_instance_id`, which the session bound to its connection, is
/// read; its arguments never are.
pub fn prepare_requested(
    gate: &Mutex<ActionGate>,
    view: &Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    // The view, then the gate: the order every holder of both takes them.
    let view = lock_view(view);
    let mut gate = lock_actions(gate);
    // A refusal is reported on the status line, not as an error.
    let _ = gate.prepare(
        &*view,
        &event.client_instance_id,
        ActionOperation::Terminate,
    );
    gate.hold_for(&*view);
    if let Err(error) = gate.publish(session) {
        eprintln!("srtop: action controls not published: {error}");
    }
}

/// Dispatches one `ACTIVATE` on the Confirm of panel `slot` (PX-028,
/// PX-030). Only the event's `client_instance_id` and `observed_revision`
/// are read.
pub fn confirm_requested(
    gate: &Mutex<ActionGate>,
    view: &Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
    slot: u32,
) {
    // The view, then the gate: the order every holder of both takes them.
    let view = lock_view(view);
    let mut gate = lock_actions(gate);
    gate.confirm_panel(
        &*view,
        &event.client_instance_id,
        event.observed_revision,
        slot,
    );
    if gate.observation_due().is_some() {
        // A watch started (PX-031): the refresh loop arms its deadline
        // timer, also during a scan in flight (verification round 3, F1).
        view.wake_observation();
    }
    gate.hold_for(&*view);
    if let Err(error) = gate.publish(session) {
        eprintln!("srtop: action controls not published: {error}");
    }
}

/// Dispatches one `ACTIVATE` on Cancel (PX-028). Nothing the event carries
/// is read. Holds `view`'s lock while it deletes the panel, so a Cancel never
/// lands between a view's planning of the panel's Confirm (PX-031-G01) and
/// the commit that publishes it, which would then name a deleted node and
/// roll back with everything committed alongside it.
pub fn cancel_requested(gate: &Mutex<ActionGate>, view: &Mutex<ProcessView>, session: &Session) {
    // The view, then the gate: the order every holder of both takes them.
    let _view = lock_view(view);
    let mut gate = lock_actions(gate);
    gate.cancel();
    if let Err(error) = gate.publish(session) {
        eprintln!("srtop: action controls not published: {error}");
    }
}

/// Dispatches one `ACTIVATE` on a Terminate… of the dashboard's window
/// (PX-073-G21): prepares the intent for the process the command is about
/// ([`ProcessView::aim`]), publishes its question, or why there is none, and
/// presents the Terminate sheet. Nothing while a sheet is presented: a second
/// client's click never replaces the question another one is reading. Only the
/// event's node, `client_instance_id` and `observed_revision` are read.
pub fn question_requested(
    view: &Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    // The view, then the gate: the order every holder of both takes them.
    let mut view = lock_view(view);
    let Some(gate) = view.action_gate() else {
        return;
    };
    if view
        .dashboard()
        .is_none_or(|dashboard| dashboard.sheet().is_some())
    {
        return;
    }
    let of = CommandOf::node(NodeId::new(event.node_id));
    let (client, observed) = (&event.client_instance_id, event.observed_revision);
    let aimed = view.aim(session, client, observed, of);
    if let Err(error) = &aimed {
        eprintln!("srtop: inspector not published: {error}");
    }
    let elsewhere = !matches!(aimed, Ok(Ok(())));
    {
        let mut gate = lock_actions(&gate);
        // A refusal is what the sheet then says.
        let _ = gate.prepare_unless(
            elsewhere.then_some(Refusal::SelectedElsewhere),
            &*view,
            &event.client_instance_id,
            ActionOperation::Terminate,
        );
        gate.hold_for(&*view);
        if let Err(error) = gate.publish(session) {
            eprintln!("srtop: terminate question not published: {error}");
            gate.cancel_pending();
            return;
        }
    }
    // The refresh loop arms the question's expiry.
    view.wake_observation();
    if let Err(error) = view.set_window(session, WindowChange::Sheet(Some(Sheet::Terminate))) {
        eprintln!("srtop: terminate sheet not presented: {error}");
    }
    let presented = view
        .dashboard()
        .filter(|dashboard| dashboard.sheet() == Some(Sheet::Terminate))
        .and_then(|dashboard| dashboard.sheet_from());
    let mut gate = lock_actions(&gate);
    match presented {
        // Only now has anyone been asked. No commit that precedes this one
        // showed the question, though its button was there already.
        Some(from) => gate.present(from),
        None => {
            // A question nobody can see is no question.
            gate.cancel_pending();
            if let Err(error) = gate.publish(session) {
                eprintln!("srtop: action controls not published: {error}");
            }
        }
    }
}

/// Whether `event`, of a control of the Terminate sheet, is one of what that
/// sheet presents now: the sheet is presented, and the event was observed at
/// or after the commit that presented this question or statement. The one rule
/// every event of the sheet passes first (PX-073-G21); one that does not is
/// an earlier question's, and changes nothing.
fn of_presented_question(
    gate: &Mutex<ActionGate>,
    view: &ProcessView,
    event: &srui_protocol::Event,
) -> bool {
    view.terminate_presented() && lock_actions(gate).presents(event.observed_revision)
}

/// Dismisses the Terminate sheet. One that could not be dismissed is due to
/// be until it is ([`ProcessView::dismiss_terminate`]), and says meanwhile
/// what became of its question.
fn dismiss_question(view: &mut ProcessView, session: &Session) {
    if let Err(error) = view.dismiss_terminate(session) {
        eprintln!("srtop: window not published: {error}");
    }
}

/// Dispatches one `ACTIVATE` on the sheet's Terminate, the Confirm of panel
/// `slot` (PX-073-G21): [`ActionGate::confirm_panel`], with every check it
/// makes, then the sheet closes if the request was made and says why
/// otherwise. The sheet is dismissed before its button is deleted, so it
/// never empties before the user's eyes.
pub fn question_answered(
    gate: &Mutex<ActionGate>,
    view: &Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
    slot: u32,
) {
    let mut view = lock_view(view);
    if !of_presented_question(gate, &view, event) {
        lock_actions(gate)
            .record("srtop: action confirm refused: that question is not presented".into());
        return;
    }
    let outcome = lock_actions(gate).confirm_panel(
        &*view,
        &event.client_instance_id,
        event.observed_revision,
        slot,
    );
    if matches!(outcome, ActionOutcome::Requested { .. }) {
        // The watch's deadline timer (PX-031).
        view.wake_observation();
        dismiss_question(&mut view, session);
    }
    republish(gate, &view, session);
    view.retry_window(session);
}

/// Dispatches one `ACTIVATE` on the sheet's Cancel or Close (PX-073-G21):
/// the sheet closes and a waiting question is withdrawn.
pub fn question_left(
    gate: &Mutex<ActionGate>,
    view: &Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let mut view = lock_view(view);
    if !of_presented_question(gate, &view, event) {
        return;
    }
    dismiss_question(&mut view, session);
    lock_actions(gate).leave();
    republish(gate, &view, session);
    view.retry_window(session);
}

/// Dispatches one `ACTIVATE` on Ask Again (PX-073-G21), which the sheet
/// offers under an expired question only.
pub fn question_repeated(
    gate: &Mutex<ActionGate>,
    view: &Mutex<ProcessView>,
    session: &Session,
    event: &srui_protocol::Event,
) {
    let view = lock_view(view);
    if !of_presented_question(gate, &view, event) {
        return;
    }
    if lock_actions(gate).ask_again(&*view, &event.client_instance_id) {
        view.wake_observation();
    }
    republish(gate, &view, session);
}

/// Publishes the gate for the state `view` is in, and the window's commands
/// that follow it.
fn republish(gate: &Mutex<ActionGate>, view: &ProcessView, session: &Session) {
    {
        let mut gate = lock_actions(gate);
        gate.hold_for(view);
        if let Err(error) = gate.publish(session) {
            eprintln!("srtop: action controls not published: {error}");
        }
    }
    view.sync_chrome(session, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{
        BootId, CreationToken, HostId, MissingReason, PidNamespaceId, SourceId, ThreadIdentity,
    };
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[derive(Debug, Default)]
    struct ManualClock(AtomicU64);

    impl ManualClock {
        fn advance(&self, by: Duration) {
            self.0.fetch_add(by.as_nanos() as u64, Ordering::SeqCst);
        }
    }

    impl MonotonicClock for ManualClock {
        fn now(&self) -> crate::on_demand::SourceTime {
            crate::on_demand::SourceTime(Duration::from_nanos(self.0.load(Ordering::SeqCst)))
        }
    }

    /// Records every intent that reaches it.
    #[derive(Default)]
    struct Recording {
        reached: Mutex<Vec<ActionIntent>>,
        answer: Mutex<Option<Execution>>,
    }

    impl ProcessActions for Recording {
        fn supports(&self, _: ActionOperation) -> bool {
            true
        }

        fn execute(&self, action: &Authorized<'_>) -> Execution {
            self.reached.lock().unwrap().push(action.intent().clone());
            self.answer
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(Execution::Requested)
        }
    }

    fn key(pid: u32, token: &str) -> ProcessKey {
        ProcessKey {
            source: SourceId("actions-unit".into()),
            host: Observed::Known(HostId("host".into())),
            boot: Observed::Known(BootId("boot".into())),
            pid_namespace: Observed::Known(PidNamespaceId(1)),
            pid: Observed::Known(pid),
            creation: CreationToken::Opaque(token.into()),
            thread: None,
        }
    }

    #[derive(Default)]
    struct Fake {
        account: Option<u32>,
        paused: bool,
        history: bool,
        resuming: bool,
        selected: Option<ProcessKey>,
        states: HashMap<ProcessKey, TargetState>,
        scans: u64,
        exited: Vec<ProcessKey>,
        departed: Vec<ProcessKey>,
        /// Whether a filter hides the selected row.
        hidden: bool,
    }

    impl Fake {
        fn current(&mut self, key: &ProcessKey, owner: Observed<u32>) {
            let pid = key.pid.clone();
            self.states.insert(
                key.clone(),
                TargetState::Current {
                    pid,
                    owner,
                    thread: key.is_thread(),
                    who: "PID · worker".into(),
                },
            );
        }
    }

    impl ActionTargets for Fake {
        fn account(&self) -> Observed<u32> {
            match self.account {
                Some(account) => Observed::Known(account),
                None => Observed::Missing(MissingReason::Unavailable),
            }
        }
        fn paused(&self) -> bool {
            self.paused
        }
        fn inspecting_history(&self) -> bool {
            self.history
        }
        fn resuming(&self) -> bool {
            self.resuming
        }
        fn selected(&self) -> Option<ProcessKey> {
            self.selected.clone()
        }
        fn selection_published(&self) -> bool {
            self.selected.is_some() && !self.hidden
        }
        fn state_of(&self, key: &ProcessKey) -> TargetState {
            self.states
                .get(key)
                .cloned()
                .unwrap_or(TargetState::Unknown)
        }
        fn scans(&self) -> u64 {
            self.scans
        }
        fn exited(&self, key: &ProcessKey) -> bool {
            self.exited.contains(key)
        }
        fn departed(&self, key: &ProcessKey) -> bool {
            self.departed.contains(key)
        }
    }

    const ME: u32 = 1000;
    const CLIENT: &[u8] = b"unit-client";

    fn gate(recording: &Arc<Recording>, clock: &Arc<ManualClock>) -> ActionGate {
        ActionGate::new(
            ActionMode::DryRun,
            Arc::clone(recording) as Arc<dyn ProcessActions>,
        )
        .with_clock(Arc::clone(clock) as Arc<dyn MonotonicClock>)
    }

    fn mine(pid: u32) -> (Fake, ProcessKey) {
        let target = key(pid, "a");
        let mut fake = Fake {
            account: Some(ME),
            selected: Some(target.clone()),
            ..Fake::default()
        };
        fake.current(&target, Observed::Known(ME));
        (fake, target)
    }

    /// A prepared intent marked published at revision 10, as `publish` does.
    fn prepared(gate: &mut ActionGate, fake: &Fake) -> IntentId {
        let id = gate
            .prepare(fake, CLIENT, ActionOperation::Terminate)
            .expect("prepared");
        gate.pending.as_mut().unwrap().confirmable_from = Some(10);
        id
    }

    /// In the window's sheet a request is for a published row: Confirm is
    /// refused for one that is hidden by then, even before the view had the
    /// gate withdraw it, and Prepare is too. The shell asks for a selection
    /// alone, as it always did.
    #[test]
    fn a_hidden_row_confirms_nothing_in_the_window() {
        for sheet in [true, false] {
            let recording = Arc::new(Recording::default());
            let clock = Arc::new(ManualClock::default());
            let mut gate = gate(&recording, &clock);
            if sheet {
                gate.place_in_sheet(400.0, NodeId::new(1));
            }
            let (mut fake, _) = mine(300);
            let id = prepared(&mut gate, &fake);
            fake.hidden = true;
            let refused = matches!(
                gate.confirm(&fake, CLIENT, 10),
                ActionOutcome::Refused { intent: Some(refused), reason: Refusal::Navigated }
                    if refused == id
            );
            assert_eq!(refused, sheet);
            let prepared = gate.prepare(&fake, CLIENT, ActionOperation::Terminate);
            assert_eq!(prepared.is_err(), sheet);
        }
    }

    #[test]
    fn an_intent_records_exactly_what_was_prepared() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        clock.advance(Duration::from_secs(5));
        let mut gate = gate(&recording, &clock);
        let (fake, target) = mine(4101);
        let id = prepared(&mut gate, &fake);
        let intent = gate.pending().unwrap().clone();
        assert_eq!(intent.id(), id);
        assert_eq!(
            intent.targets().iter().map(|t| t.key()).collect::<Vec<_>>(),
            vec![&target]
        );
        assert_eq!(intent.targets()[0].pid(), 4101);
        assert_eq!(intent.targets()[0].owner(), ME);
        assert_eq!(intent.operation(), ActionOperation::Terminate);
        assert_eq!(intent.parameters().scope(), TargetScope::SelectedProcess);
        assert_eq!(intent.context().account(), ME);
        assert_eq!(intent.context().client_instance_id(), CLIENT);
        assert_eq!(intent.created_at(), Duration::from_secs(5));
        assert_eq!(
            intent.expires_at(),
            Duration::from_secs(5) + DEFAULT_INTENT_LIFETIME
        );
        // A second prepare mints a new, larger ID and replaces the first.
        let second = prepared(&mut gate, &fake);
        assert!(second > id);
        assert_eq!(gate.pending().unwrap().id(), second);
    }

    #[test]
    fn every_ineligible_target_is_refused_and_never_reaches_the_executor() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        type Change = Box<dyn Fn(&mut Fake, &ProcessKey)>;
        let cases: Vec<(&str, Change, Refusal)> = vec![
            (
                "unknown",
                Box::new(|fake, key| {
                    fake.states.remove(key);
                }),
                Refusal::Unknown,
            ),
            (
                "historical",
                Box::new(|fake, key| {
                    fake.states.insert(key.clone(), TargetState::Historical);
                }),
                Refusal::Historical,
            ),
            (
                "unconfirmed",
                Box::new(|fake, key| {
                    fake.states.insert(key.clone(), TargetState::Unconfirmed);
                }),
                Refusal::Unconfirmed,
            ),
            (
                "replaced",
                Box::new(|fake, key| {
                    fake.states.insert(key.clone(), TargetState::Replaced);
                }),
                Refusal::Replaced,
            ),
            (
                "another owner",
                Box::new(|fake, key| fake.current(key, Observed::Known(ME + 1))),
                Refusal::NotOwned {
                    owner: Observed::Known(ME + 1),
                    account: ME,
                },
            ),
            (
                "an unread owner",
                Box::new(|fake, key| fake.current(key, Observed::Missing(MissingReason::Denied))),
                Refusal::NotOwned {
                    owner: Observed::Missing(MissingReason::Denied),
                    account: ME,
                },
            ),
            (
                "paused",
                Box::new(|fake, _| fake.paused = true),
                Refusal::Paused,
            ),
            (
                "resuming",
                Box::new(|fake, _| fake.resuming = true),
                Refusal::Resuming,
            ),
            (
                "account unknown",
                Box::new(|fake, _| fake.account = None),
                Refusal::AccountUnknown,
            ),
        ];
        for (name, change, reason) in cases {
            // At prepare.
            let mut gate = gate(&recording, &clock);
            let (mut fake, target) = mine(4101);
            change(&mut fake, &target);
            assert_eq!(
                gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
                Err(ActionOutcome::Refused {
                    intent: None,
                    reason: reason.clone()
                }),
                "prepare of {name}"
            );
            assert!(gate.pending().is_none(), "{name}");
            // At confirm: prepared while eligible, changed before the click.
            let (mut fake, target) = mine(4101);
            let id = prepared(&mut gate, &fake);
            change(&mut fake, &target);
            assert_eq!(
                gate.confirm(&fake, CLIENT, 10),
                ActionOutcome::Refused {
                    intent: Some(id),
                    reason
                },
                "confirm of {name}"
            );
            assert!(gate.pending().is_none(), "a refused intent is consumed");
        }
        // A thread and a protected PID are refused too.
        let mut gate = gate(&recording, &clock);
        let mut thread = key(4101, "a");
        thread.thread = Some(ThreadIdentity {
            tid: 4102,
            creation: CreationToken::Opaque("t".into()),
        });
        let mut fake = Fake {
            account: Some(ME),
            selected: Some(thread.clone()),
            ..Fake::default()
        };
        fake.current(&thread, Observed::Known(ME));
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::NotAProcess,
                ..
            })
        ));
        let (fake, _) = mine(1);
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::Protected(1),
                ..
            })
        ));
        let fake = Fake {
            account: Some(ME),
            ..Fake::default()
        };
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::NothingSelected,
                ..
            })
        ));
        assert!(
            recording.reached.lock().unwrap().is_empty(),
            "no ineligible target reached the executor"
        );
    }

    #[test]
    fn freshness_is_the_intents_own_and_a_confirm_is_single_use() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        let (fake, target) = mine(4101);
        // Observed before the confirmation was published: refused.
        let id = prepared(&mut gate, &fake);
        assert_eq!(
            gate.confirm(&fake, CLIENT, 9),
            ActionOutcome::Refused {
                intent: Some(id),
                reason: Refusal::StaleConfirmation {
                    observed: 9,
                    confirmable_from: Some(10)
                }
            }
        );
        // Never published: refused.
        let id = gate
            .prepare(&fake, CLIENT, ActionOperation::Terminate)
            .unwrap();
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 99),
            ActionOutcome::Refused { intent: Some(refused), reason: Refusal::StaleConfirmation { confirmable_from: None, .. } } if refused == id
        ));
        // Another client instance: refused.
        prepared(&mut gate, &fake);
        assert!(matches!(
            gate.confirm(&fake, b"someone-else", 10),
            ActionOutcome::Refused {
                reason: Refusal::OtherClient,
                ..
            }
        ));
        // Just before expiry, at a much later revision: requested.
        let id = prepared(&mut gate, &fake);
        clock.advance(DEFAULT_INTENT_LIFETIME - Duration::from_nanos(1));
        assert_eq!(
            gate.confirm(&fake, CLIENT, 10_000),
            ActionOutcome::Requested {
                intent: id,
                dry_run: true
            }
        );
        // Consumed: a second confirm has nothing to confirm.
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 10_000),
            ActionOutcome::Refused {
                reason: Refusal::NoPendingIntent,
                ..
            }
        ));
        // At expiry exactly: refused.
        prepared(&mut gate, &fake);
        clock.advance(DEFAULT_INTENT_LIFETIME);
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Refused {
                reason: Refusal::Expired,
                ..
            }
        ));
        // Cancel discards without acting.
        prepared(&mut gate, &fake);
        assert!(gate.cancel().is_some());
        assert!(gate.pending().is_none());
        let reached = recording.reached.lock().unwrap();
        assert_eq!(reached.len(), 1, "only the one valid confirm reached it");
        assert_eq!(reached[0].targets()[0].key(), &target);
    }

    #[test]
    fn the_six_outcomes_stay_distinct_and_read_only_refuses_everything() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        let (fake, _) = mine(4101);
        for (answer, kind) in [
            (Execution::Requested, "requested"),
            (Execution::Unsupported, "unsupported"),
            (Execution::Failed("denied".into()), "failed"),
            (Execution::OutcomeUnknown("lost".into()), "outcome unknown"),
        ] {
            *recording.answer.lock().unwrap() = Some(answer);
            prepared(&mut gate, &fake);
            assert_eq!(gate.confirm(&fake, CLIENT, 10).kind(), kind);
            let status = gate.view().status;
            assert!(
                !status.to_lowercase().contains("complete"),
                "{kind} is never reported complete: {status}"
            );
        }
        let kinds: BTreeSet<&str> = [
            ActionOutcome::Refused {
                intent: None,
                reason: Refusal::ReadOnly,
            },
            ActionOutcome::Unsupported {
                intent: None,
                operation: ActionOperation::Terminate,
            },
            ActionOutcome::Requested {
                intent: IntentId(1),
                dry_run: true,
            },
            ActionOutcome::ObservedComplete {
                intent: IntentId(1),
            },
            ActionOutcome::Failed {
                intent: IntentId(1),
                reason: String::new(),
            },
            ActionOutcome::OutcomeUnknown {
                intent: IntentId(1),
                reason: String::new(),
            },
        ]
        .iter()
        .map(ActionOutcome::kind)
        .collect();
        assert_eq!(kinds.len(), 6);
        // An executor that does not offer the operation: unsupported at
        // prepare, before any target is examined.
        let mut gate = ActionGate::new(
            ActionMode::DryRun,
            Arc::new(DryRunExecutor::supporting(&[])),
        );
        assert_eq!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Unsupported {
                intent: None,
                operation: ActionOperation::Terminate
            })
        );
        // Read-only: refused at prepare and at confirm, controls disabled.
        let reached = recording.reached.lock().unwrap().len();
        let mut gate = ActionGate::new(
            ActionMode::ReadOnly,
            Arc::clone(&recording) as Arc<dyn ProcessActions>,
        );
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::ReadOnly,
                ..
            })
        ));
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Refused {
                reason: Refusal::ReadOnly,
                ..
            }
        ));
        let view = gate.view();
        assert!(!view.prepare_enabled && !view.cancel_enabled && view.panel.is_none());
        assert_eq!(recording.reached.lock().unwrap().len(), reached);
    }

    #[test]
    fn a_failed_publication_of_the_controls_is_retried_by_the_next_call() {
        // PX-028 round 2 verification (V6). No transient store failure can
        // be made in one session: a deleted node's ID is never reused
        // (§6.2) and store limits are fixed per session. So the failing
        // commit goes to a session without the controls, through the real
        // `publish_if_changed` and its error branch, and the next call, with
        // the gate's state unchanged, goes to the session that has them.
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        gate.create_controls(&session, crate::COLUMN).unwrap();
        let enabled = |session: &Session, node: NodeId| {
            session.with_store(|store| {
                store
                    .get_node(node)
                    .and_then(|node| node.get_property(ENABLED))
                    .cloned()
            }) != Some(srui_sdk::Value::Bool(false))
        };
        assert!(enabled(&session, ACTION_PREPARE));
        // A prepared intent's panel is shown, its Confirm enabled.
        let (mut fake, _) = mine(4101);
        gate.prepare(&fake, CLIENT, ActionOperation::Terminate)
            .unwrap();
        gate.publish(&session).unwrap();
        let panel = gate.pending_panel().unwrap();
        assert!(enabled(&session, panel.confirm));
        fake.resuming = true;
        gate.hold_for(&fake);
        let elsewhere = Session::mint();
        assert!(
            gate.publish_if_changed(&elsewhere).is_err(),
            "the controls do not exist there"
        );
        assert!(enabled(&session, ACTION_PREPARE), "nothing reached it yet");
        assert!(gate.pending().is_some(), "a shown intent is kept");
        let before = session.current_revision();
        gate.hold_for(&fake);
        gate.publish_if_changed(&session).unwrap();
        assert!(session.current_revision() > before, "retried");
        assert!(!enabled(&session, ACTION_PREPARE));
        assert!(!enabled(&session, panel.confirm));
        // Published now: an unchanged gate commits nothing more.
        let after = session.current_revision();
        gate.publish_if_changed(&session).unwrap();
        assert_eq!(session.current_revision(), after);
    }

    /// The action controls, at their widest, fit the reserve the row ceiling
    /// charges for them in every catch-up snapshot: the fixed controls and a
    /// confirmation panel (PX-030), each text at its bound with the cut mark.
    #[test]
    fn the_widest_action_controls_fit_their_snapshot_reserve() {
        use srui_sdk::Operation;
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let mut gate = ActionGate::new(ActionMode::Terminate, Arc::new(DryRunExecutor::default()));
        gate.create_controls(&session, crate::COLUMN).unwrap();
        let (fake, _) = mine(4101);
        gate.prepare(&fake, CLIENT, ActionOperation::Terminate)
            .unwrap();
        gate.publish(&session).unwrap();
        let panel = gate.pending_panel().unwrap();
        let wide = |limit: usize| bounded(&"\u{20000}".repeat(limit / 4 + 1), limit);
        session
            .transaction(|ui| {
                ui.set(ACTIONS_STATUS, TEXT, wide(MAX_ACTIONS_STATUS_BYTES))?;
                ui.set(ACTIONS_OBSERVED, TEXT, wide(MAX_OBSERVED_BYTES))?;
                ui.set(panel.question, TEXT, wide(MAX_PANEL_TEXT_BYTES))?;
                ui.set(panel.confirm, LABEL, wide(MAX_CONFIRM_LABEL_BYTES))?;
                // PX-031-G01: Prepare's description naming why no action
                // applies to the selected target.
                ui.set(
                    ACTION_PREPARE,
                    ACCESSIBLE_DESCRIPTION,
                    wide(MAX_PREPARE_DESCRIPTION_BYTES),
                )?;
                Ok(())
            })
            .unwrap();
        let encoded: usize = session.with_store(|store| {
            [
                ACTIONS_ROW,
                ACTION_PREPARE,
                ACTION_CANCEL,
                ACTIONS_STATUS,
                ACTIONS_OBSERVED,
                panel.row,
                panel.question,
                panel.confirm,
            ]
            .iter()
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
            .sum()
        });
        assert!(
            encoded <= crate::refresh::ACTIONS_RESERVE_BYTES,
            "the widest action controls encode to {encoded} bytes"
        );
        assert!(
            encoded > crate::refresh::ACTIONS_RESERVE_BYTES / 2,
            "measured against controls that really are wide: {encoded}"
        );
    }

    // ----------------------------------------------------------------------
    // PX-030
    // ----------------------------------------------------------------------

    #[test]
    fn confirm_acts_only_while_the_selection_names_the_intents_process() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        let (mut fake, a) = mine(4101);
        let b = key(4103, "b");
        fake.current(&b, Observed::Known(ME));
        // Prepared for A; B is selected; Confirm: refused, nothing reached.
        let id = prepared(&mut gate, &fake);
        fake.selected = Some(b.clone());
        assert_eq!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Refused {
                intent: Some(id),
                reason: Refusal::Navigated
            }
        );
        // The selection cleared: refused too.
        fake.selected = Some(a.clone());
        prepared(&mut gate, &fake);
        fake.selected = None;
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Refused {
                reason: Refusal::Navigated,
                ..
            }
        ));
        // Back on A: only A is ever acted on.
        fake.selected = Some(a.clone());
        prepared(&mut gate, &fake);
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Requested { .. }
        ));
        let reached = recording.reached.lock().unwrap();
        assert_eq!(reached.len(), 1);
        assert_eq!(reached[0].targets()[0].key(), &a);
    }

    #[test]
    fn revalidation_withdraws_a_stale_intent_and_holds_one_while_paused() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        type Change = Box<dyn Fn(&mut Fake, &ProcessKey, &ManualClock)>;
        let cases: Vec<(&str, Change, Refusal)> = vec![
            (
                "navigated",
                Box::new(|fake, _, _| fake.selected = Some(key(4103, "b"))),
                Refusal::Navigated,
            ),
            (
                "expired",
                Box::new(|_, _, clock| clock.advance(DEFAULT_INTENT_LIFETIME)),
                Refusal::Expired,
            ),
            (
                "replaced",
                Box::new(|fake, key, _| {
                    fake.states.insert(key.clone(), TargetState::Replaced);
                }),
                Refusal::Replaced,
            ),
            (
                "exited",
                Box::new(|fake, key, _| {
                    fake.states.insert(key.clone(), TargetState::Historical);
                }),
                Refusal::Historical,
            ),
            (
                "owner changed",
                Box::new(|fake, key, _| fake.current(key, Observed::Known(ME + 1))),
                Refusal::NotOwned {
                    owner: Observed::Known(ME + 1),
                    account: ME,
                },
            ),
        ];
        for (name, change, reason) in cases {
            let mut gate = gate(&recording, &clock);
            let (mut fake, target) = mine(4101);
            let id = prepared(&mut gate, &fake);
            gate.revalidate(&fake);
            assert_eq!(gate.pending().map(ActionIntent::id), Some(id), "{name}");
            change(&mut fake, &target, &clock);
            gate.revalidate(&fake);
            assert!(gate.pending().is_none(), "{name} withdraws it");
            assert_eq!(gate.withdrawn(), Some((id, &reason)), "{name}");
            let view = gate.view();
            assert!(view.panel.is_none(), "{name}: the panel goes");
            assert!(
                view.status.starts_with(&format!("Withdrawn #{}", id.get()))
                    && view.status.ends_with("nothing was requested"),
                "{name}: {}",
                view.status
            );
        }
        // Paused: held, not withdrawn; Confirm disabled; still navigation
        // and expiry withdraw it.
        let mut gate = gate(&recording, &clock);
        let (mut fake, target) = mine(4101);
        prepared(&mut gate, &fake);
        fake.paused = true;
        fake.states.insert(target.clone(), TargetState::Unconfirmed);
        gate.hold_for(&fake);
        gate.revalidate(&fake);
        assert!(gate.pending().is_some(), "held while paused");
        assert!(!gate.view().panel.unwrap().confirm_enabled);
        fake.selected = None;
        gate.revalidate(&fake);
        assert_eq!(
            gate.withdrawn().map(|(_, why)| why),
            Some(&Refusal::Navigated)
        );
        assert!(recording.reached.lock().unwrap().is_empty());
    }

    /// PX-031-G01: while the selected target is a historical record, an
    /// instance whose PID another process holds, a row the latest scan did
    /// not confirm, one the server does not know, or a listed one a detail
    /// read found exited, Prepare and Confirm are published disabled, with
    /// the reason in Prepare's description and the status line; a live
    /// target enables them again. The target is the full key: the process
    /// now holding the old PID enables nothing for the old instance. What
    /// Prepare refuses, and with what, is unchanged.
    #[test]
    fn a_target_no_action_applies_to_publishes_prepare_and_confirm_disabled_with_why() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        type Change = Box<dyn Fn(&mut Fake, &ProcessKey)>;
        let cases: Vec<(&str, Change, Refusal)> = vec![
            (
                "historical",
                Box::new(|fake, key| {
                    fake.states.insert(key.clone(), TargetState::Historical);
                }),
                Refusal::Historical,
            ),
            (
                "replaced",
                Box::new(|fake, key| {
                    fake.states.insert(key.clone(), TargetState::Replaced);
                    // Another instance under the same PID: live, and mine.
                    fake.current(&super::tests::key(4101, "b"), Observed::Known(ME));
                }),
                Refusal::Replaced,
            ),
            (
                "unconfirmed",
                Box::new(|fake, key| {
                    fake.states.insert(key.clone(), TargetState::Unconfirmed);
                }),
                Refusal::Unconfirmed,
            ),
            (
                "unknown",
                Box::new(|fake, key| {
                    fake.states.remove(key);
                }),
                Refusal::Unknown,
            ),
            (
                "exited by a detail read",
                Box::new(|fake, key| fake.departed.push(key.clone())),
                Refusal::Historical,
            ),
        ];
        for (name, change, reason) in cases {
            let mut gate = gate(&recording, &clock);
            let (mut fake, target) = mine(4101);
            gate.hold_for(&fake);
            let live = gate.view();
            assert!(live.prepare_enabled, "{name}");
            assert_eq!(live.prepare_description, PREPARE_DESCRIPTION, "{name}");
            assert_eq!(live.status, DRY_RUN_STATUS, "{name}");
            prepared(&mut gate, &fake);
            assert!(gate.view().panel.unwrap().confirm_enabled, "{name}");

            change(&mut fake, &target);
            assert_eq!(target_of(&fake), Some(reason.clone()), "{name}");
            gate.hold_for(&fake);
            assert_eq!(gate.target(), Some(&reason), "{name}");
            let view = gate.view();
            assert!(!view.prepare_enabled, "{name}: Prepare");
            assert!(!view.panel.unwrap().confirm_enabled, "{name}: Confirm");
            assert!(view.cancel_enabled, "{name}: Cancel only discards");
            assert_eq!(
                view.prepare_description,
                format!(
                    "{PREPARE_DESCRIPTION} Unavailable for the selected process: {}.",
                    reason.describe()
                ),
                "{name}"
            );
            // Withdrawn by the view's revalidation; the status says why.
            gate.revalidate(&fake);
            if name != "exited by a detail read" {
                assert_eq!(
                    gate.withdrawn().map(|(_, why)| why),
                    Some(&reason),
                    "{name}"
                );
            }
            gate.cancel();
            gate.report = Report::Idle;
            assert_eq!(
                gate.view().status,
                format!(
                    "No action applies to the selected process: {}",
                    reason.describe()
                ),
                "{name}"
            );
            // The policy is unchanged: Prepare refuses exactly as before,
            // and a target only a detail read found exited is still the
            // scan's to refuse.
            let outcome = gate.prepare(&fake, CLIENT, ActionOperation::Terminate);
            if name == "exited by a detail read" {
                assert!(outcome.is_ok(), "{name}: the policy is unchanged");
            } else {
                assert_eq!(
                    outcome,
                    Err(ActionOutcome::Refused {
                        intent: None,
                        reason: reason.clone()
                    }),
                    "{name}"
                );
            }

            // A live target enables them again; for "replaced" that is the
            // process now holding PID 4101, never the old instance.
            let other = if name == "replaced" {
                key(4101, "b")
            } else {
                let spare = key(4103, "spare");
                fake.current(&spare, Observed::Known(ME));
                spare
            };
            fake.selected = Some(other.clone());
            gate.hold_for(&fake);
            assert_eq!(gate.target(), None, "{name}");
            let view = gate.view();
            assert!(view.prepare_enabled, "{name}: live again");
            assert_eq!(view.prepare_description, PREPARE_DESCRIPTION, "{name}");
            fake.selected = Some(target.clone());
            gate.hold_for(&fake);
            assert!(!gate.view().prepare_enabled, "{name}: the old instance");
        }
        assert!(recording.reached.lock().unwrap().is_empty());

        // Nothing selected, a thread, another owner: Prepare's to refuse,
        // published as before.
        let (mut fake, target) = mine(4101);
        fake.current(&target, Observed::Known(ME + 1));
        assert_eq!(target_of(&fake), None);
        fake.selected = None;
        assert_eq!(target_of(&fake), None);
        let mut gate = gate(&recording, &clock);
        gate.hold_for(&fake);
        assert!(gate.view().prepare_enabled);
    }

    /// PX-031-G01: what the view plans with the inspector's lines for a
    /// target no action applies to: Prepare and the shown Confirm disabled
    /// and Prepare's description, only where the gate last published
    /// otherwise, so a target that stays historical plans nothing more.
    /// Nothing before the controls exist, and nothing is ever enabled.
    #[test]
    fn the_controls_planned_for_an_ineligible_target_only_disable_what_is_published() {
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        assert!(gate
            .ineligible_target_controls(&Refusal::Historical)
            .is_empty());
        gate.create_controls(&session, crate::COLUMN).unwrap();
        let (mut fake, target) = mine(4101);
        gate.hold_for(&fake);
        gate.prepare(&fake, CLIENT, ActionOperation::Terminate)
            .unwrap();
        gate.publish(&session).unwrap();
        let panel = gate.pending_panel().unwrap();
        let why = format!(
            "{PREPARE_DESCRIPTION} Unavailable for the selected process: {}.",
            Refusal::Historical.describe()
        );
        assert_eq!(
            gate.ineligible_target_controls(&Refusal::Historical),
            TargetControls {
                disable: vec![ACTION_PREPARE, panel.confirm],
                prepare_description: Some(why.clone()),
            }
        );
        // Once the gate itself published them so, nothing is planned.
        fake.states.insert(target.clone(), TargetState::Historical);
        gate.hold_for(&fake);
        gate.revalidate(&fake);
        gate.publish_if_changed(&session).unwrap();
        let description = session.with_store(|store| {
            store
                .get_node(ACTION_PREPARE)
                .and_then(|node| node.get_property(ACCESSIBLE_DESCRIPTION))
                .cloned()
        });
        assert_eq!(description, Some(srui_sdk::Value::String(why)));
        assert!(gate
            .ineligible_target_controls(&Refusal::Historical)
            .is_empty());
        // Another reason changes only the description.
        assert_eq!(
            gate.ineligible_target_controls(&Refusal::Replaced),
            TargetControls {
                disable: Vec::new(),
                prepare_description: Some(format!(
                    "{PREPARE_DESCRIPTION} Unavailable for the selected process: {}.",
                    Refusal::Replaced.describe()
                )),
            }
        );
        // Read-only: Prepare is already disabled; only the reason is added.
        let mut gate = ActionGate::new(
            ActionMode::ReadOnly,
            Arc::clone(&recording) as Arc<dyn ProcessActions>,
        );
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        gate.create_controls(&session, crate::COLUMN).unwrap();
        assert!(gate
            .ineligible_target_controls(&Refusal::Historical)
            .disable
            .is_empty());
    }

    /// PX-091: History is not a hold. A pending intent is withdrawn (so
    /// returning to Live never brings it back), Prepare and Confirm are
    /// refused and published disabled while History is shown, a click on the
    /// withdrawn confirmation stays refused after Live is chosen again, and
    /// nothing reaches the executor. Observation is not stopped: the rows are
    /// still the latest scan.
    #[test]
    fn history_withdraws_the_pending_intent_and_refuses_every_action() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        let (mut fake, _) = mine(4101);
        let id = prepared(&mut gate, &fake);
        fake.history = true;
        assert_eq!(gate_of(&fake), Some(Refusal::History));
        assert_eq!(hold_of(&fake), None, "the rows are still current");
        gate.hold_for(&fake);
        gate.revalidate(&fake);
        assert!(gate.pending().is_none(), "withdrawn, not held");
        assert_eq!(gate.withdrawn(), Some((id, &Refusal::History)));
        let view = gate.view();
        assert!(!view.prepare_enabled && view.panel.is_none());
        assert_eq!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                intent: None,
                reason: Refusal::History
            })
        );
        assert!(matches!(
            gate.confirm(&fake, CLIENT, 100),
            ActionOutcome::Refused {
                reason: Refusal::NoPendingIntent,
                ..
            }
        ));
        // Back to Live: Prepare is enabled again, the old confirmation is
        // gone for good, and a fresh intent needs a fresh Prepare.
        fake.history = false;
        gate.hold_for(&fake);
        assert!(gate.view().prepare_enabled);
        assert!(matches!(
            gate.confirm_panel(&fake, CLIENT, 100, 0),
            ActionOutcome::Refused {
                reason: Refusal::Withdrawn,
                ..
            }
        ));
        assert!(recording.reached.lock().unwrap().is_empty());
        // A Confirm of an intent prepared after the return is checked again
        // in full: History shown before the click refuses it.
        let again = prepared(&mut gate, &fake);
        fake.history = true;
        assert_eq!(
            gate.confirm(&fake, CLIENT, 100),
            ActionOutcome::Refused {
                intent: Some(again),
                reason: Refusal::History
            }
        );
        assert!(recording.reached.lock().unwrap().is_empty());
    }

    #[test]
    fn a_panels_confirm_confirms_only_the_intent_shown_in_its_slot() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        let (fake, _) = mine(4101);
        prepared(&mut gate, &fake);
        let first = gate.pending_panel().unwrap();
        let second_id = prepared(&mut gate, &fake);
        let second = gate.pending_panel().unwrap();
        assert_ne!(first, second, "a new intent takes fresh node IDs");
        // The first panel's Confirm is not the second's: refused, and the
        // second stays pending.
        assert_eq!(
            gate.confirm_panel(&fake, CLIENT, 10, 0),
            ActionOutcome::Refused {
                intent: None,
                reason: Refusal::Withdrawn
            }
        );
        assert_eq!(gate.pending().map(ActionIntent::id), Some(second_id));
        assert!(recording.reached.lock().unwrap().is_empty());
        assert!(matches!(
            gate.confirm_panel(&fake, CLIENT, 10, 1),
            ActionOutcome::Requested { intent, .. } if intent == second_id
        ));
        // Consumed: the same slot again confirms nothing.
        assert!(matches!(
            gate.confirm_panel(&fake, CLIENT, 10, 1),
            ActionOutcome::Refused {
                reason: Refusal::Withdrawn,
                ..
            }
        ));
        assert_eq!(recording.reached.lock().unwrap().len(), 1);
    }

    /// PX-030 verification round 1 (F4): a new Prepare replaces the pending
    /// intent whatever its result. A refused one leaves nothing pending, and
    /// no panel, even where the old intent would otherwise be kept (a paused
    /// view holds a pending intent; the selection has not moved).
    #[test]
    fn a_refused_prepare_leaves_no_earlier_intent_pending() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock);
        let (mut fake, _) = mine(4101);
        let first = prepared(&mut gate, &fake);
        fake.paused = true;
        gate.hold_for(&fake);
        gate.revalidate(&fake);
        assert_eq!(gate.pending().map(ActionIntent::id), Some(first), "held");
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::Paused,
                ..
            })
        ));
        assert!(gate.pending().is_none(), "the refused Prepare replaced it");
        assert!(gate.view().panel.is_none());
        // The old panel's slot confirms nothing.
        fake.paused = false;
        assert!(matches!(
            gate.confirm_panel(&fake, CLIENT, 10, 0),
            ActionOutcome::Refused {
                reason: Refusal::Withdrawn,
                ..
            }
        ));
        assert!(recording.reached.lock().unwrap().is_empty());
    }

    #[test]
    fn panel_ids_are_fresh_bounded_and_clear_of_the_shell() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = gate(&recording, &clock).with_panel_slots(3);
        let (fake, _) = mine(4101);
        let mut seen = BTreeSet::new();
        for _ in 0..3 {
            prepared(&mut gate, &fake);
            let ids = gate.pending_panel().unwrap();
            for id in [ids.row, ids.question, ids.confirm] {
                assert!(id.0 >= PANEL_RANGE_START, "{id:?} is clear of the shell");
                assert!(seen.insert(id.0), "{id:?} is never reused");
            }
            assert!(gate.cancel().is_some());
        }
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::PanelsExhausted { limit: 3 },
                ..
            })
        ));
        assert!(gate.view().status.contains("restart srtop"));
        // The default bound's last panel ends where the scheme says.
        let last = gate.panel_ids(DEFAULT_CONFIRMATION_PANELS - 1);
        assert_eq!(last.confirm.0, gate.panel_base() + PANEL_RUN_SPAN - 1);
        for fixed in [
            ACTIONS_ROW,
            ACTION_PREPARE,
            ACTION_CANCEL,
            ACTIONS_STATUS,
            ACTIONS_OBSERVED,
        ] {
            assert!(fixed.0 < PANEL_RANGE_START);
        }
    }

    /// A support chain that names fixed PIDs, for any source.
    struct Chain(Mutex<Result<Vec<(u32, SupportRole)>, String>>);

    impl SupportChain for Chain {
        fn protects(&self, _: &ProcessKey, pid: u32) -> Result<(), Refusal> {
            match &*self.0.lock().unwrap() {
                Err(why) => Err(Refusal::SupportChainUnknown(why.clone())),
                Ok(members) => match members.iter().find(|(member, _)| *member == pid) {
                    Some((pid, role)) => Err(Refusal::SupportChain {
                        pid: *pid,
                        role: *role,
                    }),
                    None => Ok(()),
                },
            }
        }
    }

    #[test]
    fn the_support_chain_and_configured_pids_are_refused_at_prepare_and_confirm() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let chain = Arc::new(Chain(Mutex::new(Ok(vec![(
            4102,
            SupportRole::ClientTransport,
        )]))));
        let mut gate = gate(&recording, &clock)
            .with_protected_pids([1, 4104])
            .with_support_chain(Arc::clone(&chain) as Arc<dyn SupportChain>);
        let (fake, _) = mine(4102);
        assert_eq!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                intent: None,
                reason: Refusal::SupportChain {
                    pid: 4102,
                    role: SupportRole::ClientTransport
                }
            })
        );
        assert!(gate
            .view()
            .status
            .contains("PID 4102 is a connected client's transport (its SSH bridge)"));
        let (fake, _) = mine(4104);
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::Protected(4104),
                ..
            })
        ));
        // Prepared while not in the chain; a client connects whose transport
        // it is before Confirm: refused there.
        let (fake, _) = mine(4101);
        let id = prepared(&mut gate, &fake);
        *chain.0.lock().unwrap() = Ok(vec![(4101, SupportRole::TransportAncestor)]);
        assert_eq!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Refused {
                intent: Some(id),
                reason: Refusal::SupportChain {
                    pid: 4101,
                    role: SupportRole::TransportAncestor
                }
            }
        );
        // A chain that cannot be read refuses everything.
        *chain.0.lock().unwrap() = Err("unreadable".into());
        assert!(matches!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::SupportChainUnknown(_),
                ..
            })
        ));
        // The owner check comes first: the chain is not the only boundary.
        *chain.0.lock().unwrap() = Ok(Vec::new());
        let mut other = Fake {
            account: Some(ME),
            ..Fake::default()
        };
        let theirs = key(4105, "t");
        other.current(&theirs, Observed::Known(ME + 1));
        other.selected = Some(theirs);
        assert!(matches!(
            gate.prepare(&other, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Refused {
                reason: Refusal::NotOwned { .. },
                ..
            })
        ));
        assert!(recording.reached.lock().unwrap().is_empty());
    }

    /// An executor that cannot act on this host (PX-030).
    struct Unavailable;

    impl ProcessActions for Unavailable {
        fn supports(&self, _: ActionOperation) -> bool {
            false
        }
        fn unavailable(&self) -> Option<String> {
            Some("this system has no PID file descriptors".into())
        }
        fn execute(&self, _: &Authorized<'_>) -> Execution {
            panic!("an unavailable executor is never reached")
        }
    }

    #[test]
    fn an_unavailable_executor_keeps_terminate_disabled_with_its_reason() {
        let mut gate = ActionGate::new(ActionMode::Terminate, Arc::new(Unavailable));
        let view = gate.view();
        assert!(!view.prepare_enabled && !view.cancel_enabled);
        assert_eq!(
            view.status,
            "Terminate unavailable: this system has no PID file descriptors; nothing can be sent to any process"
        );
        assert_eq!(gate.prepare_label(), TERMINATE_LABEL);
        let (fake, _) = mine(4101);
        assert_eq!(
            gate.prepare(&fake, CLIENT, ActionOperation::Terminate),
            Err(ActionOutcome::Unsupported {
                intent: None,
                operation: ActionOperation::Terminate
            })
        );
        assert!(gate.pending().is_none());
    }

    #[test]
    fn a_terminate_gate_names_the_process_and_reports_a_sent_signal_as_requested() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = ActionGate::new(
            ActionMode::Terminate,
            Arc::clone(&recording) as Arc<dyn ProcessActions>,
        )
        .with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        let (fake, _) = mine(4101);
        let id = prepared(&mut gate, &fake);
        let view = gate.view();
        let panel = view.panel.expect("a panel");
        assert_eq!(
            panel.question,
            "Terminate PID · worker (UID 1000)? Confirm sends it SIGTERM, which asks it to exit; it may handle or ignore it."
        );
        assert_eq!(panel.confirm_label, "Confirm: terminate PID · worker");
        assert!(panel.confirm_enabled);
        assert!(!view.status.contains("dry run"), "{}", view.status);
        assert_eq!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Requested {
                intent: id,
                dry_run: false
            }
        );
        let status = gate.view().status;
        assert!(
            status.starts_with("Requested #1 (terminate PID · worker): SIGTERM was sent"),
            "{status}"
        );
        assert!(
            !status.contains("complete") && !status.contains("exited."),
            "a sent signal is not an ended process: {status}"
        );
        // An executor's refusal is a refusal, with the intent's number.
        *recording.answer.lock().unwrap() =
            Some(Execution::Refused(Refusal::NotHeld("gone".into())));
        let id = prepared(&mut gate, &fake);
        assert_eq!(
            gate.confirm(&fake, CLIENT, 10),
            ActionOutcome::Refused {
                intent: Some(id),
                reason: Refusal::NotHeld("gone".into())
            }
        );
        assert!(gate
            .view()
            .status
            .starts_with("Refused #2 (terminate PID · worker): the process could not be held for signalling: gone; nothing was requested"));
    }

    // ----------------------------------------------------------------------
    // PX-031
    // ----------------------------------------------------------------------

    /// A terminate gate over `recording` on `clock`, with a 10 s window.
    fn terminate_gate(recording: &Arc<Recording>, clock: &Arc<ManualClock>) -> ActionGate {
        ActionGate::new(
            ActionMode::Terminate,
            Arc::clone(recording) as Arc<dyn ProcessActions>,
        )
        .with_clock(Arc::clone(clock) as Arc<dyn MonotonicClock>)
    }

    /// Prepares and confirms on `fake`; the executor answers `Requested`.
    fn sent(gate: &mut ActionGate, fake: &Fake) -> IntentId {
        let id = prepared(gate, fake);
        assert_eq!(
            gate.confirm(fake, CLIENT, 10),
            ActionOutcome::Requested {
                intent: id,
                dry_run: false
            }
        );
        id
    }

    #[test]
    fn a_sent_request_is_watched_and_settles_still_running_at_its_deadline() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = terminate_gate(&recording, &clock);
        let (mut fake, target) = mine(4101);
        assert_eq!(gate.view().observed, OBSERVED_IDLE);
        sent(&mut gate, &fake);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::Watching));
        assert_eq!(gate.observing(), Some(&target));
        assert_eq!(gate.observation_due(), Some(DEFAULT_OBSERVATION_WINDOW));
        let view = gate.view();
        assert!(
            view.status
                .starts_with("Requested #1 (terminate PID · worker): SIGTERM was sent")
                && view.observed.starts_with(
                    "Watching #1 (terminate PID · worker): SIGTERM was sent; for 10 s"
                ),
            "{view:?}"
        );
        // Scans keep listing it; 1 ns before the deadline it is still watched.
        for _ in 0..3 {
            fake.scans += 1;
            gate.observe(&fake);
        }
        clock.advance(DEFAULT_OBSERVATION_WINDOW - Duration::from_nanos(1));
        gate.observe(&fake);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::Watching));
        clock.advance(Duration::from_nanos(1));
        assert_eq!(gate.observation_due(), Some(Duration::ZERO));
        gate.observe(&fake);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::StillRunning));
        assert_eq!(gate.observing(), None, "the watch ended");
        assert_eq!(gate.observation_due(), None);
        let view = gate.view();
        assert!(
            view.observed.starts_with("Still running #1 (terminate PID · worker): 10 s after SIGTERM was sent the latest scan still lists this process instance")
                && view.observed.contains("a zombie stays listed")
                && view.observed.ends_with("Nothing else was sent"),
            "{}",
            view.observed
        );
        assert!(
            view.status.starts_with("Requested #1"),
            "the request line stays: {}",
            view.status
        );
        // Nothing escalates: more observations and scans reach no executor.
        clock.advance(Duration::from_secs(60));
        fake.scans += 5;
        gate.observe(&fake);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::StillRunning));
        assert_eq!(recording.reached.lock().unwrap().len(), 1, "one request");
    }

    #[test]
    fn only_an_exit_established_by_a_scan_after_the_request_is_attributed() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let mut gate = terminate_gate(&recording, &clock);
        let (mut fake, target) = mine(4101);
        fake.scans = 7;
        sent(&mut gate, &fake);
        // The first scan after the settlement may have been sampled before
        // the signal: even an established exit is not attributed yet.
        fake.scans = 8;
        fake.exited.push(target.clone());
        fake.states.insert(target.clone(), TargetState::Historical);
        gate.observe(&fake);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::Watching));
        clock.advance(Duration::from_millis(1500));
        fake.scans = 9;
        gate.observe(&fake);
        assert_eq!(
            gate.observed(),
            Some(&ObservedOutcome::ExitedAfterRequest {
                within: Duration::from_millis(1500)
            })
        );
        let observed = gate.view().observed;
        assert!(
            observed.starts_with("Exited after the request #1 (terminate PID · worker): within 1.5 s of SIGTERM being sent a scan established that this process instance is gone")
                && observed.ends_with("whether SIGTERM or something else ended it is not known"),
            "{observed}"
        );
        assert!(!observed.contains("terminated"), "{observed}");
        // While held, a scan is not the latest: nothing is attributed.
        let (mut held, target) = mine(4101);
        let mut gate = terminate_gate(&recording, &clock);
        sent(&mut gate, &held);
        held.paused = true;
        held.scans = 5;
        held.exited.push(target);
        gate.observe(&held);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::Watching));
    }

    #[test]
    fn an_absence_that_establishes_nothing_is_an_unknown_outcome() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        // No scan after the request before the deadline.
        let mut gate = terminate_gate(&recording, &clock);
        let (mut fake, target) = mine(4101);
        sent(&mut gate, &fake);
        fake.scans = 1;
        gate.observe(&fake);
        clock.advance(DEFAULT_OBSERVATION_WINDOW);
        gate.observe(&fake);
        assert_eq!(
            gate.observed(),
            Some(&ObservedOutcome::Unknown(Unobserved::NoScan))
        );
        assert!(gate.view().observed.starts_with("Outcome unknown #1 (terminate PID · worker): no scan taken after the request was applied before the deadline"));
        // Gone from the rows without an established exit: unknown, not exited.
        let mut gate = terminate_gate(&recording, &clock);
        sent(&mut gate, &fake);
        fake.states.insert(target.clone(), TargetState::Unknown);
        fake.scans += 2;
        gate.observe(&fake);
        assert_eq!(gate.observed(), Some(&ObservedOutcome::Watching));
        clock.advance(DEFAULT_OBSERVATION_WINDOW);
        gate.observe(&fake);
        assert_eq!(
            gate.observed(),
            Some(&ObservedOutcome::Unknown(Unobserved::Unaccounted))
        );
        // Paused at the deadline: the rows are not the latest scan.
        let (mut fake, _) = mine(4101);
        let mut gate = terminate_gate(&recording, &clock);
        sent(&mut gate, &fake);
        fake.scans = 2;
        gate.observe(&fake);
        fake.paused = true;
        clock.advance(DEFAULT_OBSERVATION_WINDOW);
        gate.observe(&fake);
        assert_eq!(
            gate.observed(),
            Some(&ObservedOutcome::Unknown(Unobserved::NotCurrent))
        );
    }

    #[test]
    fn only_a_signal_the_kernel_accepted_is_watched() {
        let clock = Arc::new(ManualClock::default());
        // A dry run sent nothing.
        let recording = Arc::new(Recording::default());
        let mut dry = gate(&recording, &clock);
        let (fake, _) = mine(4101);
        let id = prepared(&mut dry, &fake);
        dry.confirm(&fake, CLIENT, 10);
        assert_eq!(dry.observed(), None);
        assert_eq!(dry.view().observed, OBSERVED_IDLE);
        let _ = id;
        // Refused, failed, unsupported or unknown: nothing to watch.
        for answer in [
            Execution::Refused(Refusal::NotHeld("gone".into())),
            Execution::Failed("no".into()),
            Execution::Unsupported,
            Execution::OutcomeUnknown("?".into()),
        ] {
            let recording = Arc::new(Recording::default());
            *recording.answer.lock().unwrap() = Some(answer.clone());
            let mut gate = terminate_gate(&recording, &clock);
            prepared(&mut gate, &fake);
            gate.confirm(&fake, CLIENT, 10);
            assert_eq!(gate.observed(), None, "{answer:?}");
            assert_eq!(gate.observation_due(), None);
        }
        // A newer sent request replaces the watch.
        let recording = Arc::new(Recording::default());
        let mut gate = terminate_gate(&recording, &clock);
        sent(&mut gate, &fake);
        let second = sent(&mut gate, &fake);
        assert!(gate
            .view()
            .observed
            .starts_with(&format!("Watching #{}", second.get())));
    }

    #[derive(Default)]
    struct Lines(Mutex<Vec<String>>);

    impl ActionLog for Lines {
        fn record(&self, line: &str) {
            self.0.lock().unwrap().push(line.to_string());
        }
    }

    #[test]
    fn the_log_records_numbers_and_kinds_only() {
        let recording = Arc::new(Recording::default());
        let clock = Arc::new(ManualClock::default());
        let lines = Arc::new(Lines::default());
        let mut gate =
            terminate_gate(&recording, &clock).with_log(Arc::clone(&lines) as Arc<dyn ActionLog>);
        let (mut fake, target) = mine(4101);
        fake.current(&target, Observed::Known(ME));
        if let Some(TargetState::Current { who, .. }) = fake.states.get_mut(&target) {
            *who = "PID 4101 · tok=hunter2 ".repeat(40);
        }
        sent(&mut gate, &fake);
        fake.scans = 2;
        fake.exited.push(target);
        gate.observe(&fake);
        prepared(&mut gate, &fake);
        gate.cancel();
        let lines = lines.0.lock().unwrap().clone();
        assert_eq!(
            lines,
            vec![
                "srtop: action #1 prepared: terminate PID 4101 (UID 1000)",
                "srtop: action #1 requested: terminate PID 4101 (UID 1000)",
                "srtop: action #1 watching PID 4101 for 10 s",
                "srtop: action #1 observed: PID 4101 exited after the request (within 0.0 s)",
                "srtop: action #2 prepared: terminate PID 4101 (UID 1000)",
                "srtop: action #2 cancelled",
            ]
        );
        for line in &lines {
            assert!(line.len() <= MAX_ACTION_LOG_BYTES, "{line}");
            assert!(
                !line.contains("hunter2") && !line.contains("tok="),
                "{line}"
            );
        }
    }
}
