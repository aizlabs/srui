import AppKit
import SemanticModel
import Text

public struct RenderLayoutMetadata: Equatable, Sendable {
    public internal(set) var minimumSize: Size?
    public internal(set) var maximumSize: Size?
    public internal(set) var preferredSize: Size?
    public internal(set) var horizontalAlignment: EnumToken?
    public internal(set) var verticalAlignment: EnumToken?

    public init(
        minimumSize: Size? = nil,
        maximumSize: Size? = nil,
        preferredSize: Size? = nil,
        horizontalAlignment: EnumToken? = nil,
        verticalAlignment: EnumToken? = nil
    ) {
        self.minimumSize = minimumSize
        self.maximumSize = maximumSize
        self.preferredSize = preferredSize
        self.horizontalAlignment = horizontalAlignment
        self.verticalAlignment = verticalAlignment
    }
}

public struct RenderAccessibilityMetadata: Equatable, Sendable {
    public internal(set) var label: String?
    public internal(set) var description: String?
    public internal(set) var valueDescription: String?
    public internal(set) var actions: [String]
    /// Platform-formatted bound shortcut (e.g. `⇧⌘R`), shown in the tooltip and accessibility help
    /// (§22.8). `nil` when the node has no shortcut or its shortcut is not bound here.
    public internal(set) var shortcut: String?

    public init(
        label: String? = nil,
        description: String? = nil,
        valueDescription: String? = nil,
        actions: [String] = [],
        shortcut: String? = nil
    ) {
        self.label = label
        self.description = description
        self.valueDescription = valueDescription
        self.actions = actions
        self.shortcut = shortcut
    }
}

/// Where a node stands in its window's shell (PX-016-G02; `SemanticModel/Shell.swift`).
public enum ShellPlacement: Equatable, Sendable {
    /// A Menu node, placed by its parent: a menu-bar menu, a submenu or a context menu. `nil`
    /// when the parent is unknown to the factory (a handle built without its store).
    case menu(MenuPlacement?)
    /// A command (Button), check item (Toggle) or Separator of a Menu. `inMenuBar` says whether
    /// the outermost Menu above it is a menu-bar menu, whose key equivalents the main menu fires,
    /// or a context menu, whose key equivalents the `ShortcutRouter` fires.
    case menuItem(inMenuBar: Bool)
    /// The Toolbar node.
    case toolbar
    /// An item of the Toolbar: its control lives in an `NSToolbarItem`, not in the content.
    case toolbarItem

    /// Whether the node is an item of a Menu.
    public var isMenuItem: Bool {
        if case .menuItem = self { return true }
        return false
    }

    /// Whether the node is a Menu.
    public var isMenu: Bool {
        if case .menu = self { return true }
        return false
    }
}

/// Retained AppKit representation associated with one semantic node (§22.3).
@MainActor
public final class RenderHandle {
    public let nodeID: NodeId
    public let nodeType: TypeRef
    public let view: NSView
    public let window: NSWindow?
    public internal(set) var parentID: NodeId?
    public internal(set) var childIDs: [NodeId]
    public internal(set) var layoutMetadata: RenderLayoutMetadata
    public internal(set) var accessibilityMetadata: RenderAccessibilityMetadata
    public internal(set) var modelAdapter: AnyObject?
    public internal(set) var actionTrampoline: AnyObject?
    /// Native text-editor observer, retained separately from collection adapters (§22.6).
    public internal(set) var textAdapter: NativeTextEditorAdapter?
    /// Content hash of the resource most recently referenced by this node (§14).
    public internal(set) var pendingResourceHash: ResourceHash?
    /// Native key equivalent of the node's `shortcut`, when bound (PX-016-G01; §7.7, §22.5).
    public internal(set) var shortcutBinding: AppKitShortcutBinding?
    /// Why the node's `shortcut` is not bound (reserved, invalid or not admitted), if it is not.
    public internal(set) var shortcutDiagnostic: ShortcutDiagnostic?
    /// The `enabled` state the server last published for this node (§7.3; absent means enabled).
    /// The native control shows it, except that a stale session window shows a Button or Toggle as
    /// not enabled and restores this value when live again (PX-022-G03,
    /// `ControlFactory.applyEnabledState(to:)`).
    public internal(set) var publishedEnabled = true
    /// The `readOnly` state the server last published for this node (absent means editable).
    var publishedReadOnly = false
    /// The dialog key (`return` or `escape`) of a Button's `shortcut`, when it holds one
    /// (PX-016-G03): bound as the button's native key equivalent, not through `shortcutBinding`.
    public internal(set) var dialogKey: ShortcutNamedKey?
    /// Whether a Button's `role` is the primary action, whose key equivalent is Return.
    var isPrimaryAction = false
    /// Whether the committed tree does not show the node (`hidden` or `collapsed`, on it or above
    /// it): its Button or Toggle then has no native key equivalent. A `hidden` view is only
    /// transparent to AppKit, which would press it.
    var withholdsKeyEquivalent = false
    /// Whether the control's help and tooltip give the stale session as the reason it is not
    /// enabled (`ControlFactory.withStaleReason(_:of:)`).
    var showsStaleReason = false
    /// The view's own compression resistance, kept while a `shrink` replaces it.
    var ownCompressionResistance: (horizontal: NSLayoutConstraint.Priority, vertical: NSLayoutConstraint.Priority)?

    /// Where the node stands in its window's shell, when it is not ordinary content
    /// (PX-016-G02): a Menu, a menu item, the Toolbar or a toolbar item. `nil` for content.
    public internal(set) var shellPlacement: ShellPlacement?
    /// The native menu of a Menu node; its children are this menu's items.
    public internal(set) var menu: NSMenu?
    /// The native item of a menu item node, and of a Menu node the item that opens its menu (in
    /// the menu bar or in its parent Menu).
    public internal(set) var menuItem: NSMenuItem?
    /// The native key equivalent a menu item shows for its `shortcut`. A menu-bar item is fired
    /// by the main menu and has no `shortcutBinding`; a context-menu item has both.
    public internal(set) var menuKeyEquivalent: AppKitShortcutBinding?
    /// The native toolbar item hosting a toolbar item node's control, once attached. `nil` for a
    /// Spacer, which is AppKit's own flexible space.
    public internal(set) var toolbarItem: NSToolbarItem?
    /// The controller of the Toolbar a toolbar item node belongs to.
    weak var toolbarController: ToolbarController?
    /// The node's `icon`, when it holds one (PX-016-G02); the control then draws it in place of
    /// its title.
    public internal(set) var icon: StandardIcon?
    /// The `role` token the node holds, kept so a Toggle that becomes a push button with its
    /// `icon` takes the bezel its role calls for.
    var roleToken: EnumToken?
    /// Whether the node's `visibility` is `hidden` or `collapsed`.
    var isSemanticallyHidden = false
    /// Whether a Toggle is drawn as a push-on/push-off button (it has an icon, or is a toolbar
    /// item) rather than as a checkbox.
    var isPushToggle = false
    /// Whether a Button or Toggle is drawn without a bezel: it has an icon and its role is
    /// ActionRole `quiet` (PX-073-G15, `IconRendering.swift`).
    var isBorderlessIcon = false
    /// The node's `spacing_role` and `padding_role` tokens, kept so a container's gap and inset
    /// are computed in one place whichever property, label or role changed.
    var spacingRoleToken: EnumToken?
    var paddingRoleToken: EnumToken?
    /// The view that draws a card behind a Row's or Column's children, while the node is a card
    /// (PX-073-G15, `CardRendering.swift`).
    var cardBackground: CardBackgroundView?
    /// The width constraints that hold a Scroll's container children to its visible width; their
    /// constant follows the Scroll's `padding_role`.
    var scrollFillConstraints: [NSLayoutConstraint] = []

    /// Holds a Scroll's document to at least the height seen of it while a shown child grows
    /// (`LayoutRenderer.reconcileScrollFill`).
    var scrollHeightConstraint: NSLayoutConstraint?
    /// What holds the Texts of a one-line Row (a stack) on one first baseline (PX-073-G15,
    /// `LayoutRenderer.reconcileRowBaseline`).
    var rowBaselineConstraints: [NSLayoutConstraint] = []

    internal var propertyConstraints: [PropertyRef: [NSLayoutConstraint]] = [:]

    public init(
        nodeID: NodeId,
        nodeType: TypeRef,
        view: NSView,
        window: NSWindow? = nil,
        parentID: NodeId? = nil,
        childIDs: [NodeId] = [],
        layoutMetadata: RenderLayoutMetadata = RenderLayoutMetadata(),
        accessibilityMetadata: RenderAccessibilityMetadata = RenderAccessibilityMetadata(),
        modelAdapter: AnyObject? = nil,
        actionTrampoline: AnyObject? = nil,
        textAdapter: NativeTextEditorAdapter? = nil
    ) {
        self.nodeID = nodeID
        self.nodeType = nodeType
        self.view = view
        self.window = window
        self.parentID = parentID
        self.childIDs = childIDs
        self.layoutMetadata = layoutMetadata
        self.accessibilityMetadata = accessibilityMetadata
        self.modelAdapter = modelAdapter
        self.actionTrampoline = actionTrampoline
        self.textAdapter = textAdapter
    }
}
