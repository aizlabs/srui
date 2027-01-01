//! What the dashboard's window says about terminating a process, in its
//! user's words (PX-073-G21; window-chrome.md §5.4; D1 §§6.2, 7.2, 7.7, 27).
//!
//! The Terminate sheet asks one question: its title names the process, one
//! line says whose it is and what Terminate does, and Cancel and Terminate
//! answer it. Nothing here decides anything. [`crate::actions::ActionGate`]
//! builds the intent when the sheet opens, re-checks it when Terminate is
//! chosen and publishes these words in the same transaction as the intent's
//! own button, so a sheet never names one process over another's button.
//!
//! The shell (srtop without `--dashboard`) keeps its own controls and the
//! wording of [`Refusal::describe`]; nothing of this module is published
//! there.

use crate::actions::{ObservedOutcome, Refusal, SupportRole, Unobserved};
use crate::source::{Observed, ProcessKey};
use std::time::Duration;

/// The longest process name a sheet or an outcome line states.
pub const MAX_NAME_BYTES: usize = 48;
/// The sheet's two ways out: of a question, and of a statement.
pub const CANCEL: &str = "Cancel";
pub const CLOSE: &str = "Close";
/// The label of [`crate::ACTION_PREPARE`] in the window, where it is shown
/// only under an expired question.
pub const ASK_AGAIN: &str = "Ask Again";
/// The line a dry run adds to the question.
pub const TEST_LINE: &str = "This is a test: nothing is sent to the process.";
/// What an enabled Terminate… says it does.
pub const TERMINATE_HELP: &str =
    "Asks you to confirm first, then asks the selected process to quit.";
pub const TEST_HELP: &str =
    "Asks you to confirm, as Terminate would. This server only tests it: nothing is sent to a process.";

/// The process a sheet or an outcome line is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub key: ProcessKey,
    /// `rdash-busy (PID 4410)`.
    pub named: String,
}

/// `PID 4410 · rdash-busy` as `rdash-busy (PID 4410)`.
pub fn named(who: &str) -> String {
    match who.split_once(" · ") {
        Some((pid, name)) => format!("{} ({pid})", crate::bounded(name, MAX_NAME_BYTES)),
        None => who.to_string(),
    }
}

/// What the Terminate sheet says beside its question and its buttons.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SheetView {
    pub title: String,
    /// Why nothing can be, or was, sent; empty while the question waits.
    pub note: String,
    /// Under the question: that this is a test, or why Terminate waits.
    pub aside: String,
    /// The label of the button that leaves the sheet.
    pub leave: String,
    /// Whether Ask Again is offered.
    pub ask_again: bool,
    /// Whether the question waits: its line takes no room otherwise.
    pub asking: bool,
}

/// The question's one secondary line: whose process it is and what
/// Terminate does.
pub fn line(owned_by: &str) -> String {
    format!(
        "Owned by {owned_by}. Terminate asks it to quit (SIGTERM); it may take a moment, or refuse."
    )
}

/// What the sheet's Terminate says of itself to assistive technology.
pub fn confirm_help(subject: Option<&Subject>) -> String {
    match subject {
        Some(subject) => format!("Asks {} to quit.", subject.named),
        None => "Asks the process to quit.".into(),
    }
}

/// Why no action applies to a process, in one sentence. It reads both as a
/// disabled Terminate…'s help and as a sheet's reason.
pub fn reason(refusal: &Refusal, lifetime: Duration) -> String {
    match refusal {
        Refusal::ReadOnly => "This server is read-only and terminates no process.".into(),
        Refusal::AccountUnknown => {
            "This server does not know its own account, so it terminates no process.".into()
        }
        Refusal::Paused => "Resume updates to terminate a process.".into(),
        Refusal::Resuming => "Wait for the first update after resuming.".into(),
        Refusal::History => "Choose Live to terminate a process.".into(),
        Refusal::Stale => {
            "No update has arrived for a while: wait for the next one to terminate a process.".into()
        }
        Refusal::SelectedElsewhere => {
            "The selected process was changed elsewhere: click another row, then the one you mean."
                .into()
        }
        Refusal::NothingSelected => "Select a process to terminate it.".into(),
        Refusal::NotAProcess => "This is a thread: select its process to terminate it.".into(),
        Refusal::PidUnknown => "The PID of this process could not be read.".into(),
        Refusal::Unconfirmed => {
            "The latest update could not confirm that this process is still running.".into()
        }
        Refusal::Historical => "This process has ended.".into(),
        Refusal::Unobserved => {
            "This process is no longer in the list, and it is not known whether it has ended."
                .into()
        }
        Refusal::Replaced => "This process has ended, and another one now uses its PID.".into(),
        Refusal::Unknown => "This process is no longer in the list.".into(),
        Refusal::NotOwned {
            owner: Observed::Known(owner),
            account,
        } => format!(
            "This process belongs to another user (UID {owner}); this server only terminates those of its own account (UID {account})."
        ),
        Refusal::NotOwned { .. } => {
            "The owner of this process could not be read, so it may belong to another user.".into()
        }
        Refusal::Protected(1) => "PID 1 is protected: every other process depends on it.".into(),
        Refusal::Protected(pid) => format!("PID {pid} is protected on this server."),
        Refusal::SupportChain { role, .. } => match role {
            SupportRole::ThisServer => "This is srtop itself, which shows you this window.",
            SupportRole::ServerAncestor => "srtop was started by this process and needs it.",
            SupportRole::ClientTransport | SupportRole::TransportAncestor => {
                "This process carries the connection of an open window."
            }
        }
        .into(),
        Refusal::SupportChainUnknown(_) => {
            "srtop could not tell which processes carry this connection, so it terminates none."
                .into()
        }
        Refusal::NoPendingIntent | Refusal::Withdrawn | Refusal::StaleConfirmation { .. } => {
            "This question is no longer open, so nothing was sent.".into()
        }
        Refusal::OtherClient => {
            "Another window asked this question, so nothing was sent from this one.".into()
        }
        Refusal::Expired => format!(
            "You did not answer within {} seconds, so nothing was sent.",
            lifetime.as_secs()
        ),
        Refusal::AccountChanged => {
            "The account of this server changed, so nothing was sent.".into()
        }
        Refusal::Navigated => {
            "This process is no longer the selected one, so nothing was sent.".into()
        }
        Refusal::PanelsExhausted { .. } => {
            "srtop has asked too many times since it started; restart it to ask again.".into()
        }
        Refusal::NotHeld(_) => {
            "It may have ended: it could not be reached safely, so nothing was sent.".into()
        }
    }
}

/// Why this host lets srtop terminate nothing, from the executor's own
/// account of it ([`crate::actions::ProcessActions::unavailable`]).
pub fn unsupported(why: &str) -> String {
    if why.contains("Linux 5.3 or later") {
        "Terminating a process needs Linux 5.3 or later on this server.".into()
    } else {
        "This server's system does not let srtop terminate a process.".into()
    }
}

/// A request the sheet sent, and how long its line stays (PX-073-G21): until
/// the outcome is known and another process is selected after that, the
/// next question is asked, or another process with its PID is selected.
#[derive(Debug, Clone)]
pub struct Aftermath {
    subject: Subject,
    dry_run: bool,
    /// What was selected when the outcome was first known.
    settled_on: Option<Option<ProcessKey>>,
}

impl Aftermath {
    pub fn new(subject: Subject, dry_run: bool) -> Self {
        Self {
            subject,
            dry_run,
            settled_on: None,
        }
    }

    pub fn settled(&self) -> bool {
        self.settled_on.is_some()
    }

    /// Whether the line still has something to say to a user who now has
    /// `selected` selected, `outcome` being what was observed so far.
    pub fn keeps(
        &mut self,
        outcome: Option<&ObservedOutcome>,
        selected: Option<ProcessKey>,
    ) -> bool {
        let waiting = !self.dry_run && matches!(outcome, None | Some(ObservedOutcome::Watching));
        // The line names a name and a PID: never beside another instance that
        // has both, which it would seem to be about, or a thread of one. A
        // thread of the watched process itself is no other.
        if selected.as_ref().is_some_and(|selected| {
            *selected != self.subject.key
                && selected.pid == self.subject.key.pid
                && !(waiting && selected.is_thread_of(&self.subject.key))
        }) {
            return false;
        }
        if waiting {
            return true;
        }
        match &self.settled_on {
            None => {
                self.settled_on = Some(selected);
                true
            }
            // A row that left takes the selection with it: still its line.
            Some(then) => {
                selected.is_none()
                    || selected == *then
                    || selected.as_ref() == Some(&self.subject.key)
            }
        }
    }

    /// The line: what was asked, and what was seen of the process since.
    pub fn text(&self, outcome: Option<&ObservedOutcome>, window: Duration) -> String {
        let named = &self.subject.named;
        let seconds = window.as_secs();
        if self.dry_run {
            return format!("Test: {named} would have been asked to quit. Nothing was sent.");
        }
        match outcome {
            None | Some(ObservedOutcome::Watching) => format!("{named} was asked to quit."),
            Some(ObservedOutcome::ExitedAfterRequest { .. }) => format!("{named} has ended."),
            Some(ObservedOutcome::StillRunning) => {
                format!("{named} is still running {seconds} seconds after it was asked to quit.")
            }
            Some(ObservedOutcome::Unknown(why)) => format!(
                "{named} was asked to quit; {}.",
                match why {
                    Unobserved::NoScan => "no update since says whether it ended",
                    Unobserved::NotCurrent => "updates are paused, so it may have ended",
                    Unobserved::Unaccounted => "the list does not say whether it ended",
                }
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::MissingReason;

    /// Every reason is one sentence without the gate's own vocabulary, short
    /// enough for a tooltip.
    #[test]
    fn every_reason_is_one_plain_sentence() {
        let role = |role| Refusal::SupportChain { pid: 7, role };
        for refusal in [
            Refusal::ReadOnly,
            Refusal::AccountUnknown,
            Refusal::Paused,
            Refusal::Resuming,
            Refusal::History,
            Refusal::Stale,
            Refusal::SelectedElsewhere,
            Refusal::NothingSelected,
            Refusal::NotAProcess,
            Refusal::PidUnknown,
            Refusal::Unconfirmed,
            Refusal::Historical,
            Refusal::Unobserved,
            Refusal::Replaced,
            Refusal::Unknown,
            Refusal::NotOwned {
                owner: Observed::Known(0),
                account: 1001,
            },
            Refusal::NotOwned {
                owner: Observed::Missing(MissingReason::Denied),
                account: 1001,
            },
            Refusal::Protected(1),
            Refusal::Protected(77),
            role(SupportRole::ThisServer),
            role(SupportRole::ServerAncestor),
            role(SupportRole::ClientTransport),
            role(SupportRole::TransportAncestor),
            Refusal::SupportChainUnknown("raw error".into()),
            Refusal::NoPendingIntent,
            Refusal::Withdrawn,
            Refusal::OtherClient,
            Refusal::StaleConfirmation {
                observed: 1,
                confirmable_from: None,
            },
            Refusal::Expired,
            Refusal::AccountChanged,
            Refusal::Navigated,
            Refusal::PanelsExhausted { limit: 4096 },
            Refusal::NotHeld("raw error".into()),
        ] {
            let text = reason(&refusal, Duration::from_secs(30));
            assert!(text.ends_with('.') && !text.contains(". "), "{text}");
            assert!(text.chars().count() <= 130, "{text}");
            for word in [
                "intent",
                "prepare",
                "confirmation",
                "dry run",
                "raw error",
                "scan",
            ] {
                assert!(!text.to_lowercase().contains(word), "{word}: {text}");
            }
        }
    }

    /// The line stays beside a thread of the process that was asked, while it
    /// is awaited, and never beside a thread of another one with its PID.
    #[test]
    fn a_line_is_not_kept_beside_a_thread_of_another_process_with_the_pid() {
        use crate::source::{
            BootId, CreationToken, HostId, PidNamespaceId, SourceId, ThreadIdentity,
        };
        let key = |start, thread| ProcessKey {
            source: SourceId("question-unit".into()),
            host: Observed::Known(HostId("host".into())),
            boot: Observed::Known(BootId("boot".into())),
            pid_namespace: Observed::Known(PidNamespaceId(1)),
            pid: Observed::Known(4101),
            creation: CreationToken::LinuxBootTicks(start),
            thread,
        };
        let thread = || {
            Some(ThreadIdentity {
                tid: 4102,
                creation: CreationToken::LinuxBootTicks(600),
            })
        };
        let keeps = |selected| {
            let subject = Subject {
                key: key(500, None),
                named: "worker (PID 4101)".into(),
            };
            Aftermath::new(subject, false).keeps(Some(&ObservedOutcome::Watching), Some(selected))
        };
        assert!(keeps(key(500, None)) && keeps(key(500, thread())));
        assert!(!keeps(key(9_999, None)) && !keeps(key(9_999, thread())));
    }

    #[test]
    fn a_process_is_named_by_its_name_first() {
        assert_eq!(named("PID 4410 · rdash-busy"), "rdash-busy (PID 4410)");
        assert_eq!(named("PID 7 · a · b"), "a · b (PID 7)");
        assert!(named(&format!("PID 7 · {}", "x".repeat(400))).len() < 80);
    }
}
