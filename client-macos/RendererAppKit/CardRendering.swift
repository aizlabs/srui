//
// CardRendering.swift
// RendererAppKit
//
// A labelled group drawn as a card (PX-073-G15; §7.1, §10, §22.4, §22.8, §23).
//
// The trigger is semantic and generic: a `Row` or `Column` that has a non-empty `label` (so it is
// already a named accessibility group, PX-073-G04) and whose `role` is Importance `emphasized`.
// Such a group is drawn with a background (`SemanticPalette.cardBackground`), a 1 pt hairline
// border in the separator colour and an 8 pt corner radius, and its `padding_role` is the inset
// of its content (`normal` without one). A labelled group with any other role, and an
// emphasized group without a label, draw nothing, as before.
//
// The drawing is one view placed behind the group's children. It is added and removed in place
// when `label` or `role` changes (§23): the group's own view, its children and their views are
// never rebuilt. It is not an accessibility element and takes no clicks, so the group stays the
// same labelled group to assistive technology and to the pointer (§22.8). Its colours are
// dynamic and resolved when it draws, through its own effective appearance.
//
// RendererAppKit is the only AppKit-touching client layer.
//

import AppKit
import SemanticModel

/// Draws a card's background and border behind the children of a Row or Column.
@MainActor
public final class CardBackgroundView: NSView {
    public static let cornerRadius: CGFloat = 8
    public static let borderWidth: CGFloat = 1
    /// The fill and the hairline border, both dynamic.
    public let fillColor: NSColor = SemanticPalette.cardBackground
    public let borderColor: NSColor = .separatorColor

    public override var isOpaque: Bool { false }

    /// A card takes no clicks: they reach the group's children, or pass through as before.
    public override func hitTest(_ point: NSPoint) -> NSView? { nil }

    public override func isAccessibilityElement() -> Bool { false }

    public override func draw(_ dirtyRect: NSRect) {
        let half = Self.borderWidth / 2
        let path = NSBezierPath(
            roundedRect: bounds.insetBy(dx: half, dy: half),
            xRadius: Self.cornerRadius - half,
            yRadius: Self.cornerRadius - half
        )
        fillColor.setFill()
        path.fill()
        path.lineWidth = Self.borderWidth
        borderColor.setStroke()
        path.stroke()
    }

    /// The colours are appearance-dependent: draw again when the appearance changes.
    public override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }
}

extension ControlFactory {
    /// Whether `handle` is a card: a Row or Column with a non-empty `label` whose `role` is
    /// Importance `emphasized`.
    func isCard(_ handle: RenderHandle) -> Bool {
        (handle.nodeType == .row || handle.nodeType == .column)
            && handle.accessibilityMetadata.label?.isEmpty == false
            && handle.roleToken == .importanceEmphasized
    }

    /// Adds or removes the card drawing of a Row or Column and gives its content the inset its
    /// state calls for. Called when `label` or `role` changes, at build and in place; the
    /// group's view and its children are untouched.
    func refreshCard(of handle: RenderHandle) {
        guard handle.nodeType == .row || handle.nodeType == .column,
              handle.view is NSStackView || handle.view is WrappingRowView else { return }
        let card = isCard(handle)
        if card, handle.cardBackground == nil {
            let background = CardBackgroundView(frame: handle.view.bounds)
            background.translatesAutoresizingMaskIntoConstraints = false
            // Behind every child, present and future: children are added above it.
            handle.view.addSubview(background, positioned: .below, relativeTo: nil)
            NSLayoutConstraint.activate([
                background.leadingAnchor.constraint(equalTo: handle.view.leadingAnchor),
                background.trailingAnchor.constraint(equalTo: handle.view.trailingAnchor),
                background.topAnchor.constraint(equalTo: handle.view.topAnchor),
                background.bottomAnchor.constraint(equalTo: handle.view.bottomAnchor),
            ])
            handle.cardBackground = background
        } else if !card, let background = handle.cardBackground {
            background.removeFromSuperview()
            handle.cardBackground = nil
        }
        // A card's default inset differs from a plain group's.
        applyContainerPadding(to: handle)
    }
}
