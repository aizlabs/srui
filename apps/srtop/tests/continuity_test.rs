//! PX-022 acceptance at the wire: what a reconnecting client of a real
//! `srtop` instance is told, and what its replica then holds (D1 §§17–18.2;
//! D2 T22–T24).
//!
//! srtop adds no continuity logic of its own. It hosts the runtime's session,
//! whose journal (`--journal-capacity`, §18.1) and incarnation token decide
//! every outcome; these tests only check that the explorer's state follows
//! those decisions:
//!
//! * Within retention the same incarnation answers `RESUME_OK` and replays
//!   exactly the commits the client missed, in order: the selected process,
//!   its tag and every row keep their item identities, and nothing is
//!   re-sent as a snapshot.
//! * Outside retention the same incarnation answers
//!   `RESYNC_REQUIRED{SAME_SESSION}` with this client's event frontier, and
//!   the snapshot carries the same identities, the same inspector target and
//!   the same tags: per-client and server-side explorer state belongs to the
//!   incarnation, not to the connection.
//! * After a real restart the new instance answers
//!   `RESYNC_REQUIRED{REPLACED}` under a new token with frontier 0, and its
//!   snapshot inherits no selection, tag or last-seen record of the old one.
//! * The window is exact: with `--journal-capacity N`, and with the runtime
//!   default when the flag is absent, exactly N missed commits replay and
//!   N + 1 resynchronize the same session.
//! * A retention window that cannot retain anything is refused at start.
//! * The opt-in process history (PX-090) is the instance's too: it keeps
//!   recording while no client is attached (§§17, 20.5 `continue`), a
//!   resumed client sees the same recording and the same history, a
//!   restarted instance is visibly a new recording, and no secret reaches
//!   its line or the instance's output.
//!
//! The client here is a minimal replica over the instance's private socket;
//! the generic client's handling of the same decisions over SSH, with its
//! window chrome, is `ProcessExplorerShellTests` (PX-022).

use srui_process_explorer::summary::FRESHNESS_TEXT;
use srui_process_explorer::tags::TAGGED_CELL;
use srui_process_explorer::{
    shell_node_ids, INSPECTOR_COMMAND, INSPECTOR_HISTORY, INSPECTOR_STATUS, MODEL, TABLE,
    TAGS_STATUS, TAG_TOGGLE,
};
use srui_protocol::{
    decode_framed, encode_framed, srui_message::Msg, ClientHello, ClientResume, EventAckStatus,
    SessionContinuity, SruiMessage,
};
use srui_sdk::{ItemId, NodeId, PropertyRef, Value, COLUMNS, TEXT};
use srui_semantic_tree::{Event as DomainEvent, ResyncSnapshot, SemanticStore};
use srui_sessiond::{SessionConfig, CORE_VERSION};
use std::{
    fs,
    io::{Read, Write},
    net::Shutdown,
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const CLIENT: &[u8] = b"px022-continuity-client";
const PROFILE: &str = "org.srui.standard-widgets/1";
/// The scripted fixture (`--fake-sequence`) publishes on most ticks, so a
/// detached client misses commits at this interval within a few ticks.
const INTERVAL_MS: &str = "50";
/// The script's one process present on every step.
const STEADY_PID: u64 = 4101;

struct SocketDirectory(PathBuf);

impl SocketDirectory {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
        // Short: AF_UNIX paths are bounded and macOS TMPDIR is deep.
        let path = PathBuf::from(format!(
            "/tmp/srtop-px022-{}-{nonce}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    fn socket(&self) -> PathBuf {
        self.0.join("s.sock")
    }
}

impl Drop for SocketDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// One owned `srtop` process; killed and reaped on drop.
struct Server(Child);

impl Server {
    fn start(socket: &Path, options: &[&str]) -> Self {
        Self::start_with_output(socket, options, Stdio::null(), Stdio::null())
    }

    /// [`Self::start`], with both of the instance's output streams written
    /// to `log` (PX-090).
    fn start_logged(socket: &Path, options: &[&str], log: &Path) -> Self {
        let file = fs::File::create(log).unwrap();
        Self::start_with_output(
            socket,
            options,
            Stdio::from(file.try_clone().unwrap()),
            Stdio::from(file),
        )
    }

    fn start_with_output(socket: &Path, options: &[&str], stdout: Stdio, stderr: Stdio) -> Self {
        let mut server = Self(
            Command::new(env!("CARGO_BIN_EXE_srtop"))
                .arg("--socket")
                .arg(socket)
                .args(options)
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(stderr)
                .spawn()
                .unwrap(),
        );
        // Generous: a newly linked binary's first exec is assessed by macOS
        // before `main` runs (see `shutdown.rs`).
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            assert!(
                server.0.try_wait().unwrap().is_none(),
                "srtop exited before it was ready"
            );
            if UnixStream::connect(socket).is_ok() {
                return server;
            }
            assert!(Instant::now() < deadline, "socket did not become ready");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// A normal stop: the instance ends, and with it its incarnation.
    fn stop(mut self) {
        assert!(Command::new("/bin/kill")
            .args(["-TERM", &self.0.id().to_string()])
            .status()
            .unwrap()
            .success());
        let status = self.0.wait().unwrap();
        assert!(status.success(), "srtop exited with {status}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// How a server answered a `CLIENT_RESUME` (§18).
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    ResumeOk { replay_from: u64 },
    Resync { continuity: SessionContinuity },
}

/// A client replica of one srtop session: it applies every commit it is sent
/// exactly as the generic client does, and remembers the continuity
/// checkpoint a warm reconnect resumes from (§18).
struct Client {
    stream: UnixStream,
    instance: &'static [u8],
    buffer: Vec<u8>,
    replica: SemanticStore,
    session_id: String,
    last_acked: u64,
    next_seq: u64,
    /// Commits applied since the last attach, in order: `(base, new)`.
    applied: Vec<(u64, u64)>,
    /// Every state of the inspector's history line this replica held, in
    /// order (PX-090).
    history_lines: Vec<String>,
}

impl Client {
    fn connect(socket: &Path) -> UnixStream {
        let stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
    }

    /// A fresh client: `CLIENT_HELLO`, then the welcome and its snapshot.
    fn hello(socket: &Path) -> Self {
        Self::hello_as(socket, CLIENT)
    }

    fn hello_as(socket: &Path, instance: &'static [u8]) -> Self {
        let mut client = Self {
            stream: Self::connect(socket),
            instance,
            buffer: Vec::new(),
            replica: SemanticStore::new(),
            session_id: String::new(),
            last_acked: 0,
            next_seq: 1,
            applied: Vec::new(),
            history_lines: Vec::new(),
        };
        client.send(&SruiMessage {
            msg: Some(Msg::ClientHello(ClientHello {
                core_version: CORE_VERSION.to_string(),
                profiles: vec![PROFILE.to_string()],
                client_instance_id: instance.to_vec(),
                ..ClientHello::default()
            })),
        });
        let welcome = loop {
            if let Some(Msg::ServerWelcome(welcome)) = client.next().msg {
                break welcome;
            }
        };
        assert!(
            welcome.snapshot_parts <= 1,
            "a client that offers no limit gets one envelope"
        );
        client.session_id = welcome.session_id;
        client.take_snapshot(welcome.initial_revision);
        client
    }

    /// The warm reconnect of this client: a new transport, then
    /// `CLIENT_RESUME` from the replica's revision and the acknowledged
    /// frontier. Returns the decision; a resync's snapshot is applied, and a
    /// `REPLACED` one replaces the replica of the old incarnation whole.
    fn resume(&mut self, socket: &Path) -> Decision {
        self.stream = Self::connect(socket);
        self.buffer.clear();
        self.applied.clear();
        self.send(&SruiMessage {
            msg: Some(Msg::ClientResume(ClientResume {
                session_id: self.session_id.clone(),
                client_instance_id: self.instance.to_vec(),
                last_applied_revision: self.revision(),
                last_acked_event_seq: self.last_acked,
                core_version: CORE_VERSION.to_string(),
                profiles: vec![PROFILE.to_string()],
                ..ClientResume::default()
            })),
        });
        loop {
            match self.next().msg {
                Some(Msg::ServerResumeOk(ok)) => {
                    assert_eq!(
                        ok.session_id, self.session_id,
                        "RESUME_OK names the requested incarnation"
                    );
                    assert_eq!(ok.last_processed_event_seq, self.last_acked);
                    return Decision::ResumeOk {
                        replay_from: ok.replay_from_revision,
                    };
                }
                Some(Msg::ServerResyncRequired(resync)) => {
                    let continuity =
                        SessionContinuity::try_from(resync.continuity).expect("a known continuity");
                    match continuity {
                        SessionContinuity::SameSession => {
                            assert_eq!(resync.session_id, self.session_id);
                            assert_eq!(resync.last_processed_event_seq, self.last_acked);
                        }
                        SessionContinuity::Replaced => {
                            assert_ne!(
                                resync.session_id, self.session_id,
                                "a replacement is a new incarnation"
                            );
                            assert_eq!(resync.last_processed_event_seq, 0);
                            // The old incarnation's replica and frontier are
                            // abandoned, never merged (§18).
                            self.replica = SemanticStore::new();
                            self.last_acked = 0;
                            self.next_seq = 1;
                            self.session_id = resync.session_id.clone();
                        }
                        SessionContinuity::Unspecified => {
                            panic!("an unspecified continuity is never sent")
                        }
                    }
                    assert!(resync.snapshot_parts <= 1);
                    self.take_snapshot(resync.snapshot_revision);
                    return Decision::Resync { continuity };
                }
                _ => {}
            }
        }
    }

    /// Reads the one snapshot envelope at `revision` and replaces the
    /// replica from it (§18, "Snapshot delivery form").
    fn take_snapshot(&mut self, revision: u64) {
        let wire = loop {
            if let Some(Msg::Transaction(transaction)) = self.next_raw().msg {
                break transaction;
            }
        };
        assert_eq!(wire.base_revision, 0, "a snapshot has base revision 0");
        assert_eq!(wire.new_revision, revision);
        let snapshot = ResyncSnapshot::try_from(wire).expect("a valid snapshot");
        self.replica
            .replace_from_snapshot(&snapshot)
            .expect("the snapshot applies");
        self.note_history();
    }

    /// Keeps the history line the replica now holds, if it changed.
    fn note_history(&mut self) {
        if let Some(Value::String(line)) = self
            .replica
            .get_node(INSPECTOR_HISTORY)
            .and_then(|node| node.get_property(TEXT))
        {
            if self.history_lines.last() != Some(line) {
                self.history_lines.push(line.clone());
            }
        }
    }

    fn revision(&self) -> u64 {
        self.replica.revision().get()
    }

    /// Loses the transport, as a dropped network does: the session is not
    /// told anything and lives on (§17).
    fn lose_transport(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    fn send(&mut self, message: &SruiMessage) {
        self.stream
            .write_all(&encode_framed(message).unwrap())
            .unwrap();
    }

    /// The next message, with every commit applied to the replica as it
    /// arrives (§12.1). A commit that does not apply fails the test.
    fn next(&mut self) -> SruiMessage {
        let message = self.next_raw();
        if let Some(Msg::Transaction(transaction)) = &message.msg {
            let base = transaction.base_revision;
            let new = transaction.new_revision;
            assert_ne!(base, 0, "no snapshot outside a continuity decision");
            self.replica
                .apply_delivered_transaction(transaction.clone())
                .unwrap_or_else(|error| panic!("commit {base} -> {new} did not apply: {error}"));
            self.applied.push((base, new));
            self.note_history();
        }
        message
    }

    fn next_raw(&mut self) -> SruiMessage {
        loop {
            let mut value = 0_usize;
            let mut prefix = None;
            for (index, byte) in self.buffer.iter().take(10).enumerate() {
                value |= usize::from(byte & 0x7f) << (7 * index);
                if byte & 0x80 == 0 {
                    prefix = Some(index + 1);
                    break;
                }
            }
            if let Some(prefix) = prefix {
                if self.buffer.len() >= prefix + value {
                    let frame: Vec<u8> = self.buffer.drain(..prefix + value).collect();
                    return decode_framed(&frame).unwrap();
                }
            }
            let mut chunk = [0_u8; 64 * 1024];
            let read = self.stream.read(&mut chunk).expect("the server answers");
            assert!(read > 0, "the server closed the connection");
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }

    /// Reads and applies messages until `done` holds for the replica.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.next();
        }
    }

    /// Sends one event and waits for its terminal acknowledgement; a
    /// processed event advances the acknowledged frontier. Returns the
    /// revision the event's effects reached (`revision_after_effect`); the
    /// commits up to it may still be on their way.
    fn settle(&mut self, event: DomainEvent) -> u64 {
        self.next_seq += 1;
        self.send(&SruiMessage {
            msg: Some(Msg::Event(
                event
                    .with_client_instance_id(self.instance.to_vec())
                    .to_wire(),
            )),
        });
        loop {
            if let Some(Msg::ServerEventAck(ack)) = self.next().msg {
                assert_eq!(
                    ack.status,
                    EventAckStatus::Processed as i32,
                    "not processed: {ack:?}"
                );
                self.last_acked = ack.last_processed_event_seq;
                return ack.revision_after_effect;
            }
        }
    }

    fn select(&mut self, item: ItemId) -> u64 {
        let seq = self.next_seq;
        let observed = self.revision();
        self.settle(DomainEvent::selection_changed(
            seq,
            format!("px022-select-{seq}"),
            observed,
            TABLE,
            item,
        ))
    }

    fn click(&mut self, node: NodeId) -> u64 {
        let seq = self.next_seq;
        let observed = self.revision();
        self.settle(DomainEvent::activate(
            seq,
            format!("px022-click-{seq}"),
            observed,
            node,
        ))
    }

    fn text(&self, node: NodeId) -> String {
        match self
            .replica
            .get_node(node)
            .and_then(|node| node.get_property(TEXT))
        {
            Some(Value::String(text)) => text.clone(),
            other => panic!("no text on {node:?}: {other:?}"),
        }
    }

    fn property(&self, node: NodeId, property: PropertyRef) -> Option<Value> {
        self.replica
            .get_node(node)
            .and_then(|node| node.get_property(property))
            .cloned()
    }

    /// The table's rows as the replica holds them: item, PID and tag cell.
    fn rows(&self) -> Vec<(ItemId, u64, String)> {
        let Some(Value::List(headings)) = self.property(TABLE, COLUMNS) else {
            panic!("the table has headings")
        };
        let at = |wanted: &str| {
            headings
                .iter()
                .position(|heading| heading == &Value::String(wanted.into()))
                .unwrap_or_else(|| panic!("no {wanted} column"))
        };
        let (pid, tag) = (at("PID"), at("Tag"));
        let model = self.replica.get_model(MODEL).expect("the process model");
        (0..model.item_count)
            .filter_map(|index| model.get_item_by_index(index))
            .map(|item| {
                let Value::List(cells) = &item.value else {
                    panic!("a row is a list of cells")
                };
                let number = match &cells[pid] {
                    Value::String(text) => text.parse().unwrap_or(0),
                    Value::UnsignedInt(number) => *number,
                    _ => 0,
                };
                let tag = match &cells[tag] {
                    Value::String(text) => text.clone(),
                    other => format!("{other:?}"),
                };
                (item.item_id, number, tag)
            })
            .collect()
    }

    /// A model's rows as cell texts, in order (PX-093).
    fn model_rows(&self, model: srui_sdk::ModelId) -> Vec<Vec<String>> {
        let Some(model) = self.replica.get_model(model) else {
            return Vec::new();
        };
        (0..model.item_count)
            .filter_map(|index| model.get_item_by_index(index))
            .map(|item| match &item.value {
                Value::List(cells) => cells
                    .iter()
                    .map(|cell| match cell {
                        Value::String(text) => text.clone(),
                        other => format!("{other:?}"),
                    })
                    .collect(),
                other => panic!("a row is a list: {other:?}"),
            })
            .collect()
    }

    fn item_of(&self, pid: u64) -> Option<ItemId> {
        self.rows()
            .into_iter()
            .find(|row| row.1 == pid)
            .map(|row| row.0)
    }

    fn tag_of(&self, pid: u64) -> Option<String> {
        self.rows()
            .into_iter()
            .find(|row| row.1 == pid)
            .map(|row| row.2)
    }
}

/// What the explorer shows about the steady process once it is selected and
/// tagged: its item, the inspector line and the tags status.
fn select_and_tag_steady_process(client: &mut Client) -> (ItemId, String) {
    let target = format!("Selected process: PID {STEADY_PID} · worker");
    client.until("the steady process", |client| {
        client.item_of(STEADY_PID).is_some()
    });
    let item = client.item_of(STEADY_PID).unwrap();
    client.select(item);
    client.until("the inspector on the steady process", |client| {
        client.text(INSPECTOR_STATUS).starts_with(&target)
    });
    client.click(TAG_TOGGLE);
    client.until("the steady process tagged", |client| {
        client.tag_of(STEADY_PID).as_deref() == Some(TAGGED_CELL)
            && client.text(TAGS_STATUS).starts_with("Tags: 1 tagged")
    });
    (item, target)
}

/// Lets a detached session commit at least `commits` more transactions,
/// observed by a second, independent client of the same instance.
fn let_the_session_advance(socket: &Path, from: u64, commits: u64) {
    let mut observer = Client::hello_as(socket, b"px022-observer");
    observer.until("the session to advance", |observer| {
        observer.revision() >= from + commits
    });
}

/// Within retention the same incarnation replays exactly the missed commits,
/// and the explorer's per-client and server-side state is all still there.
#[test]
fn a_reconnect_within_retention_replays_the_missed_commits_and_keeps_every_identity() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let _server = Server::start(
        &socket,
        &["--fake-sequence", "--refresh-interval-ms", INTERVAL_MS],
    );
    let mut client = Client::hello(&socket);
    let (item, inspector) = select_and_tag_steady_process(&mut client);
    let rows = client.rows();
    // Steps 1 and 3 of the script publish only a freshness or status line,
    // so no row may move for them either.
    let freshness = client.text(FRESHNESS_TEXT);
    let detached_at = client.revision();
    // The transport goes; the session lives on and keeps sampling (§17).
    client.lose_transport();
    let_the_session_advance(&socket, detached_at, 3);

    let decision = client.resume(&socket);
    // The runtime names the revision the replay applies to, the client's own
    // (`srui_sessiond` handshake); the first replayed commit is based on it.
    assert_eq!(
        decision,
        Decision::ResumeOk {
            replay_from: detached_at
        }
    );
    client.until("the replay", |client| client.revision() >= detached_at + 3);
    // Exactly the missed commits, contiguous and in order, and no snapshot.
    let mut expected = detached_at;
    for (base, new) in &client.applied {
        assert_eq!(
            *base, expected,
            "replay is contiguous: {:?}",
            client.applied
        );
        expected = *new;
    }
    assert_eq!(client.item_of(STEADY_PID), Some(item), "identity kept");
    for (item, pid, _) in client.rows() {
        if let Some(before) = rows.iter().find(|row| row.1 == pid) {
            assert_eq!(before.0, item, "PID {pid} kept its item identity");
        }
    }
    assert!(
        client.text(INSPECTOR_STATUS).starts_with(&inspector),
        "the inspector stays on the selected process: {}",
        client.text(INSPECTOR_STATUS)
    );
    assert_eq!(client.tag_of(STEADY_PID).as_deref(), Some(TAGGED_CELL));
    assert!(client.text(TAGS_STATUS).starts_with("Tags: 1 tagged"));
    // The replay carried newer samples: the freshness line moved on.
    assert_ne!(client.text(FRESHNESS_TEXT), freshness);
}

/// Outside retention the same incarnation resynchronizes from a snapshot,
/// which carries the same identities and the same explorer state.
#[test]
fn a_reconnect_outside_retention_resynchronizes_the_same_session_with_the_same_identities() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let _server = Server::start(
        &socket,
        &[
            "--fake-sequence",
            "--refresh-interval-ms",
            INTERVAL_MS,
            "--journal-capacity",
            "1",
        ],
    );
    let mut client = Client::hello(&socket);
    let (item, inspector) = select_and_tag_steady_process(&mut client);
    let detached_at = client.revision();
    client.lose_transport();
    // Two commits past a one-entry journal: revision `detached_at + 1` is no
    // longer retained.
    let_the_session_advance(&socket, detached_at, 3);

    let decision = client.resume(&socket);
    assert_eq!(
        decision,
        Decision::Resync {
            continuity: SessionContinuity::SameSession
        }
    );
    assert!(client.revision() >= detached_at + 3);
    assert_eq!(client.item_of(STEADY_PID), Some(item), "identity kept");
    assert!(
        client.text(INSPECTOR_STATUS).starts_with(&inspector),
        "the inspector stays on the selected process: {}",
        client.text(INSPECTOR_STATUS)
    );
    assert_eq!(client.tag_of(STEADY_PID).as_deref(), Some(TAGGED_CELL));
    // The resynchronized client is live again: the next commit applies.
    let resynced_at = client.revision();
    client.until("a commit after the snapshot", |client| {
        client.revision() > resynced_at
    });
}

/// Slower than any test: after its first sample the instance publishes
/// nothing on its own, so the only commits are the ones a test causes.
const QUIET_INTERVAL_MS: &str = "300000";

/// Detaches a client from an instance started with `capacity` (the runtime
/// default when `None`), lets exactly `missed` commits happen, one tag toggle
/// each by a second client, and resumes. A replay must be exactly those
/// commits from the client's own revision; a resync's snapshot must be at
/// exactly the revision they reached. Returns `None` for a replay, else the
/// resync's continuity.
fn continuity_after_exactly(capacity: Option<&str>, missed: u64) -> Option<SessionContinuity> {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let mut options = vec![
        "--fake-sequence",
        "--refresh-interval-ms",
        QUIET_INTERVAL_MS,
    ];
    if let Some(capacity) = capacity {
        options.extend(["--journal-capacity", capacity]);
    }
    let _server = Server::start(&socket, &options);
    let mut client = Client::hello(&socket);
    let mut observer = Client::hello_as(&socket, b"px022-bound-observer");
    observer.until("the steady process", |observer| {
        observer.item_of(STEADY_PID).is_some()
    });
    let item = observer.item_of(STEADY_PID).unwrap();
    // The sampler is quiet, so every commit is an event's effect. A selection
    // commits its inspector line and then, once its details are read off the
    // event path, the line without "loading details".
    observer.select(item);
    let inspected = format!("Selected process: PID {STEADY_PID} · worker");
    observer.until("the selected process's details", |observer| {
        observer.text(INSPECTOR_STATUS) == inspected
    });
    let detached_at = observer.revision();
    client.until("the observer's revision", |client| {
        client.revision() >= detached_at
    });
    assert_eq!(client.revision(), detached_at, "nothing commits on its own");
    client.lose_transport();
    let mut reached = detached_at;
    for _ in 0..missed {
        let after = observer.click(TAG_TOGGLE);
        assert_eq!(after, reached + 1, "one toggle, one commit");
        reached = after;
        observer.until("the toggle's commit", |observer| {
            observer.revision() >= after
        });
    }
    assert_eq!(reached, detached_at + missed);
    assert_eq!(observer.revision(), reached, "nothing commits on its own");

    let continuity = match client.resume(&socket) {
        Decision::ResumeOk { replay_from } => {
            assert_eq!(
                replay_from, detached_at,
                "replay from the client's revision"
            );
            client.until("the replay", |client| client.revision() >= reached);
            let expected: Vec<(u64, u64)> = (detached_at..reached)
                .map(|base| (base, base + 1))
                .collect();
            assert_eq!(
                client.applied, expected,
                "exactly the missed commits, contiguous and in order"
            );
            None
        }
        Decision::Resync { continuity } => {
            assert_eq!(client.revision(), reached, "the snapshot is current");
            Some(continuity)
        }
    };
    assert_eq!(client.item_of(STEADY_PID), Some(item), "identity kept");
    let tagged = client.tag_of(STEADY_PID).as_deref() == Some(TAGGED_CELL);
    assert_eq!(tagged, missed % 2 == 1, "every toggle reached the replica");
    continuity
}

const REPLAYED: Option<SessionContinuity> = None;
const SAME_SESSION: Option<SessionContinuity> = Some(SessionContinuity::SameSession);

/// `--journal-capacity N` retains exactly N commits (§18.1): N missed commits
/// replay, N + 1 resynchronize the same session. Pinned at and past the bound
/// for N = 1 and for N = 3, so a window off by one either way fails.
#[test]
fn a_journal_capacity_replays_exactly_that_many_missed_commits_and_no_more() {
    for (capacity, missed, want) in [
        ("1", 1, REPLAYED),
        ("1", 2, SAME_SESSION),
        ("3", 3, REPLAYED),
        ("3", 4, SAME_SESSION),
    ] {
        assert_eq!(
            continuity_after_exactly(Some(capacity), missed),
            want,
            "--journal-capacity {capacity} after exactly {missed} missed commits"
        );
    }
}

/// Without `--journal-capacity` srtop keeps the runtime's default window
/// (`SessionConfig::default()`), exactly: that many missed commits replay,
/// one more resynchronizes the same session.
#[test]
fn the_default_journal_capacity_is_the_runtime_default_exactly() {
    let default = u64::try_from(SessionConfig::default().journal_capacity).unwrap();
    for (missed, want) in [(default, REPLAYED), (default + 1, SAME_SESSION)] {
        assert_eq!(
            continuity_after_exactly(None, missed),
            want,
            "default journal after exactly {missed} missed commits"
        );
    }
}

/// After a real restart the requested incarnation is gone: the new instance
/// replaces it, and nothing of the old one's selection, tags or last-seen
/// records survives.
#[test]
fn a_reconnect_after_a_restart_is_replaced_and_inherits_no_selection_or_tag() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let options = ["--fake-sequence", "--refresh-interval-ms", INTERVAL_MS];
    let server = Server::start(&socket, &options);
    let mut client = Client::hello(&socket);
    let old_session = client.session_id.clone();
    select_and_tag_steady_process(&mut client);
    server.stop();
    assert!(!socket.exists(), "the stopped instance released its socket");
    let _restarted = Server::start(&socket, &options);

    let decision = client.resume(&socket);
    assert_eq!(
        decision,
        Decision::Resync {
            continuity: SessionContinuity::Replaced
        }
    );
    assert_ne!(client.session_id, old_session);
    assert_eq!(
        client.text(INSPECTOR_STATUS),
        srui_process_explorer::inspector::NO_SELECTION_STATUS
    );
    assert!(
        client.text(TAGS_STATUS).starts_with("Tags: none"),
        "no live or historical tag: {}",
        client.text(TAGS_STATUS)
    );
    assert!(client
        .rows()
        .iter()
        .all(|(_, _, tag)| tag.as_str() != TAGGED_CELL));
}

/// The recording part of a history line: everything before the target.
fn recording_of(line: &str) -> String {
    let (recording, _) = line
        .split_once(" · ")
        .unwrap_or_else(|| panic!("a history line names its recording: {line}"));
    assert!(
        recording.starts_with("Process history: recording "),
        "the history is on: {line}"
    );
    recording.to_string()
}

/// PX-090: the process history belongs to the instance. It keeps recording
/// while the only client is detached (srtop's detach policy is `continue`,
/// §20.5: the refresh loop never stops for a lost transport, §17), so the
/// resumed client finds the same recording and the same history of the
/// selected process, not one restarted at the reattach. A restarted instance
/// restores nothing (§17): its recording is a new one and no selection or
/// history of the old one carries over.
#[test]
fn the_process_history_keeps_recording_while_detached_and_a_restart_is_a_new_recording() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let options = [
        "--fake-sequence",
        "--refresh-interval-ms",
        INTERVAL_MS,
        "--process-history",
        "60",
    ];
    let server = Server::start(&socket, &options);
    let mut client = Client::hello(&socket);
    let first = client.text(INSPECTOR_HISTORY);
    let recording = recording_of(&first);
    assert!(
        recording.ends_with("kept up to 1 min; nothing is kept across restarts"),
        "{first}"
    );
    select_and_tag_steady_process(&mut client);
    let target = format!("PID {STEADY_PID} · worker: recorded since ");
    client.until("the steady process recorded", |client| {
        client.text(INSPECTOR_HISTORY).contains(&target)
    });
    let line = client.text(INSPECTOR_HISTORY);
    let since = &line[line.find(&target).unwrap()..];
    let since = since.split(';').next().unwrap().to_string();

    let detached_at = client.revision();
    client.lose_transport();
    let_the_session_advance(&socket, detached_at, 3);
    assert_eq!(
        client.resume(&socket),
        Decision::ResumeOk {
            replay_from: detached_at
        }
    );
    client.until("the replay", |client| client.revision() >= detached_at + 3);
    let resumed = client.text(INSPECTOR_HISTORY);
    assert_eq!(recording_of(&resumed), recording, "the same recording");
    assert!(
        resumed.contains(&since),
        "the same history, not one restarted at the reattach: {resumed} (was {since})"
    );
    assert!(
        client
            .history_lines
            .iter()
            .all(|line| line.starts_with(&recording)),
        "{:?}",
        client.history_lines
    );

    server.stop();
    let _restarted = Server::start(&socket, &options);
    assert_eq!(
        client.resume(&socket),
        Decision::Resync {
            continuity: SessionContinuity::Replaced
        }
    );
    let replaced = client.text(INSPECTOR_HISTORY);
    assert_ne!(
        recording_of(&replaced),
        recording,
        "a new daemon is a new recording"
    );
    assert!(
        replaced.ends_with("select a process to see what was recorded for it"),
        "no selection and no history carried over: {replaced}"
    );
}

/// PX-090: no argument of a watched process reaches the history line, any
/// other node, any row, or the instance's own output. The fake fixture's
/// PID 4101 carries the secret in its arguments, which the command-line view
/// shows where it belongs (the positive control).
#[test]
fn no_secret_reaches_the_history_line_any_other_node_or_the_instance_output() {
    const SECRET: &str = "hunter2-SECRET";
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let log = directory.0.join("srtop.log");
    let server = Server::start_logged(
        &socket,
        &[
            "--fake-source",
            "--refresh-interval-ms",
            INTERVAL_MS,
            "--process-history",
            "60",
        ],
        &log,
    );
    let mut client = Client::hello(&socket);
    client.until("worker 4101", |client| client.item_of(4101).is_some());
    let item = client.item_of(4101).unwrap();
    client.select(item);
    client.until("its arguments", |client| {
        client.text(INSPECTOR_COMMAND).contains(SECRET)
    });
    client.until("its history", |client| {
        client
            .text(INSPECTOR_HISTORY)
            .contains("PID 4101 · worker: recorded since ")
    });
    assert!(
        client.history_lines.len() >= 3,
        "{:?}",
        client.history_lines
    );
    for line in &client.history_lines {
        assert!(!line.contains(SECRET), "a history line held the secret");
    }
    for id in shell_node_ids().filter(|id| *id != INSPECTOR_COMMAND) {
        let node = client.replica.get_node(id).expect("a shell node");
        assert!(
            !format!("{:?}", node.properties).contains(SECRET),
            "node {id:?} held the secret"
        );
    }
    let model = client.replica.get_model(MODEL).expect("the process model");
    assert!(
        !format!("{:?}", model.items).contains(SECRET),
        "a row held the secret"
    );
    server.stop();
    let output = fs::read_to_string(&log).unwrap();
    assert!(
        !output.contains(SECRET),
        "the instance's output held the secret"
    );
}

/// The same three decisions over a live Linux process table (`--live-source`,
/// reading `/proc`): the instance's own process keeps its item identity and
/// the inspector stays on it through a replay and through a same-session
/// snapshot, and a restarted instance, a new process itself, inherits no
/// selection of the old one.
#[cfg(target_os = "linux")]
#[test]
fn live_procfs_identities_follow_every_continuity_decision() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    // The default window replays; a one-commit window resynchronizes.
    for capacity in [None, Some("1")] {
        let mut options = vec![
            "--live-source",
            "--no-settings",
            "--refresh-interval-ms",
            "100",
        ];
        if let Some(capacity) = capacity {
            options.extend(["--journal-capacity", capacity]);
        }
        let server = Server::start(&socket, &options);
        let own = u64::from(server.0.id());
        let mut client = Client::hello(&socket);
        client.until("srtop's own row", |client| client.item_of(own).is_some());
        let item = client.item_of(own).unwrap();
        client.select(item);
        let target = format!("Selected process: PID {own} · srtop");
        client.until("the inspector on srtop", |client| {
            client.text(INSPECTOR_STATUS).starts_with(&target)
        });
        let detached_at = client.revision();
        client.lose_transport();
        let_the_session_advance(&socket, detached_at, 3);
        let expected = match capacity {
            None => Decision::ResumeOk {
                replay_from: detached_at,
            },
            Some(_) => Decision::Resync {
                continuity: SessionContinuity::SameSession,
            },
        };
        let decision = client.resume(&socket);
        assert_eq!(decision, expected);
        client.until("a newer sample", |client| client.revision() > detached_at);
        println!(
            "PX-022 live Linux evidence: journal={capacity:?} srtop pid={own} item={item:?} \
             detached at revision {detached_at} -> {decision:?} at revision {}; inspector={:?}",
            client.revision(),
            client.text(INSPECTOR_STATUS)
        );
        assert_eq!(
            client.item_of(own),
            Some(item),
            "srtop's row kept its identity"
        );
        assert!(
            client.text(INSPECTOR_STATUS).starts_with(&target),
            "{}",
            client.text(INSPECTOR_STATUS)
        );

        // The instance stops; a new one, a new process, takes the socket.
        server.stop();
        let restarted = Server::start(&socket, &options);
        assert_eq!(
            client.resume(&socket),
            Decision::Resync {
                continuity: SessionContinuity::Replaced
            }
        );
        assert_eq!(
            client.text(INSPECTOR_STATUS),
            srui_process_explorer::inspector::NO_SELECTION_STATUS
        );
        let replacement = u64::from(restarted.0.id());
        client.until("the new instance's own row", |client| {
            client.item_of(replacement).is_some()
        });
        assert_eq!(
            client.item_of(own),
            None,
            "the stopped instance is not listed"
        );
        println!(
            "PX-022 live Linux evidence: restarted as pid={replacement} -> REPLACED, session {}; inspector={:?}",
            client.session_id,
            client.text(INSPECTOR_STATUS)
        );
        restarted.stop();
    }
}

/// A window that retains nothing would make every reconnect a snapshot
/// resync, and an unparsable one is no window at all: both are refused
/// before any socket is published (§18.1).
#[test]
fn an_unusable_journal_capacity_is_refused_without_publishing_a_socket() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    for options in [
        vec!["--journal-capacity", "0"],
        vec!["--journal-capacity", "-1"],
        vec!["--journal-capacity", "many"],
        vec!["--journal-capacity", ""],
        vec!["--journal-capacity"],
        vec!["--journal-capacity", "4", "--journal-capacity", "8"],
    ] {
        let exit = Command::new(env!("CARGO_BIN_EXE_srtop"))
            .arg("--socket")
            .arg(&socket)
            .args(&options)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!exit.success(), "{options:?} must be refused");
        assert!(!socket.exists(), "{options:?} published a socket");
    }
}

/// PX-090: a history window outside 1 to 900 seconds is refused at start,
/// never clamped, and so is the history without a process source; nothing
/// is published. Exactly the bounds start.
#[test]
fn an_unusable_process_history_window_is_refused_without_publishing_a_socket() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    for options in [
        vec!["--fake-source", "--process-history", "0"],
        vec!["--fake-source", "--process-history", "901"],
        vec!["--fake-source", "--process-history", "-1"],
        vec!["--fake-source", "--process-history", "1.5"],
        vec!["--fake-source", "--process-history", ""],
        vec!["--fake-source", "--process-history"],
        vec![
            "--fake-source",
            "--process-history",
            "60",
            "--process-history",
            "60",
        ],
        vec!["--process-history", "60"],
    ] {
        let exit = Command::new(env!("CARGO_BIN_EXE_srtop"))
            .arg("--socket")
            .arg(&socket)
            .args(&options)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!exit.success(), "{options:?} must be refused");
        assert!(!socket.exists(), "{options:?} published a socket");
    }
    for window in ["1", "900"] {
        let server = Server::start(&socket, &["--fake-source", "--process-history", window]);
        let client = Client::hello(&socket);
        let line = client.text(INSPECTOR_HISTORY);
        let expected = if window == "1" { "1 s" } else { "15 min" };
        assert!(
            recording_of(&line).contains(&format!("kept up to {expected};")),
            "{line}"
        );
        drop(client);
        server.stop();
    }
}

/// PX-093: a rule outside the grammar, a ninth rule, a rule without a
/// process source and a pressure rule are refused before a socket exists;
/// eight rules start.
#[test]
fn an_alert_rule_outside_the_grammar_is_refused_without_publishing_a_socket() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let rule = "scope=host,metric=cpu,above=50";
    let mut nine = vec!["--fake-source"];
    for _ in 0..9 {
        nine.extend(["--alert-rule", rule]);
    }
    for options in [
        vec!["--alert-rule", rule],
        vec!["--fake-source", "--alert-rule"],
        vec!["--fake-source", "--alert-rule", ""],
        vec![
            "--fake-source",
            "--alert-rule",
            "scope=host,metric=cpu,above=50;touch /tmp/px093",
        ],
        vec![
            "--fake-source",
            "--alert-rule",
            "scope=host,metric=cpu,above=$(id)",
        ],
        vec![
            "--fake-source",
            "--alert-rule",
            "scope=host,metric=cpu,above=50,exec=sh",
        ],
        vec![
            "--fake-source",
            "--alert-rule",
            "scope=host,metric=pressure,above=10",
        ],
        nine,
    ] {
        let exit = Command::new(env!("CARGO_BIN_EXE_srtop"))
            .arg("--socket")
            .arg(&socket)
            .args(&options)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!exit.success(), "{options:?} must be refused");
        assert!(!socket.exists(), "{options:?} published a socket");
    }
    assert!(!Path::new("/tmp/px093").exists(), "nothing of a rule ran");
    let mut eight = vec!["--fake-source"];
    for _ in 0..8 {
        eight.extend(["--alert-rule", rule]);
    }
    let server = Server::start(&socket, &eight);
    let client = Client::hello(&socket);
    let rules = client.model_rows(srui_process_explorer::alerts_view::RULES_MODEL);
    assert_eq!(rules.len(), 8);
    assert_eq!(rules[7][0], "R8");
    drop(client);
    server.stop();
}

/// PX-093 at the wire: a real `srtop --fake-source` with two process rules
/// lists, in its read-only tables, an alert per rule for PID 4101 (250% of
/// one CPU, 1,234,567 bytes resident), none for PID 4102 (known zeros), and
/// the helper whose figures it could not read as unknown, never as an alert.
/// Without a rule no alerts node exists.
#[test]
fn a_real_srtop_lists_threshold_alerts_at_the_wire() {
    use srui_process_explorer::alerts_view::{
        ALERTS_MODEL, ALERTS_STATUS, ALERTS_VIEW, RULES_MODEL,
    };
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let server = Server::start(&socket, &["--fake-source"]);
    let client = Client::hello(&socket);
    assert!(client.replica.get_node(ALERTS_VIEW).is_none(), "opt-in");
    drop(client);
    server.stop();
    let log = directory.0.join("srtop.log");
    let server = Server::start_logged(
        &socket,
        &[
            "--fake-source",
            "--refresh-interval-ms",
            "200",
            "--alert-rule",
            "scope=process,metric=cpu,above=100,for=1s",
            "--alert-rule",
            "scope=process,metric=memory,above=1MiB,hysteresis=1KiB",
        ],
        &log,
    );
    let mut client = Client::hello(&socket);
    client.until("both alerts", |client| {
        client.model_rows(ALERTS_MODEL).len() == 2
    });
    let rules = client.model_rows(RULES_MODEL);
    assert_eq!(
        rules[0],
        [
            "R1",
            "process CPU share of one CPU above 100.0% for 1 s; resolves at or below 100.0%; cooldown 0 s",
            "2 of 3 processes read; unknown for 1 (warming up 1)",
            "1 firing, 0 unknown, 0 closed",
        ]
    );
    assert_eq!(
        rules[1][2],
        "2 of 3 processes read; unknown for 1 (permission denied 1)"
    );
    let alerts = client.model_rows(ALERTS_MODEL);
    assert_eq!(alerts[0][..3], ["#2", "R1", "PID 4101 · worker"]);
    assert!(alerts[0][4].starts_with("firing since "), "{:?}", alerts[0]);
    assert!(alerts[0][5].starts_with("250.0% at "), "{:?}", alerts[0]);
    assert_eq!(alerts[1][..3], ["#1", "R2", "PID 4101 · worker"]);
    assert!(alerts[1][5].starts_with("1234567 B at "), "{:?}", alerts[1]);
    assert_eq!(alerts[0][3], alerts[1][3], "one instance");
    assert!(client
        .text(ALERTS_STATUS)
        .contains("; 2 firing, 0 unknown, 0 closed. Observations only: "));
    // The fixture is constant: the list stays as it is.
    let revision = client.revision();
    thread::sleep(Duration::from_millis(1000));
    client.until("a later commit or none", |_| true);
    assert_eq!(client.model_rows(ALERTS_MODEL), alerts);
    assert!(client.revision() >= revision);
    drop(client);
    server.stop();
    let output = fs::read_to_string(&log).unwrap();
    assert!(
        !output.contains("scope="),
        "no rule text is logged: {output}"
    );
}

/// PX-096 at the wire: the explanations are opt-in and read the process
/// history, so `--explanations` or `--guided-demo` without
/// `--process-history` (or given twice) is refused before a socket exists;
/// with it a real srtop publishes the fixed definitions and guide steps, and
/// no summary before a process is recorded. Without either option no node of
/// the view exists.
#[test]
fn the_explanations_are_opt_in_and_need_the_process_history_at_the_wire() {
    use srui_process_explorer::explain_view::{
        DEFINITIONS_MODEL, EXPLAIN_VIEW, GUIDE_MODEL, GUIDE_TABLE, SUMMARIES_MODEL,
    };
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    for options in [
        vec!["--fake-source", "--explanations"],
        vec!["--fake-source", "--guided-demo"],
        vec!["--explanations", "--process-history", "60"],
        vec![
            "--fake-source",
            "--process-history",
            "60",
            "--explanations",
            "--explanations",
        ],
    ] {
        let exit = Command::new(env!("CARGO_BIN_EXE_srtop"))
            .arg("--socket")
            .arg(&socket)
            .args(&options)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!exit.success(), "{options:?} must be refused");
        assert!(!socket.exists(), "{options:?} published a socket");
    }
    let server = Server::start(&socket, &["--fake-source", "--process-history", "60"]);
    let client = Client::hello(&socket);
    assert!(client.replica.get_node(EXPLAIN_VIEW).is_none(), "opt-in");
    drop(client);
    server.stop();
    let server = Server::start(
        &socket,
        &["--fake-source", "--process-history", "60", "--explanations"],
    );
    let client = Client::hello(&socket);
    assert!(client.replica.get_node(EXPLAIN_VIEW).is_some());
    assert!(
        client.replica.get_node(GUIDE_TABLE).is_none(),
        "no guide without --guided-demo"
    );
    assert_eq!(client.model_rows(DEFINITIONS_MODEL).len(), 5);
    drop(client);
    server.stop();
    let server = Server::start(
        &socket,
        &["--fake-source", "--process-history", "60", "--guided-demo"],
    );
    let client = Client::hello(&socket);
    let guide = client.model_rows(GUIDE_MODEL);
    assert_eq!(guide.len(), 7);
    assert_eq!(guide[0][0], "1");
    assert!(
        client.model_rows(SUMMARIES_MODEL).is_empty(),
        "nothing recorded yet"
    );
    drop(client);
    server.stop();
}

/// PX-073-G01: the host dashboard is opt-in (`--dashboard`, which needs a
/// process source), so an instance started without it publishes the shell
/// it always did and the R1 package is unchanged (dashboard.md §1).
#[test]
fn the_dashboard_is_opt_in_and_needs_a_process_source() {
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    for options in [
        vec!["--dashboard"],
        vec!["--fake-source", "--dashboard", "--dashboard"],
    ] {
        let exit = Command::new(env!("CARGO_BIN_EXE_srtop"))
            .arg("--socket")
            .arg(&socket)
            .args(&options)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!exit.success(), "{options:?} must be refused");
        assert!(!socket.exists(), "{options:?} published a socket");
    }
    for (options, installed) in [
        (vec!["--fake-source"], false),
        (vec!["--fake-source", "--dashboard"], true),
    ] {
        let server = Server::start(&socket, &options);
        let client = Client::hello(&socket);
        assert_eq!(
            client
                .replica
                .get_node(srui_process_explorer::window::PAGES)
                .is_some(),
            installed,
            "{options:?}"
        );
        assert_eq!(
            client
                .replica
                .get_node(srui_process_explorer::dashboard::PANEL_VISIBILITY_CPU)
                .is_some(),
            installed,
            "{options:?}"
        );
        drop(client);
        server.stop();
    }
}

/// PX-091: the Live/History view's source label and its rows as one client
/// replica holds them.
fn history_view_of(client: &Client) -> (String, Vec<Vec<Value>>) {
    use srui_process_explorer::history_view::{HISTORY_MODEL, HISTORY_STATUS};
    let rows = client
        .replica
        .get_model(HISTORY_MODEL)
        .map(|model| {
            (0..model.item_count)
                .filter_map(|index| model.get_item_by_index(index))
                .map(|item| match &item.value {
                    Value::List(cells) => cells.clone(),
                    other => panic!("a row is a list: {other:?}"),
                })
                .collect()
        })
        .unwrap_or_default();
    (client.text(HISTORY_STATUS), rows)
}

/// PX-091: the Live/History choice is the instance's, like the history it
/// shows, so every client holds the same source label whatever continuity
/// decision brought it there, even while another client changes the view
/// and the session keeps sampling:
///
/// * a client that attaches while History is shown is given History, with
///   the same recording, chosen time and rows, by its snapshot;
/// * a client that lost its transport while the other chose an earlier time
///   resumes (`RESUME_OK`) to that time, and one that lost it while the other
///   chose Live resumes to Live with no history rows;
/// * no client ever holds a label of another recording, and a restarted
///   instance (`REPLACED`) starts in Live under a new recording.
#[test]
fn live_and_history_labels_follow_every_continuity_decision_and_every_client() {
    use srui_process_explorer::history_view::{HISTORY_EARLIER, HISTORY_LIVE, HISTORY_SHOW};
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let options = [
        "--fake-sequence",
        "--refresh-interval-ms",
        INTERVAL_MS,
        "--process-history",
        "60",
    ];
    let server = Server::start(&socket, &options);
    let mut first = Client::hello(&socket);
    let recording = recording_of(&first.text(INSPECTOR_HISTORY));
    let recording_id = recording
        .trim_start_matches("Process history: recording ")
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    assert!(history_view_of(&first).0.starts_with("Showing: Live · "));
    select_and_tag_steady_process(&mut first);
    first.until("the steady process recorded", |client| {
        client.text(INSPECTOR_HISTORY).contains("recorded since")
    });
    // A few more samples, so there are earlier times to choose.
    let recorded_at = first.revision();
    first.until("more samples", |client| {
        client.revision() >= recorded_at + 6
    });
    let effect = first.click(HISTORY_SHOW);
    first.until("the choice applied", |client| client.revision() >= effect);
    let history_label = format!("Showing: History · recording {recording_id} at ");
    first.until("History", |client| {
        history_view_of(client).0.starts_with(&history_label)
            && !history_view_of(client).1.is_empty()
    });

    // A second client attaching now is given History by its snapshot.
    let mut second = Client::hello_as(&socket, b"px091-second-client");
    assert_eq!(history_view_of(&second), history_view_of(&first));

    // The first loses its transport; the second chooses an earlier time
    // while the session keeps sampling; the first resumes to that time.
    let enabled = |client: &Client, node| {
        client.property(node, srui_sdk::ENABLED) != Some(Value::Bool(false))
    };
    assert!(enabled(&second, HISTORY_EARLIER));
    first.lose_transport();
    let detached_at = first.revision();
    second.click(HISTORY_EARLIER);
    let effect = second.click(HISTORY_EARLIER);
    second.until("the second choice applied", |client| {
        client.revision() >= effect
    });
    let chosen = history_view_of(&second);
    assert!(chosen.0.starts_with(&history_label), "{}", chosen.0);
    let_the_session_advance(&socket, second.revision(), 3);
    assert_eq!(
        first.resume(&socket),
        Decision::ResumeOk {
            replay_from: detached_at
        }
    );
    second.until("the second client current", |client| {
        client.revision() >= detached_at + 5
    });
    let target = second.revision();
    first.until("the replay", |client| client.revision() >= target);
    second.until("the same revision", |client| {
        client.revision() >= first.revision()
    });
    assert_eq!(history_view_of(&first).0, history_view_of(&second).0);
    assert_eq!(history_view_of(&first).0, chosen.0, "the chosen time stays");
    for row in history_view_of(&first).1 {
        let Value::String(source) = &row[5] else {
            panic!("a source cell: {row:?}")
        };
        assert!(
            source.starts_with(&format!("recording {recording_id} · ")),
            "{row:?}"
        );
    }

    // Live while the first is detached again: it resumes to Live.
    first.lose_transport();
    let detached_at = first.revision();
    second.click(HISTORY_LIVE);
    second.until("Live", |client| {
        history_view_of(client).0.starts_with("Showing: Live · ")
    });
    assert_eq!(
        first.resume(&socket),
        Decision::ResumeOk {
            replay_from: detached_at
        }
    );
    first.until("Live after the replay", |client| {
        history_view_of(client).0.starts_with("Showing: Live · ")
    });
    assert!(history_view_of(&first).1.is_empty(), "Live holds no record");
    assert!(history_view_of(&first)
        .0
        .contains(&format!("recording {recording_id} kept")));

    // A restarted instance is a new recording, in Live.
    drop(second);
    server.stop();
    let _restarted = Server::start(&socket, &options);
    assert_eq!(
        first.resume(&socket),
        Decision::Resync {
            continuity: SessionContinuity::Replaced
        }
    );
    let (label, rows) = history_view_of(&first);
    assert!(label.starts_with("Showing: Live · "), "{label}");
    assert!(!label.contains(&recording_id), "a new recording: {label}");
    assert!(rows.is_empty());
}

/// PX-092: the comparison's status and rows as one client replica holds
/// them.
fn comparison_of(client: &Client) -> (String, Vec<Vec<Value>>) {
    use srui_process_explorer::history_view::{COMPARE_MODEL, COMPARE_STATUS};
    let rows = client
        .replica
        .get_model(COMPARE_MODEL)
        .map(|model| {
            (0..model.item_count)
                .filter_map(|index| model.get_item_by_index(index))
                .map(|item| match &item.value {
                    Value::List(cells) => cells.clone(),
                    other => panic!("a row is a list: {other:?}"),
                })
                .collect()
        })
        .unwrap_or_default();
    (client.text(COMPARE_STATUS), rows)
}

/// PX-092: the kept time is the instance's, like History's chosen time, so
/// every client holds the same comparison whatever continuity decision
/// brought it there: a client attaching while a comparison is shown gets it
/// by its snapshot, one that lost its transport while the other cleared it
/// or kept another time resumes (`RESUME_OK`) to exactly that, and a
/// restarted instance (`REPLACED`) keeps nothing.
#[test]
fn a_comparison_follows_every_continuity_decision_and_every_client() {
    use srui_process_explorer::history_view::{
        COMPARE_CLEAR, COMPARE_MARK, HISTORY_EARLIER, HISTORY_NEWEST, HISTORY_SHOW,
    };
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let options = [
        "--fake-sequence",
        "--refresh-interval-ms",
        INTERVAL_MS,
        "--process-history",
        "60",
    ];
    let server = Server::start(&socket, &options);
    let mut first = Client::hello(&socket);
    select_and_tag_steady_process(&mut first);
    first.until("the steady process recorded", |client| {
        client.text(INSPECTOR_HISTORY).contains("recorded since")
    });
    let recorded_at = first.revision();
    first.until("more samples", |client| {
        client.revision() >= recorded_at + 6
    });
    let effect = first.click(HISTORY_SHOW);
    first.until("History", |client| client.revision() >= effect);
    first.click(HISTORY_EARLIER);
    let effect = first.click(COMPARE_MARK);
    first.until("a kept time", |client| client.revision() >= effect);
    let effect = first.click(HISTORY_NEWEST);
    first.until("a comparison", |client| {
        client.revision() >= effect
            && comparison_of(client).0.starts_with("Comparing recording ")
            && !comparison_of(client).1.is_empty()
    });

    // A second client attaching now gets the comparison by its snapshot.
    let mut second = Client::hello_as(&socket, b"px092-second-client");
    assert_eq!(comparison_of(&second), comparison_of(&first));

    // Cleared while the first is detached: it resumes to no comparison.
    first.lose_transport();
    let detached_at = first.revision();
    let effect = second.click(COMPARE_CLEAR);
    second.until("cleared", |client| {
        client.revision() >= effect && comparison_of(client).0.starts_with("Compare: none · ")
    });
    let_the_session_advance(&socket, second.revision(), 3);
    assert_eq!(
        first.resume(&socket),
        Decision::ResumeOk {
            replay_from: detached_at
        }
    );
    first.until("cleared after the replay", |client| {
        comparison_of(client).0.starts_with("Compare: none · ")
    });
    assert!(comparison_of(&first).1.is_empty());

    // Another time kept while it is detached again: it resumes to exactly
    // the comparison the second client holds.
    first.lose_transport();
    let detached_at = first.revision();
    second.click(COMPARE_MARK);
    let effect = second.click(HISTORY_EARLIER);
    second.until("compared again", |client| {
        client.revision() >= effect && !comparison_of(client).1.is_empty()
    });
    let compared = comparison_of(&second);
    assert_eq!(
        first.resume(&socket),
        Decision::ResumeOk {
            replay_from: detached_at
        }
    );
    let target = second.revision();
    first.until("the replay", |client| client.revision() >= target);
    second.until("the same revision", |client| {
        client.revision() >= first.revision()
    });
    assert_eq!(comparison_of(&first), comparison_of(&second));
    assert_eq!(comparison_of(&first), compared, "both times stay");

    // A restarted instance keeps nothing: Live, no comparison.
    drop(second);
    server.stop();
    let _restarted = Server::start(&socket, &options);
    assert_eq!(
        first.resume(&socket),
        Decision::Resync {
            continuity: SessionContinuity::Replaced
        }
    );
    let (status, rows) = comparison_of(&first);
    assert_eq!(
        status,
        "Compare: choose History to compare two recorded times"
    );
    assert!(rows.is_empty());
}

/// PX-092 on Linux, live: a disposable child this test owns is recorded and
/// a time kept for comparison; the user's selection moves on, so only
/// History keeps the child's history; the child exits and is reaped, a
/// complete `/proc` scan establishes the exit, and the comparison shows it
/// `removed` with what established it, never a gap, while srtop itself,
/// recorded at both times, is compared by its formula.
#[cfg(target_os = "linux")]
#[test]
fn live_procfs_comparison_shows_an_established_exit_as_removed() {
    use srui_process_explorer::history_view::{COMPARE_MARK, HISTORY_NEWEST, HISTORY_SHOW};
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let server = Server::start(
        &socket,
        &[
            "--live-source",
            "--no-settings",
            "--refresh-interval-ms",
            "200",
            "--process-history",
            "60",
        ],
    );
    let own = u64::from(server.0.id());
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("a disposable child");
    let pid = u64::from(child.id());
    let mut client = Client::hello(&socket);
    client.until("the child's row", |client| client.item_of(pid).is_some());
    let item = client.item_of(pid).unwrap();
    client.select(item);
    client.until("the child recorded", |client| {
        client.text(INSPECTOR_HISTORY).contains("recorded since")
    });
    let effect = client.click(HISTORY_SHOW);
    client.until("History", |client| client.revision() >= effect);
    // The selection moves to srtop: History alone keeps the child's
    // history now, and srtop is recorded too.
    client.until("srtop's row", |client| client.item_of(own).is_some());
    let item = client.item_of(own).unwrap();
    client.select(item);
    let enabled = |client: &Client, node| {
        client.property(node, srui_sdk::ENABLED) != Some(Value::Bool(false))
    };
    let selected_at = client.revision();
    client.until("srtop recorded for a while", |client| {
        client.revision() >= selected_at + 4 && enabled(client, HISTORY_NEWEST)
    });
    let effect = client.click(HISTORY_NEWEST);
    client.until("the newest time", |client| client.revision() >= effect);
    let effect = client.click(COMPARE_MARK);
    client.until("a kept time", |client| {
        client.revision() >= effect && comparison_of(client).0.starts_with("Comparing from ")
    });
    // The child exits and is reaped (a zombie would still be listed).
    assert_eq!(
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .unwrap()
            .trim(),
        "sleep",
        "the child is ours"
    );
    child.kill().unwrap();
    child.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let child_row = loop {
        assert!(
            Instant::now() < deadline,
            "no removed row: {:?}",
            comparison_of(&client)
        );
        client.until("a later sample", |client| enabled(client, HISTORY_NEWEST));
        let effect = client.click(HISTORY_NEWEST);
        client.until("the newest time", |client| client.revision() >= effect);
        let (_, rows) = comparison_of(&client);
        let row = rows.into_iter().find(|row| {
            matches!(&row[1], Value::String(subject) if subject.starts_with(&format!("PID {pid} ")))
        });
        if let Some(row) = row.filter(|row| row[0] == Value::from("removed")) {
            break row;
        }
    };
    let Value::String(coverage) = &child_row[5] else {
        panic!("{child_row:?}")
    };
    assert!(
        coverage.starts_with("recorded at the earlier time; exited: "),
        "{coverage}"
    );
    let (_, rows) = comparison_of(&client);
    let srtop = rows
        .iter()
        .find(|row| matches!(&row[1], Value::String(subject) if subject.starts_with(&format!("PID {own} "))))
        .unwrap_or_else(|| panic!("srtop's row: {rows:?}"));
    let Value::String(memory) = &srtop[4] else {
        panic!("{srtop:?}")
    };
    assert!(
        memory.contains(" resident = ") && memory.ends_with(" apart"),
        "{memory}"
    );
    println!("PX-092 live comparison: child {child_row:?} | srtop {srtop:?}");
    drop(client);
    server.stop();
}

/// PX-092-G01 on Linux, live: a disposable `sleep` child this test owns is
/// recorded while sleeping and a time kept; the test stops it (`SIGSTOP`)
/// and the comparison with a later time is `run state changed`, naming
/// both states and when each scan read them; that stopped time is kept,
/// the test continues it (`SIGCONT`), and the next comparison is again a
/// run state change, from stopped back to sleeping. Only the test's own
/// child is signalled, after its `comm` is checked.
#[cfg(target_os = "linux")]
#[test]
fn live_procfs_comparison_shows_a_stopped_and_continued_worker_as_a_run_state_change() {
    use srui_process_explorer::history_view::{
        COMPARE_CLEAR, COMPARE_MARK, HISTORY_NEWEST, HISTORY_SHOW,
    };
    let directory = SocketDirectory::new();
    let socket = directory.socket();
    let server = Server::start(
        &socket,
        &[
            "--live-source",
            "--no-settings",
            "--refresh-interval-ms",
            "200",
            "--process-history",
            "60",
        ],
    );
    let mut child = std::process::Command::new("sleep")
        .arg("60")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("a disposable child");
    let pid = u64::from(child.id());
    let state_of = || {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
        let after = &stat[stat.rfind(')').unwrap() + 2..];
        after.chars().next().unwrap()
    };
    let signal = |name: &str, wanted: char| {
        assert_eq!(
            std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .unwrap()
                .trim(),
            "sleep",
            "the child is ours"
        );
        let status = std::process::Command::new("kill")
            .arg(format!("-{name}"))
            .arg(pid.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("kill runs");
        assert!(status.success(), "kill -{name} {pid}");
        let deadline = Instant::now() + Duration::from_secs(5);
        while state_of() != wanted {
            assert!(
                Instant::now() < deadline,
                "the child never reached {wanted}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut client = Client::hello(&socket);
    client.until("the child's row", |client| client.item_of(pid).is_some());
    let item = client.item_of(pid).unwrap();
    client.select(item);
    client.until("the child recorded", |client| {
        client.text(INSPECTOR_HISTORY).contains("recorded since")
    });
    let enabled = |client: &Client, node| {
        client.property(node, srui_sdk::ENABLED) != Some(Value::Bool(false))
    };
    let recorded_at = client.revision();
    client.until("a few samples", |client| {
        client.revision() >= recorded_at + 4
    });
    let effect = client.click(HISTORY_SHOW);
    client.until("History", |client| client.revision() >= effect);
    let child_row = |client: &Client| {
        comparison_of(client).1.into_iter().find(|row| {
            matches!(&row[1], Value::String(subject) if subject.starts_with(&format!("PID {pid} ")))
        })
    };
    // Compares the kept time with each newer time until the child's row is a
    // run state change, and returns it.
    let changed = |client: &mut Client| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(
                Instant::now() < deadline,
                "no run state change: {:?}",
                comparison_of(client)
            );
            client.until("a later sample", |client| enabled(client, HISTORY_NEWEST));
            let effect = client.click(HISTORY_NEWEST);
            client.until("the newest time", |client| client.revision() >= effect);
            if let Some(row) =
                child_row(client).filter(|row| row[0] == Value::from("run state changed"))
            {
                break row;
            }
        }
    };
    let keep_newest = |client: &mut Client| {
        client.until("a later sample", |client| enabled(client, HISTORY_NEWEST));
        let effect = client.click(HISTORY_NEWEST);
        client.until("the newest time", |client| client.revision() >= effect);
        let effect = client.click(COMPARE_MARK);
        client.until("a kept time", |client| {
            client.revision() >= effect && comparison_of(client).0.starts_with("Comparing from ")
        });
    };
    let cell = |row: &Vec<Value>, index: usize| match &row[index] {
        Value::String(text) => text.clone(),
        other => panic!("{other:?}"),
    };
    // Kept while sleeping.
    assert_eq!(state_of(), 'S');
    keep_newest(&mut client);
    signal("STOP", 'T');
    let stopped = changed(&mut client);
    let state = cell(&stopped, 6);
    assert!(
        state.starts_with("sleeping (S) at ") && state.contains(", then stopped (T) at "),
        "{stopped:?}"
    );
    assert!(state.ends_with(" UTC"), "{state}");
    // The History table shows it stopped at the chosen time.
    let (_, rows) = history_view_of(&client);
    let shown = rows
        .iter()
        .find(|row| matches!(&row[0], Value::String(subject) if subject.starts_with(&format!("PID {pid} "))))
        .unwrap_or_else(|| panic!("the child's history row: {rows:?}"));
    assert!(
        cell(shown, 6).starts_with("stopped (T): read at "),
        "{shown:?}"
    );
    // Kept while stopped, then continued.
    let effect = client.click(COMPARE_CLEAR);
    client.until("cleared", |client| client.revision() >= effect);
    keep_newest(&mut client);
    signal("CONT", 'S');
    let continued = changed(&mut client);
    let state = cell(&continued, 6);
    assert!(
        state.starts_with("stopped (T) at ") && state.contains(", then sleeping (S) at "),
        "{continued:?}"
    );
    println!("PX-092-G01 live run state: stopped {stopped:?} | continued {continued:?} | history {shown:?}");
    child.kill().unwrap();
    child.wait().unwrap();
    drop(client);
    server.stop();
}
