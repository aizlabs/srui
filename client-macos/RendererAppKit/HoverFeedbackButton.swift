import AppKit

/// Native button whose pointer feedback is owned entirely by the local renderer (§22.5).
@_spi(Benchmark)
@MainActor
public final class HoverFeedbackButton: NSButton, BorderlessIconSizing {
    /// A quiet icon Button draws no bezel (PX-073-G15, `IconRendering.swift`): it keeps at least
    /// the size its bezel gave it, and draws its pressed state itself.
    var leastIntrinsicSize: NSSize? {
        didSet { invalidateIntrinsicContentSize() }
    }
    var tintsBorderlessIcon = false

    public override var intrinsicContentSize: NSSize {
        boundedIntrinsicSize(super.intrinsicContentSize)
    }

    @_spi(Benchmark)
    public typealias ScreenPointerLocationProvider = @MainActor () -> NSPoint
    @_spi(Benchmark)
    public typealias ApplicationActiveProvider = @MainActor () -> Bool
    @_spi(Benchmark)
    public typealias WindowVisibilityProvider = @MainActor (NSWindow) -> Bool

    @_spi(Benchmark)
    public var screenPointerLocationProvider: ScreenPointerLocationProvider = {
        NSEvent.mouseLocation
    }
    @_spi(Benchmark)
    public var applicationActiveProvider: ApplicationActiveProvider = {
        NSApplication.shared.isActive
    }
    @_spi(Benchmark)
    public var windowVisibilityProvider: WindowVisibilityProvider = { window in
        window.isVisible
            && window.isMiniaturized == false
            && window.occlusionState.contains(.visible)
    }

    private var feedbackTrackingArea: NSTrackingArea?
    private weak var observedWindow: NSWindow?
    private var observesApplicationState = false
    @_spi(Benchmark)
    public private(set) var isPointerInside = false

    private static let windowContextNotifications: [Notification.Name] = [
        NSWindow.didMoveNotification,
        NSWindow.didResizeNotification,
        NSWindow.didMiniaturizeNotification,
        NSWindow.didDeminiaturizeNotification,
        NSWindow.didChangeOcclusionStateNotification,
    ]

    deinit {
        // Selector observers are zeroing-weak on supported macOS versions.
        // Explicit removal still releases registrations immediately.
        NotificationCenter.default.removeObserver(self)
    }

    /// A new title or bezel changes the button's natural size: re-break any wrapping row holding
    /// it (PX-070-G04).
    public override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        WrappingRowView.contentDidChange(in: self)
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        installApplicationStateObserversIfNeeded()
        observeCurrentWindow()
        reconcilePointerState()
    }

    public override func updateTrackingAreas() {
        if let feedbackTrackingArea {
            removeTrackingArea(feedbackTrackingArea)
        }
        super.updateTrackingAreas()
        let trackingArea = NSTrackingArea(
            rect: .zero,
            options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(trackingArea)
        feedbackTrackingArea = trackingArea
        reconcilePointerState()
    }

    public override func mouseEntered(with event: NSEvent) {
        super.mouseEntered(with: event)
        reconcilePointerState()
    }

    public override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        reconcilePointerState()
    }

    public override func draw(_ dirtyRect: NSRect) {
        reconcilePointerState(scheduleDisplay: false)
        super.draw(dirtyRect)
        // A pressed button already has AppKit's own highlight; tinting on top of it reads as a
        // third state that the semantic tree never described. The inset keeps the overlay inside
        // the bezel so it cannot wash out the focus ring drawn around it.
        // A borderless icon has no bezel to show pressed: it draws a stronger tint while it is.
        let pressed = tintsBorderlessIcon && isHighlighted
        guard isEnabled, pressed || (isPointerInside && isHighlighted == false) else { return }
        let overlayRect = bounds.insetBy(dx: 1, dy: 1)
        guard overlayRect.isEmpty == false else { return }
        NSColor.controlAccentColor.withAlphaComponent(pressed ? Self.pressedTintAlpha : Self.hoverTintAlpha).setFill()
        NSBezierPath(
            roundedRect: overlayRect,
            xRadius: 6,
            yRadius: 6
        ).fill()
    }

    static let hoverTintAlpha: CGFloat = 0.10
    static let pressedTintAlpha: CGFloat = 0.22

    /// Recomputes hover from current process state instead of trusting a possibly missed exit.
    @_spi(Benchmark)
    @discardableResult
    public func reconcilePointerState(scheduleDisplay: Bool = true) -> Bool {
        let pointerInside = currentPointerIsInside
        guard pointerInside != isPointerInside else { return pointerInside }
        isPointerInside = pointerInside
        if scheduleDisplay {
            needsDisplay = true
        }
        return pointerInside
    }

    private var currentPointerIsInside: Bool {
        guard applicationActiveProvider(),
              let window,
              windowVisibilityProvider(window),
              isHiddenOrHasHiddenAncestor == false else {
            return false
        }
        let pointInWindow = window.convertPoint(fromScreen: screenPointerLocationProvider())
        // `visibleRect` rather than `bounds`: an ancestor clip (a scroll view) can leave the
        // pointer inside our own coordinate space while the pixels under it belong to something
        // else. The hit test then settles overlap the other way, when a sibling is drawn on top
        // of us at that point and owns the hover.
        guard visibleRect.contains(convert(pointInWindow, from: nil)) else {
            return false
        }
        guard let hit = window.contentView?.hitTest(pointInWindow) else {
            return false
        }
        return hit === self || hit.isDescendant(of: self)
    }

    private func installApplicationStateObserversIfNeeded() {
        guard observesApplicationState == false else { return }
        observesApplicationState = true
        let center = NotificationCenter.default
        center.addObserver(
            self,
            selector: #selector(pointerContextDidChange(_:)),
            name: NSApplication.didBecomeActiveNotification,
            object: NSApplication.shared
        )
        center.addObserver(
            self,
            selector: #selector(pointerContextDidChange(_:)),
            name: NSApplication.didResignActiveNotification,
            object: NSApplication.shared
        )
    }

    private func observeCurrentWindow() {
        let center = NotificationCenter.default
        if let observedWindow {
            for name in Self.windowContextNotifications {
                center.removeObserver(self, name: name, object: observedWindow)
            }
        }
        observedWindow = window
        guard let window else { return }
        for name in Self.windowContextNotifications {
            center.addObserver(
                self,
                selector: #selector(pointerContextDidChange(_:)),
                name: name,
                object: window
            )
        }
    }

    @objc private func pointerContextDidChange(_ notification: Notification) {
        reconcilePointerState()
    }
}
