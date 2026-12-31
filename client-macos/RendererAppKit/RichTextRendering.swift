//
// RichTextRendering.swift
// RendererAppKit
//
// The native view of a standard RichText (PX-073-G15; §7.3, §10, §22.4, §22.5): a read-only,
// selectable text in a scroll view, sized to what it says. Local presentation only: nothing
// is sent, and the text, its selection and its scroll position are the text view's own.
//
// - The text starts where a Text beside it starts. A text view insets its lines by its
//   container's line fragment padding (5 pt), and a label's text starts at the label's
//   alignment rect: the padding is 0 and the container has no inset of its own, so in a
//   Column a RichText's first glyph stands under the first glyph of the Text above it.
// - The view is as high as its text at the width it is given, never less than one line and
//   never more than `maximumNaturalHeight` (the 52 pt a RichText always had): one line of text
//   is one line high, with no empty lines kept under it, and text taller than the bound
//   scrolls inside it. The height is the view's intrinsic height, so its container treats it
//   like any other child: `grow` still stretches it, a `minimum_size` raises it and a
//   `maximum_size` bounds it. It is measured again when the text or its font changes and when
//   the view's width changes (a narrower view wraps onto more lines), and an enclosing
//   wrapping Row is told (`WrappingRowView.contentDidChange`).
// - The vertical scroller is there only while the text is taller than the view.
//
// RendererAppKit is the only AppKit-touching client layer.
//

import AppKit

/// A RichText: a read-only text view in a scroll view as high as its text.
@MainActor
public final class RichTextScrollView: UnfocusedScrollerScrollView {
    /// The most the view is high by itself; taller text scrolls.
    public static let maximumNaturalHeight: CGFloat = 52
    public let textView: NSTextView
    private var naturalHeight: CGFloat = NSView.noIntrinsicMetric
    private var measuredWidth: CGFloat = -1
    private var textChanged = true

    public init() {
        // TextKit 1: the layout manager measures the text for the width at hand.
        textView = NSTextView(usingTextLayoutManager: false)
        super.init(frame: .zero)
        hasVerticalScroller = true
        hasHorizontalScroller = false
        autohidesScrollers = true
        drawsBackground = false
        textView.isEditable = false
        textView.isSelectable = true
        textView.drawsBackground = false
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = [.width]
        textView.textContainer?.widthTracksTextView = true
        textView.textContainer?.containerSize = NSSize(width: 0, height: CGFloat.greatestFiniteMagnitude)
        textView.textContainer?.lineFragmentPadding = 0
        textView.textContainerInset = .zero
        documentView = textView
        if let storage = textView.textStorage {
            NotificationCenter.default.addObserver(
                self, selector: #selector(textStorageDidChange(_:)),
                name: NSTextStorage.didProcessEditingNotification, object: storage
            )
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    deinit {
        NotificationCenter.default.removeObserver(self)
    }

    public override var intrinsicContentSize: NSSize {
        NSSize(width: NSView.noIntrinsicMetric, height: naturalHeight)
    }

    /// The height of the text as laid out for the view's current width, one line at least.
    public var textHeight: CGFloat {
        guard let manager = textView.layoutManager, let container = textView.textContainer else { return 0 }
        manager.ensureLayout(for: container)
        let font = textView.font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let line = manager.defaultLineHeight(for: font)
        return ceil(max(manager.usedRect(for: container).height, line) - 0.01)
    }

    @objc private func textStorageDidChange(_ notification: Notification) {
        // The string or its font changed: measured at the next layout pass.
        textChanged = true
        needsLayout = true
    }

    public override func layout() {
        super.layout()
        refreshNaturalHeight()
    }

    /// Measures the text for the width the last layout gave the view. A new height is the
    /// view's new intrinsic height.
    private func refreshNaturalHeight() {
        let width = contentSize.width
        guard textChanged || abs(width - measuredWidth) > 0.5 || naturalHeight == NSView.noIntrinsicMetric else { return }
        textChanged = false
        measuredWidth = width
        let height = min(textHeight, Self.maximumNaturalHeight)
        guard naturalHeight == NSView.noIntrinsicMetric || abs(height - naturalHeight) > 0.5 else { return }
        naturalHeight = height
        invalidateIntrinsicContentSize()
        WrappingRowView.contentDidChange(in: self)
    }
}
