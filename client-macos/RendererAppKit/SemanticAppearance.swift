//
// SemanticAppearance.swift
// RendererAppKit
//
// The renderer's own colours and its spacing scale (PX-073-G15; §7.1 the server names a meaning
// and the client chooses its appearance, §10 layout intent, §22.4 native mapping, §22.8
// accessibility). One place for each, so every view that draws "secondary" text, a card or a
// gap reads the same value.
//
// - `SemanticSpacing`: what `spacing_role` and `padding_role` mean in points (none 0, tight 4,
//   normal 8, relaxed 16), for every container. A container without the property keeps its own
//   default, named here too.
// - `SemanticPalette`: dynamic colours defined explicitly (no asset catalogue), each a light
//   and a dark value chosen by the appearance it is drawn in. A colour is resolved when it is
//   drawn, through the drawing view's effective appearance, never through `NSApp`'s: a window
//   whose `appearance` is dark draws its dark values in a light application.
//   `secondaryText` is the one colour of de-emphasised text (a caption, a status line, a graph's
//   axis and legend labels, a card's de-emphasised text). The system's secondary label colour
//   is 50% black, which is below WCAG's 4.5:1 on a light window; this one, the warning and the
//   error text colours reach 4.5:1 on the window background and on `cardBackground` in both
//   appearances (`SemanticAppearanceTests` measures them).
//
// RendererAppKit is the only AppKit-touching client layer.
//

import AppKit
import SemanticModel

/// The spacing scale of `spacing_role` and `padding_role`, in points.
public enum SemanticSpacing {
    public static let none: CGFloat = 0
    public static let tight: CGFloat = 4
    public static let normal: CGFloat = 8
    public static let relaxed: CGFloat = 16

    /// A Surface's and a Dialog's gap between children and inset when the node has no
    /// `spacing_role` / `padding_role`: a window's default margins, not a value of the scale.
    public static let windowDefaultSpacing: CGFloat = 14
    public static let windowDefaultPadding: CGFloat = 20

    /// The points of a SpacingRole or PaddingRole token; `nil` for an absent token or one of
    /// another enum, so each container applies its own default.
    public static func points(for token: EnumToken?) -> CGFloat? {
        switch token {
        case .spacingRoleNone, .paddingRoleNone: none
        case .spacingRoleTight, .paddingRoleTight: tight
        case .spacingRoleNormal, .paddingRoleNormal: normal
        case .spacingRoleRelaxed, .paddingRoleRelaxed: relaxed
        default: nil
        }
    }
}

/// The renderer's own dynamic colours.
public enum SemanticPalette {
    /// De-emphasised text: light `#5C5C61`, dark `#A9A9AE`.
    public static let secondaryText = dynamic("srui.secondaryText", light: 0x5C5C61, dark: 0xA9A9AE)
    /// A card's fill (a labelled group whose role is Importance `emphasized`): light `#F6F6F7`,
    /// dark `#2A2A2C`, a step away from the window background of macOS 26 in both appearances.
    public static let cardBackground = dynamic("srui.cardBackground", light: 0xF6F6F7, dark: 0x2A2A2C)
    /// TextRole `warning`: light `#9A4300`, dark `#FF9F0A`.
    public static let warningText = dynamic("srui.warningText", light: 0x9A4300, dark: 0xFF9F0A)
    /// TextRole `error`: light `#C01C1C`, dark `#FF8A80`.
    public static let errorText = dynamic("srui.errorText", light: 0xC01C1C, dark: 0xFF8A80)
    /// A graph's first series: light `#257DE0`, dark `#338CED`.
    public static let seriesFirst = dynamic("srui.seriesFirst", light: 0x257DE0, dark: 0x338CED)
    /// A graph's second series: light `#F47230`, dark `#E76624`.
    public static let seriesSecond = dynamic("srui.seriesSecond", light: 0xF47230, dark: 0xE76624)

    /// A colour that is `light` in a light appearance and `dark` in a dark one (`0xRRGGBB`).
    public static func dynamic(_ name: String, light: UInt32, dark: UInt32) -> NSColor {
        NSColor(name: NSColor.Name(name)) { appearance in
            let isDark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            return rgb(isDark ? dark : light)
        }
    }

    static func rgb(_ value: UInt32) -> NSColor {
        NSColor(
            srgbRed: CGFloat((value >> 16) & 0xFF) / 255,
            green: CGFloat((value >> 8) & 0xFF) / 255,
            blue: CGFloat(value & 0xFF) / 255,
            alpha: 1
        )
    }

    /// `color` as the sRGB colour it is in `appearance`, or `nil` for a colour with no sRGB form
    /// (a pattern).
    public static func resolved(_ color: NSColor, in appearance: NSAppearance) -> NSColor? {
        var out: NSColor?
        appearance.performAsCurrentDrawingAppearance {
            out = color.usingColorSpace(.sRGB)
        }
        return out
    }

    /// WCAG 2 relative luminance of an sRGB colour (its alpha is ignored).
    public static func relativeLuminance(_ color: NSColor) -> CGFloat {
        func linear(_ channel: CGFloat) -> CGFloat {
            channel <= 0.04045 ? channel / 12.92 : pow((channel + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear(color.redComponent) + 0.7152 * linear(color.greenComponent)
            + 0.0722 * linear(color.blueComponent)
    }

    /// WCAG 2 contrast ratio of `foreground` drawn on `background` in `appearance`. A
    /// translucent foreground (the system's label colours) is composited over the background
    /// first; `nil` when either colour has no sRGB form.
    public static func contrastRatio(
        _ foreground: NSColor, on background: NSColor, in appearance: NSAppearance
    ) -> CGFloat? {
        guard let back = resolved(background, in: appearance),
              let front = resolved(foreground, in: appearance) else { return nil }
        let alpha = front.alphaComponent
        let composited = NSColor(
            srgbRed: front.redComponent * alpha + back.redComponent * (1 - alpha),
            green: front.greenComponent * alpha + back.greenComponent * (1 - alpha),
            blue: front.blueComponent * alpha + back.blueComponent * (1 - alpha),
            alpha: 1
        )
        let a = relativeLuminance(composited)
        let b = relativeLuminance(back)
        return (max(a, b) + 0.05) / (min(a, b) + 0.05)
    }
}
