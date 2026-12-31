//
// ProcessExplorerDashboardGateTests.swift
// SRUITests
//
// PX-073-G02, the R-Dashboard release gate: dashboard.md section 11.3's evaluation tasks E1-E4,
// run through the in-process T35 automation driver (D1 section 22.9) against srtop
// `--live-source --dashboard` on an EC2 cloudbox (the section 11.1 "named VM"), over the real
// SSH subsystem, through a userspace TCP relay on this Mac that adds RTT, can cap bandwidth and
// cuts the transport (`srtop-demo tcp-relay`). The client is the unchanged generic client behind
// the real ConnectionManager, so the stale subtitle, resume, resynchronization and replacement
// are the ones a user sees (PX-022-G01, PX-095).
//
// Opt-in: `apps/srtop/rdash/gate.sh native` (or `matrix`) exports `PX073G02_*` and runs one configuration per
// invocation. Without them the suite is reported skipped, never passed. Every criterion is
// recorded (pass or fail, with its numbers) in one JSON file and one
// `PX-073-G02 gate evidence:` line, then asserted, so a failed threshold is visible and keeps
// the gate open. Workloads run in the box as its unprivileged `srui` account through
// `apps/srtop/rdash/box_helper.py`, bounded in time; the harness's reference values are its own
// reads of the box's /proc. Nothing here signals a process on this Mac but its own relay.
//
// Clocks: srtop stamps samples with the box's clock, and the helper logs workload transitions
// with the same clock, so those are compared directly. Mac-side instants (a relay cut, a
// reconnect) are moved onto the box clock by an offset measured over one persistent SSH
// session (`box_helper.py clock`), whose error is at most half that session's round trip.
//

import Accessibility
import AppKit
@testable import ConnectionManager
import Darwin
import Foundation
import Metrics
import Protocol
import RendererAppKit
import SemanticModel
@testable import Session
import Testing
import TransportSSH

// MARK: - Configuration

struct DashboardGateConfig: Sendable {
    enum ClientProfile: String, Sendable { case metrics, fallback }

    let cloudbox: String
    let box: String
    let host: String
    let key: String
    let knownHosts: String
    /// The second box, which sends the `net` workload to this one over the VPC.
    let peer: String?
    /// This box's private address, the `net` sender's destination.
    let privateIP: String?
    let relayBinary: String
    let rttMs: Int
    let rateBytesPerSecond: Int?
    let profile: ClientProfile
    let intervalMs: Int
    let tasks: Set<String>
    let evidence: URL
    let label: String
    /// The window size the tasks run in (`compact` or `wide`).
    let window: NSSize
    let windowName: String

    static func fromEnvironment() -> DashboardGateConfig? {
        let env = ProcessInfo.processInfo.environment
        guard let cloudbox = env["PX073G02_CLOUDBOX"], let box = env["PX073G02_BOX"],
              let host = env["PX073G02_HOST"], let key = env["PX073G02_KEY"],
              let knownHosts = env["PX073G02_KNOWN_HOSTS"], let relay = env["PX073G02_RELAY"],
              let evidence = env["PX073G02_EVIDENCE"] else {
            return nil
        }
        let windowName = env["PX073G02_WINDOW"] ?? "wide"
        return DashboardGateConfig(
            cloudbox: cloudbox, box: box, host: host, key: key, knownHosts: knownHosts,
            peer: env["PX073G02_PEER"].flatMap { $0.isEmpty ? nil : $0 },
            privateIP: env["PX073G02_PRIVATE_IP"].flatMap { $0.isEmpty ? nil : $0 },
            relayBinary: relay,
            rttMs: Int(env["PX073G02_RTT_MS"] ?? "0") ?? 0,
            rateBytesPerSecond: env["PX073G02_RATE"].flatMap { Int($0) },
            profile: ClientProfile(rawValue: env["PX073G02_PROFILE"] ?? "metrics") ?? .metrics,
            intervalMs: Int(env["PX073G02_INTERVAL_MS"] ?? "1000") ?? 1000,
            tasks: Set((env["PX073G02_TASKS"] ?? "E1,E2,E3,E4").split(separator: ",").map(String.init)),
            evidence: URL(fileURLWithPath: evidence),
            label: env["PX073G02_LABEL"] ?? "run",
            window: windowName == "compact" ? NSSize(width: 760, height: 560) : NSSize(width: 1500, height: 1100),
            windowName: windowName)
    }

    var interval: Double { Double(intervalMs) / 1000 }

    /// The same settings against the peer box (two-host isolation).
    func peerConfig() -> DashboardGateConfig? {
        let env = ProcessInfo.processInfo.environment
        guard let peer, let host = env["PX073G02_PEER_HOST"], let key = env["PX073G02_PEER_KEY"],
              let knownHosts = env["PX073G02_PEER_KNOWN_HOSTS"] else { return nil }
        return DashboardGateConfig(
            cloudbox: cloudbox, box: peer, host: host, key: key, knownHosts: knownHosts, peer: box, privateIP: nil,
            relayBinary: relayBinary, rttMs: rttMs, rateBytesPerSecond: rateBytesPerSecond, profile: profile,
            intervalMs: intervalMs, tasks: tasks, evidence: evidence, label: label + "-peer", window: window,
            windowName: windowName)
    }
}

// MARK: - Recorded criteria

/// One criterion's outcome with the numbers behind it.
struct GateCheck: Sendable {
    let id: String
    let pass: Bool
    let detail: String
    /// False when the run could not set the criterion up: never counted as a pass.
    var exercised = true
}

@MainActor
final class GateLedger {
    private(set) var checks: [GateCheck] = []
    private(set) var measurements: [String: String] = [:]

    func check(_ id: String, _ pass: Bool, _ detail: String) {
        checks.append(GateCheck(id: id, pass: pass, detail: detail))
        print("PX-073-G02 gate evidence: \(pass ? "PASS" : "FAIL") \(id): \(detail)")
    }

    /// A criterion this run could not set up: recorded as not exercised and as not passed.
    func notExercised(_ id: String, _ detail: String) {
        checks.append(GateCheck(id: id, pass: false, detail: detail, exercised: false))
        print("PX-073-G02 gate evidence: NOT EXERCISED \(id): \(detail)")
    }

    func measure(_ key: String, _ value: String) {
        measurements[key] = value
        print("PX-073-G02 gate measurement: \(key) = \(value)")
    }

    func json(config: DashboardGateConfig) -> String {
        func quote(_ text: String) -> String {
            let data = try? JSONSerialization.data(withJSONObject: [text], options: [])
            let array = data.flatMap { String(data: $0, encoding: .utf8) } ?? "[\"\"]"
            return String(array.dropFirst().dropLast())
        }
        let checks = self.checks.map {
            "{\"id\": \(quote($0.id)), \"pass\": \($0.pass), \"exercised\": \($0.exercised), \"detail\": \(quote($0.detail))}"
        }
        let measures = measurements.keys.sorted().map { "\(quote($0)): \(quote(measurements[$0] ?? ""))" }
        return """
        {"label": \(quote(config.label)), "rtt_added_ms": \(config.rttMs), \
        "rate_bytes_per_sec": \(config.rateBytesPerSecond.map(String.init) ?? "null"), \
        "profile": \(quote(config.profile.rawValue)), "interval_ms": \(config.intervalMs), \
        "window": \(quote(config.windowName)), "tasks": \(quote(config.tasks.sorted().joined(separator: ","))), \
        "checks": [\(checks.joined(separator: ",\n  "))],
        "measurements": {\(measures.joined(separator: ",\n  "))}}

        """
    }
}

// MARK: - Processes on this Mac

/// Runs a process to completion off the main actor; its output (stdout and stderr) is returned.
/// Bounded (PR #151 review): past `timeout` seconds the process is terminated (killed 5 s later)
/// and the call throws, without waiting for a grandchild that may still hold the pipe open.
fileprivate func gateRun(_ executable: String, _ arguments: [String], timeout: Double = 180) async throws -> (status: Int32, output: String) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    let pipe = Pipe()
    process.standardInput = FileHandle.nullDevice
    process.standardOutput = pipe
    process.standardError = pipe
    let once = GateOnce()
    return try await withCheckedThrowingContinuation { continuation in
        @Sendable func finish(_ result: Result<(status: Int32, output: String), any Error>) {
            if once.first() { continuation.resume(with: result) }
        }
        let reader = Thread {
            let data = pipe.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            let text = String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            finish(.success((process.terminationStatus, text)))
        }
        do {
            try process.run()
            reader.start()
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) {
                guard process.isRunning else { return }
                process.terminate()
                DispatchQueue.global().asyncAfter(deadline: .now() + 5) {
                    if process.isRunning { kill(process.processIdentifier, SIGKILL) }
                }
                finish(.failure(AsyncTestTimeout(description: "\(executable) \(arguments.joined(separator: " ")) still running after \(Int(timeout)) s; terminated")))
            }
        } catch {
            finish(.failure(error))
        }
    }
}

/// True exactly once, from any thread.
final class GateOnce: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false

    func first() -> Bool {
        lock.withLock {
            defer { done = true }
            return !done
        }
    }
}

/// A child process driven by lines: commands on its standard input, replies collected from its
/// standard output. Used for the TCP relay and the box clock.
final class GateLineProcess: @unchecked Sendable {
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let lock = NSLock()
    private var buffer = Data()
    private var lines: [(text: String, at: Double)] = []

    init(executable: String, arguments: [String], stderr: URL?) throws {
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        process.standardInput = input
        process.standardOutput = output
        if let stderr {
            FileManager.default.createFile(atPath: stderr.path, contents: nil)
            process.standardError = try FileHandle(forWritingTo: stderr)
        } else {
            process.standardError = FileHandle.nullDevice
        }
        output.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard let self, !data.isEmpty else { return }
            let now = Date().timeIntervalSince1970
            self.lock.withLock {
                self.buffer.append(data)
                while let newline = self.buffer.firstIndex(of: 0x0A) {
                    let line = String(decoding: self.buffer[self.buffer.startIndex..<newline], as: UTF8.self)
                    self.buffer.removeSubrange(self.buffer.startIndex...newline)
                    self.lines.append((line, now))
                }
            }
        }
        try process.run()
    }

    var lineCount: Int { lock.withLock { lines.count } }

    /// The first line at or after index `from` that satisfies `match`, with its arrival time.
    func line(from: Int, timeout: Double, _ match: (String) -> Bool) async throws -> (text: String, at: Double, index: Int) {
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            let found: (String, Double, Int)? = lock.withLock {
                guard from < lines.count else { return nil }
                for index in from..<lines.count where match(lines[index].text) {
                    return (lines[index].text, lines[index].at, index)
                }
                return nil
            }
            if let found { return found }
            try await Task.sleep(for: .milliseconds(2))
        }
        throw AsyncTestTimeout(description: "no matching line from \(process.arguments?.first ?? "?") in \(timeout) s")
    }

    func send(_ line: String) throws {
        try input.fileHandleForWriting.write(contentsOf: Data((line + "\n").utf8))
    }

    /// Closes the lifeline and waits; a child that has not exited in 5 s is killed.
    func stop() async {
        try? input.fileHandleForWriting.close()
        let process = self.process
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            Thread {
                let deadline = Date().addingTimeInterval(5)
                while process.isRunning && Date() < deadline { usleep(10_000) }
                if process.isRunning { kill(process.processIdentifier, SIGKILL) }
                process.waitUntilExit()
                continuation.resume()
            }.start()
        }
        output.fileHandleForReading.readabilityHandler = nil
    }
}

/// `srtop-demo tcp-relay` in front of the box's SSH port.
final class GateRelay: @unchecked Sendable {
    let child: GateLineProcess
    let port: UInt16

    private init(child: GateLineProcess, port: UInt16) {
        self.child = child
        self.port = port
    }

    static func start(_ config: DashboardGateConfig) async throws -> GateRelay {
        var arguments = ["tcp-relay", "--upstream", "\(config.host):22", "--rtt-ms", String(config.rttMs)]
        if let rate = config.rateBytesPerSecond { arguments += ["--rate-bytes-per-sec", String(rate)] }
        let child = try GateLineProcess(
            executable: config.relayBinary, arguments: arguments,
            stderr: config.evidence.appendingPathComponent("\(config.label)-relay.stderr"))
        let ready = try await child.line(from: 0, timeout: 10) { $0.hasPrefix("ready ") }
        let port = ready.text.split(separator: " ").first { $0.hasPrefix("port=") }.flatMap { UInt16($0.dropFirst(5)) }
        return GateRelay(child: child, port: try #require(port, "relay port in \(ready.text)"))
    }

    /// Cuts every live connection; returns the Mac time the relay reported it.
    func cut() async throws -> Double {
        let from = child.lineCount
        try child.send("cut")
        return try await child.line(from: from, timeout: 5) { $0.hasPrefix("cut ") }.at
    }

    /// Encrypted bytes carried so far, each way.
    func traffic() async throws -> (up: UInt64, down: UInt64) {
        let from = child.lineCount
        try child.send("traffic")
        let line = try await child.line(from: from, timeout: 5) { $0.hasPrefix("traffic ") }.text
        var up: UInt64 = 0, down: UInt64 = 0
        for word in line.split(separator: " ") {
            if word.hasPrefix("up=") { up = UInt64(word.dropFirst(3)) ?? 0 }
            if word.hasPrefix("down=") { down = UInt64(word.dropFirst(5)) ?? 0 }
        }
        return (up, down)
    }

    func stop() async { await child.stop() }
}

// MARK: - The box

struct GateBoxError: Error, CustomStringConvertible {
    let description: String
}

struct GateBox: Sendable {
    let config: DashboardGateConfig
    static let helper = "/home/srui/rdash/box_helper.py"

    /// `cloudbox.sh exec [-d] -u srui NAME CMD...`, as the box's unprivileged account. A failure
    /// throws and records nothing itself (PR #151 review: a `#require` here recorded an issue even
    /// for a caller that expects the failure, such as a log not written yet, under `try?`); a
    /// caller that does not expect it lets the error end the run, which fails the test.
    func exec(_ arguments: [String], on name: String? = nil, detached: Bool = false) async throws -> String {
        var words = ["exec"]
        if detached { words.append("-d") }
        words += ["-u", "srui", name ?? config.box] + arguments
        let result = try await gateRun(config.cloudbox, words)
        guard result.status == 0 else {
            throw GateBoxError(description: "box: \(arguments.joined(separator: " ")): exit \(result.status): \(result.output)")
        }
        return result.output
    }

    /// The helper; `run` tags every line it logs (`run=TOKEN`), so a reader can keep this
    /// invocation's lines and none of an earlier one's (PR #151 review).
    func helper(_ arguments: [String], on name: String? = nil, detached: Bool = false, run: String? = nil) async throws -> String {
        try await exec(["python3", "-I", Self.helper] + (run.map { ["--run", $0] } ?? []) + arguments, on: name, detached: detached)
    }

    /// A token for one helper invocation.
    static func runToken() -> String {
        String(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16)).lowercased()
    }

    /// The helper's log for `name`: one `word [k=v ...] time` per line, only invocation `run`'s
    /// when given; empty while the log does not exist yet, or when it cannot be read (every caller
    /// polls it under its own deadline). Never records an issue.
    func log(_ name: String, on box: String? = nil, run: String? = nil) async -> [(word: String, at: Double, rest: [String])] {
        let text = (try? await exec(["cat", "/home/srui/rdash/log/\(name)"], on: box)) ?? ""
        let lines: [(word: String, at: Double, rest: [String])] = text.split(whereSeparator: \.isNewline).compactMap { line in
            let words = line.split(separator: " ").map(String.init)
            guard words.count >= 2 else { return nil }
            // `word [k=v ...] time` (the helper) or `word time` (the workers' own shell lines).
            guard let at = Double(words.last!) else { return nil }
            return (words[0], at, Array(words.dropFirst().dropLast()))
        }
        return GatePoll.scoped(lines, run: run)
    }

    /// Waits for a log line `word` in `name`'s log (invocation `run`'s only, when given); an
    /// `error` line the helper logged ends the wait at once (PR #151 review).
    func waitForLog(_ name: String, _ word: String, timeout: Double, run: String? = nil) async throws -> Double {
        let deadline = Date().addingTimeInterval(timeout)
        var lines: [(word: String, at: Double, rest: [String])] = []
        while Date() < deadline {
            lines = await log(name, run: run)
            if let line = lines.first(where: { $0.word == word }) { return line.at }
            if let error = lines.first(where: { $0.word == "error" }) {
                throw AsyncTestTimeout(description: "\(name) failed before \(word): error \(error.rest.joined(separator: " "))")
            }
            try await Task.sleep(for: .seconds(1))
        }
        throw AsyncTestTimeout(description: "no \(word) in the box log \(name) after \(timeout) s; it ends \(lines.suffix(3).map(\.word))")
    }

    func restartSrtop() async throws {
        let result = try await gateRun(config.cloudbox, ["restart-srtop", "--name", config.box])
        guard result.status == 0 else { throw GateBoxError(description: "restart-srtop: exit \(result.status): \(result.output)") }
    }

    /// The sampler's records: box time, /proc/stat's first line, whole disks' sectors read and
    /// written, interfaces' receive and transmit bytes.
    func samples(_ path: String) async throws -> [GateSample] {
        let text = try await exec(["cat", path])
        return text.split(whereSeparator: \.isNewline).compactMap { line in
            guard let data = String(line).data(using: .utf8),
                  let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let at = object["t"] as? Double, let cpu = object["cpu"] as? [Int] else { return nil }
            let disk = (object["disk"] as? [String: [Int]]) ?? [:]
            let net = (object["net"] as? [String: [Int]]) ?? [:]
            return GateSample(at: at, cpu: cpu, disk: disk, net: net)
        }
    }
}

struct GateSample: Sendable {
    let at: Double
    let cpu: [Int]
    let disk: [String: [Int]]
    let net: [String: [Int]]

    var busy: Double { Double(cpu[0] + cpu[1] + cpu[2] + cpu[5] + cpu[6] + cpu[7]) }
    var total: Double { busy + Double(cpu[3] + cpu[4]) }
}

/// The harness's reference figures between two box times, from its own /proc reads.
enum GateReference {
    /// The record nearest `at`.
    static func nearest(_ samples: [GateSample], _ at: Double) -> GateSample? {
        samples.min { abs($0.at - at) < abs($1.at - at) }
    }

    /// Host CPU busy share (percent of all logical CPUs) over (from, to].
    static func cpuBusy(_ samples: [GateSample], from: Double, to: Double) -> Double? {
        guard let a = nearest(samples, from), let b = nearest(samples, to), b.total > a.total else { return nil }
        return (b.busy - a.busy) / (b.total - a.total) * 100
    }

    /// A counter interpolated linearly at `at`.
    static func counter(_ samples: [GateSample], _ at: Double, _ value: (GateSample) -> Double?) -> Double? {
        let sorted = samples.sorted { $0.at < $1.at }
        guard let after = sorted.firstIndex(where: { $0.at >= at }), after > 0 else { return nil }
        let a = sorted[after - 1], b = sorted[after]
        guard let va = value(a), let vb = value(b) else { return nil }
        return va + (vb - va) * (at - a.at) / max(b.at - a.at, 1e-6)
    }

    /// Bytes per second of a counter over (from, to].
    static func rate(_ samples: [GateSample], from: Double, to: Double, _ value: (GateSample) -> Double?) -> Double? {
        guard to > from, let a = counter(samples, from, value), let b = counter(samples, to, value) else { return nil }
        return (b - a) / (to - from)
    }
}

/// The box clock against this Mac's, over one persistent SSH session.
struct GateClock: Sendable {
    /// Box time minus Mac time, seconds.
    let offset: Double
    /// The round trip of the best reading, seconds: the offset's error is at most half of it.
    let roundTrip: Double

    func toBox(_ mac: Double) -> Double { mac + offset }
    func toMac(_ box: Double) -> Double { box - offset }

    static func measure(_ config: DashboardGateConfig) async throws -> GateClock {
        let child = try GateLineProcess(
            executable: config.cloudbox,
            arguments: ["ssh", "--name", config.box, "python3", "-I", GateBox.helper, "clock"],
            stderr: nil)
        var best: (offset: Double, roundTrip: Double)?
        do {
            for attempt in 0..<12 {
                let from = child.lineCount
                let sent = Date().timeIntervalSince1970
                try child.send("t")
                let reply = try await child.line(from: from, timeout: attempt == 0 ? 20 : 5) { Double($0) != nil }
                guard let box = Double(reply.text) else { continue }
                let roundTrip = reply.at - sent
                // The first reply also pays for the session's start.
                if attempt > 0, best == nil || roundTrip < best!.roundTrip {
                    best = (box - (sent + reply.at) / 2, roundTrip)
                }
                try await Task.sleep(for: .milliseconds(150))
            }
        } catch {
            await child.stop()
            throw error
        }
        await child.stop()
        let measured = try #require(best)
        return GateClock(offset: measured.offset, roundTrip: measured.roundTrip)
    }
}

/// The nodes of the window's visual pass: `window::FIRST_VISUAL_NODE` to
/// `window::LAST_VISUAL_NODE` (`apps/srtop/src/window.rs`). `DashboardTrafficNodesTests` compares
/// it with that file, so nodes added there cannot be left out of the traffic measured here.
private let visualNodes: ClosedRange<UInt64> = 479...576

@Suite
struct DashboardTrafficNodesTests {
    /// The value of a `NodeId` constant of srtop's `window.rs`, followed through its aliases.
    static func node(_ name: String, in source: String) throws -> UInt64 {
        var name = name
        for _ in 0..<8 {
            let prefix = "pub const \(name): NodeId = "
            let line = try #require(source.split(separator: "\n").first { $0.hasPrefix(prefix) }, "\(name) is declared")
            let value = line.dropFirst(prefix.count).prefix { $0 != ";" }
            if value.hasPrefix("NodeId::new("), let number = UInt64(value.dropFirst("NodeId::new(".count).dropLast()) { return number }
            name = String(value)
        }
        return try #require(nil as UInt64?, "\(name) has a value")
    }

    @Test
    func theVisualNodesAreTheOnesTheServerDeclares() throws {
        let window = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../../apps/srtop/src/window.rs").standardizedFileURL
        let source = try String(contentsOf: window, encoding: .utf8)
        #expect(try Self.node("FIRST_VISUAL_NODE", in: source) == visualNodes.lowerBound)
        #expect(try Self.node("LAST_VISUAL_NODE", in: source) == visualNodes.upperBound)
        // The device inspectors' rows, whose values change with every sample.
        #expect([527, 547, 575, 576].allSatisfy(GateTap.isDashboardNode) && !GateTap.isDashboardNode(visualNodes.upperBound + 1))
    }
}

// MARK: - The wire

/// A pass-through transport that counts what the server sends: every transaction's framed size
/// and arrival, whether it touches the dashboard's nodes or models (the quantity dashboard.md
/// section 7 bounds, as `traffic_since` in `apps/srtop/tests/dashboard_test.rs` classifies it),
/// and whether it changes structure. It also counts the client's CLIENT_HELLO and CLIENT_RESUME by
/// whether they offer the metrics profile, and forwards them unchanged: the numeric-fallback client
/// is the shipped client launched with `--decline-profile io.github.aizlabs.srui.metrics/1`
/// (PX-073-G05), so the server serves it as one without the profile (D1 section 11.1) and it
/// renders the Standard Widget fallback that WELCOME's negotiation leaves it.
final class GateTap: Transport, @unchecked Sendable {
    struct Inbound: Sendable {
        let bytes: Int
        let at: Double
        let dashboard: Bool
        let structural: Bool
        let sections: Bool
    }

    /// The nodes the dashboard adds to the shell (`is_dashboard_node` in
    /// `apps/srtop/src/dashboard.rs`): the cards, the CPU history graph, the panel layout controls
    /// and the collapsed container (156...201), the window's regions (230...330, PX-073-G16) and
    /// the window's commands: its toolbar, menus and sheets (331...478, `chrome::FIRST_NODE` to
    /// `chrome::LAST_NODE`, PX-073-G14), and the visual pass's labels, heads, rows and device
    /// inspectors (`visualNodes`, PX-073-G15).
    static let dashboardNodeRanges: [ClosedRange<UInt64>] = [156...201, 230...330, 331...478, visualNodes]
    static func isDashboardNode(_ node: UInt64) -> Bool { dashboardNodeRanges.contains { $0.contains(node) } }
    /// The dashboard's models: eight graphs of twenty models each from model 16 (`FIRST_MODEL`,
    /// `GRAPHS`, `MODELS_PER_GRAPH`): the four cards', the process history's two, and the Disks and
    /// Network inspectors'.
    static let dashboardModels: ClosedRange<UInt64> = 16...175
    /// The disk and network sections' device tables (PX-055, PX-056), reported beside the bound.
    static let sectionModels: Set<UInt64> = [3, 4]

    private let inner: any Transport
    private let lock = NSLock()
    private var pending = Data()
    private var received: [Inbound] = []
    private var sentEvents = 0
    private var declined = 0
    private var offered = 0
    /// When this transport (one connection attempt) was made, and when its first server frame
    /// of any kind arrived: SSH and the subsystem are up by then (verification round 2).
    let createdAt = Date().timeIntervalSince1970
    private var firstFrame: Double?

    init(inner: any Transport) {
        self.inner = inner
    }

    var inbound: [Inbound] { lock.withLock { received } }
    var events: Int { lock.withLock { sentEvents } }
    /// CLIENT_HELLO and CLIENT_RESUME frames without, and with, the metrics profile.
    var declinedHandshakes: Int { lock.withLock { declined } }
    var offeredHandshakes: Int { lock.withLock { offered } }
    var firstFrameAt: Double? { lock.withLock { firstFrame } }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        if let message = try? decodeFramedMessage(from: data) {
            let metrics = MetricsProfile.profileV1.description
            switch message.msg {
            case .event:
                lock.withLock { sentEvents += 1 }
            case .clientHello(let hello):
                countHandshake(offering: hello.profiles.contains(metrics))
            case .clientResume(let resume):
                countHandshake(offering: resume.profiles.contains(metrics))
            default:
                break
            }
        }
        try await inner.send(data: data, logicalClass: logicalClass)
    }

    private func countHandshake(offering: Bool) {
        lock.withLock {
            if offering { offered += 1 } else { declined += 1 }
        }
    }

    func receiveStream() -> AsyncThrowingStream<Data, Error> {
        let inner = self.inner
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    for try await chunk in inner.receiveStream() {
                        self.observe(chunk)
                        continuation.yield(chunk)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func close() async { await inner.close() }

    func acknowledgeReceived(byteCount: Int) async {
        await inner.acknowledgeReceived(byteCount: byteCount)
    }

    private func observe(_ chunk: Data) {
        let now = Date().timeIntervalSince1970
        lock.lock()
        defer { lock.unlock() }
        if firstFrame == nil { firstFrame = now }
        pending.append(chunk)
        while let prefix = Self.lengthPrefix(pending), pending.count >= prefix.header + prefix.length {
            let base = pending.startIndex
            let payload = pending.subdata(in: (base + prefix.header)..<(base + prefix.header + prefix.length))
            pending = pending.subdata(in: (base + prefix.header + prefix.length)..<pending.endIndex)
            guard let message = try? SRUIMessage(serializedBytes: payload),
                  case .transaction(let transaction) = message.msg else { continue }
            var dashboard = false, structural = false, sections = false
            for operation in transaction.operations {
                switch operation.op {
                case .setProperty(let op): dashboard = dashboard || Self.isDashboardNode(op.nodeID)
                case .batchPropertySet(let op): dashboard = dashboard || Self.isDashboardNode(op.nodeID)
                case .modelInsert(let op):
                    dashboard = dashboard || Self.dashboardModels.contains(op.modelID)
                    sections = sections || Self.sectionModels.contains(op.modelID)
                    structural = structural || Self.isSeriesSet(op.modelID)
                case .modelDelete(let op):
                    dashboard = dashboard || Self.dashboardModels.contains(op.modelID)
                    sections = sections || Self.sectionModels.contains(op.modelID)
                    structural = structural || Self.isSeriesSet(op.modelID)
                case .modelUpdate(let op):
                    dashboard = dashboard || Self.dashboardModels.contains(op.modelID)
                    sections = sections || Self.sectionModels.contains(op.modelID)
                case .modelResetRange(let op):
                    dashboard = dashboard || Self.dashboardModels.contains(op.modelID)
                    sections = sections || Self.sectionModels.contains(op.modelID)
                case .createNode, .deleteNode, .moveNode, .reorderChildren, .createModel:
                    structural = true
                default:
                    break
                }
            }
            received.append(Inbound(bytes: prefix.header + prefix.length, at: now, dashboard: dashboard,
                                    structural: structural, sections: sections))
        }
    }

    /// A graph's `SeriesSet` (the first of its models, `FIRST_MODEL` + 20 per graph in
    /// `apps/srtop/src/dashboard.rs`): a series added or removed is an insert or delete here,
    /// never a sample, so such a transaction is a change of the graph's structure.
    static func isSeriesSet(_ model: UInt64) -> Bool {
        dashboardModels.contains(model) && (model - dashboardModels.lowerBound) % 20 == 0
    }

    private static func lengthPrefix(_ data: Data) -> (length: Int, header: Int)? {
        var value = 0
        for (index, byte) in data.prefix(10).enumerated() {
            value |= Int(byte & 0x7f) << (7 * index)
            if byte & 0x80 == 0 { return (value, index + 1) }
        }
        return nil
    }
}

// MARK: - The client

/// The unchanged generic client behind the real ConnectionManager, its transport going through
/// the relay to the box.
@MainActor
final class GateSession {
    let config: DashboardGateConfig
    let relay: GateRelay
    let recorder = ContinuityRecorder()
    private(set) var manager: ConnectionManager!
    private(set) var controller: SessionController?
    private(set) var taps: [GateTap] = []
    private(set) var id: SavedConnection.ID?
    private let temp: URL

    init(config: DashboardGateConfig, relay: GateRelay) throws {
        self.config = config
        self.relay = relay
        temp = try TestFixtureDirectory.make(prefix: "srui-px073g02")
        let ssh = SSHConfiguration(
            host: "127.0.0.1", port: relay.port, user: "srui", subsystem: "srui", identityFile: config.key,
            knownHostsFile: config.knownHosts, strictHostKeyChecking: .yes, batchMode: true, connectTimeout: 20,
            extraOptions: ["HostKeyAlias": config.host, "Ciphers": "chacha20-poly1305@openssh.com", "Compression": "no"])
        let recorder = self.recorder
        // PX-073-G05: the numeric-fallback client is the shipped client's launch option.
        let launch = ["srui-client"] + (config.profile == .fallback ? ["--decline-profile", MetricsProfile.uri] : [])
        manager = ConnectionManager(
            store: SavedConnectionStore(url: temp.appendingPathComponent("connections.json")),
            clientCapabilities: try ClientProfileOffer.fromLaunchArguments(launch),
            attemptFactory: { [weak self] request in
                let generation = recorder.adopt(request.context)
                let tap = GateTap(inner: SSHTransport(configuration: ssh))
                self?.taps.append(tap)
                return RecordingConnectionAttempt(
                    inner: ConnectionManager.makeSessionControllerAttempt(
                        request: request, transport: tap,
                        configureController: { controller in self?.controller = controller }),
                    generation: generation, recorder: recorder)
            })
    }

    var tap: GateTap? { taps.last }
    var renderer: AppKitRenderer? { recorder.renderer }
    var applier: TransactionApplier? { recorder.applier }
    var revision: UInt64 { applier?.lastAppliedRevision.value ?? 0 }
    var window: NSWindow? { renderer?.registry.handle(for: NodeId(1))?.window }
    var status: ConnectionStatus { id.map { manager.status(for: $0) } ?? .unknown }

    func inspector() throws -> SemanticInspector {
        try #require(controller, "a session controller").makeSemanticInspector()
    }

    func connect() async throws {
        id = manager.connect(ConnectDraft(label: "px073g02-\(config.box)", host: config.host, port: "22", user: "srui"))
        try #require(id != nil, "the connection was refused")
        try await waitFor("\(config.box) connected (status and rows are read when this times out)", timeout: 60) {
            self.status == .connected && self.tableRows().count > 0
        }
        #expect(manager.open(id: try #require(id)))
        try present()
    }

    func reconnect() {
        if let id { manager.connect(id: id) }
    }

    func present() throws {
        let window = try #require(self.window, "the session window")
        recorder.watch(window)
        SurfacePresentation.forHostApplication().present(window)
        window.setFrame(NSRect(origin: .zero, size: config.window), display: true)
        window.contentView?.layoutSubtreeIfNeeded()
    }

    func waitFor(_ description: String, timeout: Double, _ condition: @MainActor () -> Bool) async throws {
        do {
            try await AsyncTestSupport.eventually(timeout: .milliseconds(Int(timeout * 1000)), description: description) {
                self.recorder.watch(self.window)
                return condition()
            }
        } catch {
            // The session's own state when a wait fails, so a failed run says where it stood.
            throw AsyncTestTimeout(description: "\(description) within \(timeout) s; session \(config.box): status \(status), "
                + "subtitle \"\(window?.subtitle ?? "no window")\", revision \(revision), rows \(tableRows().count), "
                + "attempts \(recorder.allEvents), alert \(manager.alert.map { "\($0.title): \($0.message)" } ?? "none")")
        }
    }

    // Reading the replica.

    /// A node of the replica, or nil (before a session exists, too): a read that polls, so it
    /// never records an issue (PR #151 review: `try?` around `inspector()`'s `#require` still
    /// recorded one).
    func node(_ id: UInt64) -> SemanticNodeSnapshot? {
        controller?.makeSemanticInspector().snapshot().node(NodeId(id))
    }

    func text(_ id: UInt64) -> String { node(id)?.text ?? "" }

    /// A table's rows from the replica: item ID and cell text, in model order.
    func rows(_ table: UInt64) -> [(itemID: ItemId, cells: [String])] {
        guard let model = applier?.currentSnapshot.store.getModelForNode(NodeId(table)) else { return [] }
        return model.items.sorted { $0.key < $1.key }.map { entry in
            guard case .list(let cells) = entry.value.value else { return (entry.value.itemID, []) }
            return (entry.value.itemID, cells.map { cell in
                switch cell {
                case .unsignedInt(let number): return String(number)
                case .signedInt(let number): return String(number)
                case .string(let text): return text
                default: return String(describing: cell)
                }
            })
        }
    }

    func tableRows() -> [(itemID: ItemId, cells: [String])] { rows(5) }

    var nativeTable: NSTableView? {
        (renderer?.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView
    }

    func graph(_ id: UInt64) -> MetricsGraphSnapshot? {
        (renderer?.registry.view(for: NodeId(id)) as? MetricsGraphView)?.snapshot
    }

    /// T35: one control activated through the semantic path, waiting for its settlement.
    func activate(_ id: UInt64) async throws {
        let handle = try #require(try inspector().node(id: NodeId(id)), "#\(id)")
        _ = try await handle.activate()
    }

    /// T35: one check item or toggle set through the semantic path, as choosing it does.
    func check(_ id: UInt64, _ value: Bool = true) async throws {
        let handle = try #require(try inspector().node(id: NodeId(id)), "#\(id)")
        _ = try await handle.setValue(.bool(value))
    }

    func select(table: UInt64, item: ItemId) async throws {
        let handle = try #require(try inspector().node(id: NodeId(table)), "#\(table)")
        _ = try await handle.select(item)
    }

    /// Whether the Terminate sheet is presented (its Dialog's `visibility`; PX-073-G14).
    var terminateSheetShown: Bool {
        guard let sheet = node(ProcessExplorerDashboardGateTests.terminateSheet) else { return false }
        return sheet.state.visibility == nil || sheet.state.visibility == .visibilityVisible
    }

    /// Prepare, as the window offers it since PX-073-G14: Process › Terminate… presents the
    /// Terminate sheet, and Prepare Dry Run is its default button. The sheet stays presented, with
    /// the status line that says what was prepared or why it was refused.
    func prepareInTerminateSheet() async throws {
        if !terminateSheetShown {
            try await activate(ProcessExplorerDashboardGateTests.terminateItem)
            try await waitFor("the Terminate sheet", timeout: 20) { self.terminateSheetShown }
        }
        try await activate(ProcessExplorerDashboardGateTests.prepare)
    }

    /// The Terminate sheet's Cancel: discards a prepared request and dismisses the sheet. Nothing
    /// if the sheet is not presented.
    func cancelTerminateSheet() async throws {
        guard terminateSheetShown else { return }
        try await activate(ProcessExplorerDashboardGateTests.terminateCancel)
        try await waitFor("the Terminate sheet dismissed", timeout: 20) { !self.terminateSheetShown }
    }

    /// Shows a page of the window's pages (PX-073-G16) as a click on its tab does: the strip's
    /// segment is selected and its action sent. Returns once the page is shown and the server has
    /// recorded it.
    func showPage(_ page: UInt64) async throws {
        let pages = NodeId(ProcessExplorerDashboardGateTests.pages)
        let tabs = try #require(renderer?.registry.view(for: pages) as? SemanticTabsView, "the pages are native tabs")
        guard tabs.shownPageID != NodeId(page) else { return }
        tabs.strip.selectedSegment = try #require(tabs.tabPageIDs.firstIndex(of: NodeId(page)), "page #\(page) has a tab")
        _ = tabs.strip.sendAction(tabs.strip.action, to: tabs.strip.target)
        try await waitFor("page #\(page) shown", timeout: 20) {
            (self.renderer?.registry.view(for: pages) as? SemanticTabsView)?.shownPageID == NodeId(page)
                && self.node(ProcessExplorerDashboardGateTests.pages)?.value == .itemID(ItemId(page))
        }
    }

    func shutdown() async {
        recorder.closeWindows()
        await manager.shutdown()
        TestFixtureDirectory.release(temp)
    }
}

// MARK: - Series, from the graph (metrics profile) or its fallback table (both)

struct GatePoint: Sendable, Hashable {
    /// Box clock, seconds; a fallback row's whole-second time plus 0.5.
    let at: Double
    let value: Double?
    let gap: String?
    let text: String
    /// A fallback row's item id, issued by the SDK from one counter per graph (nil for the native
    /// graph's samples).
    var row: UInt64? = nil
}

@MainActor
enum GateSeries {
    static let cpuGraph: UInt64 = 160, memoryGraph: UInt64 = 166, diskGraph: UInt64 = 172
    static let networkGraph: UInt64 = 178, drillGraph: UInt64 = 180
    /// PX-073-G16: the inspector's resident memory history (`drillGraph` is its CPU history), and
    /// the Disks and Network inspectors' graphs, which show the series of the device selected in
    /// the page's table (`window::device_page`).
    static let residentGraph: UInt64 = 329, diskDeviceGraph: UInt64 = 295, networkDeviceGraph: UInt64 = 309
    static func fallback(of graph: UInt64) -> UInt64 { graph + 1 }

    /// Every series of a graph node from the native graph's snapshot.
    static func native(_ session: GateSession, _ graph: UInt64) -> [String: [GatePoint]] {
        guard let snapshot = session.graph(graph) else { return [:] }
        var out: [String: [GatePoint]] = [:]
        for series in snapshot.series {
            out[series.label] = series.samples.map { sample in
                let at = Double(snapshot.epochUnixMs + sample.offset) / 1000
                switch sample {
                case .value(_, let value):
                    return GatePoint(at: at, value: value, gap: nil, text: MetricsFormat.value(value, unit: series.unit))
                case .gap(_, let reason):
                    let word = MetricsFormat.gap(reason, durationMilliseconds: nil)
                    return GatePoint(at: at, value: nil, gap: word, text: word)
                }
            }
        }
        return out
    }

    /// The fallback table's rows, by Series cell: time (to the second) and the Value cell.
    static func fallbackRows(_ session: GateSession, _ graph: UInt64, day: Double) -> [String: [GatePoint]] {
        var out: [String: [GatePoint]] = [:]
        for row in session.rows(fallback(of: graph)) {
            let cells = row.cells
            guard cells.count >= 3, let clock = cells.first(where: { isClock($0) }) else { continue }
            let parts = clock.split(separator: ":").compactMap { Double($0) }
            var at = day + parts[0] * 3600 + parts[1] * 60 + parts[2] + 0.5
            // A row just before midnight read just after it.
            if at > Date().timeIntervalSince1970 + 43_200 { at -= 86_400 }
            let valueText = cells[cells.count - 1]
            out[cells[0], default: []].append(GatePoint(
                at: at, value: number(valueText), gap: number(valueText) == nil ? valueText : nil, text: valueText,
                row: row.itemID.value))
        }
        // Two rows can share a second (sampling jitter across the truncation): their ids order them.
        return out.mapValues(GateAccumulator.ordered)
    }

    static func isClock(_ text: String) -> Bool {
        text.range(of: #"^[0-9]{2}:[0-9]{2}:[0-9]{2}$"#, options: .regularExpression) != nil
    }

    /// `37.4%`, `12.0 MiB/s`, `512 B/s`, `1.2 KiB/s`: the number in its unit's base.
    static func number(_ text: String) -> Double? {
        let scales: [(String, Double)] = [
            (" GiB/s", 1_073_741_824), (" MiB/s", 1_048_576), (" KiB/s", 1024), (" B/s", 1),
            (" GiB", 1_073_741_824), (" MiB", 1_048_576), (" KiB", 1024), (" B", 1), ("%", 1),
        ]
        for (suffix, scale) in scales where text.hasSuffix(suffix) {
            return Double(text.dropLast(suffix.count).replacingOccurrences(of: ",", with: "")).map { $0 * scale }
        }
        return nil
    }

    /// The UTC midnight (box clock) of today, for fallback times.
    static func utcDay() -> Double {
        let now = Date().timeIntervalSince1970
        return now - now.truncatingRemainder(dividingBy: 86_400)
    }

    /// The series the configuration can read: the native graph's with the metrics profile,
    /// otherwise the fallback table's.
    static func read(_ session: GateSession, _ graph: UInt64) -> [String: [GatePoint]] {
        session.config.profile == .metrics ? native(session, graph) : fallbackRows(session, graph, day: utcDay())
    }

    /// The series of a device page's inspector graph, each named by its label and the device:
    /// `Read nvme0n1`, `Written nvme0n1`, `In ens5`, `Out ens5`. Since PX-073-G15 a device's
    /// series are labelled by direction alone, like the card's aggregates (`Read`, `Written`),
    /// and the graph names its device once, at the head of its summary (`nvme0n1: Read …`): the
    /// series are `device`'s exactly while the summary begins with its name, and are none of
    /// its otherwise.
    static func read(_ session: GateSession, _ graph: UInt64, device: String) -> [String: [GatePoint]] {
        guard (session.node(graph)?.valueDescription ?? "").hasPrefix("\(device): ") else { return [:] }
        return Dictionary(uniqueKeysWithValues: read(session, graph).map { ("\($0.key) \(device)", $0.value) })
    }
}

// MARK: - The suite

@Suite(.serialized, .enabled(if: DashboardGateConfig.fromEnvironment() != nil,
                             "needs the R-Dashboard gate harness: apps/srtop/rdash/gate.sh native or matrix"))
struct ProcessExplorerDashboardGateTests {
    /// The filter field is the toolbar's search field since PX-073-G14 (the same node, 26). The
    /// shell's filter status line (27) and its history line (149) are not shown in the approved
    /// window, but srtop keeps publishing them, and the tasks read the committed filter and the
    /// recording from them as before.
    static let filterInput: UInt64 = 26, filterStatus: UInt64 = 27
    static let inspectorProcess: UInt64 = 56, inspectorDetails: UInt64 = 58, historyLine: UInt64 = 149
    /// PX-073-G14's commands (`apps/srtop/src/chrome.rs`): View › Sort By › CPU, a check item whose
    /// title carries the direction while CPU is the sort key (the shell's Sort by CPU button, 24,
    /// is not shown); the toolbar's Pause, which reads Resume while paused (the shell's Pause view,
    /// 62, is not shown); and Terminate…: the Process menu's item, the toolbar's and the inspector's
    /// buttons, each of which presents the Terminate sheet, whose default button is Prepare Dry
    /// Run (the shell's Prepare, the same node 84) above the action status line (87), and whose
    /// Cancel discards a prepared request and dismisses the sheet.
    static let sortCPU: UInt64 = 380, pause: UInt64 = 332
    static let terminateItem: UInt64 = 436, toolbarTerminate: UInt64 = 338, inspectorTerminate: UInt64 = 328
    static let terminateSheet: UInt64 = 459, terminateCancel: UInt64 = 464
    static let prepare: UInt64 = 84, actionsStatus: UInt64 = 87, inspectorTag: UInt64 = 79
    static let diskTable: UInt64 = 143, networkTable: UInt64 = 148
    /// PX-073-G16's window (`apps/srtop/src/window.rs`): the pages (`Tabs`) and their page nodes,
    /// the Processes page's Split of the table and the inspector, the inspector's History caption,
    /// the status bar's left text (the row count, the selection and the committed filter), and the
    /// device inspectors' columns with their Activity groups.
    static let pages: UInt64 = 260, processesPage: UInt64 = 261, disksPage: UInt64 = 262, networkPage: UInt64 = 263
    static let splitID: UInt64 = 274, historyCaption: UInt64 = 281, statusLeft: UInt64 = 312, statusRight: UInt64 = 314
    static let diskInspector: UInt64 = 286, diskActivity: UInt64 = 292
    static let networkInspector: UInt64 = 300, networkActivity: UInt64 = 306
    /// PX-073-G15: each device inspector's Column of label and value rows (`window::device_inspector`).
    static let diskFields: UInt64 = 527, networkFields: UInt64 = 547
    /// D1 section 31.4 / dashboard.md E1(d).
    static let localBudgetMs = 50.0, localDriftMs = 20.0

    @Test(.timeLimit(.minutes(40)))
    @MainActor
    func dashboardEvaluationTasks() async throws {
        let config = try #require(DashboardGateConfig.fromEnvironment())
        try FileManager.default.createDirectory(at: config.evidence, withIntermediateDirectories: true)
        _ = NSApplication.shared
        let ledger = GateLedger()
        let box = GateBox(config: config)
        let clock = try await GateClock.measure(config)
        let baseline = try await Self.baselineRTT(config)
        let effectiveRTT = baseline + Double(config.rttMs) / 1000
        ledger.measure("clock_offset_s", String(format: "%.4f (error <= %.4f)", clock.offset, clock.roundTrip / 2))
        ledger.measure("baseline_rtt_ms", String(format: "%.1f (median TCP connect to the box's port 22)", baseline * 1000))
        ledger.measure("effective_rtt_ms", String(format: "%.1f = baseline + %d added", effectiveRTT * 1000, config.rttMs))
        _ = try await box.helper(["reset"])
        let relay = try await GateRelay.start(config)
        let session = try GateSession(config: config, relay: relay)
        var failure: (any Error)?
        // PX-073-G05: every CLIENT_HELLO and CLIENT_RESUME of every attempt matches the
        // configuration (fallback: none offers the metrics profile; metrics: every one does).
        func offerMatches() -> (pass: Bool, detail: String) {
            let offered = session.taps.reduce(0) { $0 + $1.offeredHandshakes }
            let declined = session.taps.reduce(0) { $0 + $1.declinedHandshakes }
            return (config.profile == .metrics ? offered > 0 && declined == 0 : declined > 0 && offered == 0,
                    "\(config.profile) client, \(session.taps.count) attempt(s): \(offered) handshake(s) offered the metrics profile, \(declined) did not")
        }
        do {
            try await session.connect()
            let first = offerMatches()
            try #require(first.pass, "\(first.detail)")
            try await Self.waitForDashboard(session)
            let background = "background"
            _ = try await box.helper(["background", "1500"], detached: true)
            try await session.waitFor("the 200 sleepers listed", timeout: 30) {
                session.tableRows().filter { $0.cells.count > 1 && $0.cells[1] == "sleep" }.count >= 200
            }
            ledger.measure("workload_\(background)", "200 sleepers listed")
            try await Self.clippingCheck(session, ledger: ledger, when: "default")
            if config.tasks.contains("E1") {
                try await Self.e1(session, box: box, clock: clock, rtt: effectiveRTT, ledger: ledger)
            }
            if config.tasks.contains("E2") {
                try await Self.e2(session, box: box, clock: clock, ledger: ledger)
            }
            if config.tasks.contains("E3") {
                try await Self.e3(session, box: box, ledger: ledger)
                try await Self.clippingCheck(session, ledger: ledger, when: "devices selected")
            }
            if config.tasks.contains("E4") {
                try await Self.e4(session, box: box, clock: clock, rtt: effectiveRTT, long: config.tasks.contains("E4long"), ledger: ledger)
            }
        } catch {
            failure = error
            ledger.check("run", false, "the run ended early: \(error)")
        }
        _ = try? await box.helper(["stop"])
        await session.shutdown()
        await relay.stop()
        // Including every resume after E4's cuts and the replacement's reattach.
        let offer = offerMatches()
        ledger.check("profile_offer", offer.pass, offer.detail)
        let json = ledger.json(config: config)
        try json.write(to: config.evidence.appendingPathComponent("\(config.label).json"), atomically: true, encoding: .utf8)
        let failed = ledger.checks.filter { !$0.pass }
        print("PX-073-G02 gate summary (\(config.label)): \(ledger.checks.count - failed.count) of \(ledger.checks.count) criteria passed; failed: \(failed.filter(\.exercised).map(\.id)); not exercised: \(failed.filter { !$0.exercised }.map(\.id))")
        if let failure { throw failure }
        for check in ledger.checks {
            #expect(check.pass, "\(check.id): \(check.detail)")
        }
    }

    /// Two hosts, two windows (PX-095): a worker on B is listed only in B's window; B's
    /// selection, history and prepared intent never reach A's; the identity lines differ; a
    /// transport cut on A leaves B live.
    @Test(.timeLimit(.minutes(10)),
          .enabled(if: ProcessInfo.processInfo.environment["PX073G02_PEER_HOST"] != nil))
    @MainActor
    func twoHostsKeepSelectionHistoryAndIntentApart() async throws {
        let config = try #require(DashboardGateConfig.fromEnvironment())
        let peerConfig = try #require(config.peerConfig())
        try FileManager.default.createDirectory(at: config.evidence, withIntermediateDirectories: true)
        _ = NSApplication.shared
        let ledger = GateLedger()
        let boxA = GateBox(config: config), boxB = GateBox(config: peerConfig)
        _ = try await boxA.helper(["reset"])
        _ = try await boxB.helper(["reset"])
        let relayA = try await GateRelay.start(config), relayB = try await GateRelay.start(peerConfig)
        let a = try GateSession(config: config, relay: relayA), b = try GateSession(config: peerConfig, relay: relayB)
        var failure: (any Error)?
        do {
            try await a.connect()
            try await b.connect()
            try await Self.waitForDashboard(a)
            try await Self.waitForDashboard(b)
            b.window?.setFrameOrigin(NSPoint(x: 80, y: 80))
            _ = try await Self.typeFilter(a, "rdash", ledger: ledger)
            _ = try await Self.typeFilter(b, "rdash", ledger: ledger)
            let name = "rdash-iso-\(Int.random(in: 1000...9999))"
            _ = try await boxB.helper(["busy", name, "90"], detached: true)
            try await b.waitFor("\(name) in B", timeout: 30) { b.tableRows().contains { $0.cells.count > 1 && $0.cells[1] == name } }
            var seenInA = false
            let revisionA = a.revision
            for _ in 0..<10 {
                seenInA = seenInA || a.tableRows().contains { $0.cells.count > 1 && $0.cells[1] == name }
                try await Task.sleep(for: .seconds(1))
            }
            // A must have been live meanwhile, or an empty listing in A proves nothing (PR #151 review).
            ledger.check("isolation-listing", DashboardGatePredicates.isolatedListing(
                             seenInA: seenInA, aConnected: a.status == .connected, revisionBefore: revisionA, revisionAfter: a.revision),
                         "a worker started on B (\(name)) is listed in B's window and never in A's over 10 s: \(seenInA ? "LISTED IN A" : "not in A"); A meanwhile \(a.status), revision \(revisionA) -> \(a.revision)")
            // B's selection, history and intent.
            let rows = b.tableRows()
            let index = try #require(rows.firstIndex { $0.cells.count > 1 && $0.cells[1] == name })
            let pid = rows[index].cells[0]
            let inspectorA = a.text(Self.inspectorProcess), historyA = a.text(Self.historyLine)
            let drillA = a.node(GateSeries.drillGraph)?.valueDescription ?? ""
            try #require(b.nativeTable).selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
            try await b.waitFor("B inspects \(name)", timeout: 20) { b.text(Self.inspectorProcess).hasPrefix("Selected process: PID \(pid) \u{00B7} \(name)") }
            try await b.waitFor("B records \(name)", timeout: 20) { (b.node(GateSeries.drillGraph)?.valueDescription ?? "").contains(name) }
            if b.node(Self.prepare)?.state.enabled == true {
                try await b.prepareInTerminateSheet()
                try await b.waitFor("B's intent", timeout: 20) { b.text(Self.actionsStatus).contains("Prepared #") }
            }
            try await Task.sleep(for: .seconds(3))
            let leaked = [a.text(Self.inspectorProcess), a.text(Self.historyLine), a.node(GateSeries.drillGraph)?.valueDescription ?? "", a.text(Self.actionsStatus)]
                .filter { $0.contains(name) || $0.contains("Prepared #") }
            ledger.check("isolation-state", leaked.isEmpty && a.text(Self.inspectorProcess) == inspectorA && a.text(Self.historyLine) == historyA
                            && (a.node(GateSeries.drillGraph)?.valueDescription ?? "") == drillA,
                         "B: \"\(b.text(Self.inspectorProcess))\", \"\(b.text(Self.actionsStatus))\"; A unchanged: inspector \"\(a.text(Self.inspectorProcess))\", history \"\(a.text(Self.historyLine))\", actions \"\(a.text(Self.actionsStatus))\"; A lines naming B's worker or intent: \(leaked)")
            // B's intent kept apart: only meaningful when B has one (PR #151 review).
            let intentB = b.text(Self.actionsStatus)
            if intentB.contains("Prepared #") {
                ledger.check("isolation-intent", !a.text(Self.actionsStatus).contains("Prepared #") && !a.text(Self.actionsStatus).contains(name),
                             "B \"\(intentB)\"; A \"\(a.text(Self.actionsStatus))\"")
            } else {
                ledger.notExercised("isolation-intent", "B could not prepare an intent: \"\(intentB)\"")
            }
            let identityA = a.window?.sessionIdentityText ?? "", identityB = b.window?.sessionIdentityText ?? ""
            ledger.check("isolation-identity", identityA != identityB && identityA.contains(config.host) && identityB.contains(peerConfig.host)
                            && a.window?.tabbingIdentifier != b.window?.tabbingIdentifier,
                         "A \"\(identityA)\" (tab group \(a.window?.tabbingIdentifier ?? "")), B \"\(identityB)\" (tab group \(b.window?.tabbingIdentifier ?? ""))")
            // A cut on A's transport leaves B live.
            _ = try await relayA.cut()
            try await a.waitFor("A stale", timeout: 15) { (a.window?.subtitle ?? "").contains("(stale)") }
            let revisionB = b.revision
            try await Task.sleep(for: .seconds(3))
            ledger.check("isolation-transport", b.status == .connected && (b.window?.subtitle ?? "x") == "" && b.revision > revisionB,
                         "A \"\(a.window?.subtitle ?? "")\"; B status \(b.status), subtitle \"\(b.window?.subtitle ?? "")\", revision \(revisionB) -> \(b.revision)")
        } catch {
            failure = error
            ledger.check("isolation-run", false, "the run ended early: \(error)")
        }
        _ = try? await boxA.helper(["stop"])
        _ = try? await boxB.helper(["stop"])
        await a.shutdown()
        await b.shutdown()
        await relayA.stop()
        await relayB.stop()
        try ledger.json(config: config).write(to: config.evidence.appendingPathComponent("isolation.json"), atomically: true, encoding: .utf8)
        let failed = ledger.checks.filter { !$0.pass }
        print("PX-073-G02 isolation summary: \(ledger.checks.count - failed.count) of \(ledger.checks.count) criteria passed; failed: \(failed.map(\.id))")
        if let failure { throw failure }
        for check in ledger.checks { #expect(check.pass, "\(check.id): \(check.detail)") }
    }

    // MARK: Environment

    /// The median TCP connect time to the box's SSH port from this Mac: the path's own RTT under
    /// any RTT the relay adds.
    static func baselineRTT(_ config: DashboardGateConfig) async throws -> Double {
        var times: [Double] = []
        for _ in 0..<9 {
            let host = config.host
            let took: Double? = await withCheckedContinuation { continuation in
                Thread {
                    var address = sockaddr_in()
                    address.sin_family = sa_family_t(AF_INET)
                    address.sin_port = in_port_t(22).bigEndian
                    inet_pton(AF_INET, host, &address.sin_addr)
                    let fd = socket(AF_INET, SOCK_STREAM, 0)
                    // Each attempt bounded at 5 s (PR #151 review): an unreachable box fails the
                    // run in under a minute, not after nine kernel connect timeouts.
                    var connectTimeout: Int32 = 5
                    setsockopt(fd, IPPROTO_TCP, TCP_CONNECTIONTIMEOUT, &connectTimeout, socklen_t(MemoryLayout<Int32>.size))
                    let start = Date()
                    let result = withUnsafePointer(to: &address) {
                        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
                    }
                    let elapsed = Date().timeIntervalSince(start)
                    close(fd)
                    continuation.resume(returning: result == 0 ? elapsed : nil)
                }.start()
            }
            if let took { times.append(took) }
            try await Task.sleep(for: .milliseconds(100))
        }
        let sorted = times.sorted()
        return try #require(sorted.isEmpty ? nil : sorted[sorted.count / 2], "the box's port 22 answered")
    }

    @MainActor
    static func waitForDashboard(_ session: GateSession) async throws {
        try await session.waitFor("the dashboard", timeout: 60) {
            guard let registry = session.renderer?.registry else { return false }
            return [5, splitID, GateSeries.cpuGraph, GateSeries.drillGraph].allSatisfy { registry.handle(for: NodeId($0)) != nil }
                && !(GateSeries.read(session, GateSeries.cpuGraph)["CPU busy"] ?? []).isEmpty
        }
    }

    // MARK: Split-pane clipping (PX-073-G01's generic SplitRendering limitation, PX-070-G03)

    /// For the nodes the tasks read on the Processes page, whether their content is wider than what
    /// their pane of the page's Split shows (`SplitPaneReach`: a wrapped line, or one inside a
    /// document that scrolls sideways, is shown). Since PX-073-G16 the cards' graphs are in no
    /// Split and the History caption is shown where the long history line was; since PX-073-G14 the
    /// filter, sampling and action status lines are in no pane (the action status is in the
    /// Terminate sheet), and the inspector ends with its Tag and Terminate… buttons.
    @MainActor
    static func clippingCheck(_ session: GateSession, ledger: GateLedger, when: String) async throws {
        guard let registry = session.renderer?.registry, let window = session.window,
              let split = registry.view(for: NodeId(splitID)) as? NSSplitView else { return }
        let nodes: [(String, UInt64)] = [
            ("inspector process line", inspectorProcess), ("inspector details", inspectorDetails),
            ("inspector metrics", 59), ("history caption", historyCaption),
            ("inspector Tag", inspectorTag), ("inspector Terminate…", inspectorTerminate),
            ("CPU history graph", GateSeries.drillGraph), ("resident memory history graph", GateSeries.residentGraph),
            ("process table", 5),
        ]
        let (checked, clipped) = SplitPaneReach.check(
            split: split, nodes: nodes.map { (name: $0.0, view: registry.view(for: NodeId($0.1))) })
        ledger.measure("split_clipping_\(session.config.windowName)_\(when)",
                       "window \(Int(window.frame.width))x\(Int(window.frame.height)); checked \(checked) nodes; clipped: \(clipped.isEmpty ? "none" : clipped.joined(separator: "; "))")
    }

    // MARK: E1 Locate a busy process

    @MainActor
    static func e1(_ session: GateSession, box: GateBox, clock: GateClock, rtt: Double, ledger: GateLedger) async throws {
        let config = session.config
        let interval = config.interval
        var actions = 0
        // From the default state: the window opens sorted by CPU, descending (PX-073-G17), and the
        // item's title carries the direction. Any other order (a stored view's) takes View › Sort
        // By › CPU, or its key equivalent ⌘4: one action. Choosing the sort key again reverses it.
        if !(session.node(sortCPU)?.label ?? "").hasSuffix("↓") {
            try await session.check(sortCPU)
            actions += 1
        }
        try await session.waitFor("CPU sort", timeout: 20) {
            session.node(sortCPU)?.label == "CPU ↓" && session.node(sortCPU)?.value == .bool(true)
        }
        let name = "rdash-b-\(Int.random(in: 1000...9999))"
        _ = try await box.helper(["sampler", "/home/srui/rdash/log/e1-sampler.jsonl", "120", "100"], detached: true)
        _ = try await box.helper(["usage", "/home/srui/rdash/log/e1-usage.json", "60", "srtop", "srui-ssh-bridge", "sshd"], detached: true)
        let payloadFrom = session.tap?.inbound.count ?? 0
        let encryptedFrom = try await session.relay.traffic()
        let windowFrom = Date().timeIntervalSince1970
        let busyRun = GateBox.runToken()
        _ = try await box.helper(["busy", name, "100"], detached: true, run: busyRun)
        try await session.waitFor("\(name) first in the CPU sort", timeout: 30) {
            let rows = session.tableRows()
            return rows.first.map { $0.cells.count > 1 && $0.cells[1] == name } ?? false
        }
        let firstAt = Date().timeIntervalSince1970
        let started = clock.toMac(try await box.waitForLog(name, "start", timeout: 20, run: busyRun))
        let firstAfter = firstAt - started
        ledger.check("E1a", firstAfter <= 2 * interval + 1,
                     String(format: "the worker was the first row of the CPU sort %.2f s after it started (limit %.1f s = 2 intervals + 1 s)", firstAfter, 2 * interval + 1))

        // Local feedback: native row selections and typing, timed to the native result.
        let table = try #require(session.nativeTable)
        var selections: [Double] = []
        // The last native selection is not the worker (row 0), so the inspector must change.
        for row in [0, 3, 1, 2, 4] where row < table.numberOfRows {
            let start = ContinuousClock.now
            table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
            table.displayIfNeeded()
            let shown = table.selectedRow == row && (table.rowView(atRow: row, makeIfNecessary: false)?.isSelected ?? true)
            selections.append(Self.ms(start.duration(to: .now)))
            #expect(shown, "row \(row) shown selected")
            try await Task.sleep(for: .milliseconds(150))
        }
        // T35: select the worker's row through the semantic path; time to the inspector's answer.
        let workerRow = try #require(session.tableRows().first { $0.cells.count > 1 && $0.cells[1] == name })
        let pid = workerRow.cells[0]
        try await session.waitFor("the inspector on another process", timeout: 20) {
            session.text(inspectorProcess).hasPrefix("Selected process: PID ")
                && !session.text(inspectorProcess).hasPrefix("Selected process: PID \(pid) ")
        }
        let selectStart = Date().timeIntervalSince1970
        try await session.select(table: 5, item: workerRow.itemID)
        actions += 1
        try await session.waitFor("the inspector names \(name)", timeout: 20) {
            session.text(inspectorProcess).hasPrefix("Selected process: PID \(pid) · \(name)")
                && session.text(inspectorDetails).contains("Started:")
        }
        let inspected = Date().timeIntervalSince1970 - selectStart
        let inspectorLimit = rtt + interval + 0.25
        ledger.check("E1e", inspected <= inspectorLimit,
                     String(format: "inspector result %.0f ms after the T35 selection (limit RTT %.0f + interval %.0f + 250 = %.0f ms); %@ / %@",
                            inspected * 1000, rtt * 1000, interval * 1000, inspectorLimit * 1000,
                            session.text(inspectorProcess), session.text(inspectorDetails)))
        ledger.check("E1b", actions <= 3, "\(actions) user actions from the default state (sorted by CPU, select the first row); limit 3")

        // Typing into the filter field through its own key handling.
        let typing = try await Self.typeFilter(session, "rdash", ledger: ledger)
        let local = selections + typing.local
        let localMedian = Self.median(local)
        ledger.measure("E1_local_selection_ms", Self.list(selections))
        ledger.measure("E1_local_typing_ms", Self.list(typing.local))
        ledger.measure("E1_remote_filter_result_ms", Self.list(typing.remote))
        ledger.measure("E1_local_median_ms", String(format: "%.2f", localMedian))
        ledger.check("E1d", DashboardGatePredicates.localFeedback(local, budget: localBudgetMs),
                     String(format: "local selection and typing feedback max %.2f ms, median %.2f ms (limit 50 ms at every RTT; the drift against 0 ms added RTT, limit 20 ms, is compared across runs)", local.max() ?? 0, localMedian))

        // (c) the CPU panel against the harness's own /proc/stat reads.
        try await session.waitFor("12 CPU samples with the worker", timeout: 40) {
            (GateSeries.read(session, GateSeries.cpuGraph)["CPU busy"] ?? []).filter { $0.at > clock.toBox(started) + 2 * interval && $0.value != nil }.count >= 10
        }
        let points = Array((GateSeries.read(session, GateSeries.cpuGraph)["CPU busy"] ?? [])
            .filter { $0.at > clock.toBox(started) + 2 * interval && $0.value != nil }.suffix(10))
        let reference = try await box.samples("/home/srui/rdash/log/e1-sampler.jsonl")
        let referenceValues = points.compactMap { GateReference.cpuBusy(reference, from: $0.at - interval, to: $0.at) }
        let panelMedian = Self.median(points.compactMap(\.value)), referenceMedian = Self.median(referenceValues)
        ledger.check("E1c", referenceValues.count == points.count && abs(panelMedian - referenceMedian) <= 2,
                     String(format: "CPU panel median busy share over %d samples %.2f%%, harness /proc/stat reference %.2f%% (difference %.2f pp, limit 2)", points.count, panelMedian, referenceMedian, abs(panelMedian - referenceMedian)))

        // Payload against transport over the window, and the collection overhead.
        try await Task.sleep(for: .seconds(max(0, 62 - (Date().timeIntervalSince1970 - windowFrom))))
        let encryptedTo = try await session.relay.traffic()
        let windowSeconds = Date().timeIntervalSince1970 - windowFrom
        let inbound = (session.tap?.inbound ?? []).dropFirst(payloadFrom)
        let payload = inbound.reduce(0) { $0 + $1.bytes }
        let dashboard = inbound.filter(\.dashboard).reduce(0) { $0 + $1.bytes }
        ledger.measure("E1_payload_vs_transport", String(format: "over %.1f s: SRUI payload down %.0f B/s (dashboard transactions %.0f B/s), encrypted SSH down %.0f B/s, up %.0f B/s",
                                                         windowSeconds, Double(payload) / windowSeconds, Double(dashboard) / windowSeconds,
                                                         Double(encryptedTo.down - encryptedFrom.down) / windowSeconds, Double(encryptedTo.up - encryptedFrom.up) / windowSeconds))
        ledger.measure("E1_dashboard_bytes_per_second", String(format: "%.0f", Double(dashboard) / windowSeconds))
        let usage = (try? await box.exec(["cat", "/home/srui/rdash/log/e1-usage.json"])) ?? "unavailable"
        ledger.measure("E1_overhead_background_busy", usage.replacingOccurrences(of: "\n", with: " "))
        // E1's worker ends with E1: the next task's workload is its own (section 11.2).
        _ = try await box.helper(["stop", name])
    }

    /// Types `text` into the filter field (since PX-073-G14 the toolbar's search field) through the
    /// field editor's key handling: each local echo and each committed filter result. The result
    /// is read from the shell's filter status line (node 27), which names the committed text:
    /// srtop keeps publishing it and the client keeps its native text, though the approved window
    /// does not show it (the status bar's left text, `... · filter "text"`, is what a user reads).
    @MainActor
    static func typeFilter(_ session: GateSession, _ text: String, ledger: GateLedger) async throws -> (local: [Double], remote: [Double]) {
        let window = try #require(session.window)
        let field = try #require(session.renderer?.registry.handle(for: NodeId(filterInput))?.view as? NSTextField)
        let status = try #require(session.renderer?.registry.handle(for: NodeId(filterStatus))?.view as? NSTextField)
        #expect(window.makeFirstResponder(field))
        let editor = try #require(window.firstResponder as? NSTextView, "the field editor owns input")
        let codes: [Character: UInt16] = ["r": 15, "d": 2, "a": 0, "s": 1, "h": 4]
        var typed = ""
        var local: [Double] = [], remote: [Double] = []
        for character in text {
            typed.append(character)
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
                context: nil, characters: String(character), charactersIgnoringModifiers: String(character),
                isARepeat: false, keyCode: codes[character] ?? 0))
            let start = ContinuousClock.now
            editor.keyDown(with: event)
            let echoed = editor.string == typed && field.stringValue == typed
            local.append(ms(start.duration(to: .now)))
            #expect(echoed, "the field shows \(typed)")
            let deadline = ContinuousClock.now + .seconds(20)
            while !status.stringValue.contains("\"\(typed)\"") {
                guard ContinuousClock.now < deadline else {
                    throw AsyncTestTimeout(description: "the filter result for \(typed); status \(status.stringValue)")
                }
                try await Task.sleep(for: .milliseconds(1))
            }
            remote.append(ms(start.duration(to: .now)))
        }
        window.makeFirstResponder(nil)
        return (local, remote)
    }

    // MARK: E2 Inspect a trend

    @MainActor
    static func e2(_ session: GateSession, box: GateBox, clock: GateClock, ledger: GateLedger) async throws {
        let config = session.config
        let interval = config.interval
        _ = try await box.helper(["stop", "rdash-b-"])
        let name = "rdash-t-\(Int.random(in: 1000...9999))"
        let period = 10
        // Names stay within the kernel's 15-byte comm, which is what srtop lists.
        _ = try await box.helper(["sampler", "/home/srui/rdash/log/e2-sampler.jsonl", "150", "100"], detached: true)
        let trendRun = GateBox.runToken()
        _ = try await box.helper(["trend", name, "80", String(period)], detached: true, run: trendRun)
        // The table holds a window of a few hundred rows: the filter brings the worker into it.
        if !session.text(filterStatus).contains("\"rdash\"") {
            _ = try await Self.typeFilter(session, "rdash", ledger: ledger)
        }
        try await session.waitFor("\(name) listed", timeout: 30) {
            session.tableRows().contains { $0.cells.count > 1 && $0.cells[1] == name }
        }
        let row = try #require(session.tableRows().first { $0.cells.count > 1 && $0.cells[1] == name })
        let pid = row.cells[0]
        try await session.select(table: 5, item: row.itemID)
        try await session.waitFor("\(name) inspected", timeout: 20) {
            session.text(inspectorProcess).hasPrefix("Selected process: PID \(pid) · \(name)")
        }
        // Observe for 62 s, keeping every point the graph or its fallback shows.
        let host = GateAccumulator(), process = GateAccumulator()
        let observeUntil = Date().addingTimeInterval(62)
        while Date() < observeUntil {
            host.add(GateSeries.read(session, GateSeries.cpuGraph))
            process.add(GateSeries.read(session, GateSeries.drillGraph))
            try await Task.sleep(for: .milliseconds(500))
        }
        // (c) Pause for three intervals, then Resume.
        // The toolbar's Pause (View › Pause Updates, ⌥⌘P), which reads Resume while paused.
        try await session.waitFor("Pause", timeout: 10) { session.node(pause)?.label == "Pause" }
        let pauseFrom = clock.toBox(Date().timeIntervalSince1970)
        try await session.activate(pause)
        try await session.waitFor("paused", timeout: 20) { session.node(pause)?.label == "Resume" }
        let pausedLine = session.node(GateSeries.cpuGraph)?.valueDescription ?? ""
        // What the window says of sampling while paused: the status bar's right text.
        let samplingLine = session.text(statusRight)
        try await Task.sleep(for: .milliseconds(Int(3 * interval * 1000)))
        try await session.activate(pause)
        try await session.waitFor("resumed", timeout: 20) { session.node(pause)?.label == "Pause" }
        let pauseTo = clock.toBox(Date().timeIntervalSince1970) + interval
        try await Task.sleep(for: .milliseconds(Int(3 * interval * 1000) + 500))
        host.add(GateSeries.read(session, GateSeries.cpuGraph))
        process.add(GateSeries.read(session, GateSeries.drillGraph))

        // (a) transitions at the worker's own logged times, within one interval.
        let log = await box.log(name, run: trendRun)
        let transitions = log.filter { $0.word == "busy" || $0.word == "idle" }.map { ($0.word, $0.at) }
        let uncertainty = config.profile == .fallback ? 0.5 : 0
        // The per-sample series and the worker's own times, kept so E2(a) can be re-evaluated.
        func series(_ points: [GatePoint]) -> String {
            // `time:value`, or `time:gap=reason` with the reason's spaces as underscores, so the
            // tokens split on spaces whatever the gap's words (verification round 4, W4).
            points.map { point in
                let value = point.value.map { String(format: "%.2f", $0) }
                    ?? "gap=" + (point.gap ?? "gap").replacingOccurrences(of: " ", with: "_")
                return String(format: "%.3f:%@", point.at, value)
            }.joined(separator: " ")
        }
        ledger.measure("E2a_logged_transitions", transitions.map { String(format: "%@:%.3f", $0.0, $0.1) }.joined(separator: " "))
        ledger.measure("E2a_host_series", series(host.points("CPU busy")))
        ledger.measure("E2a_process_series", series(process.points("CPU")))
        let hostSeen = Self.transitions(host.points("CPU busy"), transitions, interval: interval, uncertainty: uncertainty)
        let processSeen = Self.transitions(process.points("CPU"), transitions, interval: interval, uncertainty: uncertainty)
        ledger.check("E2a", hostSeen.seen >= 3 && processSeen.seen >= 3,
                     "busy/idle transitions visible within one interval of the worker's own times: host series \(hostSeen.seen) of \(hostSeen.tried) (\(hostSeen.detail)); process history \(processSeen.seen) of \(processSeen.tried) (\(processSeen.detail)); at least 3 each")

        // (b) the fallback's values against the published samples and the reference.
        let reference = try await box.samples("/home/srui/rdash/log/e2-sampler.jsonl")
        let fallback = GateSeries.fallbackRows(session, GateSeries.cpuGraph, day: GateSeries.utcDay())["CPU busy"] ?? []
        var exact = true, compared = 0, worst = 0.0, unmatched = 0
        var mismatches: [String] = []
        if config.profile == .metrics, let snapshot = session.graph(GateSeries.cpuGraph),
           let series = snapshot.series.first(where: { $0.label == "CPU busy" }) {
            // The published samples' texts by second. Two items can share a second (the last value
            // before a pause and the pause's gap, or two samples when sampling jitter crosses the
            // truncation): each fallback row claims a distinct one (PR #151 review).
            var bySecond: [String: [String]] = [:]
            for (index, sample) in series.samples.enumerated() {
                guard let second = MetricsFormat.sampleClock(epochUnixMs: snapshot.epochUnixMs, offset: Int64(sample.offset)) else { continue }
                switch sample {
                case .value(_, let value): bySecond[second, default: []].append(MetricsFormat.value(value, unit: series.unit))
                case .gap(let offset, let reason):
                    let next = index + 1 < series.samples.count ? series.samples[index + 1].offset : nil
                    bySecond[second, default: []].append(MetricsFormat.gap(reason, durationMilliseconds: next.map { $0 - offset }))
                }
            }
            let rows = fallback.map { (clock: MetricsFormat.clock(unixMilliseconds: UInt64(($0.at - 0.5) * 1000)), text: $0.text) }
            // A fallback row with no published sample of its second is a mismatch, never skipped
            // (PR #151 review): the native series holds every sample its last 60 rows show.
            let matched = DashboardGatePredicates.matchByClock(rows) { bySecond[$0] ?? [] }
            compared = matched.compared
            unmatched = matched.unmatched
            exact = matched.mismatched.isEmpty
            for index in matched.mismatched.prefix(4) {
                mismatches.append("\(rows[index].clock) fallback \"\(rows[index].text)\" published \"\((bySecond[rows[index].clock] ?? []).joined(separator: " | "))\"")
            }
            if unmatched > 0 { mismatches.append("\(unmatched) fallback rows whose second published nothing") }
        }
        // Second-resolution fallback times: the reference interval is searched within that second.
        let tolerance = 2.0
        let referencePass = Self.fractionWithin(fallback, reference, interval: interval, tolerance: tolerance)
        let referenced = referencePass.count
        worst = referencePass.worst
        ledger.check("E2b", (config.profile == .fallback || DashboardGatePredicates.fallbackMatchesPublished(compared: compared, unmatched: unmatched, exact: exact))
                        && referencePass.count > 0 && referencePass.fraction == 1,
                     String(format: "%@; %d fallback rows against the /proc/stat reference: %.0f%% within ±2 pp (median deviation %.2f pp, worst %.2f pp; rows are timed to the second)",
                            config.profile == .metrics ? "\(compared) fallback rows matched the published samples \(exact ? "exactly" : "NOT exactly: \(mismatches)"), \(unmatched) without a published sample" : "no published samples on this client (numeric fallback only)",
                            referenced, referencePass.fraction * 100, referencePass.median, worst))

        // (c) the pause is a labelled gap with its duration, never a zero.
        let points = host.points("CPU busy")
        let gaps = points.filter { $0.gap?.contains("paused") == true }
        let fallbackGaps = (GateSeries.fallbackRows(session, GateSeries.cpuGraph, day: GateSeries.utcDay())["CPU busy"] ?? [])
            .filter { $0.text.hasPrefix("paused") }
        let zeros = points.filter { $0.value == 0 && $0.at >= pauseFrom - interval && $0.at <= pauseTo + interval }.count
        let interpolated = points.filter { $0.value != nil && $0.at > pauseFrom + interval && $0.at < pauseTo - interval }.count
        ledger.check("E2c", DashboardGatePredicates.pauseShown(
                            fallbackGaps: fallbackGaps.map(\.text), nativeGaps: config.profile == .metrics ? gaps.count : nil,
                            pause: 3 * interval, interval: interval, zeros: zeros, interpolated: interpolated),
                     "pause of \(3 * interval) s: \(gaps.count) paused gap item(s) in the series, fallback rows \(fallbackGaps.map(\.text)); \(zeros) zero values and \(interpolated) values inside the pause; panel summary while paused: \"\(pausedLine)\"; sampling line: \"\(samplingLine)\"")

        // (d) the recording start, and after the worker's exit the history stays, read-only.
        let historyLine = session.text(Self.historyLine)
        let drillSummary = session.node(GateSeries.drillGraph)?.valueDescription ?? ""
        _ = try await box.waitForLog(name, "end", timeout: 60, run: trendRun)
        try await session.waitFor("the exited process's history", timeout: 20) {
            (session.node(GateSeries.drillGraph)?.valueDescription ?? "").contains("exited")
        }
        try await Task.sleep(for: .milliseconds(Int(2 * interval * 1000)))
        let exited = session.node(GateSeries.drillGraph)?.valueDescription ?? ""
        let kept = !(GateSeries.read(session, GateSeries.drillGraph)["CPU"] ?? []).isEmpty
        let inspectorAfter = session.text(inspectorProcess)
        let targetsExited = inspectorAfter.hasPrefix("Selected process: PID \(pid) ")
        // The action controls the window offers (PX-073-G14): Terminate… in the Process menu, the
        // toolbar and the inspector, and Prepare Dry Run in the Terminate sheet they present.
        let prepareEnabled = [prepare, terminateItem, toolbarTerminate, inspectorTerminate]
            .contains { session.node($0)?.state.enabled ?? false }
        // Whatever the controls show, the server is the authority: a Prepare for the exited
        // process must be refused (dry-run executor; nothing is ever signalled).
        var refusal = "not pressed"
        if prepareEnabled && targetsExited {
            try await session.prepareInTerminateSheet()
            try await Task.sleep(for: .seconds(2))
            refusal = session.text(actionsStatus)
            // The tasks that follow use the window: the sheet is dismissed.
            try await session.cancelTerminateSheet()
        }
        let refused = !(prepareEnabled && targetsExited) || refusal.lowercased().contains("refused")
        // "No action is enabled for it": the control itself, not only the server's refusal.
        ledger.check("E2d", drillSummary.contains("recorded since") && kept && exited.contains("exited") && refused
                        && !(prepareEnabled && targetsExited),
                     "history line \"\(historyLine)\"; drill-down \"\(drillSummary)\"; after the exit \"\(exited)\", samples kept: \(kept); inspector \"\(inspectorAfter)\"; Terminate… or Prepare shown enabled: \(prepareEnabled); a Prepare for the exited process: \"\(refusal)\"")

        // (e) retained samples within section 7's caps.
        var counts: [String] = []
        var retained: [(graph: UInt64, count: Int, cap: Int)] = []
        for graph in [GateSeries.cpuGraph, GateSeries.memoryGraph, GateSeries.diskGraph, GateSeries.networkGraph, GateSeries.drillGraph,
                      GateSeries.residentGraph, GateSeries.diskDeviceGraph, GateSeries.networkDeviceGraph] {
            let fallbackRows = GateSeries.fallbackRows(session, graph, day: GateSeries.utcDay())
            for (label, rows) in fallbackRows {
                counts.append("#\(graph) \(label) fallback \(rows.count)")
                retained.append((graph, rows.count, 60))
            }
            if config.profile == .metrics, let snapshot = session.graph(graph) {
                for series in snapshot.series {
                    counts.append("#\(graph) \(series.label) \(series.samples.count)")
                    retained.append((graph, series.samples.count, 900))
                }
            }
        }
        ledger.check("E2e", DashboardGatePredicates.retainedWithinCaps(retained, required: GateSeries.cpuGraph),
                     "retained: \(counts.joined(separator: ", ")) (caps: 900 samples per series, 60 fallback rows per series; the CPU panel's required)")
    }

    /// E2(a)'s judgement, `DashboardGateTransitions.judge` (unit tested by
    /// DashboardGateTransitionTests): the sample whose window holds the worker's logged time shows the
    /// overlap it should, the sample before it the old level and the one after it the new level.
    @MainActor
    static func transitions(_ points: [GatePoint], _ logged: [(String, Double)], interval: Double, uncertainty: Double)
        -> (seen: Int, tried: Int, detail: String) {
        let outcome = DashboardGateTransitions.judge(
            points.map { (at: $0.at, value: $0.value) }, logged: logged.map { (word: $0.0, at: $0.1) },
            interval: interval, uncertainty: uncertainty)
        return (outcome.seen, outcome.tried, outcome.detail)
    }

    @MainActor
    static func fractionWithin(_ rows: [GatePoint], _ reference: [GateSample], interval: Double, tolerance: Double)
        -> (fraction: Double, median: Double, worst: Double, count: Int) {
        var deviations: [Double] = []
        for row in rows {
            guard let value = row.value else { continue }
            // The best of the reference intervals the whole-second time allows.
            let candidates = stride(from: -0.5, through: 0.5, by: 0.1).compactMap {
                GateReference.cpuBusy(reference, from: row.at + $0 - interval, to: row.at + $0)
            }
            if let best = candidates.map({ abs($0 - value) }).min() { deviations.append(best) }
        }
        guard !deviations.isEmpty else { return (0, .infinity, .infinity, 0) }
        return (Double(deviations.filter { $0 <= tolerance }.count) / Double(deviations.count), median(deviations),
                deviations.max() ?? .infinity, deviations.count)
    }

    // MARK: E3 Inspect disk and network activity

    @MainActor
    static func e3(_ session: GateSession, box: GateBox, ledger: GateLedger) async throws {
        let config = session.config
        let interval = config.interval
        var structureChanges: [String] = []
        var changeCounts: [Int] = []
        func structural(_ what: String, _ act: () async throws -> Void) async throws {
            let from = session.tap?.inbound.count ?? 0
            try await act()
            try await Task.sleep(for: .milliseconds(Int(2 * interval * 1000) + 500))
            let count = (session.tap?.inbound ?? []).dropFirst(from).filter(\.structural).count
            structureChanges.append("\(what): \(count)")
            changeCounts.append(count)
        }
        // The Disk and Network cards record their aggregates from the start (PX-073-G16: no panel
        // is expanded, so nothing changes structure here), with the harness reading /proc meanwhile.
        _ = try await box.helper(["sampler", "/home/srui/rdash/log/e3-first.jsonl", "60", "100"], detached: true)
        try await Task.sleep(for: .seconds(2))
        var firstItems: [String] = []
        for (graph, panel) in [(GateSeries.diskGraph, "Disk"), (GateSeries.networkGraph, "Network")] {
            try await session.waitFor("\(panel) samples", timeout: 20) { GateSeries.read(session, graph).values.contains { $0.count >= 2 } }
            for (label, points) in GateSeries.read(session, graph) {
                firstItems.append("\(panel) \(label) first item \(points.first?.text ?? "none")")
            }
        }
        // Show the Disks and the Network page and select the box's disk and interface in the page's
        // table: the page's inspector graph then shows that device's own series (PX-073-G16; the
        // Show series buttons are gone). Showing the page and selecting the device, the whole of
        // what a user does to see a device's series, changes structure exactly once.
        let disk = "nvme0n1"
        let interface = try await Self.primaryInterface(box)
        for (page, table, device, graph) in [(disksPage, diskTable, disk, GateSeries.diskDeviceGraph),
                                             (networkPage, networkTable, interface, GateSeries.networkDeviceGraph)] {
            try await session.waitFor("\(device) listed", timeout: 20) { session.rows(table).contains { $0.cells.first == device } }
            let row = try #require(session.rows(table).first { $0.cells.first == device })
            try await structural("Select \(device) and show its series") {
                try await session.showPage(page)
                try await session.select(table: table, item: row.itemID)
                try await session.waitFor("the series of \(device)", timeout: 20) {
                    !GateSeries.read(session, graph, device: device).isEmpty
                }
            }
            try await session.waitFor("\(device) series samples", timeout: 20) {
                GateSeries.read(session, graph, device: device).contains { $0.value.count >= 2 }
            }
            for (label, points) in GateSeries.read(session, graph, device: device).sorted(by: { $0.key < $1.key }) {
                firstItems.append("\(label) first item \(points.first?.text ?? "none")")
            }
        }
        // The card's aggregate series and the page inspector's device series, by label. The two
        // graphs label their series alike since PX-073-G15 (`Read`, `Written`), so a device's are
        // named with it (`Read nvme0n1`: `GateSeries.read(_:_:device:)`) and never coincide with
        // the card's.
        func diskSeries() -> [String: [GatePoint]] {
            GateSeries.read(session, GateSeries.diskGraph)
                .merging(GateSeries.read(session, GateSeries.diskDeviceGraph, device: disk)) { card, _ in card }
        }
        func networkSeries() -> [String: [GatePoint]] {
            GateSeries.read(session, GateSeries.networkGraph)
                .merging(GateSeries.read(session, GateSeries.networkDeviceGraph, device: interface)) { card, _ in card }
        }
        ledger.measure("E3_first_items", firstItems.joined(separator: "; "))
        // A series shown after collection started begins with the collector's current rate, so a
        // first 0 B/s is a false zero only if the box itself moved bytes then (checked against the
        // harness's reads). The very first sample of a fresh srtop is checked in E4 (replacement).
        let firstReference = try await box.samples("/home/srui/rdash/log/e3-first.jsonl")
        var falseZeros: [String] = [], unsettled: [String] = []
        for (series, panel) in [(GateSeries.read(session, GateSeries.diskGraph), "disk"),
                                (GateSeries.read(session, GateSeries.diskDeviceGraph, device: disk), "disk"),
                                (GateSeries.read(session, GateSeries.networkGraph), "network"),
                                (GateSeries.read(session, GateSeries.networkDeviceGraph, device: interface), "network")] {
            for (label, points) in series {
                guard let first = points.first, first.value == 0 else { continue }
                // `Read`, `Written`, `In`, `Out` are the card's aggregates; with a device's name
                // after the direction (`Read nvme0n1`) the series is that device's.
                let words = label.split(separator: " ").map(String.init)
                let device = words.count > 1 ? words.last : nil
                let index = (words.first == "Read" || words.first == "In") ? 0 : 1
                let counter: (GateSample) -> Double? = { sample in
                    let table = panel == "disk" ? sample.disk : sample.net
                    let scale = panel == "disk" ? 512.0 : 1.0
                    if let device { return table[device].map { Double($0[index]) * scale } }
                    return table.values.map { Double($0[index]) * scale }.reduce(0, +)
                }
                // No read covering the first item's interval settles nothing (PR #151 review: it was
                // read as no bytes moved).
                switch DashboardGatePredicates.firstZero(moved: GateReference.rate(firstReference, from: first.at - interval, to: first.at, counter)) {
                case .settled: break
                case .falseZero(let moved): falseZeros.append(String(format: "%@ first 0 B/s while the box moved %.0f B/s", label, moved))
                case .unsettled: unsettled.append("\(label) first 0 B/s with no harness read of its interval")
                }
            }
        }
        ledger.check("E3c", falseZeros.isEmpty && unsettled.isEmpty,
                     "first items of the cards' series and of the selected devices' series: \(firstItems.joined(separator: "; ")); false zeros: \(falseZeros.isEmpty ? "none" : falseZeros.joined(separator: "; ")); unsettled: \(unsettled.isEmpty ? "none" : unsettled.joined(separator: "; ")) (no check observes a published warming-up item; PX-073-G06)")

        // The transfers, with the harness's own /proc reads.
        _ = try await box.helper(["sampler", "/home/srui/rdash/log/e3-sampler.jsonl", "150", "100"], detached: true)
        let trafficFrom = session.tap?.inbound.count ?? 0
        let trafficStart = Date().timeIntervalSince1970
        let diskAccumulator = GateAccumulator(), netAccumulator = GateAccumulator()
        // Each transfer is waited for until its `end`, its helper's `error`, or a deadline from
        // its own size and pace plus a margin for fsync, SSH reads and the last interval (PR #151
        // review: a transfer that failed after `start` was polled until the test's time limit).
        // A failed or late transfer is recorded under E3(a) with its log, and E3 goes on.
        var transferFailures: [String] = []
        func waitForTransfer(_ name: String, run: String, seconds: Double, accumulate: () -> Void,
                             alsoFailed: () async -> GatePoll.Step = { .pending }) async throws -> Double? {
            let outcome = try await GatePoll.until(
                deadline: Date().timeIntervalSince1970 + seconds, every: 1, now: { Date().timeIntervalSince1970 },
                sleep: { try await Task.sleep(for: .milliseconds(Int($0 * 1000))) }) {
                accumulate()
                let step = GatePoll.step(await box.log(name, run: run))
                if case .pending = step { return await alsoFailed() }
                return step
            }
            switch outcome {
            case .done(let at): return at
            case .failed(let reason): transferFailures.append("\(name) failed (\(reason))")
            case .expired: transferFailures.append(String(format: "%@ not ended within %.0f s", name, seconds))
            }
            let tail = (await box.log(name, run: run)).suffix(3).map { "\($0.word) \($0.rest.joined(separator: " "))" }
            transferFailures[transferFailures.count - 1] += "; its log ends \(tail)"
            return nil
        }
        let diskMiB = 512.0, diskChunkMiB = 8.0, diskSeconds = 24.0
        let diskRun = GateBox.runToken()
        _ = try await box.helper(["disk", String(Int(diskMiB)), String(Int(diskChunkMiB)), String(Int(diskSeconds))], detached: true, run: diskRun)
        let diskStart = try await box.waitForLog("disk", "start", timeout: 30, run: diskRun)
        let diskEnd = try await waitForTransfer("disk", run: diskRun, seconds: diskSeconds + 30) {
            diskAccumulator.add(diskSeries())
        }
        try await Task.sleep(for: .milliseconds(Int(2 * interval * 1000) + 500))
        diskAccumulator.add(diskSeries())

        var netStart = 0.0, netEnd: Double?
        if let peer = config.peer, let target = config.privateIP {
            // 256 MiB at 10,240 KiB/s: 25.6 s; the receiver gives up after 120 s.
            let sendMiB = 256.0, sendKiB = 10240.0, receiveSeconds = 120.0
            let receiveRun = GateBox.runToken(), sendRun = GateBox.runToken()
            _ = try await box.helper(["net-recv", "47300", String(Int(receiveSeconds))], detached: true, run: receiveRun)
            _ = try await box.waitForLog("net-recv", "listening", timeout: 30, run: receiveRun)
            _ = try await box.helper(["net-send", target, "47300", String(Int(sendMiB)), String(Int(sendKiB))], on: peer, detached: true, run: sendRun)
            netStart = try await box.waitForLog("net-recv", "start", timeout: 30, run: receiveRun)
            netEnd = try await waitForTransfer("net-recv", run: receiveRun, seconds: min(receiveSeconds, sendMiB * 1024 / sendKiB + 30), accumulate: {
                netAccumulator.add(networkSeries())
            }, alsoFailed: {
                // This sender's own failure, on the peer box, ends the wait as well; an earlier
                // sender's lines there carry another token.
                if case .failed(let reason) = GatePoll.step(await box.log("net-send", on: peer, run: sendRun)) { return .failed("the sender: \(reason)") }
                return .pending
            })
            try await Task.sleep(for: .milliseconds(Int(2 * interval * 1000) + 500))
            netAccumulator.add(networkSeries())
        }
        let trafficSeconds = Date().timeIntervalSince1970 - trafficStart
        let reference = try await box.samples("/home/srui/rdash/log/e3-sampler.jsonl")

        // (a) mean rates over the transfers against /proc/diskstats and /proc/net/dev.
        var rateNotes: [String] = []
        var ratesPass = true
        func compare(_ points: [GatePoint], from: Double, to: Double, what: String, _ counter: (GateSample) -> Double?) {
            let inside = points.filter { $0.value != nil && $0.at - interval >= from && $0.at <= to + interval }
            guard let first = inside.first, let last = inside.last, inside.count >= 5 else {
                rateNotes.append("\(what): only \(inside.count) samples")
                ratesPass = false
                return
            }
            let mean = inside.compactMap(\.value).reduce(0, +) / Double(inside.count)
            let expected = GateReference.rate(reference, from: first.at - interval, to: last.at, counter) ?? .nan
            let deviation = abs(mean - expected) / max(expected, 1)
            rateNotes.append(String(format: "%@ mean %.0f B/s over %d samples, reference %.0f B/s (%.1f%%)", what, mean, inside.count, expected, deviation * 100))
            ratesPass = ratesPass && deviation <= 0.10
        }
        if let diskEnd {
            compare(diskAccumulator.points("Written \(disk)"), from: diskStart, to: diskEnd, what: "Written \(disk)") { s in s.disk[disk].map { Double($0[1]) * 512 } }
            compare(diskAccumulator.points("Written"), from: diskStart, to: diskEnd, what: "Written (aggregate)") { s in s.disk[disk].map { Double($0[1]) * 512 } }
        }
        if config.peer != nil {
            if let netEnd {
                compare(netAccumulator.points("In \(interface)"), from: netStart, to: netEnd, what: "In \(interface)") { s in s.net[interface].map { Double($0[0]) } }
                compare(netAccumulator.points("Out \(interface)"), from: netStart, to: netEnd, what: "Out \(interface)") { s in s.net[interface].map { Double($0[1]) } }
                compare(netAccumulator.points("In"), from: netStart, to: netEnd, what: "In (aggregate)") { s in s.net[interface].map { Double($0[0]) } }
            }
        } else {
            rateNotes.append("network transfer not run: no peer box")
            ratesPass = false
        }
        if !transferFailures.isEmpty {
            rateNotes.append("transfers that did not complete: " + transferFailures.joined(separator: "; "))
            ratesPass = false
        }
        ledger.check("E3a", ratesPass, rateNotes.joined(separator: "; "))

        // (b) each figure states unit, scope, interval and sample time; (d) names no process.
        let summaries = [GateSeries.diskGraph, GateSeries.networkGraph].map { session.node($0)?.valueDescription ?? "" }
        // The sections' lines (now read in the cards' About dialogs) and, since PX-073-G16, the
        // lines of the Disks and Network inspectors for the selected device: its name and
        // subtitle, the Activity heading, and (PX-073-G15) each row's label and value.
        let fieldRows = [diskFields, networkFields].flatMap { session.node($0)?.childIDs.map(\.value) ?? [] }
        let deviceLines = ([139, 144, diskInspector, diskActivity, networkInspector, networkActivity] + fieldRows).flatMap { section in
            (session.node(section)?.childIDs ?? []).compactMap { session.node($0.value)?.text }
        }
        let stated = summaries.allSatisfy { $0.contains("/s") && $0.contains("every ") && $0.contains(" UTC") }
        let scoped = [GateSeries.diskGraph, GateSeries.networkGraph].allSatisfy { graph in
            (session.node(graph)?.label ?? "").isEmpty == false
        }
        ledger.check("E3b", stated && scoped,
                     "panel summaries: \(summaries); graph labels: \([GateSeries.diskGraph, GateSeries.networkGraph].map { session.node($0)?.label ?? "" }); section lines: \(deviceLines)")
        // A process named as responsible: a PID or a workload's own name (python3 moves the
        // bytes, rdash-* are the workers). “srtop's network namespace” names a scope, not a cause.
        let processWords = ["python3", "rdash", "PID "]
        let named = (summaries + deviceLines).filter { line in processWords.contains { line.contains($0) } }
        ledger.check("E3d", DashboardGatePredicates.namesNoProcess(summaries: summaries, lines: deviceLines, words: processWords),
                     (named.isEmpty ? "no panel or section line names a process" : "lines naming a process: \(named)")
                        + " (\(summaries.filter { !$0.isEmpty }.count) of \(summaries.count) panel summaries and \(deviceLines.count) section lines read)")

        // (e) structure changed exactly once per change; per-sample traffic under the bound.
        let window = (session.tap?.inbound ?? []).dropFirst(trafficFrom)
        let dashboardRate = Double(window.filter(\.dashboard).reduce(0) { $0 + $1.bytes }) / trafficSeconds
        let sectionsRate = Double(window.filter(\.sections).reduce(0) { $0 + $1.bytes }) / trafficSeconds
        let allRate = Double(window.reduce(0) { $0 + $1.bytes }) / trafficSeconds
        ledger.check("E3e", DashboardGatePredicates.structureAndTraffic(changes: changeCounts, dashboardRate: dashboardRate, bound: 8192),
                     String(format: "structural transactions per change: %@; during the transfers (%.0f s, every card recording, one device's series in each of the Disks and Network inspectors) the dashboard's own transactions %.0f B/s (bound 8,192 B/s); the disk and network sections %.0f B/s and all transactions %.0f B/s, reported beside it (A12)",
                            structureChanges.joined(separator: ", "), trafficSeconds, dashboardRate, sectionsRate, allRate))
        // The tasks that follow read the Processes page: its table's viewport and its inspector.
        try await session.showPage(processesPage)
    }

    static func primaryInterface(_ box: GateBox) async throws -> String {
        let route = try await box.exec(["ip", "-o", "route", "show", "default"])
        let words = route.split(separator: " ").map(String.init)
        let index = try #require(words.firstIndex(of: "dev"), "a default route: \(route)")
        return words[index + 1]
    }

    // MARK: E4 Recover after disconnect

    @MainActor
    static func e4(_ session: GateSession, box: GateBox, clock: GateClock, rtt: Double, long: Bool, ledger: GateLedger) async throws {
        let config = session.config
        let interval = config.interval
        let name = "rdash-e4-\(Int.random(in: 1000...9999))"
        _ = try await box.helper(["busy", name, "120"], detached: true)
        // A second owned row the filter keeps, so a Down Arrow and a T35 selection while stale
        // have another row to move to (verification round 1, finding 1).
        let other = "rdash-i-\(Int.random(in: 1000...9999))"
        _ = try await box.helper(["idle", other, "600"], detached: true)
        if let peer = config.peer, let target = config.privateIP {
            _ = try await box.helper(["net-recv", "47301", "200"], detached: true, run: GateBox.runToken())
            try await Task.sleep(for: .seconds(2))
            _ = try await box.helper(["net-send", target, "47301", "256", "2048"], on: peer, detached: true, run: GateBox.runToken())
        }
        // A filter set and the worker selected.
        if !(session.text(filterStatus).contains("\"rdash\"")) {
            _ = try await Self.typeFilter(session, "rdash", ledger: ledger)
        }
        try await session.waitFor("\(name) and \(other) listed", timeout: 30) {
            let names = session.tableRows().compactMap { $0.cells.count > 1 ? $0.cells[1] : nil }
            return names.contains(name) && names.contains(other)
        }
        let rows = session.tableRows()
        let index = try #require(rows.firstIndex { $0.cells.count > 1 && $0.cells[1] == name })
        let pid = rows[index].cells[0]
        // The user's own selection of the worker, natively, so the highlight is the user's.
        let table = try #require(session.nativeTable)
        table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
        let inspected = "Selected process: PID \(pid) · \(name)"
        try await session.waitFor("\(name) inspected", timeout: 20) { session.text(inspectorProcess).hasPrefix(inspected) }
        let filterBefore = session.text(filterStatus)
        let viewportBefore = table.rows(in: table.visibleRect)
        let selectedBefore = table.selectedRow

        // The commit rate, for the long cut.
        let revisionFrom = session.revision
        try await Task.sleep(for: .seconds(15))
        let commitRate = Double(session.revision - revisionFrom) / 15
        ledger.measure("E4_commit_rate_per_s", String(format: "%.2f", commitRate))

        // Short cut.
        let short = try await Self.cutAndResume(session, clock: clock, rtt: rtt, detached: 10, label: "E4 short cut", ledger: ledger)
        ledger.check("E4c-short", short.events == ["connecting", "ready"] && short.completed <= 12 * rtt + 3,
                     String(format: "after a 10 s cut: attempt %@ (RESUME_OK needs no resynchronization), complete %.2f s after the reconnect (limit 12 × RTT %.0f ms + 3 s = %.2f s)",
                            "\(short.events)", short.completed, rtt * 1000, 12 * rtt + 3) + "; " + short.currency)
        let viewportAfter = table.rows(in: table.visibleRect)
        // The committed filter text (the status line's row counts move with the host).
        func committed(_ line: String) -> String { line.split(separator: "\"").dropFirst().first.map(String.init) ?? line }
        ledger.check("E4d", session.text(inspectorProcess).hasPrefix(inspected) && committed(session.text(filterStatus)) == committed(filterBefore)
                        && table.selectedRow == selectedBefore && selectedBefore == index && abs(viewportAfter.location - viewportBefore.location) <= 1,
                     "after RESUME_OK: inspector \"\(session.text(inspectorProcess))\" (expected \"\(inspected)\"), filter \"\(session.text(filterStatus))\", selected row \(table.selectedRow) (before \(selectedBefore)), viewport \(viewportAfter) (before \(viewportBefore))")
        // (e) the samples the server took while detached, and none it did not take, in the host
        // series and in the selected worker's history (PR #151 review: both, by the same rules),
        // with the graphs' fallback rows and their ids in either profile.
        let tolerance = config.profile == .fallback ? 1.0 : 0.25
        let uncertainty = config.profile == .fallback ? 0.5 : 0
        let day = GateSeries.utcDay()
        let hostSeries = GateSeries.read(session, GateSeries.cpuGraph)
        let hostRows = GateSeries.fallbackRows(session, GateSeries.cpuGraph, day: day)
        let historySeries = GateSeries.read(session, GateSeries.drillGraph)
        let historyRows = GateSeries.fallbackRows(session, GateSeries.drillGraph, day: day)
        for (key, graph) in [("E4e_host_series", hostSeries), ("E4e_host_rows", hostRows),
                             ("E4e_history_series", historySeries), ("E4e_history_rows", historyRows)] {
            ledger.measure(key, DashboardGateDetached.record(graph, cut: short.cutBox, reconnect: short.reconnectBox, interval: interval))
        }
        ledger.measure("E4e_cut_reconnect", String(format: "%.3f %.3f", short.cutBox, short.reconnectBox))
        for check in DashboardGateDetached.criterion(
            host: hostSeries, hostRows: hostRows, history: historySeries, historyRows: historyRows,
            cut: short.cutBox, reconnect: short.reconnectBox, interval: interval, tolerance: tolerance, uncertainty: uncertainty) {
            ledger.check(check.id, check.passed, check.detail)
        }

        if long {
            // Twice the journal's 1,024 entries at the measured commit rate: the rate falls while no
            // client is attached, and a cut the journal still covers would resume, not resynchronize.
            let needed = min(900, Int((2 * 1024 / max(commitRate, 0.1)).rounded(.up)))
            let longCut = try await Self.cutAndResume(session, clock: clock, rtt: rtt, detached: Double(needed), label: "E4 long cut", ledger: ledger)
            ledger.check("E4c-long", longCut.events.contains("resynchronizing") && longCut.events.last == "ready" && longCut.completed <= 12 * rtt + 3,
                         String(format: "after a %d s cut (2 × the 1,024-entry journal at %.2f commits/s): attempt %@, complete %.2f s after the reconnect (limit %.2f s)",
                                needed, commitRate, "\(longCut.events)", longCut.completed, 12 * rtt + 3) + "; " + longCut.currency)
        }

        // Replacement: an intent prepared for a live owned worker (PR #151 review: the busy worker
        // may have ended during the long cut), srtop restarted while attached.
        let target = "rdash-r-\(Int.random(in: 1000...9999))"
        _ = try await box.helper(["idle", target, "120"], detached: true)
        try? await session.waitFor("\(target) listed", timeout: 30) {
            session.tableRows().contains { $0.cells.count > 1 && $0.cells[1] == target }
        }
        if let index = session.tableRows().firstIndex(where: { $0.cells.count > 1 && $0.cells[1] == target }) {
            session.nativeTable?.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
            try? await session.waitFor("\(target) inspected", timeout: 20) {
                session.text(inspectorProcess).contains("\u{00B7} \(target)") && session.node(prepare)?.state.enabled == true
            }
            if session.node(prepare)?.state.enabled == true {
                // Prepared in the Terminate sheet, which stays presented through the restart: the
                // new incarnation's sheet is dismissed and holds no intent.
                try await session.prepareInTerminateSheet()
                try? await session.waitFor("an intent for \(target)", timeout: 20) {
                    session.text(actionsStatus).contains("Prepared #") && session.text(actionsStatus).contains(target)
                }
            }
        }
        let intentBefore = session.text(actionsStatus)
        let prepared = intentBefore.contains("Prepared #") && intentBefore.contains(target)
        let identityBefore = session.window?.sessionIdentityText ?? ""
        let historyBefore = session.text(historyLine)
        let generations = session.taps.count
        try await box.restartSrtop()
        try await session.waitFor("disconnected by the restart", timeout: 30) {
            if case .disconnected = session.status { return true }
            return false
        }
        let reconnectAt = Date().timeIntervalSince1970
        session.reconnect()
        try await session.waitFor("rebuilt from the new incarnation", timeout: 60) {
            session.status == .connected && session.taps.count > generations && (session.window?.subtitle ?? "x") == ""
                && session.tableRows().count > 0
        }
        try session.present()
        let rebuilt = Date().timeIntervalSince1970 - reconnectAt
        let events = session.recorder.events(of: session.taps.count)
        try await session.waitFor("the new recording", timeout: 20) { session.text(historyLine) != historyBefore && !session.text(historyLine).isEmpty }
        let identityAfter = session.window?.sessionIdentityText ?? ""
        let intentAfter = session.text(actionsStatus)
        let confirmEnabled = intentAfter.contains("Prepared #")
        ledger.check("E4f", events.contains("replaced") && identityAfter != identityBefore && !identityAfter.isEmpty
                        && session.text(historyLine) != historyBefore,
                     String(format: "attempt %@ rebuilt in %.2f s; identity \"%@\" -> \"%@\"; history \"%@\" -> \"%@\"",
                            "\(events)", rebuilt, identityBefore, identityAfter, historyBefore, session.text(historyLine)))
        // No old intent survives: only meaningful when one existed before the restart.
        let intentDetail = "intent before \"\(intentBefore)\", after \"\(intentAfter)\""
        if prepared {
            ledger.check("E4f-intent", !confirmEnabled, intentDetail)
        } else {
            ledger.notExercised("E4f-intent", "no intent could be prepared for \(target) before the restart; " + intentDetail)
        }
        // E3(c) at a fresh start: the CPU series of the new incarnation begins warming up.
        try await session.waitFor("the new CPU series", timeout: 20) { !(GateSeries.read(session, GateSeries.cpuGraph)["CPU busy"] ?? []).isEmpty }
        let first = (GateSeries.read(session, GateSeries.cpuGraph)["CPU busy"] ?? []).first?.text ?? "none"
        ledger.measure("E4_replaced_cpu_first_item", first)
    }

    struct CutResult {
        let events: [String]
        let completed: Double
        let cutBox: Double
        let reconnectBox: Double
        /// The panels (c) waited for, and what was missing if they never all became current.
        let currency: String
    }

    /// Cuts the transport at the relay, checks the stale window, waits `detached` seconds and
    /// reconnects: (a) the stale subtitle within 1 s, (b) nothing zeroed, no selection change and
    /// no action while stale, then the time until the subtitle is clear and every expanded panel
    /// shows a sample newer than the reconnect.
    @MainActor
    static func cutAndResume(_ session: GateSession, clock: GateClock, rtt: Double, detached: Double, label: String, ledger: GateLedger) async throws -> CutResult {
        let window = session.window
        let generations = session.taps.count
        let summariesBefore = [GateSeries.cpuGraph, GateSeries.memoryGraph].map { session.node($0)?.valueDescription ?? "" }
        // (c)'s panels: every one that showed series before the cut, with each of its series
        // (PR #151 review), recorded so the run can be re-judged.
        // Since PX-073-G16 a selected device's series are in its page's inspector graph, no longer
        // in the Disk or Network panel's: those two graphs are waited for like the panels', so the
        // series (c) requires are the ones it required before.
        let panelGraphs: [(String, UInt64)] = [("CPU", GateSeries.cpuGraph), ("Memory", GateSeries.memoryGraph),
                                               ("Disk", GateSeries.diskGraph), ("Network", GateSeries.networkGraph),
                                               ("Disk device", GateSeries.diskDeviceGraph),
                                               ("Network device", GateSeries.networkDeviceGraph)]
        func observePanels() -> [String: [String: [GatePoint]]] {
            Dictionary(uniqueKeysWithValues: panelGraphs.map { ($0.0, GateSeries.read(session, $0.1)) })
        }
        let expected = DashboardGateCurrency.expanded(observePanels())
        ledger.measure("\(label) panels before the cut",
                       expected.keys.sorted().map { "\($0): \(expected[$0]!.sorted().joined(separator: " | "))" }.joined(separator: "; "))
        let cutAt = try await session.relay.cut()
        try await session.waitFor("stale", timeout: 15) { (session.window?.subtitle ?? "").contains("(stale)") }
        let staleAfter = Date().timeIntervalSince1970 - cutAt
        let subtitle = session.window?.subtitle ?? ""
        ledger.check("E4a \(label)", staleAfter <= 1, String(format: "stale subtitle \"%@\" %.0f ms after the relay's EOF (limit 1,000 ms)", subtitle, staleAfter * 1000))
        // (b) while stale.
        let table = try #require(session.nativeTable)
        let selected = table.selectedRowIndexes
        let eventsBefore = session.tap?.events ?? 0
        // The user's Down Arrow on the table, as a real key event (PX-022-G02's gate).
        if let window = session.window {
            window.makeFirstResponder(table)
            let down = String(Character(UnicodeScalar(UInt16(NSDownArrowFunctionKey))!))
            if let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [.numericPad, .function], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, characters: down,
                charactersIgnoringModifiers: down, isARepeat: false, keyCode: 125) {
                table.keyDown(with: event)
            }
        }
        try await Task.sleep(for: .milliseconds(500))
        let selectionHeld = table.selectedRowIndexes == selected
        // T35 too: a semantic selection of another row is refused while detached.
        var automationRefused: Bool?
        let current = selected.first.flatMap { index in session.tableRows().dropFirst(index).first?.itemID }
        if let item = session.tableRows().first(where: { $0.itemID != current })?.itemID {
            do {
                try await session.select(table: 5, item: item)
                automationRefused = false
            } catch {
                // Any thrown error counts as refused; its text is recorded so the kind is visible.
                automationRefused = true
                ledger.measure("\(label) T35 selection while stale", "\(error)")
            }
        }
        // The action controls as the user meets them (PX-073-G14: the inspector's and the toolbar's
        // Terminate…, which present the Terminate sheet, and the sheet's Prepare Dry Run): shown
        // enabled or not, and whether a click on each while detached sends anything (D1 section
        // 18: no new semantic event until a decision).
        let actionButtons = [inspectorTerminate, toolbarTerminate, prepare].compactMap {
            session.renderer?.registry.view(for: NodeId($0)) as? NSButton
        }
        let prepareEnabled = actionButtons.contains { $0.isEnabled }
        for button in actionButtons { NativeActivation.click(button) }
        let summariesStale = [GateSeries.cpuGraph, GateSeries.memoryGraph].map { session.node($0)?.valueDescription ?? "" }
        let zeroed = zip(summariesBefore, summariesStale).contains { before, now in now != before && (now.contains(" 0.0%") || now.contains(" 0 B")) }
        try await Task.sleep(for: .seconds(max(0, detached - (Date().timeIntervalSince1970 - cutAt))))
        let sentWhileStale = (session.tap?.events ?? 0) - eventsBefore
        let listed = table.numberOfRows
        // With fewer than two rows neither selection check can show anything: not exercised.
        let exercised = listed >= 2 && automationRefused != nil
        let kept = DashboardGatePredicates.valuesKept(before: summariesBefore, stale: summariesStale)
        let staleCheck = (exercised && selectionHeld && automationRefused == true && kept && !zeroed && sentWhileStale == 0,
                          "while stale (\(listed) rows listed): the user's Down Arrow moved the selection: \(exercised ? "\(!selectionHeld)" : "not exercised"); T35 selection of another row refused: \(automationRefused.map { "\($0)" } ?? "not exercised"); Terminate… or Prepare shown enabled: \(prepareEnabled), and clicked: events sent while stale \(sentWhileStale); summaries unchanged: \(summariesBefore == summariesStale), zeroed: \(zeroed)")
        // Reconnect.
        let reconnectAt = Date().timeIntervalSince1970
        var connectedAt: Double?, clearedAt: Double?
        session.reconnect()
        // Current: subtitle cleared and every panel expanded before the cut still showing each of
        // its series, each with a sample newer than the reconnect (a fallback row's second + 0.5 s
        // only when its whole second is after it); complete at the later of those times.
        let tracker = DashboardGateCurrency.Tracker(
            expected: expected, after: clock.toBox(reconnectAt) + (session.config.profile == .fallback ? 0.5 : 0))
        do {
            try await session.waitFor("\(label): current again", timeout: max(60, 12 * rtt + 30)) {
                let now = Date().timeIntervalSince1970
                if connectedAt == nil, session.status == .connected, session.taps.count > generations { connectedAt = now }
                if clearedAt == nil, connectedAt != nil, (session.window?.subtitle ?? "x") == "" { clearedAt = now }
                guard session.status == .connected, session.taps.count > generations, (session.window?.subtitle ?? "x") == "" else { return false }
                return tracker.observe(observePanels(), at: now)
            }
        } catch {
            // Never current: (c) fails with what was missing, and the run goes on.
            ledger.measure("\(label) not current", "\(error)")
        }
        let completed = tracker.completedAt.map { max($0, clearedAt ?? $0) - reconnectAt } ?? .infinity
        // The clicks on Terminate… and Prepare while stale must not have been kept and sent after
        // the resume: no intent prepared, no Terminate sheet presented.
        try await Task.sleep(for: .milliseconds(Int(2 * session.config.interval * 1000)))
        let replayed = session.text(actionsStatus).contains("Prepared #") || session.terminateSheetShown
        // The selection part of E4(b) on its own, so its result is visible whatever Prepare shows.
        let selectionDetail = "\(listed) rows listed while stale; the user's Down Arrow moved the selection: \(exercised ? "\(!selectionHeld)" : "not exercised"); a T35 selection of another row was refused: \(automationRefused.map { "\($0)" } ?? "not exercised")"
        if exercised {
            ledger.check("E4b-selection \(label)", selectionHeld && automationRefused == true, selectionDetail)
        } else {
            ledger.notExercised("E4b-selection \(label)", selectionDetail)
        }
        ledger.check("E4b \(label)", staleCheck.0 && !replayed && !prepareEnabled,
                     staleCheck.1 + "; after the resume the stale clicks had presented the Terminate sheet or prepared an intent: \(replayed) (\"\(session.text(actionsStatus))\")")
        // Phases (verification round 2): the attempt's transport made, its first server frame (SSH
        // and the subsystem up), ready (handshake and resume done), every panel current.
        let attempt = session.tap
        ledger.measure("\(label) phases", String(format: "transport made %.2f s, first server frame %.2f s, connected (ready) %.2f s, every panel current %.2f s after the reconnect",
                                                  (attempt?.createdAt ?? .nan) - reconnectAt, (attempt?.firstFrameAt ?? .nan) - reconnectAt,
                                                  (connectedAt ?? .nan) - reconnectAt, completed))
        ledger.measure("\(label) milestones", String(format: "connected %.2f s, subtitle cleared %.2f s, every panel current %.2f s after the reconnect; %d transactions (%d B) arrived in that time",
                                                      (connectedAt ?? .nan) - reconnectAt, (clearedAt ?? .nan) - reconnectAt, completed,
                                                      (session.tap?.inbound ?? []).filter { $0.at >= reconnectAt }.count,
                                                      (session.tap?.inbound ?? []).filter { $0.at >= reconnectAt }.reduce(0) { $0 + $1.bytes }))
        if session.window !== window { try session.present() }
        return CutResult(events: session.recorder.events(of: session.taps.count), completed: completed,
                         cutBox: clock.toBox(cutAt), reconnectBox: clock.toBox(reconnectAt), currency: tracker.detail)
    }

    // MARK: Numbers

    static func ms(_ duration: Duration) -> Double {
        let (seconds, attoseconds) = duration.components
        return Double(seconds) * 1000 + Double(attoseconds) / 1e15
    }

    static func median(_ values: [Double]) -> Double {
        let sorted = values.sorted()
        return sorted.isEmpty ? .nan : sorted[sorted.count / 2]
    }

    static func list(_ values: [Double]) -> String {
        "[" + values.map { String(format: "%.2f", $0) }.joined(separator: ", ") + "]"
    }
}
