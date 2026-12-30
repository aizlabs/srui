//
// WrappingRowRendering.swift
// RendererAppKit
//
// A standard Row inside a vertical container (a Column, a Surface, a Scroll's content, an
// extension's fallback column) as a row that wraps (PX-070-G04; §10, §22.4, §23).
//
// §10 lets the client compute geometry from intent; it does not ask a Row to keep one line it
// cannot fit. Before this, such a Row was an `NSStackView` inside its own horizontally scrolling
// `NSScrollView` (PX-068): a line wider than its container was cut at the container's edge (a
// status line, a meter caption, the last buttons of a control row) and reachable only by a
// sideways scroll whose scroller hides, and the row's width followed its content, not its
// container. Now:
//
// - The row takes its container's width (`LayoutRenderer.reconcileFillConstraints`). Its children
//   are placed left to right at their natural width; a child that does not fit on the current line
//   starts a new one. A wrapping Text (a non-editable label without a line limit) that does not
//   fit stays on the line when a useful width is left there (`minimumWrapWidth`,
//   `minimumWrapShare`) and wraps at that width; otherwise it starts a new line and wraps at the
//   row's width. A child wider than the row by itself is given the row's width.
// - Children with `grow > 0` (horizontal hugging below 250) share what a line leaves over, so a
//   group of growing panels widens with its container and wraps into fewer columns when narrow.
//   Other children keep their natural width; a line's content sits at the container's
//   horizontal alignment (leading, center, trailing).
// - Lines are stacked by constraints: each line is a layout guide as tall as its tallest child,
//   the next line starts `spacing` below it, and the row is as tall as its lines. A child's height
//   (a wrapped Text, a Column whose own Text wraps at the width it was given) is therefore the
//   engine's, never an estimate, and a line can never be drawn over the next one.
// - The row's intrinsic width is its single-line width, held at `rowCompressionPriority`: above a
//   stack's hugging (so an unconstrained container still shows the row on one line) and below a
//   Split pane's document width (500), so a row never widens a pane's content.
// - Vertical alignment within a line follows `vertical_alignment` (top, center (default), bottom,
//   fill), `spacing_role` is the gap between children and between lines, `padding_role` the
//   inset, as for the stack it replaces. Children that are collapsed (`isHidden`) take no space.
// - With the default (center) alignment the Texts of one line share a first baseline
//   (PX-073-G15), so an 11 pt caption and a 13 pt figure read as one line of text: together
//   they are centred on the line as one block, and every other child is centred by its frame.
// - A Text is told the exact width it is placed at (PX-073-G15). A width that differed from
//   the last one by half a point used to be left alone: the Text then wrapped at the narrower
//   old width, reported two lines, and the row was two lines high although every child fitted
//   on one. For the same reason a line that fits within the half-point tolerance of the line
//   break does not shrink its Texts by that fraction.
// - Nothing here sends anything: line breaks are local geometry (§22.5).
//
// Line breaks come from each child's own constraints (`fittingSize`), never the row's: every
// constraint the row puts on a child relates it to the row or a line guide, so it is held by the
// row. A wrapping Text is measured with its cell. The row re-breaks when its width changes and
// when a committed property change marks it (`contentDidChange`, from `LayoutRenderer`), because
// a child's new natural width does not by itself lay out its row.
//

import AppKit

/// The leaf views `ControlFactory` creates whose natural size can change after they are laid out
/// (a Text's string or font, a Toggle's title, an Image's bitmap arriving or being evicted; a
/// Button is a `HoverFeedbackButton`, which does the same). AppKit invalidates a view's intrinsic
/// size on every such change, whichever path made it, but nothing lays out the view's row: these
/// views tell every enclosing `WrappingRowView` to re-break its lines (PX-070-G04).
@MainActor
public final class SizeReportingLabel: NSTextField {
    public override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        WrappingRowView.contentDidChange(in: self)
    }
}

/// See `SizeReportingLabel`. As a quiet icon Toggle it draws no bezel (PX-073-G15,
/// `IconRendering.swift`): it keeps at least the size its bezel gave it, and its symbol is
/// drawn in the accent colour while it is on, since there is no bezel to show pressed.
@MainActor
public final class SizeReportingCheckbox: NSButton, BorderlessIconSizing {
    var leastIntrinsicSize: NSSize? {
        didSet { invalidateIntrinsicContentSize() }
    }
    var tintsBorderlessIcon = false

    public override var intrinsicContentSize: NSSize {
        boundedIntrinsicSize(super.intrinsicContentSize)
    }

    public override var state: NSControl.StateValue {
        didSet { refreshBorderlessTint() }
    }

    /// A click changes the state through the cell: the tint follows before the action is sent.
    public override func sendAction(_ action: Selector?, to target: Any?) -> Bool {
        refreshBorderlessTint()
        return super.sendAction(action, to: target)
    }

    func refreshBorderlessTint() {
        guard tintsBorderlessIcon else { return }
        contentTintColor = state == .on ? .controlAccentColor : SemanticPalette.secondaryText
    }

    public override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        WrappingRowView.contentDidChange(in: self)
    }
}

/// See `SizeReportingLabel`.
@MainActor
public final class SizeReportingImageView: NSImageView {
    public override func invalidateIntrinsicContentSize() {
        super.invalidateIntrinsicContentSize()
        WrappingRowView.contentDidChange(in: self)
    }
}

/// A standard Row whose children wrap onto further lines when its container is narrower than
/// they are (PX-070-G04).
@MainActor
public final class WrappingRowView: NSView {
    /// Where a line's content sits horizontally when it leaves width over.
    public enum LineAlignment: Sendable, Equatable {
        case leading, center, trailing
    }

    /// Where a child sits vertically within its line (`vertical_alignment`).
    public enum ChildAlignment: Sendable, Equatable {
        case top, center, bottom, fill
    }

    /// The row's children in order, collapsed ones included.
    public private(set) var arrangedSubviews: [NSView] = []
    /// A row is horizontal; kept for code that reads a stack's orientation.
    public let orientation: NSUserInterfaceLayoutOrientation = .horizontal
    /// Gap between neighbouring children and between lines.
    public var spacing: CGFloat = SemanticSpacing.normal {
        didSet { if spacing != oldValue { setNeedsArrange() } }
    }
    /// Inset around the lines.
    public var edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 0, right: 0) {
        didSet { setNeedsArrange() }
    }
    /// Vertical placement of a child within its line.
    public var alignment: ChildAlignment = .center {
        didSet { if alignment != oldValue { setNeedsArrange() } }
    }
    /// Horizontal placement of a line's content (the container's horizontal alignment).
    public var lineAlignment: LineAlignment = .leading {
        didSet { if lineAlignment != oldValue { setNeedsArrange() } }
    }

    /// The children on each line after the last layout pass, in order (collapsed children omitted).
    public private(set) var lines: [[NSView]] = []

    /// Horizontal compression resistance of the row's single-line width: above a stack's hugging
    /// (250), below a Split pane's document width (`SplitPaneView.scrollDocumentFollowPriority`,
    /// 500) and below the fill constraints (999) that hold it at its container's width.
    static let rowCompressionPriority = NSLayoutConstraint.Priority(rawValue: 300)
    /// Vertical compression resistance of the reported lines' height (PX-073-G16): below the
    /// priority AppKit holds a window's size at (500). The reported height is the last layout
    /// pass's, so held any higher it would keep a window from getting shorter even where a
    /// child may give height up (a graph, whose own resistance is below 500 too). The lines
    /// still hold the row (999) to what its children need: a control's own height (750) is
    /// never squeezed.
    static let linesCompressionPriority = NSLayoutConstraint.Priority(rawValue: 490)
    /// A Text that does not fit stays on its line when the width left there is at least this
    /// share of the row's width and `minimumWrapWidth` (or its whole natural width, when smaller).
    static let minimumWrapShare: CGFloat = 0.4
    static let minimumWrapWidth: CGFloat = 160

    private struct Placement: Equatable {
        var view: NSView
        var x: CGFloat
        var width: CGFloat

        /// Exact, but for arithmetic noise: a child placed half a point narrower than it now
        /// needs is not "the same placement" (a Text would wrap in it).
        static func == (lhs: Placement, rhs: Placement) -> Bool {
            lhs.view === rhs.view && abs(lhs.x - rhs.x) < 0.01 && abs(lhs.width - rhs.width) < 0.01
        }
    }

    private var placements: [[Placement]] = []
    private var arrangedConstraints: [NSLayoutConstraint] = []
    private var lineGuides: [NSLayoutGuide] = []
    /// Per line with several Texts, the block they form on a shared first baseline.
    private var textGuides: [NSLayoutGuide] = []
    private var blockGuide: NSLayoutGuide?
    /// Everything besides the placements that `rebuildConstraints` turns into a constant or a
    /// relation: a change to any of them rebuilds the constraints even when no child moved.
    private struct VerticalKey: Equatable {
        var alignment: ChildAlignment
        var spacing: CGFloat
        var top: CGFloat
        var bottom: CGFloat
    }
    private var appliedVerticalKey: VerticalKey?
    private var singleLineWidth: CGFloat = 0
    /// The lines' height at the last layout pass, reported as the intrinsic height.
    private var linesHeight: CGFloat = NSView.noIntrinsicMetric
    private var arrangedWidth: CGFloat = -1
    private var needsArrange = true

    public init() {
        super.init(frame: .zero)
        translatesAutoresizingMaskIntoConstraints = false
        setContentCompressionResistancePriority(Self.rowCompressionPriority, for: .horizontal)
        setContentCompressionResistancePriority(Self.linesCompressionPriority, for: .vertical)
        setContentHuggingPriority(.defaultLow, for: .horizontal)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    /// Appends `view` as the row's last child.
    public func addArrangedSubview(_ view: NSView) {
        view.translatesAutoresizingMaskIntoConstraints = false
        arrangedSubviews.append(view)
        addSubview(view)
        setNeedsArrange()
    }

    public override func willRemoveSubview(_ subview: NSView) {
        super.willRemoveSubview(subview)
        guard let index = arrangedSubviews.firstIndex(where: { $0 === subview }) else { return }
        arrangedSubviews.remove(at: index)
        setNeedsArrange()
    }

    /// Asks the next layout pass to measure the children again and re-break the lines.
    public func setNeedsArrange() {
        needsArrange = true
        needsLayout = true
        invalidateIntrinsicContentSize()
    }

    /// Marks every `WrappingRowView` enclosing `view` (and `view` itself): a child's natural size
    /// may have changed (a new text, a collapsed child), which does not lay out its row by itself.
    public static func contentDidChange(in view: NSView) {
        var current: NSView? = view
        while let candidate = current {
            (candidate as? WrappingRowView)?.setNeedsArrange()
            current = candidate.superview
        }
    }

    /// The single-line width, and the lines' height at the last layout pass. The lines'
    /// constraints set the height; reporting it as well lets a containing stack treat the row
    /// like any other child (its hugging and compression resistance, and a stack's own tie-break
    /// between equally hugging children), so which child a stack stretches does not depend on how
    /// the layout engine got to its state (a property changed in place or a fresh mount).
    public override var intrinsicContentSize: NSSize {
        let visible = arrangedSubviews.filter { !$0.isHidden }
        let width = visible.map { naturalSize(of: $0).width }.reduce(0, +)
            + spacing * CGFloat(max(0, visible.count - 1)) + edgeInsets.left + edgeInsets.right
        singleLineWidth = width
        return NSSize(width: width, height: linesHeight)
    }

    public override func updateConstraints() {
        // The first pass, before any width is known: one line, so the row has a height.
        if lineGuides.isEmpty, !arrangedSubviews.isEmpty {
            arrange(for: bounds.width > 0 ? bounds.width : intrinsicContentSize.width)
        }
        super.updateConstraints()
    }

    public override func layout() {
        if needsArrange || abs(bounds.width - arrangedWidth) > 0.5 {
            arrange(for: bounds.width)
        }
        super.layout()
        let height: CGFloat
        if alignment == .fill {
            // A filled block is as tall as the row its container stretches (999), so its frame is
            // no measure of the lines: feeding it back would keep the row at any height it was
            // once stretched to. Its lines' own heights are: each line's tallest child that has
            // an intrinsic height (alignment-rect sized; a wrapped Text's for its width). A child
            // without one (a scroll view) adds nothing; the row's `>=` hold on its lines (999)
            // still keeps it tall enough.
            let lineHeights = placements.map { line in
                line.map { item -> CGFloat in
                    let h = item.view.intrinsicContentSize.height
                    return h == NSView.noIntrinsicMetric ? 0 : h
                }.max() ?? 0
            }
            height = lineHeights.reduce(0, +) + spacing * CGFloat(max(0, lineHeights.count - 1))
                + edgeInsets.top + edgeInsets.bottom
        } else {
            height = (blockGuide?.frame.height ?? 0) + edgeInsets.top + edgeInsets.bottom
        }
        let rounded = ceil(height - 0.01)
        if linesHeight == NSView.noIntrinsicMetric || abs(rounded - linesHeight) > 0.5 {
            linesHeight = rounded
            invalidateIntrinsicContentSize()
        }
    }

    // MARK: - Measuring

    /// Whether `view` is a Text that wraps (a non-editable label without a line limit).
    static func wraps(_ view: NSView) -> Bool {
        guard let field = view as? NSTextField, !field.isEditable, !field.isBezeled else { return false }
        return field.maximumNumberOfLines == 0 && field.cell?.wraps == true
    }

    /// Whether `view` is a Text (a label), whose first baseline a line's Texts share.
    static func isText(_ view: NSView) -> Bool {
        guard let field = view as? NSTextField else { return false }
        return !field.isEditable && !field.isBezeled
    }

    /// Whether `view` takes what its line leaves over: it grows (`grow > 0`, hugging below 250)
    /// or it is greedy (`takesAvailableWidth`).
    ///
    /// As in the one-line `NSStackView` it replaces (.fill distribution), a child with no width of
    /// its own also takes the spare width: a Spacer, a TextInput, a Progress bar, a Separator (no
    /// intrinsic width), and a Row or Column holding such a child.
    static func isFlexible(_ view: NSView, depth: Int = 0) -> Bool {
        flexibility(of: view, depth: depth).flexible
    }

    /// Whether `view` has no width of its own and takes the width it is offered: a graph, a
    /// scroll view (a Table, List, Tree, Scroll, text area), a Split, a terminal, anything with
    /// `grow > 0`, and a Row or Column holding such a child (PX-070-G04). In a Column such a child
    /// takes the Column's width (`LayoutRenderer.reconcileFillConstraints`) instead of an
    /// ambiguous one, so a panel's graph widens with its panel.
    static func takesAvailableWidth(_ view: NSView, depth: Int = 0) -> Bool {
        flexibility(of: view, depth: depth).takes
    }

    /// `takesAvailableWidth` and `isFlexible` of `view`, from one walk of its subtree: each child
    /// is classified once, so the walk is linear in the subtree however deeply containers nest.
    /// - takes: not collapsed, and it grows (hugging below 250), is a graph, scroll view, Split or
    ///   terminal, is a row (horizontal) holding a shown child that is flexible, or is a Column
    ///   (vertical) holding a child that takes the available width. Collapsed children do not
    ///   count; a visibility change reconciles every ancestor's fill constraints
    ///   (`LayoutRenderer.apply(property:)`), as a remount would build them.
    /// - flexible: it grows or takes the available width, it is a Row or Column holding a shown
    ///   flexible child, or it is a leaf without a width of its own (not a Grid; a Separator
    ///   always, whichever way it currently draws).
    private static func flexibility(of view: NSView, depth: Int) -> (takes: Bool, flexible: Bool) {
        guard depth < 64 else { return (false, false) }
        let grows = view.contentHuggingPriority(for: .horizontal) < .defaultLow
        let greedy = view is MetricsGraphView || view is NSScrollView || view is SemanticSplitView || view is TerminalView
        let shown = !view.isHidden
        let children: [NSView]?
        let horizontal: Bool
        if let stack = view as? NSStackView {
            children = stack.arrangedSubviews
            horizontal = stack.orientation == .horizontal
        } else if let row = view as? WrappingRowView {
            children = row.arrangedSubviews
            horizontal = true
        } else {
            children = nil
            horizontal = false
        }
        guard let children else {
            let takes = shown && (grows || greedy)
            // A Separator (`NSBox`) picks its orientation from its frame: placed narrow, it turns
            // into a vertical rule with a 1 pt intrinsic width and would never be offered the
            // spare width a one-line stack gives it.
            let leaf = !(view is NSGridView)
                && ((view as? NSBox)?.boxType == .separator || view.intrinsicContentSize.width == NSView.noIntrinsicMetric)
            return (takes, grows || takes || leaf)
        }
        var shownFlexible = false
        var childTakes = false
        for child in children {
            let classified = flexibility(of: child, depth: depth + 1)
            if !child.isHidden && classified.flexible { shownFlexible = true }
            if classified.takes { childTakes = true }
        }
        let takes = shown && (grows || greedy || (horizontal ? shownFlexible : childTakes))
        return (takes, grows || takes || shownFlexible)
    }

    /// What `view`'s size hints say about its width (`minimum_size`, `maximum_size`,
    /// `preferred_size`, tagged `ControlFactory.sizeHintIdentifier`). A minimum and a maximum are
    /// required, so they bound every placement; a preferred width is a 750 preference, so it is
    /// only the child's natural width (still within the bounds), never a lower bound when a line
    /// is narrower than it.
    struct WidthHints: Equatable {
        var minimum: CGFloat = 0
        var maximum: CGFloat = .greatestFiniteMagnitude
        var preferred: CGFloat?

        func bounded(_ width: CGFloat) -> CGFloat {
            min(max(width, minimum), max(minimum, maximum))
        }
    }

    static func widthHints(of view: NSView) -> WidthHints {
        var hints = WidthHints()
        for c in view.constraints where c.isActive && c.identifier == ControlFactory.sizeHintIdentifier
            && c.firstAttribute == .width && (c.firstItem as? NSView) === view {
            switch c.relation {
            case .greaterThanOrEqual: hints.minimum = max(hints.minimum, c.constant)
            case .lessThanOrEqual: hints.maximum = min(hints.maximum, c.constant)
            case .equal:
                if c.priority >= .required {
                    hints.minimum = max(hints.minimum, c.constant)
                    hints.maximum = min(hints.maximum, c.constant)
                } else {
                    hints.preferred = c.constant
                }
            @unknown default: break
            }
        }
        return hints
    }

    /// The child's natural width: its preferred width when it has one, otherwise its measured
    /// width (a Text's cell, which knows nothing of the hints; any other view's `fittingSize`),
    /// within its minimum and maximum.
    private func naturalSize(of view: NSView) -> NSSize {
        let hints = Self.widthHints(of: view)
        let measured: NSSize
        if Self.wraps(view), let field = view as? NSTextField {
            // The single-line width the field itself reports with no wrap width, as a one-line
            // stack laid it out; the field's own `preferredMaxLayoutWidth` is the row's to set.
            let probe = Self.measuringLabel
            probe.font = field.font
            probe.attributedStringValue = field.attributedStringValue
            let size = probe.intrinsicContentSize
            measured = NSSize(width: size.width, height: size.height)
        } else {
            // `fittingSize` is a frame size; the row places alignment rects (anchors), and a
            // control's frame reaches past its alignment rect by its bezel's inset (7 pt each
            // side for a push button on macOS 15, none on macOS 26).
            let fitting = view.fittingSize
            let aligned = view.alignmentRect(forFrame: NSRect(origin: .zero, size: fitting))
            // A view with no size of its own (a Separator's 0 pt frame) has a negative alignment
            // width when its insets are applied: it is 0 wide, not less.
            measured = NSSize(width: max(0, ceil(aligned.width - 0.01)), height: max(0, ceil(aligned.height - 0.01)))
        }
        return NSSize(width: hints.bounded(hints.preferred ?? measured.width), height: measured.height)
    }

    // MARK: - Resolving flexible lengths

    /// One child of a line for `resolveFlexibleWidths`: its hypothetical width (`base`, already
    /// within its bounds), its required bounds and its grow and shrink factors.
    struct FlexItem: Equatable {
        var base: CGFloat
        var minimum: CGFloat = 0
        var maximum: CGFloat = .greatestFiniteMagnitude
        var grow: CGFloat = 0
        var shrink: CGFloat = 0
    }

    /// The widths of a line's children for `available` points (gaps already taken off), by CSS
    /// Flexbox §9.7 "Resolving Flexible Lengths": positive free space goes to the children by
    /// grow factor, negative free space comes from them by shrink factor times base width; a
    /// child that crosses a bound is clamped and frozen (every maximum violator when the total
    /// violation is negative, every minimum violator when it is positive, all when it is zero),
    /// and the rest is distributed again until nothing is left or every child is frozen. When
    /// space is negative and no child declares a shrink factor, every child shrinks by its base
    /// width (a lone control wider than the row is squeezed to it, as a stack squeezed it).
    static func resolveFlexibleWidths(_ items: [FlexItem], available: CGFloat) -> [CGFloat] {
        guard !items.isEmpty else { return [] }
        var items = items
        let initialFree = available - items.map(\.base).reduce(0, +)
        let growing = initialFree >= 0
        if !growing, items.allSatisfy({ $0.shrink <= 0 }) {
            for index in items.indices { items[index].shrink = 1 }
        }
        var target = items.map(\.base)
        var frozen = items.map { growing ? $0.grow <= 0 : ($0.shrink <= 0 || $0.base <= 0) }
        for _ in 0..<(items.count + 1) {
            let open = items.indices.filter { !frozen[$0] }
            guard !open.isEmpty else { break }
            let used = items.indices.reduce(CGFloat(0)) { $0 + (frozen[$1] ? target[$1] : items[$1].base) }
            var remaining = available - used
            if growing {
                let factors = open.map { items[$0].grow }.reduce(0, +)
                if factors < 1 { remaining = min(remaining, initialFree * factors) }
                for index in open { target[index] = items[index].base + remaining * items[index].grow / factors }
            } else {
                let scaled = open.map { items[$0].shrink * items[$0].base }.reduce(0, +)
                if scaled > 0 {
                    for index in open {
                        target[index] = items[index].base + remaining * items[index].shrink * items[index].base / scaled
                    }
                }
            }
            var violation: CGFloat = 0
            var clamped = target
            for index in open {
                clamped[index] = min(max(target[index], items[index].minimum), items[index].maximum)
                violation += clamped[index] - target[index]
            }
            for index in open {
                let delta = clamped[index] - target[index]
                if abs(violation) < 0.001 || (violation > 0 && delta > 0) || (violation < 0 && delta < 0) {
                    frozen[index] = true
                }
                target[index] = clamped[index]
            }
            if abs(violation) < 0.001 { break }
        }
        return target
    }

    /// Weights of `grow` and `shrink` the semantic tree set on a child (`ControlFactory`), kept
    /// beside the view; a view without an entry has no explicit weight.
    static let growWeights = NSMapTable<NSView, NSNumber>.weakToStrongObjects()
    /// The Texts whose `role` is `caption` (`ControlFactory.applyRole`): a row's line never ends
    /// with one of them when another child follows it.
    static let captionViews = NSHashTable<NSView>.weakObjects()
    static let shrinkWeights = NSMapTable<NSView, NSNumber>.weakToStrongObjects()

    /// A child's grow factor: its `grow` when positive; otherwise 1 when it takes spare width by
    /// nature (`isFlexible`: a Spacer, a TextInput, a Progress bar, a graph, a table, as in the
    /// one-line stack, which shares spare width equally among them), else 0.
    static func growFactor(of view: NSView) -> CGFloat {
        if let weight = growWeights.object(forKey: view)?.doubleValue, weight > 0 { return CGFloat(weight) }
        return isFlexible(view) ? 1 : 0
    }

    /// A child's shrink factor: its explicit `shrink`, else 1 for a wrapping Text (which wraps
    /// narrower), else 0.
    static func shrinkFactor(of view: NSView) -> CGFloat {
        if let weight = shrinkWeights.object(forKey: view)?.doubleValue { return CGFloat(max(0, weight)) }
        return wraps(view) ? 1 : 0
    }

    /// A wrapping label never in a window, measuring a Text's single-line intrinsic width.
    private static let measuringLabel: NSTextField = {
        let label = NSTextField(labelWithString: "")
        label.maximumNumberOfLines = 0
        label.lineBreakMode = .byWordWrapping
        label.preferredMaxLayoutWidth = 0
        return label
    }()

    // MARK: - Arranging

    /// Breaks the visible children into lines for `width` and positions them.
    // lc-debt: every arrange re-measures every child (fittingSize solves each child's subtree), so
    // a row of large containers costs one solve per child per width change or committed change;
    // upgrade path: cache natural sizes per child and invalidate them from `contentDidChange`.
    private func arrange(for width: CGFloat) {
        needsArrange = false
        arrangedWidth = width
        let available = max(0, width - edgeInsets.left - edgeInsets.right)
        let visible = arrangedSubviews.filter { !$0.isHidden }
        let naturals = visible.map { naturalSize(of: $0).width }

        // 1. Break lines on hypothetical sizes (natural or preferred width within the size hints).
        // A wrapping Text that does not fit stays on its line when a useful width is left there;
        // resolving the line then shrinks it to that width.
        var breaks: [[(view: NSView, base: CGFloat)]] = []
        var current: [(view: NSView, base: CGFloat)] = []
        var used: CGFloat = 0
        for (view, natural) in zip(visible, naturals) {
            let gap = current.isEmpty ? 0 : spacing
            if used + gap + natural <= available + 0.5 {
                current.append((view, natural))
                used += gap + natural
                continue
            }
            let left = available - used - gap
            if !current.isEmpty, Self.wraps(view),
               left >= max(Self.widthHints(of: view).minimum,
                           min(natural, max(Self.minimumWrapWidth, available * Self.minimumWrapShare))) {
                current.append((view, natural))
                used = available
                continue
            }
            if !current.isEmpty {
                // A caption stays with what it captions (PX-073-G15): a line does not end with
                // a caption Text whose value starts the next one.
                var carried: [(view: NSView, base: CGFloat)] = []
                if current.count > 1, let last = current.last, Self.captionViews.contains(last.view) {
                    carried = [current.removeLast()]
                }
                breaks.append(current)
                current = carried
            }
            current.append((view, natural))
            used = current.map(\.base).reduce(0, +) + spacing * CGFloat(current.count - 1)
        }
        if !current.isEmpty { breaks.append(current) }

        // 2. Resolve each line's widths (CSS Flexbox §9.7), then each child's x.
        var lineList: [[Placement]] = []
        for line in breaks {
            let items = line.map { entry -> FlexItem in
                let hints = Self.widthHints(of: entry.view)
                return FlexItem(base: entry.base, minimum: hints.minimum, maximum: max(hints.minimum, hints.maximum),
                                grow: Self.growFactor(of: entry.view), shrink: Self.shrinkFactor(of: entry.view))
            }
            // A line the break admitted within its half-point tolerance is not short of room:
            // shrinking its Texts by that fraction would wrap each of them.
            var room = available - spacing * CGFloat(line.count - 1)
            let bases = items.map(\.base).reduce(0, +)
            if bases > room, bases <= room + 0.5 { room = bases }
            let widths = Self.resolveFlexibleWidths(items, available: room)
            let filled = widths.reduce(0, +) + spacing * CGFloat(line.count - 1)
            let leftover = max(0, available - filled)
            var x = edgeInsets.left + (lineAlignment == .center ? (leftover / 2).rounded(.down)
                : lineAlignment == .trailing ? leftover : 0)
            var placed: [Placement] = []
            for (entry, width) in zip(line, widths) {
                placed.append(Placement(view: entry.view, x: x, width: width))
                x += width + spacing
            }
            lineList.append(placed)
        }
        lines = lineList.map { $0.map(\.view) }
        for line in lineList {
            for item in line {
                // Exactly the width it is placed at, however little that changed: a Text left
                // at a narrower old width wraps there and reports two lines (PX-073-G15).
                if let field = item.view as? NSTextField, Self.wraps(field),
                   field.preferredMaxLayoutWidth != item.width {
                    field.preferredMaxLayoutWidth = item.width
                }
            }
        }
        let key = VerticalKey(alignment: alignment, spacing: spacing, top: edgeInsets.top, bottom: edgeInsets.bottom)
        guard lineList != placements || appliedVerticalKey != key || lineGuides.isEmpty else { return }
        placements = lineList
        appliedVerticalKey = key
        rebuildConstraints()
    }

    /// One layout guide per line, stacked `spacing` apart between the insets; each child sits
    /// inside its line's guide at its x and width.
    private func rebuildConstraints() {
        NSLayoutConstraint.deactivate(arrangedConstraints)
        lineGuides.forEach(removeLayoutGuide)
        lineGuides = []
        textGuides.forEach(removeLayoutGuide)
        textGuides = []
        if let blockGuide { removeLayoutGuide(blockGuide) }
        var constraints: [NSLayoutConstraint] = []
        func make(_ c: NSLayoutConstraint, _ priority: Float = 1000) -> NSLayoutConstraint {
            c.priority = .init(priority)
            constraints.append(c)
            return c
        }
        // The lines as one block, placed in the row like the one-line stack placed its children:
        // at the top, centered (the default) or at the bottom of a row its container makes taller
        // than its lines, or (fill) from the top inset to the bottom inset.
        let block = NSLayoutGuide()
        addLayoutGuide(block)
        blockGuide = block
        _ = make(block.leadingAnchor.constraint(equalTo: leadingAnchor))
        _ = make(block.trailingAnchor.constraint(equalTo: trailingAnchor))
        let insetCenter = (edgeInsets.top - edgeInsets.bottom) / 2
        switch alignment {
        case .top:
            _ = make(block.topAnchor.constraint(equalTo: topAnchor, constant: edgeInsets.top))
        case .center:
            _ = make(block.centerYAnchor.constraint(equalTo: centerYAnchor, constant: insetCenter), 999)
            _ = make(block.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: edgeInsets.top), 999)
        case .bottom:
            _ = make(block.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -edgeInsets.bottom), 999)
            _ = make(block.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: edgeInsets.top), 999)
        case .fill:
            _ = make(block.topAnchor.constraint(equalTo: topAnchor, constant: edgeInsets.top))
            _ = make(block.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -edgeInsets.bottom), 999)
        }
        // The row holds its lines (999, so its own required size hints win and the lines overflow
        // instead of breaking a constraint), and prefers no more (1). An empty row (or one whose
        // children are all collapsed) prefers its padding's height the same way.
        _ = make(bottomAnchor.constraint(greaterThanOrEqualTo: block.bottomAnchor, constant: edgeInsets.bottom), 999)
        _ = make(bottomAnchor.constraint(equalTo: block.bottomAnchor, constant: edgeInsets.bottom), 1)
        var previous: NSLayoutGuide?
        for (index, line) in placements.enumerated() {
            let guide = NSLayoutGuide()
            addLayoutGuide(guide)
            lineGuides.append(guide)
            _ = make(guide.leadingAnchor.constraint(equalTo: leadingAnchor))
            _ = make(guide.trailingAnchor.constraint(equalTo: trailingAnchor))
            if let previous {
                _ = make(guide.topAnchor.constraint(equalTo: previous.bottomAnchor, constant: spacing))
            } else {
                _ = make(guide.topAnchor.constraint(equalTo: block.topAnchor))
            }
            // A line hugs its tallest child (above the row's own preference, so the lines keep
            // `spacing` between them); only the last line takes what a filled block leaves over
            // (it hugs less). A child without an intrinsic height (a scroll view) stretches to its
            // line (2) rather than being left ambiguous.
            _ = make(guide.heightAnchor.constraint(equalToConstant: 0), index == placements.count - 1 ? 3 : 4)
            // The line's Texts share a first baseline (center alignment; PX-073-G15): they form
            // one block, as tall as they are together, centred on the line.
            let texts = alignment == .center ? line.map(\.view).filter(Self.isText) : []
            var textBlock: NSLayoutGuide?
            if texts.count > 1 {
                let block = NSLayoutGuide()
                addLayoutGuide(block)
                textGuides.append(block)
                _ = make(block.leadingAnchor.constraint(equalTo: leadingAnchor))
                _ = make(block.widthAnchor.constraint(equalToConstant: 0))
                _ = make(block.centerYAnchor.constraint(equalTo: guide.centerYAnchor), 999)
                _ = make(block.heightAnchor.constraint(equalToConstant: 0), 5)
                textBlock = block
            }
            for item in line {
                let view = item.view
                _ = make(view.heightAnchor.constraint(equalTo: guide.heightAnchor), 2)
                _ = make(view.leadingAnchor.constraint(equalTo: leadingAnchor, constant: item.x))
                _ = make(view.trailingAnchor.constraint(equalTo: leadingAnchor, constant: item.x + item.width), 999)
                // 999, not required: a child's own required size hints win over its line.
                _ = make(view.topAnchor.constraint(greaterThanOrEqualTo: guide.topAnchor), 999)
                _ = make(view.bottomAnchor.constraint(lessThanOrEqualTo: guide.bottomAnchor), 999)
                switch alignment {
                case .top:
                    _ = make(view.topAnchor.constraint(equalTo: guide.topAnchor), 999)
                case .center:
                    if let textBlock, let first = texts.first, texts.contains(where: { $0 === view }) {
                        _ = make(view.topAnchor.constraint(greaterThanOrEqualTo: textBlock.topAnchor), 999)
                        _ = make(view.bottomAnchor.constraint(lessThanOrEqualTo: textBlock.bottomAnchor), 999)
                        if view !== first {
                            _ = make(view.firstBaselineAnchor.constraint(equalTo: first.firstBaselineAnchor), 999)
                        }
                    } else {
                        _ = make(view.centerYAnchor.constraint(equalTo: guide.centerYAnchor), 999)
                    }
                case .bottom:
                    _ = make(view.bottomAnchor.constraint(equalTo: guide.bottomAnchor), 999)
                case .fill:
                    _ = make(view.topAnchor.constraint(equalTo: guide.topAnchor), 999)
                    _ = make(view.bottomAnchor.constraint(equalTo: guide.bottomAnchor), 999)
                }
            }
            previous = guide
        }
        if let previous {
            _ = make(block.bottomAnchor.constraint(equalTo: previous.bottomAnchor))
        } else {
            _ = make(block.heightAnchor.constraint(equalToConstant: 0))
        }
        NSLayoutConstraint.activate(constraints)
        arrangedConstraints = constraints
    }
}
