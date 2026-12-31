// SurfacePresentation — whether this process may put surface windows on the user's display.
// Implements the presentation side of §22 (macOS rendering architecture) and §22.3 (a Surface
// maps to an `NSWindow` + root content view).
//
// RendererAppKit is the only AppKit-touching client layer; SemanticModel must never import AppKit.
import AppKit

/// How `LayoutRenderer.showWindows()` brings surface windows into the window list.
///
/// AppKit's activation policy is the process-wide declaration of whether a process presents UI:
/// an app that does sets `.regular` (or `.accessory` for an agent/menu-bar app) during startup,
/// before it creates windows. A process that never declares one keeps AppKit's default
/// `.prohibited`: test hosts (`xctest`, `swiftpm-testing-helper`), the SSH bridge, and any other
/// headless embedder of this renderer.
///
/// `.prohibited` suppresses the Dock tile and activation but *not* window display — ordering a
/// window front from such a process still hands it to the window server, which is why a test run
/// flashes real windows across the developer's desktop and leaves them sitting there when a test
/// process parks instead of exiting.
///
/// So a `.prohibited` host gets `concealed` surfaces: mounted, attached to a real `NSWindow`,
/// laid out, drawable, `isVisible`, and ordered into the window list — but fully transparent,
/// non-interactive, and ordered to the back, so nothing is painted where a user can see it.
/// Every renderer invariant stays observable: native identity, view counts, cell contents,
/// `layoutSubtreeIfNeeded()`, `displayIfNeeded()` and `cacheDisplay(in:to:)` are unaffected by a
/// window's alpha.
@MainActor
public enum SurfacePresentation: Equatable, Sendable {
    /// Order the surface front and make it key: the host app has declared that it presents UI.
    case onScreen
    /// Order the surface in, but transparent, non-interactive and behind everything else.
    case concealed

    /// The presentation implied by a declared activation policy.
    public static func forActivationPolicy(
        _ policy: NSApplication.ActivationPolicy
    ) -> SurfacePresentation {
        switch policy {
        case .regular, .accessory:
            return .onScreen
        case .prohibited:
            return .concealed
        @unknown default:
            return .concealed
        }
    }

    /// The presentation implied by `application`'s declared activation policy.
    public static func forHostApplication(
        _ application: NSApplication = NSApplication.shared
    ) -> SurfacePresentation {
        forActivationPolicy(application.activationPolicy())
    }

    /// Brings `window` into the window list under this policy.
    ///
    /// Either branch fully determines the window's presentation state, so a host that mounted its
    /// surfaces before declaring `.regular`/`.accessory` — or that declares one later and presents
    /// again — gets a visible, interactive window rather than the transparent, click-through one a
    /// previous `concealed` presentation left behind. `1` is `NSWindow`'s own default alpha; a host
    /// that wants a translucent surface sets its alpha after presenting.
    ///
    /// Without `asKey` the window is ordered in just behind the key window, which keeps the
    /// keyboard, and one that is in already keeps its place (PX-073-G12). Neither form activates
    /// the application.
    public func present(_ window: NSWindow, asKey: Bool = true) {
        switch self {
        case .onScreen:
            window.alphaValue = 1
            window.ignoresMouseEvents = false
            if asKey {
                window.makeKeyAndOrderFront(nil)
            } else if !window.isVisible {
                if let key = Self.keyWindow {
                    window.order(.below, relativeTo: key.windowNumber)
                } else {
                    window.orderFront(nil)
                }
            }
        case .concealed:
            window.alphaValue = 0
            window.ignoresMouseEvents = true
            window.orderBack(nil)
        }
    }

    /// The application's key window, or while it is not active, and has none, its frontmost one:
    /// the one that will be key when the user comes back to it.
    public static var keyWindow: NSWindow? {
        let application = NSApplication.shared
        return application.keyWindow ?? application.orderedWindows.first { $0.isVisible && $0.canBecomeKey }
    }

    /// Whether making one of the windows `own` key would take the keyboard from another session's
    /// window, or a sheet on one: the user may be typing there.
    public static func takesKeyFromAnotherSession(
        own: [NSWindow], keyWindow: NSWindow? = SurfacePresentation.keyWindow
    ) -> Bool {
        guard let keyWindow else { return false }
        let holder = keyWindow.sheetParent ?? keyWindow
        return holder.contentView is SurfaceContentView && !own.contains { $0 === holder }
    }
}
