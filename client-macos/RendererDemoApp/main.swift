//
// main.swift
// RendererDemoApp
//
// Entry point for the SRUI macOS client and its transport demos.
//

import AppKit
import ConnectionManager
import RendererAppKit
import SemanticModel
import Session
import SwiftUI
import TransportSSH

@main
struct RendererDemoApp {
    @MainActor
    static func main() {
        let application = NSApplication.shared
        application.setActivationPolicy(.regular)
        SRUIApplicationMenu.install(on: application)

        let args = CommandLine.arguments
        // PX-073-G05: `--decline-profile NAME/VERSION` (repeatable) leaves an optional profile out
        // of every CLIENT_HELLO and CLIENT_RESUME (§15). One that cannot be honoured is refused
        // before anything starts.
        let clientCapabilities: CapabilitySet
        do {
            clientCapabilities = try ClientProfileOffer.fromLaunchArguments(args)
        } catch {
            FileHandle.standardError.write(Data("srui-client: \(error)\n".utf8))
            exit(64)
        }
        let declined = ClientProfileOffer.implemented.subtracting(clientCapabilities)
        if !declined.isEmpty {
            FileHandle.standardError.write(Data(
                "srui-client: not offering \(declined.toStringArray().joined(separator: ", ")) (\(ClientProfileOffer.declineOption))\n".utf8))
        }

        if let sshIndex = args.firstIndex(of: "--ssh"), sshIndex + 1 < args.count {
            let host = args[sshIndex + 1]
            var port: UInt16?
            var user: String?
            var subsystem = "srui"
            var identity: String?
            var knownHosts: String?
            var batchMode = true
            var connectTimeout: TimeInterval = 30.0

            if let pIdx = args.firstIndex(of: "--port"), pIdx + 1 < args.count {
                port = UInt16(args[pIdx + 1])
            }
            if let uIdx = args.firstIndex(of: "--user"), uIdx + 1 < args.count {
                user = args[uIdx + 1]
            }
            if let sIdx = args.firstIndex(of: "--subsystem"), sIdx + 1 < args.count {
                subsystem = args[sIdx + 1]
            }
            if let iIdx = args.firstIndex(of: "--identity"), iIdx + 1 < args.count {
                identity = args[iIdx + 1]
            }
            if let kIdx = args.firstIndex(of: "--known-hosts"), kIdx + 1 < args.count {
                knownHosts = args[kIdx + 1]
            }
            if args.contains("--interactive") {
                batchMode = false
            }
            if let tIdx = args.firstIndex(of: "--connect-timeout"), tIdx + 1 < args.count,
               let seconds = TimeInterval(args[tIdx + 1]) {
                connectTimeout = seconds
            }

            let config = SSHConfiguration(
                host: host,
                port: port,
                user: user,
                subsystem: subsystem,
                identityFile: identity,
                knownHostsFile: knownHosts,
                batchMode: batchMode,
                connectTimeout: connectTimeout
            )
            runLiveSession(transport: SSHTransport(configuration: config), clientCapabilities: clientCapabilities)
        } else if let socketIndex = args.firstIndex(of: "--socket"), socketIndex + 1 < args.count {
            let socketPath = args[socketIndex + 1]
            runLiveSession(transport: UnixSocketTransport(socketPath: socketPath), clientCapabilities: clientCapabilities)
        } else if let tcpIndex = args.firstIndex(of: "--tcp"), tcpIndex + 2 < args.count {
            let host = args[tcpIndex + 1]
            let port = UInt16(args[tcpIndex + 2]) ?? 8080
            runLiveSession(transport: TCPSocketTransport(host: host, port: port), clientCapabilities: clientCapabilities)
        } else if args.contains("--demo") {
            RendererDemo.run()
        } else {
            runConnectionManager(clientCapabilities: clientCapabilities)
        }
    }

    @MainActor
    private static func runConnectionManager(clientCapabilities: CapabilitySet) -> Never {
        let application = NSApplication.shared

        let manager = ConnectionManager(clientCapabilities: clientCapabilities)
        let delegate = ConnectionManagerApplicationDelegate(manager: manager)
        ConnectionManagerApplicationDelegate.retained = delegate
        application.delegate = delegate
        application.finishLaunching()
        delegate.start()
        application.run()
        fatalError("NSApplication run loop terminated")
    }

    @MainActor
    private static func runLiveSession(transport: any Transport, clientCapabilities: CapabilitySet) -> Never {
        RendererDiagnostics.log("Launching SRUI Client with live transport...")
        let application = NSApplication.shared

        let renderer = AppKitRenderer()
        let applier = TransactionApplier()
        let outbox = EventOutbox()
        let controller = SessionController(
            transport: transport,
            applier: applier,
            outbox: outbox,
            renderer: renderer,
            clientCapabilities: clientCapabilities
        )
        controller.attachRenderer(renderer)

        let delegate = LiveApplicationDelegate(controller: controller, renderer: renderer)
        LiveApplicationDelegate.retained = delegate
        application.delegate = delegate
        application.finishLaunching()
        delegate.start()
        application.run()
        fatalError("NSApplication run loop terminated")
    }
}

@MainActor
private final class ConnectionManagerApplicationDelegate: NSObject, NSApplicationDelegate,
    CollectionExportMenuAction, NSMenuItemValidation {
    static var retained: ConnectionManagerApplicationDelegate?

    private let manager: ConnectionManager
    private let window: NSWindow
    private var startupTask: Task<Void, Never>?
    private var isStopping = false

    init(manager: ConnectionManager) {
        self.manager = manager

        let hostingController = NSHostingController(
            rootView: ConnectionManagerView(manager: manager)
        )
        window = NSWindow(contentViewController: hostingController)
        window.title = "SRUI Connections"
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable]
        window.setContentSize(NSSize(width: 720, height: 460))
        window.center()
        window.isReleasedWhenClosed = false

        super.init()
    }

    func start() {
        guard startupTask == nil else { return }
        startupTask = Task { [weak self] in
            guard let self else { return }
            await manager.load()
            guard !Task.isCancelled else { return }
            startupTask = nil
            window.makeKeyAndOrderFront(nil)
            NSApplication.shared.activate(ignoringOtherApps: true)
        }
    }

    func applicationShouldHandleReopen(
        _ sender: NSApplication,
        hasVisibleWindows _: Bool
    ) -> Bool {
        guard startupTask == nil else { return true }
        if window.isMiniaturized {
            window.deminiaturize(nil)
        }
        window.makeKeyAndOrderFront(nil)
        NSApplication.shared.activate(ignoringOtherApps: true)
        return true
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    /// File > Export Collection… (PX-094): the local export command for the session whose window
    /// is key.
    @objc func exportCollection(_ sender: Any?) {
        let window = NSApplication.shared.keyWindow ?? NSApplication.shared.mainWindow
        Task { @MainActor in
            let outcome = await manager.exportCollection(
                from: window,
                interaction: AppKitCollectionExportInteraction()
            )
            CollectionExportCommand.present(outcome)
        }
    }

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        menuItem.action == #selector(exportCollection(_:)) ? !manager.isExporting : true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !isStopping else { return .terminateNow }
        isStopping = true
        let startupTask = self.startupTask
        self.startupTask = nil

        Task {
            startupTask?.cancel()
            await startupTask?.value
            await manager.shutdown()
            NSApplication.shared.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }
}

@MainActor
private final class LiveApplicationDelegate: NSObject, NSApplicationDelegate, CollectionExportMenuAction,
    NSMenuItemValidation {
    static var retained: LiveApplicationDelegate?

    private let controller: SessionController
    private let renderer: AppKitRenderer
    private var isStopping = false
    private var isExporting = false

    init(controller: SessionController, renderer: AppKitRenderer) {
        self.controller = controller
        self.renderer = renderer
    }

    func start() {
        NSApplication.shared.activate(ignoringOtherApps: true)
        Task {
            do {
                try await controller.start()
            } catch {
                RendererDiagnostics.log("SessionController start failed: \(error)")
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard !isStopping else { return .terminateNow }
        isStopping = true

        Task {
            await controller.stop()
            NSApplication.shared.reply(toApplicationShouldTerminate: true)
        }
        return .terminateLater
    }

    /// File > Export Collection… (PX-094): the local export command for this session.
    @objc func exportCollection(_ sender: Any?) {
        guard !isExporting else { return }
        isExporting = true
        Task { @MainActor in
            let outcome = await CollectionExportCommand.run(
                controller: controller,
                endpoint: nil,
                interaction: AppKitCollectionExportInteraction()
            )
            isExporting = false
            CollectionExportCommand.present(outcome)
        }
    }

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        menuItem.action == #selector(exportCollection(_:)) ? !isExporting : true
    }
}
