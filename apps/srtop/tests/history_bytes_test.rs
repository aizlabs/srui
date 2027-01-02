//! PX-090: the history's byte accounting is the real allocation, not an
//! estimate. A counting global allocator measures every byte the store
//! holds, and [`History::bytes`] must equal it exactly — after creation, at
//! and past the sample bound, after a history is dropped, and after an
//! admission the byte budget refused — and dropping the store returns every
//! byte. This binary holds this one test, so no other test allocates while
//! it measures.

use srui_process_explorer::history::{
    History, HistoryConfig, Observation, Recording, RecordingId, Refusal, RunState, Watched,
    MAX_HISTORY_BYTES, MAX_HISTORY_SAMPLES,
};
use srui_process_explorer::inspector::ProcessState;
use srui_process_explorer::source::{
    BootId, CreationToken, HostId, Observed, PidNamespaceId, ProcessKey, SourceId, ThreadIdentity,
};
use srui_sdk::metrics::Reading;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, UNIX_EPOCH};

/// Bytes currently allocated through the global allocator.
static LIVE: AtomicIsize = AtomicIsize::new(0);

struct Counting;

// SAFETY: every call is forwarded unchanged to the system allocator; the
// counter is only arithmetic on the sizes the caller's layout states.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc(layout);
        if !pointer.is_null() {
            LIVE.fetch_add(layout.size() as isize, Ordering::SeqCst);
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let pointer = System.alloc_zeroed(layout);
        if !pointer.is_null() {
            LIVE.fetch_add(layout.size() as isize, Ordering::SeqCst);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        System.dealloc(pointer, layout);
        LIVE.fetch_sub(layout.size() as isize, Ordering::SeqCst);
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let moved = System.realloc(pointer, layout, new_size);
        if !moved.is_null() {
            LIVE.fetch_add(new_size as isize - layout.size() as isize, Ordering::SeqCst);
        }
        moved
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn live() -> isize {
    LIVE.load(Ordering::SeqCst)
}

fn key(pid: u32, source: &str, token: CreationToken, thread: Option<ThreadIdentity>) -> ProcessKey {
    ProcessKey {
        source: SourceId(source.into()),
        host: Observed::Known(HostId("a-host-name.example.org".into())),
        boot: Observed::Known(BootId("0d8e3f1c-6a0c-4f8e-9a51-1f3a0b2c4d5e".into())),
        pid_namespace: Observed::Known(PidNamespaceId(4026531836)),
        pid: Observed::Known(pid),
        creation: token,
        thread,
    }
}

fn read(key: &ProcessKey, subject: &str, value: f64) -> Watched {
    Watched {
        key: key.clone(),
        subject: subject.into(),
        observation: Observation::Read {
            cpu_over_ms: 1_000,
            cpu: Reading::Sample(value),
            resident: Reading::Sample(value * 4096.0),
            state: RunState::Read(ProcessState::from_code(b'S').unwrap()),
        },
    }
}

#[test]
fn the_history_counts_exactly_the_bytes_it_allocates() {
    // Every input is built before the baseline, so only what the store
    // allocates is measured.
    let keys = [
        key(300, "procfs:/proc", CreationToken::LinuxBootTicks(77), None),
        key(
            301,
            "fixture",
            CreationToken::Opaque("an-opaque-token".into()),
            None,
        ),
        key(
            302,
            "procfs:/proc",
            CreationToken::LinuxBootTicks(78),
            Some(ThreadIdentity {
                tid: 303,
                creation: CreationToken::Opaque("thread-token".into()),
            }),
        ),
        key(304, "procfs:/proc", CreationToken::LinuxBootTicks(79), None),
        key(305, "procfs:/proc", CreationToken::LinuxBootTicks(80), None),
    ];
    let subjects = [
        "PID 300 · worker".to_string(),
        "PID 301 · a name with ünicode — dashes".to_string(),
        "TID 303 of PID 302 · thread".to_string(),
        // Longer than the subject bound: the store keeps a cut copy.
        "x".repeat(400),
        "PID 305 · fifth".to_string(),
    ];
    let watched: Vec<Watched> = keys
        .iter()
        .zip(&subjects)
        .map(|(key, subject)| read(key, subject, 1.0))
        .collect();
    let room_for_three = {
        // A key that fits nowhere once three histories exist.
        let huge = key(
            400,
            &"s".repeat(MAX_HISTORY_BYTES),
            CreationToken::LinuxBootTicks(1),
            None,
        );
        let mut three = watched[..3].to_vec();
        three.push(read(&huge, "PID 400 · huge", 1.0));
        (three, huge)
    };
    let host = [Reading::Sample(12.5), Reading::Sample(1e9)];
    let recording = Recording::new(
        RecordingId::new(1),
        UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        Duration::ZERO,
    );
    let at = |ms: u64| Duration::from_millis(ms);

    let baseline = live();
    let mut history = Box::new(History::new(HistoryConfig::default(), recording));
    let measured = |history: &History| (live() - baseline) as usize == history.bytes();
    assert!(
        measured(&history),
        "empty: {} vs {}",
        live() - baseline,
        history.bytes()
    );

    // Four histories, every sample bound reached and passed.
    for index in 0..1000u64 {
        history.record(
            at(index * 50),
            Duration::from_millis(50),
            host,
            &watched[..4],
        );
    }
    assert_eq!(history.processes().len(), 4);
    assert!(
        history
            .processes()
            .iter()
            .all(|entry| entry.evicted() == 100),
        "past the sample bound"
    );
    assert!(
        measured(&history),
        "four at the bound: {} vs {}",
        live() - baseline,
        history.bytes()
    );
    assert!(history.bytes() <= MAX_HISTORY_BYTES);
    // A fifth is refused by the process limit and allocates nothing.
    history.record(at(60_000), Duration::from_millis(50), host, &watched);
    assert!(measured(&history), "after the process limit");
    // Unwatched histories are freed whole.
    history.record(at(60_050), Duration::from_millis(50), host, &watched[..2]);
    assert_eq!(history.processes().len(), 2);
    assert!(measured(&history), "after dropping two");
    // The byte budget refuses a history whose key does not fit, and keeps
    // none of what it tried.
    let (three, huge) = &room_for_three;
    history.record(at(60_100), Duration::from_millis(50), host, three);
    assert_eq!(history.refusal(huge), Some(Refusal::ByteBudget));
    assert_eq!(history.processes().len(), 3);
    assert!(
        measured(&history),
        "after the byte budget: {} vs {}",
        live() - baseline,
        history.bytes()
    );
    // Age eviction frees no allocation: series stay at their bound.
    history.expire(at(60_100 + 900_001));
    assert!(history.processes().iter().all(|entry| entry
        .series(srui_process_explorer::history::ProcessSeries::CpuShare)
        .capacity()
        == MAX_HISTORY_SAMPLES));
    assert!(measured(&history), "after age eviction");
    let (counted, allocated) = (history.bytes(), live() - baseline);
    drop(history);
    assert_eq!(live(), baseline, "every byte returned");
    // Printed last: a captured print allocates its buffer.
    println!("PX-090 byte accounting: {counted} bytes counted, {allocated} allocated");
}
