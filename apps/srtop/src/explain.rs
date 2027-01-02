//! Evidence-based explanations of recorded samples (PX-096; design §§4
//! inv. 10 and 18, 6.3, 22.9, 29).
//!
//! * **Server-owned rules, structured text.** Everything here is a pure
//!   function of the process history ([`History`], PX-090): fixed metric
//!   definitions ([`DEFINITIONS`]) and deterministic observation summaries
//!   ([`summaries`]), turned into table cells by
//!   [`crate::explain_view`]. No rule text, script or other code reaches a
//!   client (inv. 10 and 18), no model or network service is asked, and the
//!   same history always yields the same summaries.
//! * **What a summary is.** One fixed rule over the newest
//!   [`WINDOW_ITEMS`] recorded items of one series: *sustained high sampled
//!   CPU* (every item a sample of at least [`HIGH_CPU_TENTHS`] tenths of a
//!   percent) and *increasing sampled resident memory* (every item a sample,
//!   each at least the one before, the newest above the oldest), for each
//!   recorded process instance, and the same two rules over the host
//!   summary's CPU and memory used. A summary carries the items it was
//!   computed from — the window, oldest first, by their offsets on the
//!   recording's timeline — so every one links to its recorded
//!   observations, the very items the History view (PX-091) steps through.
//! * **Insufficient data is said, never filled in.** A summary whose rule
//!   holds on every sample of the window is [`Finding::Observed`] only when
//!   the window holds [`WINDOW_ITEMS`] items and none is a gap. Fewer items,
//!   or a gap among them (warming up, unavailable, permission denied, not
//!   provided, collector error, stale, paused), make it
//!   [`Finding::Uncertain`], with the count and the reasons; a gap is never
//!   taken as high, low, rising or a zero. A sample that breaks the rule, a
//!   window without the samples the rule needs, or a history that is no
//!   longer kept (its process is no longer watched) leaves no summary at all.
//! * **No diagnosis.** A summary states what the samples show and the
//!   formula that showed it, never a cause: high CPU is not a fault and a
//!   rising resident figure is not a leak. Nothing is known between two
//!   reads, and every summary says so.
//! * **Identity.** A process summary belongs to the history's whole
//!   [`ProcessKey`] (PX-090), never to a PID: a newer process under a
//!   reused PID is another history and so another summary.
//! * **Bounded.** At most [`MAX_SUMMARIES`] summaries (two per recorded
//!   process, at most [`crate::history::MAX_HISTORY_PROCESSES`], and two for
//!   the host summary), each with at most [`WINDOW_ITEMS`] observations;
//!   evaluating one reads at most [`WINDOW_ITEMS`] items from the back of
//!   its series.

use srui_sdk::metrics::{GapReason, Reading};

use crate::history::{History, HostSeries, ProcessSeries, Series};
use crate::lastseen::Departure;
use crate::source::ProcessKey;

/// How many of a series' newest recorded items a summary reads.
pub const WINDOW_ITEMS: usize = 5;
/// The CPU share a sample must reach to count as high, in tenths of a
/// percent: 80.0% of one CPU for a process, of all logical CPUs for the host.
pub const HIGH_CPU_TENTHS: i64 = 800;
/// The most summaries one history yields.
pub const MAX_SUMMARIES: usize = 2 * crate::history::MAX_HISTORY_PROCESSES + 2;
/// The most observations all summaries list together.
pub const MAX_OBSERVATIONS: usize = MAX_SUMMARIES * WINDOW_ITEMS;

/// One built-in metric definition: what a recorded series measures, in
/// fixed words, with the catalogue entry it condenses (`crate::metric`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definition {
    pub metric: &'static str,
    pub definition: &'static str,
    pub unit: &'static str,
    /// The catalogue's stable identifier, or the history's for a gap.
    pub reference: &'static str,
}

/// The definitions the explanations list, in series order, then what a gap
/// is. Each condenses its catalogue entry (`crate::metric`), which holds the
/// exact sources and caveats.
pub const DEFINITIONS: [Definition; 5] = [
    Definition {
        metric: "CPU",
        definition: "CPU time the process instance used between two scans, divided by the time between them. 100% is one logical CPU fully used, so a multithreaded process can exceed 100%.",
        unit: "percent of one logical CPU",
        reference: crate::metric::CPU_USAGE.id,
    },
    Definition {
        metric: "Resident",
        definition: "Bytes of the process in real memory at the scan. Shared pages count in full for every process mapping them; swapped-out pages do not count. It is not what the process allocated.",
        unit: "bytes",
        reference: crate::metric::RESIDENT_MEMORY.id,
    },
    Definition {
        metric: "Host CPU",
        definition: "Busy share of the time of all logical CPUs between two reads: user, nice, system, irq, softirq and steal over those plus idle and iowait.",
        unit: "percent of all logical CPUs",
        reference: crate::metric::SYSTEM_CPU.id,
    },
    Definition {
        metric: "Host memory used",
        definition: "MemTotal minus MemAvailable: memory the kernel does not estimate as available for new applications without swapping.",
        unit: "bytes",
        reference: crate::metric::MEMORY_USED.id,
    },
    Definition {
        metric: "Gap",
        definition: "A read with no value, and why: warming up, unavailable, permission denied, not provided, collector error, stale (no successful read for 3 intervals) or paused. Never a zero.",
        unit: "none",
        reference: "process history (PX-090)",
    },
];

/// Which fixed rule a summary applies, to which series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A process's CPU share: every item a sample of at least
    /// [`HIGH_CPU_TENTHS`].
    SustainedHighCpu,
    /// A process's resident memory: every item a sample, each at least the
    /// one before, the newest above the oldest.
    IncreasingResident,
    /// The host's CPU busy share, as [`Kind::SustainedHighCpu`].
    SustainedHighHostCpu,
    /// The host's memory used, as [`Kind::IncreasingResident`].
    IncreasingHostMemory,
}

impl Kind {
    pub const PROCESS: [Self; 2] = [Self::SustainedHighCpu, Self::IncreasingResident];
    pub const HOST: [Self; 2] = [Self::SustainedHighHostCpu, Self::IncreasingHostMemory];

    /// What the summary observes, in words.
    pub const fn title(self) -> &'static str {
        match self {
            Self::SustainedHighCpu => "sustained high sampled CPU",
            Self::IncreasingResident => "increasing sampled resident memory",
            Self::SustainedHighHostCpu => "sustained high sampled host CPU",
            Self::IncreasingHostMemory => "increasing sampled host memory used",
        }
    }

    /// The series' name as its definition gives it.
    pub const fn series(self) -> &'static str {
        match self {
            Self::SustainedHighCpu => "CPU",
            Self::IncreasingResident => "Resident",
            Self::SustainedHighHostCpu => "Host CPU",
            Self::IncreasingHostMemory => "Host memory used",
        }
    }

    const fn rising(self) -> bool {
        matches!(self, Self::IncreasingResident | Self::IncreasingHostMemory)
    }

    /// The rule, in fixed words.
    pub const fn formula(self) -> &'static str {
        match self {
            Self::SustainedHighCpu => "each of the newest 5 recorded CPU items is a sample of at least 80.0% of one CPU",
            Self::IncreasingResident => "each of the newest 5 recorded Resident items is a sample at least the one before, and the newest is above the oldest; rise = newest − oldest",
            Self::SustainedHighHostCpu => "each of the newest 5 recorded Host CPU items is a sample of at least 80.0% of all logical CPUs",
            Self::IncreasingHostMemory => "each of the newest 5 recorded Host memory used items is a sample at least the one before, and the newest is above the oldest; rise = newest − oldest",
        }
    }

    /// What the samples cannot establish, whatever they show.
    pub const fn limits(self) -> &'static str {
        match self {
            Self::SustainedHighCpu | Self::SustainedHighHostCpu => "Nothing is known between reads; each sample averages its scan interval. High CPU is not a fault: no cause is implied.",
            Self::IncreasingResident | Self::IncreasingHostMemory => "Nothing is known between reads. A rise is not a leak: shared and cached pages count, and pages may be freed later. No cause is implied.",
        }
    }

    /// A sample in this series' unit, exactly as recorded.
    pub fn amount(self, value: f64) -> String {
        match self {
            Self::SustainedHighCpu => format!("{value:.1}% of one CPU"),
            Self::SustainedHighHostCpu => format!("{value:.1}% of all CPUs"),
            Self::IncreasingResident | Self::IncreasingHostMemory => format!("{value:.0} B"),
        }
    }
}

/// Whether the rule's evidence is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finding {
    /// The window holds [`WINDOW_ITEMS`] samples and every one keeps the rule.
    Observed,
    /// Every sample of the window keeps the rule, but items are missing or
    /// are gaps: the rule cannot be said to hold.
    Uncertain,
}

/// Whom a summary is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Host,
    /// One recorded process instance, by its whole key.
    Process(ProcessKey),
}

/// One observation summary and the recorded items it was computed from.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub kind: Kind,
    pub subject: Subject,
    /// `PID 300 · worker` or `host summary`.
    pub name: String,
    pub finding: Finding,
    /// The window: the newest recorded items of the series, oldest first,
    /// by offset on the recording's timeline.
    pub observations: Vec<(u64, Reading)>,
    /// Whether the oldest of them is a gap that began before the history's
    /// window (PX-090: kept at its edge).
    pub began_before_window: bool,
    /// When a scan established that the instance left, if it did: the
    /// history ended there and nothing after it was recorded.
    pub ended: Option<(u64, Departure)>,
}

impl Summary {
    /// The samples of the window, oldest first.
    pub fn samples(&self) -> impl Iterator<Item = (u64, f64)> + '_ {
        self.observations
            .iter()
            .filter_map(|(at, reading)| match reading {
                Reading::Sample(value) => Some((*at, *value)),
                Reading::Gap(_) => None,
            })
    }

    /// The gap reasons in the window, each once, in the order they appear.
    pub fn gaps(&self) -> Vec<GapReason> {
        let mut reasons = Vec::new();
        for (_, reading) in &self.observations {
            if let Reading::Gap(reason) = reading {
                if !reasons.contains(reason) {
                    reasons.push(*reason);
                }
            }
        }
        reasons
    }

    /// How many of the window's items are gaps.
    pub fn gap_items(&self) -> usize {
        self.observations
            .iter()
            .filter(|(_, reading)| matches!(reading, Reading::Gap(_)))
            .count()
    }
}

/// Tenths of a percent, as the history recorded them (PX-090 stores the
/// table's tenths divided by ten).
fn tenths(value: f64) -> i64 {
    (value * 10.0).round() as i64
}

/// A rule's finding, its window (oldest first) and whether the window's
/// oldest item is a gap that began before the history's window.
type Evaluated = (Finding, Vec<(u64, Reading)>, bool);

/// Applies `kind`'s rule to the newest [`WINDOW_ITEMS`] items of `series`:
/// the window and its finding, or `None` when there is nothing to say (no
/// item, too few samples, or a sample that breaks the rule).
fn evaluate(kind: Kind, series: &Series) -> Option<Evaluated> {
    let mut window: Vec<(u64, Reading)> = series.iter().rev().take(WINDOW_ITEMS).collect();
    window.reverse();
    let samples: Vec<f64> = window
        .iter()
        .filter_map(|(_, reading)| match reading {
            Reading::Sample(value) => Some(*value),
            Reading::Gap(_) => None,
        })
        .collect();
    // A value the history could not have recorded keeps no rule.
    if samples.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let holds = if kind.rising() {
        samples.len() >= 2
            && samples.windows(2).all(|pair| pair[1] >= pair[0])
            && samples[samples.len() - 1] > samples[0]
    } else {
        !samples.is_empty()
            && samples
                .iter()
                .all(|value| tenths(*value) >= HIGH_CPU_TENTHS)
    };
    if !holds {
        return None;
    }
    let complete = window.len() == WINDOW_ITEMS && samples.len() == WINDOW_ITEMS;
    // Only the oldest kept item can have begun before the window.
    let clipped = series.began_before_window() && series.len() <= WINDOW_ITEMS;
    let finding = if complete {
        Finding::Observed
    } else {
        Finding::Uncertain
    };
    Some((finding, window, clipped))
}

/// The host summary's name in a summary.
pub const HOST_NAME: &str = "host summary";

/// Every summary `history` supports now: the host summary's first (when the
/// history keeps one), then each recorded process in the history's order,
/// each in [`Kind`] order. At most [`MAX_SUMMARIES`].
pub fn summaries(history: &History) -> Vec<Summary> {
    let mut found = Vec::new();
    for (kind, series) in Kind::HOST.into_iter().zip(HostSeries::ALL) {
        let Some(kept) = history.host(series) else {
            continue;
        };
        if let Some((finding, observations, began_before_window)) = evaluate(kind, kept) {
            found.push(Summary {
                kind,
                subject: Subject::Host,
                name: HOST_NAME.to_string(),
                finding,
                observations,
                began_before_window,
                ended: None,
            });
        }
    }
    for process in history.observed() {
        for (kind, series) in Kind::PROCESS.into_iter().zip(ProcessSeries::ALL) {
            if let Some((finding, observations, began_before_window)) =
                evaluate(kind, process.series(series))
            {
                found.push(Summary {
                    kind,
                    subject: Subject::Process(process.key().clone()),
                    name: process.subject().to_string(),
                    finding,
                    observations,
                    began_before_window,
                    ended: process.ended(),
                });
            }
        }
    }
    debug_assert!(found.len() <= MAX_SUMMARIES);
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryConfig, Observation, Recording, RecordingId, RunState, Watched};
    use crate::lastseen::Exit;
    use crate::source::{
        BootId, CreationToken, HostId, Observed, PidNamespaceId, ProcessKey, SourceId,
    };
    use std::time::{Duration, UNIX_EPOCH};

    const HOST: [Reading; 2] = [Reading::Sample(10.0), Reading::Sample(1024.0)];

    fn key(pid: u32, creation: u64) -> ProcessKey {
        ProcessKey {
            source: SourceId("fixture".into()),
            host: Observed::Known(HostId("host-a".into())),
            boot: Observed::Known(BootId("boot-a".into())),
            pid_namespace: Observed::Known(PidNamespaceId(1)),
            pid: Observed::Known(pid),
            creation: CreationToken::LinuxBootTicks(creation),
            thread: None,
        }
    }

    fn history() -> History {
        History::new(
            HistoryConfig::new(Duration::from_secs(900)).unwrap(),
            Recording::new(
                RecordingId::new(0x0096_0096),
                UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                Duration::ZERO,
            ),
        )
    }

    fn read(key: &ProcessKey, cpu: Reading, resident: Reading) -> Watched {
        Watched {
            key: key.clone(),
            subject: "PID 300 · worker".into(),
            observation: Observation::Read {
                cpu_over_ms: 1_000,
                cpu,
                resident,
                state: RunState::Gap(GapReason::NotProvided),
            },
        }
    }

    fn record(history: &mut History, second: u64, host: [Reading; 2], watched: &[Watched]) {
        history.record(
            Duration::from_secs(second),
            Duration::from_secs(1),
            host,
            watched,
        );
    }

    fn kinds(history: &History) -> Vec<(Kind, Finding)> {
        summaries(history)
            .iter()
            .map(|s| (s.kind, s.finding))
            .collect()
    }

    #[test]
    fn every_definition_condenses_a_catalogue_entry_and_names_no_zero_for_a_gap() {
        assert_eq!(DEFINITIONS[0].reference, "process.cpu_usage");
        assert_eq!(DEFINITIONS[1].reference, "process.resident_memory");
        assert_eq!(DEFINITIONS[2].reference, "system.cpu_busy");
        assert_eq!(DEFINITIONS[3].reference, "system.memory_used");
        let series: Vec<&str> = Kind::PROCESS
            .iter()
            .chain(&Kind::HOST)
            .map(|kind| kind.series())
            .collect();
        for (definition, series) in DEFINITIONS.iter().zip(series) {
            assert_eq!(definition.metric, series);
        }
        assert!(DEFINITIONS[4].definition.ends_with("Never a zero."));
    }

    #[test]
    fn sustained_high_cpu_needs_five_samples_at_or_above_the_threshold() {
        let worker = key(300, 1);
        let mut h = history();
        let cpu = [85.0, 80.0, 250.0, 99.9, 80.0];
        for (second, value) in cpu.iter().enumerate() {
            record(
                &mut h,
                second as u64,
                HOST,
                &[read(
                    &worker,
                    Reading::Sample(*value),
                    Reading::Sample(4096.0),
                )],
            );
            let expected = if second + 1 < WINDOW_ITEMS {
                vec![(Kind::SustainedHighCpu, Finding::Uncertain)]
            } else {
                vec![(Kind::SustainedHighCpu, Finding::Observed)]
            };
            assert_eq!(kinds(&h), expected, "after {} reads", second + 1);
        }
        let summary = &summaries(&h)[0];
        assert_eq!(summary.subject, Subject::Process(worker.clone()));
        assert_eq!(
            summary.observations,
            (0..5)
                .map(|s| (s * 1000, Reading::Sample(cpu[s as usize])))
                .collect::<Vec<_>>()
        );
        // 79.9% breaks the rule: no summary, not an uncertain one.
        record(
            &mut h,
            5,
            HOST,
            &[read(
                &worker,
                Reading::Sample(79.9),
                Reading::Sample(4096.0),
            )],
        );
        assert!(kinds(&h).is_empty());
    }

    #[test]
    fn a_gap_in_the_window_makes_a_summary_uncertain_and_is_never_high_or_low() {
        let worker = key(300, 1);
        let mut h = history();
        for second in 0..5 {
            record(
                &mut h,
                second,
                HOST,
                &[read(
                    &worker,
                    Reading::Sample(90.0),
                    Reading::Sample(4096.0 * (second + 1) as f64),
                )],
            );
        }
        assert_eq!(
            kinds(&h),
            [
                (Kind::SustainedHighCpu, Finding::Observed),
                (Kind::IncreasingResident, Finding::Observed)
            ]
        );
        // A pause is a gap at the pause: both become uncertain.
        h.pause(Duration::from_millis(5000));
        let now = summaries(&h);
        assert!(
            now.iter().all(|s| s.finding == Finding::Uncertain),
            "{now:?}"
        );
        assert!(now.iter().all(|s| s.gaps() == [GapReason::Paused]));
        assert!(now.iter().all(|s| s.observations.len() == WINDOW_ITEMS));
        // Unread figures are gaps too; the remaining samples still keep the
        // rules, so they stay uncertain rather than vanish or turn normal.
        for second in 6..8 {
            record(
                &mut h,
                second,
                HOST,
                &[read(
                    &worker,
                    Reading::Gap(GapReason::Denied),
                    Reading::Gap(GapReason::Denied),
                )],
            );
        }
        let now = summaries(&h);
        assert_eq!(now.len(), 2, "{now:?}");
        assert!(now.iter().all(|s| s.finding == Finding::Uncertain));
        assert_eq!(now[0].gaps(), [GapReason::Paused, GapReason::Denied]);
        // A failed scan for the host and every process: collector error.
        for second in 8..12 {
            record(
                &mut h,
                second,
                crate::history::FAILED_HOST_READINGS,
                &[Watched {
                    observation: Observation::Missing(GapReason::CollectorError),
                    ..read(&worker, Reading::Sample(0.0), Reading::Sample(0.0))
                }],
            );
        }
        // Three gap items and two samples remain; still uncertain for CPU.
        // The resident rule needs two samples at least: the rising pair is
        // still in the window.
        let now = summaries(&h);
        assert!(
            now.iter().all(|s| s.finding == Finding::Uncertain),
            "{now:?}"
        );
        // Once the window holds only gaps there is nothing to say.
        for second in 12..20 {
            record(
                &mut h,
                second,
                HOST,
                &[read(
                    &worker,
                    Reading::Gap(GapReason::Unavailable),
                    Reading::Gap(GapReason::Denied),
                )],
            );
            if second % 2 == 0 {
                h.pause(Duration::from_millis(second * 1000 + 500));
            }
        }
        assert!(summaries(&h).is_empty(), "{:?}", summaries(&h));
    }

    #[test]
    fn increasing_resident_needs_no_decrease_and_a_rise_over_the_window() {
        let worker = key(300, 1);
        let mut h = history();
        let resident = [100.0, 100.0, 200.0, 200.0, 300.0];
        for (second, value) in resident.iter().enumerate() {
            record(
                &mut h,
                second as u64,
                HOST,
                &[read(&worker, Reading::Sample(1.0), Reading::Sample(*value))],
            );
        }
        assert_eq!(kinds(&h), [(Kind::IncreasingResident, Finding::Observed)]);
        // Flat over the whole window: no rise, no summary.
        let mut flat = history();
        for second in 0..5 {
            record(
                &mut flat,
                second,
                HOST,
                &[read(&worker, Reading::Sample(1.0), Reading::Sample(300.0))],
            );
        }
        assert!(kinds(&flat).is_empty());
        // One decrease anywhere in the window: no summary.
        record(
            &mut h,
            5,
            HOST,
            &[read(&worker, Reading::Sample(1.0), Reading::Sample(299.0))],
        );
        assert!(kinds(&h).is_empty());
        // One sample is not enough to say anything rose.
        let mut one = history();
        record(
            &mut one,
            0,
            HOST,
            &[read(&worker, Reading::Sample(1.0), Reading::Sample(300.0))],
        );
        assert!(kinds(&one).is_empty());
        record(
            &mut one,
            1,
            HOST,
            &[read(&worker, Reading::Sample(1.0), Reading::Sample(301.0))],
        );
        assert_eq!(
            kinds(&one),
            [(Kind::IncreasingResident, Finding::Uncertain)]
        );
    }

    #[test]
    fn a_summary_belongs_to_one_instance_and_its_history_alone() {
        let old = key(300, 1);
        let new = key(300, 2);
        let mut h = history();
        for second in 0..5 {
            record(
                &mut h,
                second,
                HOST,
                &[read(&old, Reading::Sample(95.0), Reading::Sample(1.0))],
            );
        }
        // A scan establishes the old instance's exit; the newcomer under the
        // same PID is a separate history with its own single read.
        record(
            &mut h,
            5,
            HOST,
            &[
                Watched {
                    observation: Observation::Left(Departure::Exited(Exit::Replaced)),
                    ..read(&old, Reading::Sample(0.0), Reading::Sample(0.0))
                },
                read(&new, Reading::Sample(95.0), Reading::Sample(1.0)),
            ],
        );
        let now = summaries(&h);
        assert_eq!(now.len(), 2, "{now:?}");
        assert_eq!(now[0].subject, Subject::Process(old.clone()));
        assert_eq!(now[0].finding, Finding::Observed);
        assert_eq!(now[0].ended.map(|(at, _)| at), Some(5000));
        assert_eq!(now[1].subject, Subject::Process(new.clone()));
        assert_eq!(now[1].finding, Finding::Uncertain);
        assert_eq!(now[1].observations, [(5000, Reading::Sample(95.0))]);
        // Unwatched: the history is dropped and its summaries with it.
        record(
            &mut h,
            6,
            HOST,
            &[read(&new, Reading::Sample(95.0), Reading::Sample(1.0))],
        );
        assert!(summaries(&h)
            .iter()
            .all(|s| s.subject == Subject::Process(new.clone())));
    }

    #[test]
    fn the_host_summary_has_the_same_rules_and_none_without_it() {
        let mut h = history();
        for second in 0..5 {
            record(
                &mut h,
                second,
                [
                    Reading::Sample(80.0),
                    Reading::Sample(1024.0 * (second + 1) as f64),
                ],
                &[],
            );
        }
        assert_eq!(
            kinds(&h),
            [
                (Kind::SustainedHighHostCpu, Finding::Observed),
                (Kind::IncreasingHostMemory, Finding::Observed)
            ]
        );
        assert!(summaries(&h).iter().all(|s| s.name == HOST_NAME));
        let mut without = history().without_host_summary();
        for second in 0..5 {
            record(
                &mut without,
                second,
                [Reading::Sample(99.0), Reading::Sample(1.0)],
                &[],
            );
        }
        assert!(summaries(&without).is_empty());
    }

    #[test]
    fn the_window_reads_only_the_newest_items_and_stays_bounded() {
        let workers: Vec<ProcessKey> = (0..6).map(|pid| key(400 + pid, 1)).collect();
        let mut h = history();
        for second in 0..200 {
            let watched: Vec<Watched> = workers
                .iter()
                .map(|w| {
                    read(
                        w,
                        Reading::Sample(100.0),
                        Reading::Sample((second + 1) as f64),
                    )
                })
                .collect();
            record(
                &mut h,
                second,
                [Reading::Sample(90.0), Reading::Sample((second + 1) as f64)],
                &watched,
            );
        }
        let now = summaries(&h);
        assert_eq!(now.len(), MAX_SUMMARIES);
        let observations: usize = now.iter().map(|s| s.observations.len()).sum();
        assert_eq!(observations, MAX_OBSERVATIONS);
        for summary in &now {
            assert_eq!(
                summary.observations.first().map(|(at, _)| *at),
                Some(195_000),
                "the newest five of 200"
            );
        }
    }
}
