// ChoiceRendering.swift
// RendererAppKit
//
// Native mapping of the standard choice controls ChoiceGroup and Select (PX-016-G03).
// Implements: §7.2/§7.4 (mutually exclusive choices in `items`, the selection in `value`),
// §7.6 (local selection indication, then one `SELECTION_CHANGED(node_id, item_id)`), §22.4
// (ChoiceGroup as `NSSegmentedControl` or radio buttons, Select as `NSPopUpButton`), §22.8 (native
// accessibility role, label and value) and §23 (choices, selection and enabled state change in
// place; the control is never rebuilt for them).
//
// Both controls are self-contained views: they take choices and a selection, report a user's
// change through `onUserSelection`, and know nothing of `RenderHandle` or the layout, so a
// toolbar item can host the same views (PX-016-G02). A Select with nothing selected is blank in
// content, where its label stands beside it, and shows a placeholder where its host gives it one
// (`placeholderTitle`: a toolbar item's label, PX-073-G15); it is as wide as its widest choice
// either way.
//
// RendererAppKit is the only AppKit-touching client layer; the choice grammar is platform-neutral
// data in SemanticModel/Choice.swift.
import AppKit
import SemanticModel

/// How a ChoiceGroup is drawn (§22.4 "radio-style controls or `NSSegmentedControl` when locally
/// appropriate").
public enum ChoiceGroupPresentation: Equatable, Sendable {
    case segmented
    case radioButtons

    /// Most choices a segmented control shows.
    public static let maxSegments = 5
    /// Longest title, in characters, a segment shows.
    public static let maxSegmentTitleLength = 20

    /// The rule: a segmented control for at most `maxSegments` choices whose titles are all at
    /// most `maxSegmentTitleLength` characters, radio buttons otherwise. A segmented control with
    /// more or longer segments stops fitting beside other controls and truncates its titles; a
    /// column of radio buttons shows every title in full.
    public init(for choices: [Choice]) {
        let fits = choices.count <= Self.maxSegments
            && choices.allSatisfy { $0.title.count <= Self.maxSegmentTitleLength }
        self = fits ? .segmented : .radioButtons
    }
}

/// A ChoiceGroup: one `NSSegmentedControl`, or a column of radio buttons, by
/// `ChoiceGroupPresentation`. The view itself stays the same object when the presentation, the
/// choices or the selection change.
@MainActor
public final class SemanticChoiceGroupView: NSView {
    /// The choices shown, in order.
    public private(set) var choices: [Choice] = []
    /// The selected choice, or `nil`: the server's `value`, or the user's later local change.
    public private(set) var selectedID: ItemId?
    public private(set) var presentation: ChoiceGroupPresentation = .segmented
    /// Called once for each user change of the selection, never for `setSelected(_:)`.
    public var onUserSelection: (@MainActor (ItemId) -> Void)?

    /// The segmented control, while the presentation is `.segmented`.
    public private(set) var segmentedControl: NSSegmentedControl?
    /// The radio buttons in choice order, while the presentation is `.radioButtons`.
    public private(set) var radioButtons: [NSButton] = []
    private var radioStack: NSStackView?

    private var groupLabel: String?
    private var groupHelp: String?

    public var isEnabled = true {
        didSet { applyEnabled() }
    }

    /// Whether the group is a segmented control whatever its choices: a toolbar item has no room
    /// for a column of radio buttons (PX-016-G02). Set before the choices arrive.
    public var alwaysSegmented = false

    public init() {
        super.init(frame: .zero)
        installSegmented()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    /// The native control that is the accessibility group: the segmented control or the radio
    /// column. It carries the node's label, help and value (§22.8).
    public var groupControl: NSView {
        segmentedControl ?? radioStack ?? self
    }

    /// Replaces the choices in place, switching presentation only when the rule says so.
    public func setChoices(_ newChoices: [Choice]) {
        choices = newChoices
        let wanted = alwaysSegmented ? .segmented : ChoiceGroupPresentation(for: newChoices)
        if wanted != presentation || (segmentedControl == nil && radioStack == nil) {
            presentation = wanted
            switch wanted {
            case .segmented: installSegmented()
            case .radioButtons: installRadioButtons()
            }
        }
        reloadChoices()
    }

    /// Shows the server's selection. Sends nothing.
    public func setSelected(_ itemID: ItemId?) {
        selectedID = itemID
        showSelection()
    }

    // The host is not an accessibility element; its group control carries the node's metadata.
    public override func setAccessibilityLabel(_ label: String?) {
        groupLabel = label
        applyGroupMetadata()
    }

    public override func setAccessibilityHelp(_ help: String?) {
        groupHelp = help
        applyGroupMetadata()
    }

    /// An `NSControl`'s accessibility element is its cell, so the label is set there too.
    private func applyGroupMetadata() {
        let control = groupControl
        control.setAccessibilityLabel(groupLabel)
        control.setAccessibilityHelp(groupHelp)
        (control as? NSControl)?.cell?.setAccessibilityLabel(groupLabel)
    }

    private func installSegmented() {
        let control = NSSegmentedControl(frame: .zero)
        control.trackingMode = .selectOne
        control.segmentStyle = .automatic
        control.target = self
        control.action = #selector(segmentChosen(_:))
        radioStack = nil
        radioButtons = []
        segmentedControl = control
        install(control)
    }

    private func installRadioButtons() {
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 6
        // The column is exactly as tall as its buttons, which never stretch (`reloadChoices`), so
        // spare space in a window cannot open gaps between the radio buttons.
        stack.distribution = .fill
        stack.setAccessibilityElement(true)
        stack.setAccessibilityRole(.radioGroup)
        segmentedControl = nil
        radioButtons = []
        radioStack = stack
        install(stack)
    }

    private func install(_ control: NSView) {
        subviews.forEach { $0.removeFromSuperview() }
        control.translatesAutoresizingMaskIntoConstraints = false
        addSubview(control)
        // The control keeps its natural size at the top leading corner. The host hugs it just
        // below a container's explicit fill (999), and above an ordinary control's hugging (750),
        // so spare space in a window goes to another view and never stretches the choices apart.
        let hugTrailing = control.trailingAnchor.constraint(equalTo: trailingAnchor)
        let hugBottom = control.bottomAnchor.constraint(equalTo: bottomAnchor)
        hugTrailing.priority = .init(998)
        hugBottom.priority = .init(998)
        NSLayoutConstraint.activate([
            control.leadingAnchor.constraint(equalTo: leadingAnchor),
            control.topAnchor.constraint(equalTo: topAnchor),
            control.bottomAnchor.constraint(lessThanOrEqualTo: bottomAnchor),
            control.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
            hugTrailing,
            hugBottom,
        ])
        applyGroupMetadata()
        applyEnabled()
    }

    private func reloadChoices() {
        if let control = segmentedControl {
            control.segmentCount = choices.count
            for (index, choice) in choices.enumerated() {
                control.setLabel(choice.title, forSegment: index)
                control.setWidth(0, forSegment: index)
            }
        } else if let stack = radioStack {
            while radioButtons.count > choices.count {
                let button = radioButtons.removeLast()
                stack.removeArrangedSubview(button)
                button.removeFromSuperview()
            }
            while radioButtons.count < choices.count {
                let button = NSButton(radioButtonWithTitle: "", target: self, action: #selector(radioChosen(_:)))
                button.isEnabled = isEnabled
                button.setContentHuggingPriority(.required, for: .vertical)
                radioButtons.append(button)
                stack.addArrangedSubview(button)
            }
            for (index, choice) in choices.enumerated() {
                radioButtons[index].title = choice.title
                radioButtons[index].tag = index
            }
        }
        showSelection()
    }

    private func showSelection() {
        let index = selectedID.flatMap { id in choices.firstIndex { $0.itemID == id } }
        if let control = segmentedControl {
            // -1 deselects every segment of a select-one control.
            control.selectedSegment = index ?? -1
        }
        for (position, button) in radioButtons.enumerated() {
            button.state = position == index ? .on : .off
        }
        groupControl.setAccessibilityValue(index.map { choices[$0].title })
    }

    private func applyEnabled() {
        segmentedControl?.isEnabled = isEnabled
        radioButtons.forEach { $0.isEnabled = isEnabled }
    }

    /// A user's choice of the choice at `index`: from the control itself, or from the entry a
    /// toolbar's overflow menu shows for it (PX-016-G02).
    func userChose(index: Int) {
        guard isEnabled, choices.indices.contains(index) else {
            showSelection()
            return
        }
        let itemID = choices[index].itemID
        // Choosing the selected choice again changes nothing, so it reports nothing (§7.6).
        guard itemID != selectedID else {
            showSelection()
            return
        }
        selectedID = itemID
        showSelection()
        onUserSelection?(itemID)
    }

    @objc private func segmentChosen(_ sender: NSSegmentedControl) {
        userChose(index: sender.selectedSegment)
    }

    @objc private func radioChosen(_ sender: NSButton) {
        userChose(index: sender.tag)
    }
}

/// A Select: a compact `NSPopUpButton` whose menu holds the choices (§22.4).
@MainActor
public final class SemanticSelectButton: NSPopUpButton {
    /// The choices shown, in order.
    public private(set) var choices: [Choice] = []
    /// The selected choice, or `nil`: the server's `value`, or the user's later local change.
    public private(set) var selectedID: ItemId?
    /// Called once for each user change of the selection, never for `setSelected(_:)`.
    public var onUserSelection: (@MainActor (ItemId) -> Void)?

    public init() {
        super.init(frame: .zero, pullsDown: false)
        autoenablesItems = false
        target = self
        action = #selector(itemChosen(_:))
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    /// Replaces the menu's items in place.
    public func setChoices(_ newChoices: [Choice]) {
        choices = newChoices
        // Menu items are added directly: `addItem(withTitle:)` would drop a repeated title, and
        // two choices may share one (their ItemIds differ).
        let menu = self.menu ?? NSMenu()
        menu.removeAllItems()
        for choice in newChoices {
            menu.addItem(NSMenuItem(title: choice.title, action: nil, keyEquivalent: ""))
        }
        self.menu = menu
        showSelection()
    }

    /// Shows the server's selection. Sends nothing.
    public func setSelected(_ itemID: ItemId?) {
        selectedID = itemID
        showSelection()
    }

    /// What the pop-up says while no choice is selected (PX-073-G15): `nil`, as in content,
    /// leaves it blank beside its label; a toolbar item, whose label the toolbar does not
    /// draw, shows the node's `label` there, so the control is never an empty capsule.
    public var placeholderTitle: String? {
        didSet { if placeholderTitle != oldValue { showSelection() } }
    }

    /// Whether the placeholder is what the pop-up shows now.
    public var showsPlaceholder: Bool {
        (cell as? NSPopUpButtonCell)?.usesItemFromMenu == false
    }

    /// The title drawn in the pop-up now: the selected choice's, the placeholder, or none.
    public var displayedTitle: String {
        showsPlaceholder ? (placeholderTitle ?? "") : (titleOfSelectedItem ?? "")
    }

    private func showSelection() {
        let index = selectedID.flatMap { id in choices.firstIndex { $0.itemID == id } }
        let popUpCell = cell as? NSPopUpButtonCell
        // `select(nil)` shows no selected item; `synchronizeTitleAndSelectedItem()` would select
        // the first one instead.
        if let index {
            popUpCell?.usesItemFromMenu = true
            selectItem(at: index)
        } else if let placeholderTitle, !placeholderTitle.isEmpty {
            select(nil)
            // An item of its own, outside the menu: the menu still holds only the choices.
            popUpCell?.usesItemFromMenu = false
            popUpCell?.menuItem = NSMenuItem(title: placeholderTitle, action: nil, keyEquivalent: "")
        } else {
            popUpCell?.usesItemFromMenu = true
            select(nil)
        }
        invalidateIntrinsicContentSize()
    }

    /// As wide as its widest choice, as AppKit sizes a pop-up, also while the placeholder is
    /// shown (AppKit then sizes it for the placeholder alone): choosing never resizes it and no
    /// title is cut.
    public override var intrinsicContentSize: NSSize {
        var size = super.intrinsicContentSize
        guard showsPlaceholder, let placeholderTitle, let font else { return size }
        func width(_ title: String) -> CGFloat { (title as NSString).size(withAttributes: [.font: font]).width }
        // What the pop-up needs besides a title: its bezel and arrows.
        let chrome = max(0, size.width - width(placeholderTitle))
        let widest = choices.map { width($0.title) }.max() ?? 0
        size.width = max(size.width, ceil(chrome + widest))
        return size
    }

    @objc private func itemChosen(_ sender: Any?) {
        userChose(index: indexOfSelectedItem)
    }

    /// A user's choice of the choice at `index`: from the pop-up itself, or from the entry a
    /// toolbar's overflow menu shows for it (PX-016-G02).
    func userChose(index: Int) {
        guard isEnabled, choices.indices.contains(index) else {
            showSelection()
            return
        }
        let itemID = choices[index].itemID
        // Choosing the selected choice again changes nothing, so it reports nothing (§7.6).
        guard itemID != selectedID else {
            showSelection()
            return
        }
        selectedID = itemID
        showSelection()
        onUserSelection?(itemID)
    }
}

extension ControlFactory {
    /// Builds the native control of a ChoiceGroup; its choices and selection arrive through
    /// `apply(property:value:to:store:)` (`items`, `value`).
    func makeChoiceGroupView(for node: Node) -> SemanticChoiceGroupView {
        let view = SemanticChoiceGroupView()
        let nodeID = node.id
        view.onUserSelection = { [weak self] itemID in
            self?.reportChoice(nodeID: nodeID, itemID: itemID)
        }
        return view
    }

    /// Builds the native control of a Select.
    func makeSelectButton(for node: Node) -> SemanticSelectButton {
        let button = SemanticSelectButton()
        let nodeID = node.id
        button.onUserSelection = { [weak self] itemID in
            self?.reportChoice(nodeID: nodeID, itemID: itemID)
        }
        return button
    }

    /// One `SELECTION_CHANGED(node_id, item_id)` for a user's change (§7.6). A stale session
    /// window shows these controls as not enabled, so nothing arrives here while the session
    /// could not carry the report (PX-022-G02).
    func reportChoice(nodeID: NodeId, itemID: ItemId) {
        guard allowsEventSendingControls else { return }
        onInteraction?(.selectionChanged(nodeID: nodeID, itemID: itemID))
    }

    /// Applies `items` to a ChoiceGroup or Select. `true` when `handle` is one.
    func applyChoices(_ value: Value?, to handle: RenderHandle) -> Bool {
        // The store refuses a malformed list, so a parse failure signals a store bypass: the
        // control then shows no choice rather than a guess (§4 inv. 13).
        let choices = value.flatMap { try? parseChoices($0).get() } ?? []
        if let group = handle.view as? SemanticChoiceGroupView {
            group.setChoices(choices)
            return true
        }
        if let select = handle.view as? SemanticSelectButton {
            select.setChoices(choices)
            return true
        }
        return false
    }

    /// Applies `value` to a ChoiceGroup, Select or Tabs. `true` when `handle` is one.
    func applyChoiceSelection(_ value: Value?, to handle: RenderHandle) -> Bool {
        if let group = handle.view as? SemanticChoiceGroupView {
            group.setSelected(value?.asItemID)
            return true
        }
        if let select = handle.view as? SemanticSelectButton {
            select.setSelected(value?.asItemID)
            return true
        }
        if let tabs = handle.view as? SemanticTabsView {
            tabs.setSelectedPage(value?.asItemID.map(tabsPageNodeID))
            return true
        }
        return false
    }
}
