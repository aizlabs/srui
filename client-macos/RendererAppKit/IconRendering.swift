// IconRendering.swift
// RendererAppKit
//
// macOS mapping of the standard `icon` property of a Button or Toggle (PX-016-G02).
// Implements: §7.1 (the server names a meaning, the client chooses its appearance), §4 inv. 13
// (a value this client cannot map draws no guessed symbol), §22.4 (system symbols), §22.8 (the
// node's `label` stays its accessible name and becomes its tooltip, since no title is drawn) and
// §23 (setting, changing and clearing `icon` restyles the existing control).
//
// A control with an icon draws the icon in place of its title, in a Toolbar and in content. A
// Toggle with an icon is a push-on/push-off button showing a pressed state instead of a checkbox
// with a box nobody would look for beside an icon; so is every Toggle in a Toolbar.
//
// RendererAppKit is the only AppKit-touching client layer; the closed `Icon` enum is
// platform-neutral data in SemanticModel (`RegistryTables.swift`, `Shell.swift`).
import AppKit
import SemanticModel

/// The system symbol each semantic `Icon` value maps to on macOS.
public enum AppKitIcon {
    /// The SF Symbol name of `icon`. Every case is listed: adding an `Icon` value to the registry
    /// does not compile until it is mapped here (§4 inv. 13).
    public static func symbolName(for icon: StandardIcon) -> String {
        switch icon {
        case .pause: "pause.fill"
        case .resume: "play.fill"
        case .refresh: "arrow.clockwise"
        case .tag: "tag"
        case .stop: "xmark.octagon"
        case .topPane: "rectangle.topthird.inset.filled"
        case .trailingSidebar: "sidebar.trailing"
        case .info: "info.circle"
        case .filter: "line.3.horizontal.decrease"
        case .previous: "chevron.backward"
        case .next: "chevron.forward"
        case .disclosureOpen: "chevron.down"
        case .disclosureClosed: "chevron.forward"
        }
    }

    /// The system image of `icon`, or `nil` where this system has no such symbol.
    public static func image(for icon: StandardIcon) -> NSImage? {
        NSImage(systemSymbolName: symbolName(for: icon), accessibilityDescription: nil)
    }
}

extension ControlFactory {
    /// Applies the standard `icon` property to a Button or Toggle.
    func applyIcon(_ value: Value?, to handle: RenderHandle) {
        var icon: StandardIcon?
        if let value {
            switch parseIcon(value) {
            case .success(let parsed):
                icon = parsed
            case .failure(let error):
                // The stores refuse this, so it signals a store bypass: the control keeps its
                // title rather than drawing a guessed symbol (§4 inv. 13).
                RendererDiagnostics.log("icon node=\(handle.nodeID) not drawn: \(error)")
            }
        }
        handle.icon = icon
        refreshButtonFace(of: handle)
        refreshShortcutDiscoverability(of: handle)
    }

    /// Whether `handle`'s control draws no title of its own, so its `label` is shown as its
    /// tooltip: a control with an icon, and every item of a Toolbar.
    func namesItselfByToolTip(_ handle: RenderHandle) -> Bool {
        handle.icon != nil || handle.shellPlacement == .toolbarItem
    }

    /// What a Button or Toggle draws: its title, or its icon in place of the title, with the bezel
    /// its placement calls for. Called when `label`, `icon` or `role` changes; the control is
    /// restyled, never replaced.
    func refreshButtonFace(of handle: RenderHandle) {
        guard handle.nodeType == .button || handle.nodeType == .toggle,
              let button = handle.view as? NSButton else { return }
        let inToolbar = handle.shellPlacement == .toolbarItem
        let image = handle.icon.flatMap(AppKitIcon.image(for:))
        // The title stays the label even when only the image is drawn: it is what the button's
        // cell reports as its accessibility title (§22.8).
        button.title = handle.accessibilityMetadata.label ?? defaultLabel(for: handle.nodeType)
        button.cell?.setAccessibilityLabel(image == nil ? nil : handle.accessibilityMetadata.label)

        var drawsCheckbox = false
        if handle.nodeType == .toggle {
            let push = image != nil || inToolbar
            if push != handle.isPushToggle {
                // `setButtonType` rewrites the image and its position; the state is the node's.
                let state = button.state
                button.setButtonType(push ? .pushOnPushOff : .switch)
                button.state = state
                handle.isPushToggle = push
                if push {
                    button.isBordered = true
                    button.bezelStyle = Self.contentBezel(for: handle.roleToken)
                }
            }
            drawsCheckbox = !push
        }
        if inToolbar {
            button.bezelStyle = .toolbar
        }
        // A checkbox's image is its box, which `setButtonType` owns.
        guard !drawsCheckbox else { return }
        if let image {
            button.image = image
            button.imagePosition = .imageOnly
        } else {
            button.image = nil
            button.imagePosition = .noImage
        }
    }

    /// The bezel of a bordered Button or push Toggle in content, by its action role.
    static func contentBezel(for role: EnumToken?) -> NSButton.BezelStyle {
        role.flatMap(StandardActionRole.init(enumToken:)) == .quiet ? .inline : .rounded
    }
}
