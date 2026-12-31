//
// ConnectionManager.swift
// ConnectionManager
//
// Client-owned connection chrome and warm reconnect orchestration (§6.3, §17, §18, §19.1).
//
// A persisted revision is presentation metadata only. After a cold launch, a saved session ID is
// resumed with a fresh client identity and an empty revision-zero replica. Warm reconnects reuse
// the in-memory applier, outbox, resource cache, ingress gate, and renderer.
//
// Every window of a session shows the connection status as client-owned chrome (PX-022-G01): stale
// while detached or catching up, rebuilding after a REPLACED decision, and cleared once ready. It is
// written only with the status, by the current attempt generation (§18), never from a server claim.
// A dropped session context closes its windows, so none is left on screen without that status.
//
// PX-023: the Connect form's endpoint is validated by `ConnectionEndpoint` before it becomes `ssh`
// argv, and a saved entry is validated again before every attempt. Host-key verification stays
// OpenSSH's (`StrictHostKeyChecking=yes`, `BatchMode=yes`, the user's own known_hosts, §19.1, §25),
// and every failure is a blocking "Connection Failed" alert with no trust-anyway path.
//
// PX-023 round 5: no alert content is derived from `ssh`'s output, which a peer can shape. When
// `ssh` exits 255 before any SRUI byte (`SSHTransport.localFailureBeforeStream()`), the alert
// quotes its stderr verbatim under a label saying it can include the server's words, and adds
// only a `KnownHostsHint` computed from the local known_hosts files. The app writes no host-key
// verdict and no trust-changing advice.
//
// PX-024: the saved-connections file (versioned; an unreadable one is moved aside, never written
// over) holds only the endpoint, its local label, the last session ID (validated on load and
// before any server-reported ID is stored) and that revision as presentation metadata. Nothing
// in it is continuity state: a relaunched manager builds a fresh `ConnectionSessionContext` (new
// outbox, so a new `client_instance_id`; an empty replica). Until a session has been ready in a
// context, it attaches with `CLIENT_HELLO`, so ready follows the WELCOME catch-up snapshot and
// the window shows the complete current state; a WELCOME naming another session is reported as
// the saved session's replacement. Removing an entry forgets it locally and sends nothing.
//
// PX-095: several connections run at once, each in its own `ConnectionSessionContext` (replica,
// outbox and so its `client_instance_id` and `event_seq`, resource cache, ingress gate, continuity
// context, renderer and so its selection memory and collection caches) and its own attempt
// generation (`activeTokens`, keyed by the saved entry). Nothing is shared between two contexts,
// so two hosts that serve the same node IDs, process IDs and names cannot share a selection, an
// event or a cached identity, and a confirmation can only be sent through the session whose window
// shows it. Every window of a session carries a client-owned identity line naming the host, the
// account and the incarnation (`session_id`, §17) its replica came from, apart from the server's
// title and the status subtitle. An alert about one connection is never cleared by an attempt of
// another, and one merged into another connection's alert names its own endpoint.
//
// PX-073-G05: every attempt offers the manager's `clientCapabilities` in CLIENT_HELLO and
// CLIENT_RESUME (§15). A launch with `--decline-profile NAME/VERSION` leaves that optional profile
// out of the offer, so the server serves the session as one without it (§11.1 fallback).
//
// PX-073-G07: a session's windows stay where the user put them, and its alerts appear where the
// user is looking. A resume's or a replacement's snapshot rebuilds the windows at the frame and
// divider positions the session's renderer remembers (`LayoutRenderer.surfaceFrameMemory`, the
// Split proportions); a fresh context that replaces an emptied one of the same saved entry adopts
// them. The loss of a transport that had been ready is reported in the session's window subtitle
// and the Connections row (`lostConnectionReasons`), never in a modal alert, which would bring the
// Connections window front and take focus from the stale window; a failure of an attempt that never
// became ready (the user pressed Connect) is still the blocking "Connection Failed" alert. The
// "Session Replaced" alert waits for the replacement's window and is shown as a sheet on the
// session's frontmost window (`SessionWindowAlertPresenting`); if the attempt ends first, or the
// session has no window on screen, it is shown on the Connections window as before.
//

import AppKit
import Foundation
import Observation
import RendererAppKit
import Resources
import SemanticModel
import Session
import TransportSSH

public struct SavedConnection: Identifiable, Codable, Hashable, Sendable {
    public typealias ID = UUID

    public var id: ID
    public var label: String
    public var host: String
    public var port: UInt16?
    public var user: String
    public var sessionID: String?
    public var lastKnownRevision: UInt64

    public init(
        id: ID = UUID(),
        label: String,
        host: String,
        port: UInt16? = nil,
        user: String,
        sessionID: String? = nil,
        lastKnownRevision: UInt64 = 0
    ) {
        self.id = id
        self.label = label
        self.host = host
        self.port = port
        self.user = user
        self.sessionID = sessionID
        self.lastKnownRevision = lastKnownRevision
    }

    /// The Connections row's caption for a remembered session (PX-024). `lastKnownRevision` is
    /// presentation metadata only (§18): after a relaunch no committed replica stands behind it,
    /// so the caption says when the session was last seen and never offers it as a resume point.
    var sessionCaption: String? {
        sessionID.map { "Session \($0) · last seen at revision \(lastKnownRevision)" }
    }

    /// The most Unicode scalars a session ID may have to be stored, shown or compared (PX-024
    /// round 2). `session_id` is an opaque token (§17); `srui-sessiond` mints 32 lowercase hex
    /// characters (`mint_session_id`). The bound leaves four times that for another server's
    /// format (a 36-character UUID string, a prefixed token) and refuses anything longer.
    static let maximumSessionIDScalars = 128

    /// `id` if it may be stored, shown in the caption and sent back as a session ID, else `nil`:
    /// non-empty, at most `maximumSessionIDScalars` scalars, and free of every control or
    /// invisible scalar `ConnectionEndpoint` refuses in a field (NUL, newline, ESC, format,
    /// separator, surrogate, private-use, unassigned). Applied to the saved file on load and to
    /// every session ID the server reports before it is stored or shown.
    static func validSessionID(_ id: String) -> String? {
        guard !id.isEmpty,
              id.utf8.count <= ConnectionEndpoint.maximumRawFieldBytes,
              id.unicodeScalars.count <= maximumSessionIDScalars,
              ConnectionEndpoint.firstDisallowedScalar(in: id) == nil else {
            return nil
        }
        return id
    }
}

public struct ConnectDraft: Identifiable, Equatable, Sendable {
    public var id: UUID
    public var label: String
    public var host: String
    public var port: String
    public var user: String

    public init(
        id: UUID = UUID(),
        label: String = "",
        host: String = "",
        port: String = "",
        user: String = ""
    ) {
        self.id = id
        self.label = label
        self.host = host
        self.port = port
        self.user = user
    }

    /// The endpoint the fields name, or why they name none (PX-023).
    public var endpoint: Result<ConnectionEndpoint, ConnectionEndpoint.ParseError> {
        ConnectionEndpoint.parse(host: host, user: user, port: port)
    }

    public var validationMessage: String? {
        switch endpoint {
        case .success:
            return ConnectionEndpoint.validate(label: label)?.description
        case .failure(let error):
            return error.description
        }
    }

    /// The saved entry for a valid draft. An empty name defaults to the endpoint itself.
    var savedConnection: SavedConnection? {
        guard validationMessage == nil, case .success(let endpoint) = endpoint else { return nil }
        return SavedConnection(
            id: id,
            label: normalizedLabel.isEmpty ? endpoint.displayString : normalizedLabel,
            host: endpoint.host,
            port: endpoint.port,
            user: endpoint.user
        )
    }

    private var normalizedLabel: String {
        ConnectionEndpoint.trimmed(label)
    }
}

enum ConnectionPrimaryAction: Equatable, Sendable {
    case connect
    case open
    case unavailable

    var title: String {
        switch self {
        case .connect, .unavailable:
            return "Connect"
        case .open:
            return "Open"
        }
    }

    var isEnabled: Bool {
        self != .unavailable
    }
}

public enum ConnectionStatus: Equatable, Sendable {
    case unknown
    case connecting
    case resynchronizing
    case connected
    case disconnected(resumeAvailable: Bool)

    var primaryAction: ConnectionPrimaryAction {
        switch self {
        case .unknown, .disconnected:
            return .connect
        case .connected:
            return .open
        case .connecting, .resynchronizing:
            return .unavailable
        }
    }

    public var displayText: String {
        switch self {
        case .unknown:
            return "unknown"
        case .connecting:
            return "connecting"
        case .resynchronizing:
            return "resynchronizing"
        case .connected:
            return "connected"
        case .disconnected(resumeAvailable: true):
            return "disconnected — resume will be attempted"
        case .disconnected(resumeAvailable: false):
            return "disconnected"
        }
    }

    /// Client-owned chrome every window of the session shows for this status, or `nil` for none
    /// (PX-022-G01). It is derived only from the client's own transport state, never from a server
    /// property. While the transport is not delivering live state (§17 DETACHED, or the catch-up
    /// that follows a §18 continuity decision) the window still shows the replica at
    /// `lastAppliedRevision`, so the text says that data is stale.
    func sessionWindowStatus(lastAppliedRevision: UInt64) -> String? {
        switch self {
        case .unknown, .connected:
            return nil
        case .connecting:
            return "connecting — showing data from revision \(lastAppliedRevision) (stale)"
        case .resynchronizing:
            return "resynchronizing — showing data from revision \(lastAppliedRevision) (stale)"
        case .disconnected:
            return "disconnected — showing data from revision \(lastAppliedRevision) (stale)"
        }
    }

    /// Window chrome from a REPLACED continuity decision until its snapshot is ready (§18): the old
    /// incarnation's replica is discarded, so there is no revision to call stale.
    static let sessionReplacedWindowStatus = "session replaced — rebuilding"
}

public struct ConnectionAlert: Identifiable, Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case invalidInput
        case connectionFailed
        case sessionReplaced
        case persistenceFailed
    }

    public let id: UUID
    public let kind: Kind
    public let connectionID: SavedConnection.ID?
    public let title: String
    public let message: String

    public init(
        id: UUID = UUID(),
        kind: Kind,
        connectionID: SavedConnection.ID? = nil,
        title: String,
        message: String
    ) {
        self.id = id
        self.kind = kind
        self.connectionID = connectionID
        self.title = title
        self.message = message
    }
}

public actor SavedConnectionStore {
    public nonisolated let url: URL

    private let beforeSave: (@Sendable ([SavedConnection]) async -> Void)?

    public static var defaultURL: URL {
        let applicationSupport = FileManager.default.urls(
            for: .applicationSupportDirectory,
            in: .userDomainMask
        ).first ?? FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support", isDirectory: true)
        return applicationSupport
            .appendingPathComponent("SRUI", isDirectory: true)
            .appendingPathComponent("saved-connections.json", isDirectory: false)
    }

    public init(url: URL = SavedConnectionStore.defaultURL) {
        self.url = url
        self.beforeSave = nil
    }

    init(
        url: URL,
        beforeSave: @escaping @Sendable ([SavedConnection]) async -> Void
    ) {
        self.url = url
        self.beforeSave = beforeSave
    }

    /// The file this build writes (PX-024 round 2): `{"connections": [...], "version": 1}`. A
    /// file that is a bare JSON array is the pre-versioned form of version 1 and still loads.
    public static let currentVersion = 1

    /// Why `load()` refused the file. Nothing is ever written over a file `load()` refused: it is
    /// first moved aside to `backupURL`, replacing any earlier backup (one file, never more).
    public enum LoadError: Error, CustomStringConvertible, Equatable, Sendable {
        /// The file was moved to `backup`; the next save writes a fresh file in its place.
        case movedAside(reason: String, backup: URL)
        /// The move itself failed, so the file is still at `file` and this store refuses to save.
        case leftInPlace(reason: String, file: URL)

        public var description: String {
            switch self {
            case .movedAside(let reason, let backup):
                return "The saved connections file could not be read (\(reason)). It was moved to "
                    + "\(backup.path) and SRUI will not write over it; SRUI starts with no saved connections."
            case .leftInPlace(let reason, let file):
                return "The saved connections file could not be read (\(reason)) and could not be moved "
                    + "aside, so SRUI will not save connections over \(file.path). Move it away and relaunch."
            }
        }
    }

    /// Refused by `save` while an unreadable file could not be moved aside.
    public struct UnreadableFileInPlace: Error, CustomStringConvertible, Sendable {
        public let file: URL
        public var description: String {
            "\(file.path) could not be read or moved aside; SRUI will not write over it."
        }
    }

    /// The single fixed backup name next to the file (`<name>.unreadable`).
    public nonisolated var backupURL: URL {
        url.appendingPathExtension("unreadable")
    }

    private var unreadableFileInPlace = false

    private struct VersionedFile: Codable {
        var version: Int
        var connections: [SavedConnection]
    }

    private struct VersionHeader: Decodable {
        var version: Int
    }

    private struct FormatError: Error, CustomStringConvertible {
        let description: String
    }

    /// The saved entries, normalised (`normalized(_:)`). A file that cannot be read as saved
    /// connections (truncated, another shape, an out-of-range number, an unknown version) is
    /// moved aside before this throws, so no later save can destroy it.
    public func load() throws -> [SavedConnection] {
        guard FileManager.default.fileExists(atPath: url.path) else { return [] }
        let loaded: [SavedConnection]
        do {
            loaded = try Self.decode(Data(contentsOf: url))
        } catch {
            let reason = String(String(describing: error).prefix(400))
            if Self.moveAside(url, to: backupURL) {
                unreadableFileInPlace = false
                throw LoadError.movedAside(reason: reason, backup: backupURL)
            }
            unreadableFileInPlace = true
            throw LoadError.leftInPlace(reason: reason, file: url)
        }
        unreadableFileInPlace = false
        return Self.normalized(loaded)
    }

    /// One `rename(2)`: atomic, and it replaces an earlier backup, so at most one is kept.
    private static func moveAside(_ file: URL, to backup: URL) -> Bool {
        rename(file.path, backup.path) == 0
    }

    static func decode(_ data: Data) throws -> [SavedConnection] {
        let isJSONWhitespace: (UInt8) -> Bool = { $0 == 0x20 || $0 == 0x09 || $0 == 0x0A || $0 == 0x0D }
        let decoder = JSONDecoder()
        switch data.first(where: { !isJSONWhitespace($0) }) {
        case UInt8(ascii: "["):
            return try decoder.decode([SavedConnection].self, from: data)
        case UInt8(ascii: "{"):
            let version = try decoder.decode(VersionHeader.self, from: data).version
            guard version == currentVersion else {
                throw FormatError(description: "version \(version) is not one this build reads (\(currentVersion))")
            }
            return try decoder.decode(VersionedFile.self, from: data).connections
        default:
            throw FormatError(description: "not a saved-connections file")
        }
    }

    /// Loaded entries as the manager may use them: the first entry of each ID is kept and later
    /// duplicates are dropped (two rows must never share one session context or one removal),
    /// and a session ID `SavedConnection.validSessionID` refuses is dropped with its revision,
    /// so the entry keeps its endpoint and label and has no remembered session.
    static func normalized(_ loaded: [SavedConnection]) -> [SavedConnection] {
        var seen = Set<SavedConnection.ID>()
        var result: [SavedConnection] = []
        for var entry in loaded {
            guard seen.insert(entry.id).inserted else { continue }
            if let sessionID = entry.sessionID, SavedConnection.validSessionID(sessionID) == nil {
                entry.sessionID = nil
                entry.lastKnownRevision = 0
            }
            result.append(entry)
        }
        return result
    }

    public func save(_ connections: [SavedConnection]) async throws {
        if let beforeSave {
            await beforeSave(connections)
        }
        guard unreadableFileInPlace == false else {
            throw UnreadableFileInPlace(file: url)
        }

        let directory = url.deletingLastPathComponent()
        try FileManager.default.createDirectory(
            at: directory,
            withIntermediateDirectories: true
        )
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        let data = try encoder.encode(VersionedFile(version: Self.currentVersion, connections: connections))
        try data.write(to: url, options: .atomic)
    }
}

enum ConnectionAttemptEvent: Equatable, Sendable {
    case connecting
    case resynchronizing
    case replaced(previousSessionID: String?, newSessionID: String)
    case ready(sessionID: String, revision: UInt64)
    case failed(String)
    /// `ssh` exited 255 before any SRUI byte (PX-023 round 5). `stderr` is quoted verbatim and
    /// never interpreted; `hint` comes only from the local known_hosts files, or is `nil`.
    case sshFailedBeforeStream(stderr: String, hint: KnownHostsHint?)
    case stopped
}

/// Thrown by an attempt's `start()` when `ssh` exited 255 before the handshake could begin.
struct SSHFailedBeforeStream: Error, Equatable, Sendable {
    let stderr: String
    let hint: KnownHostsHint?

    /// `nil` unless `transport` is `ssh` and its child exited 255 before any SRUI byte. Only the
    /// exit itself is the trigger; the hint is computed from local files by `lookup`.
    static func check(_ transport: SSHTransport?, lookup: any KnownHostsLookup) async -> SSHFailedBeforeStream? {
        guard let transport, let local = await transport.localFailureBeforeStream() else {
            return nil
        }
        let hint = await lookup.hint(for: transport.configuration)
        return SSHFailedBeforeStream(stderr: local.stderr, hint: hint)
    }
}

protocol ConnectionAttempt: Sendable {
    var events: AsyncStream<ConnectionAttemptEvent> { get }
    func start() async throws
    func stop() async
}

/// Shows a connection's alert on one of its session's windows (PX-073-G07).
@MainActor
protocol SessionWindowAlertPresenting: AnyObject {
    /// Shows `alert` attached to `window`. Returns `false` if this host puts no window on screen,
    /// and the manager then shows the alert on the Connections window. Calls `interrupted` if the
    /// window closes (a remount rebuilds it) before the user dismissed the alert.
    func present(
        _ alert: ConnectionAlert,
        on window: NSWindow,
        interrupted: @escaping @MainActor () -> Void
    ) -> Bool
}

/// The production presenter: an informational sheet on the session window, brought front.
@MainActor
final class SheetSessionWindowAlertPresenter: SessionWindowAlertPresenting {
    /// One sheet's state, shared by its completion and its parent window's close observer.
    @MainActor
    private final class Sheet {
        var observer: NSObjectProtocol?
        var finished = false

        func finish() -> Bool {
            guard !finished else { return false }
            finished = true
            if let observer {
                NotificationCenter.default.removeObserver(observer)
            }
            observer = nil
            return true
        }
    }

    func present(
        _ alert: ConnectionAlert,
        on window: NSWindow,
        interrupted: @escaping @MainActor () -> Void
    ) -> Bool {
        // A host that declared no UI (a test runner) gets no sheet: its surfaces are concealed.
        guard SurfacePresentation.forHostApplication() == .onScreen else { return false }
        let panel = NSAlert()
        panel.alertStyle = .informational
        panel.messageText = alert.title
        panel.informativeText = alert.message
        panel.addButton(withTitle: "OK")
        let sheet = Sheet()
        sheet.observer = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: window,
            queue: .main
        ) { _ in
            MainActor.assumeIsolated {
                guard sheet.finish() else { return }
                window.endSheet(panel.window)
                interrupted()
            }
        }
        // Not while the user is in another session's window: the sheet waits on its own.
        if !SurfacePresentation.takesKeyFromAnotherSession(own: [window]) {
            window.makeKeyAndOrderFront(nil)
        }
        panel.beginSheetModal(for: window) { _ in
            _ = sheet.finish()
        }
        return true
    }
}

@MainActor
final class ConnectionSessionContext {
    let applier = TransactionApplier()
    let outbox = EventOutbox()
    let resourceCache = ResourceCache()
    let transactionIngressGate = TransactionIngressGate()
    let continuityContext = SessionContinuityContext()
    let renderer = AppKitRenderer()
    var hasStartedAttempt = false
    /// Whether a session has ever been ready in this context (PX-024 round 2). Only then are its
    /// replica and outbox this process's own continuity checkpoint (§18, warm reconnect), so only
    /// then does a reconnect send `CLIENT_RESUME`. A context without one (a cold relaunch, or
    /// attempts that never became ready) attaches with `CLIENT_HELLO`, whose WELCOME catch-up
    /// snapshot is applied before ready, as for any fresh attach.
    private(set) var hasBeenReady = false

    /// The controller of the attempt now running on this context, for the local export command
    /// (PX-094). Weak: the attempt owns it.
    weak var controller: SessionController?

    /// The saved entry whose session this context holds, for its windows' identity line (PX-095).
    /// Its label and endpoint never change for one entry; its session ID is not read from here.
    var identifiedConnection: SavedConnection?
    /// The session incarnation (`session_id`, §17) whose replica this context holds, as the
    /// transport reported it at ready or at a REPLACED decision, `nil` before either. Held as
    /// reported (cut to one scalar past `maximumShownSessionIDLength`, so an over-long ID stays
    /// over-long and bounded); `ConnectionManager.shownSessionID` decides whether it is shown.
    var incarnation: String?

    /// The identity line every window of this context shows (PX-095), or `nil` without an entry.
    var windowIdentity: SessionWindowIdentity? {
        identifiedConnection.map { ConnectionManager.sessionWindowIdentity(for: $0, incarnation: incarnation) }
    }

    /// A session has been ready here and its replica still holds a committed revision: the
    /// process-local continuity checkpoint a `CLIENT_RESUME` stands on (§18, PX-024 round 3).
    var hasCommittedReplica: Bool {
        hasBeenReady && applier.lastAppliedRevision > .initial
    }

    /// A session was ready here, but its replica has since been discarded (a REPLACED decision
    /// whose snapshot never arrived). Its outbox identity is bound to a session whose frontier the
    /// client no longer holds a replica for, so the next attempt starts from a fresh context, as a
    /// cold relaunch does: a new identity, frontier 0, and `CLIENT_HELLO` (PX-024 round 3).
    var needsFreshContext: Bool {
        hasBeenReady && applier.lastAppliedRevision == .initial
    }

    private var revisionReadySessionID: String?

    func invalidatePersistableRevision() {
        revisionReadySessionID = nil
    }

    func markPersistableRevisionReady(for sessionID: String) {
        revisionReadySessionID = sessionID
        hasBeenReady = true
    }

    func persistableRevision(for sessionID: String?) -> UInt64? {
        guard let sessionID, revisionReadySessionID == sessionID else {
            return nil
        }
        return applier.lastAppliedRevision.value
    }
}

@MainActor
struct ConnectionAttemptRequest {
    let connection: SavedConnection
    let configuration: SSHConfiguration
    let context: ConnectionSessionContext
    let isWarmReconnect: Bool
    /// The profiles the attempt's `CLIENT_HELLO` and `CLIENT_RESUME` offer (§15): the manager's,
    /// so a profile declined at launch (PX-073-G05) is declined by every attempt.
    var clientCapabilities: CapabilitySet = ClientProfileOffer.implemented

    /// The saved session this attempt reattaches to, if any.
    var requestedSessionID: String? {
        connection.sessionID
    }

    /// The session ID the controller resumes (`CLIENT_RESUME`), or `nil` for `CLIENT_HELLO`.
    ///
    /// PX-024 round 2: a saved session is resumed only from a context that has been ready, where
    /// a real committed replica and its outbox exist. Without one, `RESUME_OK` would replay from
    /// revision 1 after a `ready` emitted at revision 0, so the window would read as live over an
    /// empty, then historical, replica; `ServerResumeOk` carries no replay target to wait for.
    /// The documented attach path is used instead (§18 allows, not requires, the cold resume):
    /// HELLO with the fresh identity, ready only after the WELCOME snapshot. A different session
    /// in the WELCOME is reported as a replacement of the saved one.
    ///
    /// PX-024 round 3: "has been ready" alone is not enough. A REPLACED decision discards the
    /// replica (revision 0) and, if the transport then drops before the replacement's snapshot,
    /// a revision-0 resume would hit the same ready-before-replay gap. So a resume also needs a
    /// committed replica (`hasCommittedReplica`); `beginAttempt` gives such an emptied context a
    /// fresh one first (`needsFreshContext`).
    var resumeSessionID: String? {
        context.hasCommittedReplica ? connection.sessionID : nil
    }

    var resumeRevision: UInt64 {
        context.applier.lastAppliedRevision.value
    }
}

typealias ConnectionAttemptFactory = @MainActor (ConnectionAttemptRequest) -> any ConnectionAttempt

private actor SessionControllerConnectionAttempt: ConnectionAttempt {
    nonisolated let events: AsyncStream<ConnectionAttemptEvent>

    private let continuation: AsyncStream<ConnectionAttemptEvent>.Continuation
    private let controller: SessionController
    /// The transport when it is `ssh`: its exit before the stream triggers the known_hosts hint.
    private let sshTransport: SSHTransport?
    private let knownHostsLookup: any KnownHostsLookup
    /// The saved session a `CLIENT_HELLO` attach stands in for (PX-024 round 2), or `nil`.
    private let rememberedSessionID: String?
    private var forwardingTask: Task<Void, Never>?
    private var stopTask: Task<Void, Never>?

    init(
        controller: SessionController,
        sshTransport: SSHTransport?,
        knownHostsLookup: any KnownHostsLookup,
        rememberedSessionID: String? = nil
    ) {
        self.rememberedSessionID = rememberedSessionID
        let pair = AsyncStream.makeStream(
            of: ConnectionAttemptEvent.self,
            bufferingPolicy: .bufferingNewest(16)
        )
        self.events = pair.stream
        self.continuation = pair.continuation
        self.controller = controller
        self.sshTransport = sshTransport
        self.knownHostsLookup = knownHostsLookup
    }

    func start() async throws {
        try Task.checkCancellation()
        guard forwardingTask == nil else { return }

        let lifecycleEvents = controller.lifecycleEvents
        let sshTransport = self.sshTransport
        let knownHostsLookup = self.knownHostsLookup
        let continuation = self.continuation
        let remembered = self.rememberedSessionID
        forwardingTask = Task {
            // A HELLO attach of a remembered session: the server attaches this client to the one
            // session it serves. A different ID is a replacement of the saved one, reported as
            // such before its snapshot is ready, exactly as a REPLACED resume decision is (§18).
            var attached = false
            func attach(_ sessionID: String) -> Bool {
                defer { attached = true }
                guard !attached, let remembered, remembered != sessionID else { return false }
                continuation.yield(.replaced(previousSessionID: remembered, newSessionID: sessionID))
                return true
            }
            lifecycleLoop: for await event in lifecycleEvents {
                switch event {
                case .connecting:
                    continuation.yield(.connecting)
                case .resynchronizing(let resynchronization):
                    switch resynchronization {
                    case .fresh(let sessionID):
                        if !attach(sessionID) {
                            continuation.yield(.resynchronizing)
                        }
                    case .sameSession(_):
                        continuation.yield(.resynchronizing)
                    case .replaced(let previousSessionID, let newSessionID):
                        attached = true
                        continuation.yield(.replaced(
                            previousSessionID: previousSessionID,
                            newSessionID: newSessionID
                        ))
                    }
                case .ready(let sessionID, let revision):
                    _ = attach(sessionID)
                    continuation.yield(.ready(sessionID: sessionID, revision: revision))
                case .failed(let failure):
                    if let local = await SSHFailedBeforeStream.check(sshTransport, lookup: knownHostsLookup) {
                        continuation.yield(.sshFailedBeforeStream(stderr: local.stderr, hint: local.hint))
                    } else {
                        continuation.yield(.failed(failure.description))
                    }
                case .stopped:
                    continuation.yield(.stopped)
                    break lifecycleLoop
                }
            }
            continuation.finish()
        }

        try Task.checkCancellation()
        do {
            try await controller.start()
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            if let local = await SSHFailedBeforeStream.check(sshTransport, lookup: knownHostsLookup) {
                throw local
            }
            throw error
        }
    }

    /// Stops the controller once; every caller awaits that same stop to its end.
    ///
    /// `SessionController.stop()` returns at once while another stop is running, and `shutdown()`
    /// stops attempts concurrently with their own `runAttempt` tail. Without one shared stop, the
    /// tail could return from `stop()` while the controller still renders, and close a dropped
    /// context's windows before a render in flight reopens them (PX-022-G01).
    func stop() async {
        if stopTask == nil {
            stopTask = Task { await self.performStop() }
        }
        await stopTask?.value
    }

    private func performStop() async {
        await controller.stop()
        let forwardingTask = self.forwardingTask
        forwardingTask?.cancel()
        continuation.finish()
        await forwardingTask?.value
        self.forwardingTask = nil
    }
}

@MainActor
@Observable
public final class ConnectionManager {
    public private(set) var entries: [SavedConnection] = []
    public private(set) var statuses: [SavedConnection.ID: ConnectionStatus] = [:]
    public private(set) var alert: ConnectionAlert?
    /// Why each connection's transport was lost after its session had been ready (PX-073-G07),
    /// shown in its Connections row instead of an alert. Cleared by its next attempt, `remove`,
    /// and `load`; at most one entry per saved connection.
    public private(set) var lostConnectionReasons: [SavedConnection.ID: String] = [:]

    @ObservationIgnored private let store: SavedConnectionStore
    @ObservationIgnored private let attemptFactory: ConnectionAttemptFactory
    @ObservationIgnored private let sessionWindowAlertPresenter: any SessionWindowAlertPresenting
    /// A "Session Replaced" alert waiting for the replacement's window (PX-073-G07), per saved
    /// connection. Shown on that window at ready, or on the Connections window when the attempt
    /// fails or stops first; dropped with the connection's context, its removal and shutdown.
    /// Observed (not shown anywhere) so a test can wait for it.
    private var pendingWindowAlerts: [SavedConnection.ID: ConnectionAlert] = [:]
    /// Attempt tokens whose session has been ready (PX-073-G07): their transport's end is a loss,
    /// not a failed Connect. Each leaves with its attempt in the `runAttempt` tail.
    @ObservationIgnored private var establishedTokens: Set<UInt64> = []
    /// What every attempt offers (§15); `ClientProfileOffer.implemented` unless the launch declined
    /// an optional profile (PX-073-G05).
    @ObservationIgnored let clientCapabilities: CapabilitySet
    @ObservationIgnored private var contexts: [SavedConnection.ID: ConnectionSessionContext] = [:]
    @ObservationIgnored private var activeTokens: [SavedConnection.ID: UInt64] = [:]
    @ObservationIgnored private var attemptsByToken: [UInt64: any ConnectionAttempt] = [:]
    @ObservationIgnored private var tasksByToken: [UInt64: Task<Void, Never>] = [:]
    @ObservationIgnored private var pendingFirstSuccess: Set<SavedConnection.ID> = []
    @ObservationIgnored private var persistenceTail: Task<String?, Never>?
    @ObservationIgnored private var nextAttemptToken: UInt64 = 0
    @ObservationIgnored private var isShuttingDown = false
    @ObservationIgnored private var exportInProgress = false

    /// `clientCapabilities` is the offer of every attempt; build it with
    /// `ClientProfileOffer.fromLaunchArguments` so a declined profile is refused when it cannot be
    /// honoured (PX-073-G05). The default offers every profile this client implements.
    public init(
        store: SavedConnectionStore = SavedConnectionStore(),
        clientCapabilities: CapabilitySet = ClientProfileOffer.implemented
    ) {
        self.store = store
        self.clientCapabilities = clientCapabilities
        self.attemptFactory = { request in
            Self.makeSessionControllerAttempt(
                request: request,
                transport: SSHTransport(configuration: request.configuration)
            )
        }
        self.sessionWindowAlertPresenter = SheetSessionWindowAlertPresenter()
        self.windowFrameDefaults = .standard
    }

    /// Where each saved connection's window frames are kept across launches (PX-073-G15;
    /// `SurfaceFrameStore`), keyed by the saved entry's own `id`: stable across launches and
    /// never a host, an account or a session id. The application keeps them in its standard
    /// defaults; a manager built with an attempt factory (tests) keeps none unless it is given
    /// a suite. A removed entry's frames are deleted with it.
    @ObservationIgnored public var windowFrameDefaults: UserDefaults?

    init(
        store: SavedConnectionStore,
        clientCapabilities: CapabilitySet = ClientProfileOffer.implemented,
        sessionWindowAlertPresenter: (any SessionWindowAlertPresenting)? = nil,
        attemptFactory: @escaping ConnectionAttemptFactory
    ) {
        self.store = store
        self.clientCapabilities = clientCapabilities
        self.attemptFactory = attemptFactory
        self.sessionWindowAlertPresenter = sessionWindowAlertPresenter ?? SheetSessionWindowAlertPresenter()
    }

    public func load() async {
        guard isShuttingDown == false else { return }
        do {
            let loaded = try await store.load()
            entries = loaded
            var initialStatuses: [SavedConnection.ID: ConnectionStatus] = [:]
            for entry in loaded {
                initialStatuses[entry.id] = .unknown
            }
            statuses = initialStatuses
            lostConnectionReasons = [:]
            alert = nil
        } catch {
            entries = []
            statuses = [:]
            presentAlert(ConnectionAlert(
                kind: .persistenceFailed,
                title: "Couldn’t Load Connections",
                message: String(describing: error)
            ))
        }
    }

    public func status(for connectionID: SavedConnection.ID) -> ConnectionStatus {
        statuses[connectionID] ?? .unknown
    }

    public func dismissAlert() {
        alert = nil
    }

    private func presentAlert(_ candidate: ConnectionAlert) {
        guard let current = alert, current.kind == .sessionReplaced else {
            alert = candidate
            return
        }

        let detail: String
        if candidate.kind == .connectionFailed,
           candidate.connectionID == current.connectionID {
            detail = "The replacement connection then failed: \(candidate.message)"
        } else if let other = candidate.connectionID,
                  other != current.connectionID,
                  let name = endpointName(for: other) {
            // PX-095: another connection's alert, folded into this one, says whose it is.
            detail = "\(candidate.title) (\(name)): \(candidate.message)"
        } else {
            detail = "\(candidate.title): \(candidate.message)"
        }
        alert = ConnectionAlert(
            id: current.id,
            kind: .sessionReplaced,
            connectionID: current.connectionID,
            title: current.title,
            message: "\(current.message)\n\n\(detail)"
        )
    }

    @discardableResult
    public func connect(_ draft: ConnectDraft) -> SavedConnection.ID? {
        guard isShuttingDown == false else { return nil }
        guard let connection = draft.savedConnection else {
            presentAlert(ConnectionAlert(
                kind: .invalidInput,
                connectionID: draft.id,
                title: "Can’t Connect",
                message: draft.validationMessage ?? "The connection details are invalid."
            ))
            return nil
        }
        guard entries.contains(where: { $0.id == connection.id }) == false else {
            presentAlert(ConnectionAlert(
                kind: .invalidInput,
                connectionID: connection.id,
                title: "Can’t Connect",
                message: "A saved connection with this identifier already exists."
            ))
            return nil
        }

        entries.append(connection)
        statuses[connection.id] = .unknown
        pendingFirstSuccess.insert(connection.id)
        beginAttempt(for: connection)
        return connection.id
    }

    public func connect(id connectionID: SavedConnection.ID) {
        guard isShuttingDown == false else { return }
        guard let connection = entries.first(where: { $0.id == connectionID }) else {
            presentAlert(ConnectionAlert(
                kind: .invalidInput,
                connectionID: connectionID,
                title: "Can’t Connect",
                message: "This saved connection no longer exists."
            ))
            return
        }
        // The saved-connections file is local input that a cold launch connects from without the
        // form, so it passes the same endpoint validation before it can become `ssh` argv (PX-023).
        if let error = ConnectionEndpoint.validate(
            savedHost: connection.host,
            user: connection.user,
            port: connection.port
        ) {
            presentAlert(ConnectionAlert(
                kind: .invalidInput,
                connectionID: connectionID,
                title: "Can’t Connect",
                message: "This saved connection’s endpoint is invalid: \(error.description) Remove it and add it again."
            ))
            return
        }
        beginAttempt(for: connection)
    }

    @discardableResult
    public func open(id connectionID: SavedConnection.ID) -> Bool {
        guard isShuttingDown == false,
              statuses[connectionID] == .connected,
              let context = contexts[connectionID] else {
            return false
        }

        context.renderer.bringWindowsToFront()
        return true
    }

    public func remove(id connectionID: SavedConnection.ID) {
        guard isShuttingDown == false else { return }
        guard entries.contains(where: { $0.id == connectionID }) else { return }

        entries.removeAll(where: { $0.id == connectionID })
        statuses.removeValue(forKey: connectionID)
        pendingFirstSuccess.remove(connectionID)
        lostConnectionReasons.removeValue(forKey: connectionID)
        pendingWindowAlerts.removeValue(forKey: connectionID)
        if activeTokens[connectionID] == nil {
            discardContext(for: connectionID)
        }
        // PX-073-G15: the removed entry's window frames go with it. A session still running keeps
        // its windows, and moving one must not write the entry again.
        contexts[connectionID]?.renderer.layoutRenderer.surfaceFrameStore = nil
        if let windowFrameDefaults {
            SurfaceFrameStore.removeAll(scope: connectionID.uuidString, from: windowFrameDefaults)
        }

        enqueueSave(entries) { [weak self] errorMessage in
            guard let self, let errorMessage else { return }
            self.presentAlert(ConnectionAlert(
                kind: .persistenceFailed,
                connectionID: connectionID,
                title: "Couldn’t Delete Connection",
                message: errorMessage
            ))
        }
    }

    public func shutdown() async {
        guard isShuttingDown == false else { return }
        isShuttingDown = true

        let tasks = Array(tasksByToken.values)
        let attempts = Array(attemptsByToken.values)
        for task in tasks {
            task.cancel()
        }

        await withTaskGroup(of: Void.self) { group in
            for attempt in attempts {
                group.addTask {
                    await attempt.stop()
                }
            }
        }
        for task in tasks {
            await task.value
        }

        tasksByToken.removeAll()
        attemptsByToken.removeAll()
        activeTokens.removeAll()
        establishedTokens.removeAll()
        pendingWindowAlerts.removeAll()

        let neverConnected = pendingFirstSuccess
        pendingFirstSuccess.removeAll()
        entries.removeAll { neverConnected.contains($0.id) }
        for connectionID in neverConnected {
            statuses.removeValue(forKey: connectionID)
            discardContext(for: connectionID)
        }

        for index in entries.indices {
            if let context = contexts[entries[index].id],
               let revision = context.persistableRevision(
                   for: entries[index].sessionID
               ) {
                entries[index].lastKnownRevision = revision
            }
            setStatus(
                .disconnected(resumeAvailable: entries[index].sessionID != nil),
                for: entries[index].id
            )
        }

        if let errorMessage = await save(entries) {
            presentAlert(ConnectionAlert(
                kind: .persistenceFailed,
                title: "Couldn’t Save Connections",
                message: errorMessage
            ))
        }
    }

    /// `configureController` lets tests install `SessionController` interceptors before start.
    static func makeSessionControllerAttempt(
        request: ConnectionAttemptRequest,
        transport: any Transport,
        knownHostsLookup: any KnownHostsLookup = SSHKnownHostsLookup(),
        configureController: ((SessionController) -> Void)? = nil
    ) -> any ConnectionAttempt {
        let controller = SessionController(
            transport: transport,
            applier: request.context.applier,
            outbox: request.context.outbox,
            renderer: request.context.renderer,
            resourceCache: request.context.resourceCache,
            sessionId: request.resumeSessionID,
            clientCapabilities: request.clientCapabilities,
            continuityContext: request.context.continuityContext,
            transactionIngressGate: request.context.transactionIngressGate
        )
        controller.attachRenderer(request.context.renderer)
        request.context.controller = controller
        configureController?(controller)
        return SessionControllerConnectionAttempt(
            controller: controller,
            sshTransport: transport as? SSHTransport,
            knownHostsLookup: knownHostsLookup,
            rememberedSessionID: request.resumeSessionID == nil ? request.requestedSessionID : nil
        )
    }

    /// The one SSH configuration every connection uses, whatever application serves the remote
    /// `srui` subsystem (PX-023: counter and srtop alike). The remote app never chooses any of it.
    /// Identity, agent and known_hosts are the user's own OpenSSH setup (§19.1); host keys are
    /// checked strictly and never prompted for, so an unknown or changed key fails the attempt.
    nonisolated static func sshConfiguration(for connection: SavedConnection) -> SSHConfiguration {
        SSHConfiguration(
            host: connection.host,
            port: connection.port,
            user: connection.user,
            subsystem: "srui",
            identityFile: nil,
            knownHostsFile: nil,
            strictHostKeyChecking: .yes,
            batchMode: true,
            connectTimeout: 30,
            extraOptions: [:],
            sshBinaryPath: "/usr/bin/ssh"
        )
    }

    private func beginAttempt(for connection: SavedConnection) {
        precondition(nextAttemptToken < UInt64.max, "ConnectionManager attempt token exhausted")
        nextAttemptToken += 1
        let token = nextAttemptToken
        let previousToken = activeTokens[connection.id]

        let context: ConnectionSessionContext
        if let existing = contexts[connection.id], existing.needsFreshContext == false {
            context = existing
        } else {
            // An emptied context is dropped like any other (its windows close); an attempt still
            // running on it is superseded below and closes them again in its `runAttempt` tail.
            let created = ConnectionSessionContext()
            if let emptied = contexts.removeValue(forKey: connection.id) {
                closeWindows(of: emptied)
                // PX-073-G07: the same saved entry's windows open where they were.
                created.renderer.layoutRenderer.adoptLocalWindowPresentation(
                    emptied.renderer.layoutRenderer.localWindowPresentation
                )
            }
            contexts[connection.id] = created
            context = created
        }
        // PX-073-G15: this entry's windows reopen at the frames the user last gave them.
        context.renderer.layoutRenderer.surfaceFrameStore = windowFrameDefaults.map {
            SurfaceFrameStore(defaults: $0, scope: connection.id.uuidString)
        }
        lostConnectionReasons.removeValue(forKey: connection.id)
        // PX-095: the context's windows name this entry's host, account and incarnation.
        context.identifiedConnection = connection
        context.renderer.setSessionWindowIdentity(context.windowIdentity)

        let configuration = Self.sshConfiguration(for: connection)
        let request = ConnectionAttemptRequest(
            connection: connection,
            configuration: configuration,
            context: context,
            isWarmReconnect: context.hasStartedAttempt,
            clientCapabilities: clientCapabilities
        )
        context.hasStartedAttempt = true

        let attempt = attemptFactory(request)
        activeTokens[connection.id] = token
        if let previousToken {
            tasksByToken[previousToken]?.cancel()
        }
        attemptsByToken[token] = attempt
        setStatus(.connecting, for: connection.id)
        // PX-095: a new attempt dismisses only its own connection's alert (or one that names no
        // connection), never another host's; a replacement disclosure stays until dismissed.
        if let current = alert, current.kind != .sessionReplaced,
           current.connectionID == nil || current.connectionID == connection.id {
            alert = nil
        }

        let task = Task { [weak self] in
            guard let self else {
                await attempt.stop()
                return
            }
            await self.runAttempt(
                attempt,
                connectionID: connection.id,
                token: token,
                context: context
            )
        }
        tasksByToken[token] = task
    }

    private func runAttempt(
        _ attempt: any ConnectionAttempt,
        connectionID: SavedConnection.ID,
        token: UInt64,
        context: ConnectionSessionContext
    ) async {
        var handledTerminalEvent = false

        do {
            guard activeTokens[connectionID] == token else {
                throw CancellationError()
            }
            try Task.checkCancellation()
            try await attempt.start()
            try Task.checkCancellation()

            for await event in attempt.events {
                try Task.checkCancellation()
                if await handle(
                    event,
                    connectionID: connectionID,
                    token: token
                ) {
                    handledTerminalEvent = true
                    break
                }
            }
        } catch is CancellationError {
            // Supersession and application shutdown are ordinary ownership transitions.
        } catch let local as SSHFailedBeforeStream {
            handledTerminalEvent = await recordFailure(
                local.stderr,
                connectionID: connectionID,
                token: token,
                sshHint: .some(local.hint)
            )
        } catch {
            handledTerminalEvent = await recordFailure(
                String(describing: error),
                connectionID: connectionID,
                token: token
            )
        }

        if handledTerminalEvent == false,
           Task.isCancelled == false,
           activeTokens[connectionID] == token {
            await recordStopped(connectionID: connectionID, token: token)
        }

        await attempt.stop()
        attemptsByToken.removeValue(forKey: token)
        tasksByToken.removeValue(forKey: token)
        establishedTokens.remove(token)
        if activeTokens[connectionID] == token {
            activeTokens.removeValue(forKey: connectionID)
            if entries.contains(where: { $0.id == connectionID }) == false {
                discardContext(for: connectionID)
            }
        }
        // Only now can this attempt's controller no longer render into `context` (`stop()` is
        // shared, so it returns only once the controller has finished stopping): a render already
        // in flight when the session failed may have reopened windows `discardContext` closed
        // (PX-022-G01). So a context the manager no longer owns closes its windows again here.
        if contexts[connectionID] !== context {
            closeWindows(of: context)
        }
    }

    private func handle(
        _ event: ConnectionAttemptEvent,
        connectionID: SavedConnection.ID,
        token: UInt64
    ) async -> Bool {
        guard activeTokens[connectionID] == token else { return true }
        guard let index = entries.firstIndex(where: { $0.id == connectionID }) else {
            // A removed entry's session keeps running until its transport ends, and its windows
            // stay open until then, so they keep following the transport (PX-022-G01). When it
            // ends, nothing will reconnect it: its windows close at once, not after the stop
            // (they would read as live meanwhile), and the `runAttempt` tail closes them again.
            switch event {
            case .failed, .sshFailedBeforeStream, .stopped:
                discardContext(for: connectionID)
                return true
            case .connecting:
                showWindowStatus(.connecting, for: connectionID)
                return false
            case .resynchronizing:
                showWindowStatus(.resynchronizing, for: connectionID)
                return false
            case .replaced(_, let newSessionID):
                showIncarnation(newSessionID, for: connectionID)
                showWindowStatus(.resynchronizing, for: connectionID, replaced: true)
                return false
            case .ready(let sessionID, _):
                showIncarnation(sessionID, for: connectionID)
                showWindowStatus(.connected, for: connectionID)
                return false
            }
        }

        switch event {
        case .connecting:
            setStatus(.connecting, for: connectionID)
            return false

        case .resynchronizing:
            contexts[connectionID]?.invalidatePersistableRevision()
            setStatus(.resynchronizing, for: connectionID)
            return false

        case .replaced(let previousSessionID, let newSessionID):
            contexts[connectionID]?.invalidatePersistableRevision()
            // A server-reported ID is stored and shown only if it passes the saved file's rule.
            let replacement = SavedConnection.validSessionID(newSessionID)
            entries[index].sessionID = replacement
            entries[index].lastKnownRevision = 0
            showIncarnation(newSessionID, for: connectionID)
            setStatus(.resynchronizing, for: connectionID, replaced: true)
            let endpoint = ConnectionEndpoint.displayString(
                host: entries[index].host,
                port: entries[index].port,
                user: entries[index].user
            )
            let persistenceError = await save(entries)
            guard activeTokens[connectionID] == token else { return true }

            // Shown only as a strict token (PX-095 round 1): the message names the endpoint, and
            // a server-chosen ID must not be able to name another one after it.
            let newName = Self.shownSessionID(newSessionID) ?? "a session with an invalid ID"
            var message: String
            if let previous = previousSessionID.flatMap(Self.shownSessionID) {
                message = "Remote session \(previous) on \(endpoint) was replaced by \(newName). "
            } else {
                message = "The saved remote session on \(endpoint) was replaced by \(newName). "
            }
            message += "SRUI is rebuilding from authoritative state."
            if let persistenceError {
                message += "\n\nThe replacement could not be saved: \(persistenceError)"
            }
            // PX-073-G07: shown on the replacement's window once it is ready, not now on the
            // Connections window, which that window would then cover. A later replacement before
            // ready supersedes it; its message names the incarnation it replaced.
            pendingWindowAlerts[connectionID] = ConnectionAlert(
                kind: .sessionReplaced,
                connectionID: connectionID,
                title: "Session Replaced",
                message: message
            )
            return false

        case .ready(let sessionID, let revision):
            let stored = SavedConnection.validSessionID(sessionID)
            entries[index].sessionID = stored
            entries[index].lastKnownRevision = stored == nil ? 0 : revision
            contexts[connectionID]?.markPersistableRevisionReady(for: sessionID)
            pendingFirstSuccess.remove(connectionID)
            establishedTokens.insert(token)
            showIncarnation(sessionID, for: connectionID)
            setStatus(.connected, for: connectionID)
            presentPendingWindowAlert(for: connectionID)
            let persistenceError = await save(entries)
            guard activeTokens[connectionID] == token else { return true }
            if let persistenceError {
                presentAlert(ConnectionAlert(
                    kind: .persistenceFailed,
                    connectionID: connectionID,
                    title: "Couldn’t Save Connection",
                    message: persistenceError
                ))
            }
            return false

        case .failed(let message):
            return await recordFailure(
                message,
                connectionID: connectionID,
                token: token
            )

        case .sshFailedBeforeStream(let stderr, let hint):
            return await recordFailure(
                stderr,
                connectionID: connectionID,
                token: token,
                sshHint: .some(hint)
            )

        case .stopped:
            await recordStopped(connectionID: connectionID, token: token)
            return true
        }
    }

    @discardableResult
    private func recordFailure(
        _ message: String,
        connectionID: SavedConnection.ID,
        token: UInt64,
        sshHint: KnownHostsHint?? = nil
) async -> Bool {
        guard activeTokens[connectionID] == token else { return true }

        // Read before `markDisconnected`, which forgets a draft that never connected. For an
        // `ssh` exit before the stream (`sshHint` set, its inner value possibly nil), `message` is
        // `ssh`'s stderr, quoted verbatim; nothing in it decides anything in the alert.
        let sshMessage = sshHint.map { hint in
            Self.sshFailureMessage(
                endpoint: entries.first(where: { $0.id == connectionID }).map {
                    ConnectionEndpoint.displayString(host: $0.host, port: $0.port, user: $0.user)
                },
                hint: hint,
                stderr: message
            )
        }

        let persistenceError = await markDisconnected(
            connectionID: connectionID,
            token: token
        )
        guard activeTokens[connectionID] == token else { return true }
        // A replacement disclosure still waiting for its window goes to the Connections window
        // first, so a failure of the replacement's catch-up folds into it.
        flushPendingWindowAlert(for: connectionID)

        // PX-073-G07: the transport of a session that was ready ended. Its windows already say so
        // in their subtitle; the Connections row says why. No modal alert: it would bring the
        // Connections window front and take focus from the window the user is reading.
        if establishedTokens.contains(token) {
            if entries.contains(where: { $0.id == connectionID }) {
                lostConnectionReasons[connectionID] = sshMessage ?? message
            }
            if let persistenceError {
                presentAlert(ConnectionAlert(
                    kind: .persistenceFailed,
                    connectionID: connectionID,
                    title: "Couldn’t Save Connection",
                    message: persistenceError
                ))
            }
            return true
        }

        var fullMessage = sshMessage ?? message
        if let persistenceError {
            fullMessage += "\n\nThe latest connection metadata could not be saved: \(persistenceError)"
        }
        presentAlert(ConnectionAlert(
            kind: .connectionFailed,
            connectionID: connectionID,
            title: "Connection Failed",
            message: fullMessage
        ))
        return true
    }

    /// The label above `ssh`'s quoted stderr: what follows is not SRUI's and may be the server's.
    nonisolated static let sshOutputLabel = "ssh reported (this text can include messages from the server):"

    /// The alert text for an `ssh` exit before the stream. Everything SRUI writes depends only on
    /// the endpoint and the local known_hosts hint; `stderr` is appended verbatim after the label.
    nonisolated static func sshFailureMessage(endpoint: String?, hint: KnownHostsHint?, stderr: String) -> String {
        var text = endpoint.map { "SRUI could not connect to \($0)." } ?? "SRUI could not connect."
        if let hint {
            text += "\n\n" + hint.text
        }
        return text + "\n\n" + sshOutputLabel + "\n" + stderr
    }

    private func recordStopped(
        connectionID: SavedConnection.ID,
        token: UInt64
    ) async {
        guard activeTokens[connectionID] == token else { return }
        let persistenceError = await markDisconnected(
            connectionID: connectionID,
            token: token
        )
        guard activeTokens[connectionID] == token else { return }
        flushPendingWindowAlert(for: connectionID)
        if let persistenceError {
            presentAlert(ConnectionAlert(
                kind: .persistenceFailed,
                connectionID: connectionID,
                title: "Couldn’t Save Connection",
                message: persistenceError
            ))
        }
    }

    private func markDisconnected(
        connectionID: SavedConnection.ID,
        token: UInt64
    ) async -> String? {
        guard activeTokens[connectionID] == token else { return nil }
        guard let index = entries.firstIndex(where: { $0.id == connectionID }) else {
            // The entry was removed while its session ran: the session has now ended, so its
            // windows close at once (PX-022-G01).
            discardContext(for: connectionID)
            return nil
        }

        let wasPending = pendingFirstSuccess.remove(connectionID) != nil
        if wasPending {
            entries.remove(at: index)
            statuses.removeValue(forKey: connectionID)
            discardContext(for: connectionID)
        } else {
            if let context = contexts[connectionID],
               let revision = context.persistableRevision(
                   for: entries[index].sessionID
               ) {
                entries[index].lastKnownRevision = revision
            }
            setStatus(
                .disconnected(resumeAvailable: entries[index].sessionID != nil),
                for: connectionID
            )
        }
        return await save(entries)
    }

    /// Records a connection's status and puts the matching client-owned chrome on every window of
    /// its session (PX-022-G01). Callers have already established that they speak for the current
    /// attempt generation (the `activeTokens` checks), so a superseded attempt's late outcome never
    /// reaches either one (§18, generation-bound resume attempts).
    private func setStatus(
        _ status: ConnectionStatus,
        for connectionID: SavedConnection.ID,
        replaced: Bool = false
    ) {
        statuses[connectionID] = status
        showWindowStatus(status, for: connectionID, replaced: replaced)
    }

    /// Puts the chrome for `status` on every window of the connection's session, if it still has
    /// a context. Used directly only for a removed entry whose attempt is still running: it has no
    /// row status any more, but its windows are still on screen (PX-022-G01).
    ///
    /// N is the applier's `lastAppliedRevision` when the transition happens, not a rendered
    /// revision: it can briefly lead or trail what the window draws, but every non-live state says
    /// `(stale)`, so live data is never claimed.
    private func showWindowStatus(
        _ status: ConnectionStatus,
        for connectionID: SavedConnection.ID,
        replaced: Bool = false
    ) {
        guard let context = contexts[connectionID] else { return }
        context.renderer.setSessionWindowStatus(
            replaced
                ? ConnectionStatus.sessionReplacedWindowStatus
                : status.sessionWindowStatus(
                    lastAppliedRevision: context.applier.lastAppliedRevision.value
                )
        )
    }

    /// Records the incarnation whose replica the connection's context now holds (the transport's
    /// ready, or a REPLACED decision) and puts it on every window's identity line (PX-095). Callers
    /// speak for the current attempt generation, as for `setStatus`.
    private func showIncarnation(_ sessionID: String, for connectionID: SavedConnection.ID) {
        guard let context = contexts[connectionID] else { return }
        context.incarnation = String(sessionID.unicodeScalars.prefix(Self.maximumShownSessionIDLength + 1))
        context.renderer.setSessionWindowIdentity(context.windowIdentity)
    }

    /// The longest session ID a window or alert shows (PX-095 round 1). `srui-sessiond` (and so
    /// srtop) mints 32 lowercase hex characters (`mint_session_id`); 64 leaves room for another
    /// server's UUID string or prefixed token.
    nonisolated static let maximumShownSessionIDLength = 64

    /// `id` if it may be shown next to an endpoint, else `nil` (PX-095 round 1): 1 to
    /// `maximumShownSessionIDLength` ASCII letters, digits, `.`, `_` or `-`. The session ID is
    /// server-chosen and `SavedConnection.validSessionID` admits spaces, `·`, quotes and `@`, so
    /// an ID such as `x · saved as “prod” · root@host-b:22` could make the rest of the line read
    /// as another host; this charset can name no endpoint, label or separator, and has no
    /// lookalike or invisible scalar. Storage keeps the looser rule; only display is strict.
    nonisolated static func shownSessionID(_ id: String) -> String? {
        guard (1...maximumShownSessionIDLength).contains(id.unicodeScalars.count),
              id.unicodeScalars.allSatisfy({ scalar in
                  switch scalar {
                  case "a"..."z", "A"..."Z", "0"..."9", ".", "_", "-": return true
                  default: return false
                  }
              }) else {
            return nil
        }
        return id
    }

    /// The identity line of a session's windows (PX-095): the endpoint the client itself connected
    /// to (account and host, and the port when one is set), the incarnation (`session_id`, §17)
    /// whose replica the windows show, and the entry's local name when it differs from the
    /// endpoint. The endpoint comes first: a local name is the user's free text and can look like
    /// another endpoint. Nothing in it comes from a server property; the session ID is the one the
    /// handshake attached to, shown only if `shownSessionID` admits it (otherwise `session with an
    /// invalid ID`). The local name is shown only if it passes the Connect form's rule
    /// (`ConnectionEndpoint.validate(label:)`: at most 128 scalars, no control, format or
    /// separator scalar), since the saved file is not checked for it on load. `groupIdentifier`
    /// is unique per saved entry, so no window tab group spans two connections.
    nonisolated static func sessionWindowIdentity(
        for connection: SavedConnection,
        incarnation: String?
    ) -> SessionWindowIdentity {
        let endpoint = ConnectionEndpoint.displayString(
            host: connection.host,
            port: connection.port,
            user: connection.user
        )
        let session = incarnation.map { reported in
            shownSessionID(reported).map { "session \($0)" } ?? "session with an invalid ID"
        } ?? "no session attached yet"
        var text = endpoint + " · " + session
        let label = ConnectionEndpoint.trimmed(connection.label)
        if label != endpoint, !label.isEmpty, ConnectionEndpoint.validate(label: label) == nil {
            text += " · saved as “\(label)”"
        }
        return SessionWindowIdentity(
            text: text,
            groupIdentifier: "org.srui.session.\(connection.id.uuidString)"
        )
    }

    /// Whether the local export command is running (PX-094); the File menu item is disabled then.
    public var isExporting: Bool { exportInProgress }

    /// Runs the local export command (PX-094) for the session whose window is `window`, one at a
    /// time. The source endpoint is the saved entry the client connected to, never a server claim.
    public func exportCollection(
        from window: NSWindow?,
        interaction: any CollectionExportInteraction
    ) async -> CollectionExportOutcome {
        guard !exportInProgress else { return .failed("An export is already running.") }
        guard let window,
              let context = contexts.values.first(where: { context in
                  context.renderer.registry.surfaceHandles.contains { $0.window === window }
              }),
              let controller = context.controller else {
            return .failed("Choose a window of a connected session first.")
        }
        exportInProgress = true
        defer { exportInProgress = false }
        let endpoint = context.identifiedConnection.map {
            ConnectionEndpoint.displayString(host: $0.host, port: $0.port, user: $0.user)
        }
        return await CollectionExportCommand.run(controller: controller, endpoint: endpoint, interaction: interaction)
    }

    /// The endpoint of a connection, for an alert that names it (PX-095), or `nil` if unknown.
    private func endpointName(for connectionID: SavedConnection.ID) -> String? {
        guard let connection = entries.first(where: { $0.id == connectionID })
            ?? contexts[connectionID]?.identifiedConnection else {
            return nil
        }
        return ConnectionEndpoint.displayString(
            host: connection.host,
            port: connection.port,
            user: connection.user
        )
    }

    /// Drops a session context and closes its windows.
    ///
    /// A dropped context is never reconnected or reopened: `connect` mints a fresh one and `open`
    /// needs one, and removing an entry only forgets it locally (D2 T38; the remote session lives
    /// on, §17). Its windows must not outlive it. AppKit keeps a shown `NSWindow` alive after its
    /// renderer is released, and nothing else would close it, so the window would stay on screen
    /// frozen, and with its status cleared it would read as a live session. The status is cleared
    /// at once so the renderer holds no transport claim. Pending text in those windows belongs to
    /// the dropped outbox and is not sent (§18.3 covers resume only).
    ///
    /// It runs as soon as nothing can bring the session back for that entry: a failed first
    /// connection, the end of a removed entry's session (its `.failed` or `.stopped`, or any
    /// failure reaching `markDisconnected`), `remove(id:)` with no attempt running, and drafts
    /// that never connected, at shutdown. The windows close at once, so none stays on screen
    /// without its status while the attempt finishes its save and stop. A render already in flight may reopen them after that (a
    /// first connection that fails mid-snapshot), so the attempt's `runAttempt` tail closes the
    /// windows of every context the manager no longer owns again, after its shared `stop()` has
    /// finished and the controller can no longer render.
    private func discardContext(for connectionID: SavedConnection.ID) {
        pendingWindowAlerts.removeValue(forKey: connectionID)
        guard let context = contexts.removeValue(forKey: connectionID) else { return }
        closeWindows(of: context)
    }

    /// Shows the connection's waiting "Session Replaced" alert on its session's frontmost window
    /// (PX-073-G07), or on the Connections window when the session has none on screen or the host
    /// shows no windows. If the window closes before the alert is dismissed (a remount rebuilds
    /// it), the alert waits again and goes to the rebuilt window.
    private func presentPendingWindowAlert(for connectionID: SavedConnection.ID) {
        guard let pending = pendingWindowAlerts.removeValue(forKey: connectionID) else { return }
        guard let context = contexts[connectionID],
              let window = Self.frontmostWindow(of: context),
              sessionWindowAlertPresenter.present(pending, on: window, interrupted: { [weak self] in
                  self?.windowAlertInterrupted(pending, for: connectionID)
              }) else {
            presentAlert(pending)
            return
        }
    }

    /// A sheet's window closed under it: show the alert again once the rebuild has finished (the
    /// remount that closed the window mounts its successor in the same main-actor turn).
    private func windowAlertInterrupted(_ alert: ConnectionAlert, for connectionID: SavedConnection.ID) {
        guard isShuttingDown == false, entries.contains(where: { $0.id == connectionID }) else { return }
        pendingWindowAlerts[connectionID] = alert
        Task { @MainActor [weak self] in
            self?.presentPendingWindowAlert(for: connectionID)
        }
    }

    /// Shows a waiting alert on the Connections window: its attempt ended before the window it
    /// waited for was ready.
    private func flushPendingWindowAlert(for connectionID: SavedConnection.ID) {
        if let pending = pendingWindowAlerts.removeValue(forKey: connectionID) {
            presentAlert(pending)
        }
    }

    /// The session's Surface window the user is looking at: the key one, else the frontmost in
    /// the window list, else any on screen; `nil` if none is.
    static func frontmostWindow(of context: ConnectionSessionContext) -> NSWindow? {
        let windows = context.renderer.registry.surfaceHandles.compactMap(\.window).filter(\.isVisible)
        if let key = windows.first(where: \.isKeyWindow) {
            return key
        }
        let ordered = NSApplication.shared.orderedWindows
        return ordered.first { candidate in windows.contains { $0 === candidate } } ?? windows.first
    }

    /// Closes every Surface window of a context the manager no longer owns, by mounting an empty
    /// store (`LayoutRenderer.tearDown`), as a REPLACED reset does. Idempotent.
    private func closeWindows(of context: ConnectionSessionContext) {
        context.renderer.setSessionWindowStatus(nil)
        guard context.renderer.registry.isEmpty == false else { return }
        // Mounting a store with no roots registers nothing, so it cannot throw.
        try? context.renderer.attach(store: SemanticStore())
    }

    @discardableResult
    private func enqueueSave(
        _ snapshot: [SavedConnection],
        completion: (@MainActor @Sendable (String?) -> Void)? = nil
    ) -> Task<String?, Never> {
        let pendingConnectionIDs = pendingFirstSuccess
        let persistableSnapshot = snapshot.filter {
            pendingConnectionIDs.contains($0.id) == false
        }
        let predecessor = persistenceTail
        let store = self.store

        let task = Task { @MainActor in
            _ = await predecessor?.value

            let errorMessage: String?
            do {
                try await store.save(persistableSnapshot)
                errorMessage = nil
            } catch {
                errorMessage = String(describing: error)
            }
            completion?(errorMessage)
            return errorMessage
        }
        persistenceTail = task
        return task
    }

    private func save(_ snapshot: [SavedConnection]) async -> String? {
        await enqueueSave(snapshot).value
    }

    func waitForPersistenceForTesting() async {
        _ = await persistenceTail?.value
    }

    func pendingWindowAlertForTesting(_ connectionID: SavedConnection.ID) -> ConnectionAlert? {
        pendingWindowAlerts[connectionID]
    }

    func hasActiveAttemptForTesting(_ connectionID: SavedConnection.ID) -> Bool {
        activeTokens[connectionID] != nil
    }

    var isShuttingDownForTesting: Bool {
        isShuttingDown
    }
}
