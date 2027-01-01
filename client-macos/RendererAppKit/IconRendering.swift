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
// A quiet icon control (PX-073-G15): a Button or Toggle in content that has an `icon` and whose
// `role` is ActionRole `quiet` is drawn without a bezel, its symbol in the renderer's secondary
// text colour (`SemanticPalette.secondaryText`; a Toggle that is on draws it in the accent
// colour, since it has no bezel to show pressed). It keeps the size its inline bezel gave it, so
// its hit area is not the glyph's, its hover and pressed feedback (`HoverFeedbackButton`), its
// action and its accessibility (the label stays its name, §22.8). Setting or clearing the icon
// or the role restyles the same control (§23). A quiet control without an icon keeps the inline
// bezel, and a toolbar item the toolbar's.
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

/// A Button's or Toggle's native control, which can be drawn without its bezel (a quiet icon
/// control, PX-073-G15) and then still reports the size its bezel gave it.
@MainActor
protocol BorderlessIconSizing: AnyObject {
    /// The least intrinsic size while the control draws no bezel; `nil` with a bezel.
    var leastIntrinsicSize: NSSize? { get set }
    /// Whether the control is a borderless icon, which draws its own pressed feedback.
    var tintsBorderlessIcon: Bool { get set }
}

extension BorderlessIconSizing {
    /// `natural` raised to `leastIntrinsicSize` on each axis that has a metric.
    func boundedIntrinsicSize(_ natural: NSSize) -> NSSize {
        guard let least = leastIntrinsicSize else { return natural }
        func bounded(_ value: CGFloat, _ floor: CGFloat) -> CGFloat {
            value == NSView.noIntrinsicMetric ? value : max(value, floor)
        }
        return NSSize(width: bounded(natural.width, least.width), height: bounded(natural.height, least.height))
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

    /// Whether `handle` is a titled Button its server published as not enabled: its tooltip is
    /// then its `accessible_description` (§22.8, "secondary accessibility description or tooltip
    /// text"), where a server says why it cannot be used (PX-073-G21). An enabled one's title says
    /// enough, and a menu item and an icon show theirs always.
    func explainsItselfWhileDisabled(_ handle: RenderHandle) -> Bool {
        handle.nodeType == .button && !handle.publishedEnabled && !namesItselfByToolTip(handle)
    }

    /// Whether `handle` is a Button whose role is the destructive action (§7.5).
    func isDestructive(_ handle: RenderHandle) -> Bool {
        handle.nodeType == .button
            && handle.roleToken.flatMap(StandardActionRole.init(enumToken:)) == .destructive
    }

    /// What a Button or Toggle draws: its title, or its icon in place of the title, with the bezel
    /// its placement calls for. Called when `label`, `icon` or `role` changes, and when `enabled` does for a
    /// destructive action (its title's colour, PX-073-G21); the control is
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
        if image == nil, !inToolbar, isDestructive(handle), button.isEnabled {
            // A push button ignores `contentTintColor`, so its title says it in red, as the
            // destructive button of a system alert does. Not enabled, it dims like any other.
            let centered = NSMutableParagraphStyle()
            centered.alignment = .center
            button.attributedTitle = NSAttributedString(string: button.title, attributes: [
                .foregroundColor: NSColor.systemRed,
                .font: button.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize),
                .paragraphStyle: centered,
            ])
        }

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
        if !drawsCheckbox {
            if let image {
                button.image = image
                button.imagePosition = .imageOnly
            } else {
                button.image = nil
                button.imagePosition = .noImage
            }
        }
        let quiet = handle.roleToken.flatMap(StandardActionRole.init(enumToken:)) == .quiet
        applyBorderlessIcon(quiet && image != nil && !inToolbar && !drawsCheckbox, to: button, of: handle)
    }

    /// Draws a quiet icon control without its bezel, or gives the bezel back (PX-073-G15). The
    /// borderless control reports at least the size its inline bezel gave it, so the hit area
    /// does not shrink to the glyph.
    private func applyBorderlessIcon(_ borderless: Bool, to button: NSButton, of handle: RenderHandle) {
        guard borderless != handle.isBorderlessIcon else {
            // `applyRole` cleared the quiet role's tint: a borderless icon keeps its own.
            if borderless {
                button.contentTintColor = SemanticPalette.secondaryText
                (button as? SizeReportingCheckbox)?.refreshBorderlessTint()
            }
            return
        }
        handle.isBorderlessIcon = borderless
        let sizing = button as? BorderlessIconSizing
        if borderless {
            sizing?.leastIntrinsicSize = nil
            button.isBordered = true
            button.bezelStyle = .inline
            let bezelled = button.intrinsicContentSize
            button.isBordered = false
            sizing?.leastIntrinsicSize = bezelled
            sizing?.tintsBorderlessIcon = true
            button.contentTintColor = SemanticPalette.secondaryText
            (button as? SizeReportingCheckbox)?.refreshBorderlessTint()
        } else {
            sizing?.leastIntrinsicSize = nil
            sizing?.tintsBorderlessIcon = false
            // A checkbox draws no bezel of its own; every other face takes its bezel back.
            if handle.nodeType == .button || handle.isPushToggle {
                button.isBordered = true
                button.bezelStyle = handle.shellPlacement == .toolbarItem
                    ? .toolbar : Self.contentBezel(for: handle.roleToken)
            }
            // An action role other than quiet set its own tint in `applyRole`. Quiet, no role and
            // a role that is not an action's (an Importance) tint nothing, whatever the
            // borderless icon was tinted with, on or off.
            let action = handle.roleToken.flatMap(StandardActionRole.init(enumToken:))
            if action == nil || action == .quiet {
                button.contentTintColor = nil
            }
        }
        button.invalidateIntrinsicContentSize()
        button.needsDisplay = true
    }

    /// The bezel of a bordered Button or push Toggle in content, by its action role. A quiet
    /// control that has an icon draws no bezel at all (`applyBorderlessIcon`).
    static func contentBezel(for role: EnumToken?) -> NSButton.BezelStyle {
        role.flatMap(StandardActionRole.init(enumToken:)) == .quiet ? .inline : .rounded
    }
}
