//
// NativeTextEditorAdapter.swift
// RendererAppKit
//
// Observes AppKit text controls without taking over keyboard, selection, caret,
// clipboard, or text-input-client behavior (§22.6). Immediate editing feedback
// stays in the field editor / text view; SRUI only sees committed whole values.
//

import AppKit
import SemanticModel
import Text

/// `@MainActor` observer for `NSTextField` / `NSTextView` editors (§22.6).
@MainActor
public final class NativeTextEditorAdapter: NSObject, NSTextFieldDelegate, NSTextViewDelegate {
    public let nodeID: NodeId
    public private(set) var validationState: StandardValidationState?
    /// Test hook: when non-`nil`, replaces AppKit marked-text detection.
    public var compositionOverride: Bool?

    private weak var session: TextEditingSession?
    private weak var textField: NSTextField?
    private weak var textView: NSTextView?
    private var applyingAuthoritative = false
    private var lastKnownComposing = false
    private var readOnly = false
    private var enabled = true

    public init(nodeID: NodeId, session: TextEditingSession, textField: NSTextField) {
        self.nodeID = nodeID
        self.session = session
        self.textField = textField
        super.init()
        textField.delegate = self
    }

    public init(nodeID: NodeId, session: TextEditingSession, textView: NSTextView) {
        self.nodeID = nodeID
        self.session = session
        self.textView = textView
        super.init()
        textView.delegate = self
    }

    public var currentString: String {
        if let textField {
            return textField.stringValue
        }
        return textView?.string ?? ""
    }

    public var isComposing: Bool {
        if let compositionOverride {
            return compositionOverride
        }
        if let editor = textField?.currentEditor() as? NSTextView {
            return editor.hasMarkedText()
        }
        return textView?.hasMarkedText() ?? false
    }

    /// Applies an authoritative published string.
    ///
    /// `nil` is the empty string. Callers that know the updated node must pass
    /// `ControlFactory.displayedEditorText` so a cleared `.value` still shows `.text`.
    public func applyAuthoritative(_ value: Value?) {
        if let value, value.asString == nil {
            // Wrong-typed content has no native representation, but it is still a publication
            // boundary: retire stale protocol work without wiping the last renderable string.
            session?.noteInvalidPublishedValue(nodeID: nodeID)
            return
        }
        applyAuthoritativeString(value?.asString ?? "")
    }

    public func applyAuthoritativeString(_ string: String) {
        guard let session else {
            assignNativeString(string)
            return
        }
        switch session.applyPublishedValue(nodeID: nodeID, published: string) {
        case .apply:
            assignNativeString(string)
        case .keepLocal:
            if let local = session.localValue(for: nodeID), currentString != local {
                assignNativeString(local)
            }
        case .deferred:
            break
        }
    }

    /// Whether the control and its session state are those of an editor rebuilt for `value`. They
    /// are not after an edit was canceled: the session forgets the text, and the control keeps it
    /// (§18.3, §22.6). Nor are they for a value that is not a string: the rebuilt one drops the
    /// user's text (`applyAuthoritative`).
    func isAsRemounted(for value: Value?) -> Bool {
        if let value, value.asString == nil { return false }
        return session?.isAsRemounted(nodeID: nodeID, showing: currentString, published: value?.asString ?? "") ?? false
    }

    public func applyReadOnly(_ readOnly: Bool) {
        self.readOnly = readOnly
        applyEditability()
    }

    public func applyEnabled(_ enabled: Bool) {
        self.enabled = enabled
        textField?.isEnabled = enabled
        applyEditability()
    }

    private func applyEditability() {
        let editable = enabled && !readOnly
        textField?.isEditable = editable
        textView?.isEditable = editable
        textView?.isSelectable = enabled
    }

    public func applyValidation(_ value: Value?) {
        let state = value?.asEnumToken.flatMap(StandardValidationState.init(enumToken:))
        validationState = state
        let color: NSColor?
        switch state {
        case .warning:
            color = NSColor.systemOrange.withAlphaComponent(0.22)
        case .error:
            color = NSColor.systemRed.withAlphaComponent(0.22)
        default:
            color = nil
        }
        if let textField {
            textField.drawsBackground = true
            textField.backgroundColor = color ?? NSColor.textBackgroundColor
        }
        if let textView {
            textView.drawsBackground = true
            textView.backgroundColor = color ?? NSColor.textBackgroundColor
        }
    }

    public func notifyTextDidChangeForTests() {
        emitLocalChange(flushImmediately: false)
    }

    public func notifyEndEditingForTests() {
        emitEndEditing()
    }

    public func controlTextDidChange(_ obj: Notification) {
        emitLocalChange(flushImmediately: false)
    }

    public func controlTextDidEndEditing(_ obj: Notification) {
        emitEndEditing()
    }

    public func textDidChange(_ notification: Notification) {
        emitLocalChange(flushImmediately: false)
    }

    public func textDidEndEditing(_ notification: Notification) {
        emitEndEditing()
    }

    private func emitLocalChange(flushImmediately: Bool) {
        guard !applyingAuthoritative else { return }
        let composing = isComposing
        let endedComposition = lastKnownComposing && !composing
        lastKnownComposing = composing
        if let applied = session?.setComposing(composing, nodeID: nodeID) {
            assignNativeString(applied)
            return
        }
        session?.noteLocalValue(
            currentString,
            nodeID: nodeID,
            composing: composing,
            flushImmediately: (flushImmediately || endedComposition) && !composing
        )
    }

    private func emitEndEditing() {
        guard !applyingAuthoritative else { return }
        if session?.isPreservingLocalTextAcrossRemount == true {
            lastKnownComposing = false
            // Teardown destroys marked text. Drop composing so the replacement adapter
            // can apply or keepLocal instead of deferring, but do not flush a TEXT_EDIT.
            session?.abandonComposition(nodeID: nodeID)
            return
        }
        lastKnownComposing = false
        if let applied = session?.setComposing(false, nodeID: nodeID) {
            assignNativeString(applied)
            return
        }
        session?.noteLocalValue(
            currentString,
            nodeID: nodeID,
            composing: false,
            flushImmediately: false
        )
        session?.endEditing(nodeID: nodeID)
    }

    private func assignNativeString(_ string: String) {
        if currentString == string {
            return
        }

        let fieldEditor = textField?.currentEditor() as? NSTextView
        let activeEditor = textView ?? fieldEditor
        let selectedRanges = activeEditor?.selectedRanges ?? []

        applyingAuthoritative = true
        defer { applyingAuthoritative = false }
        if let textField {
            textField.stringValue = string
            // While a field is first responder, AppKit renders through its shared field editor.
            fieldEditor?.string = string
        }
        if let textView {
            textView.string = string
        }
        if let activeEditor, !selectedRanges.isEmpty {
            activeEditor.selectedRanges = Self.clampedSelectionRanges(
                selectedRanges,
                utf16Length: string.utf16.count
            )
        }
    }

    private static func clampedSelectionRanges(
        _ ranges: [NSValue],
        utf16Length: Int
    ) -> [NSValue] {
        ranges.map { value in
            let range = value.rangeValue
            guard range.location != NSNotFound else {
                return NSValue(range: NSRange(location: utf16Length, length: 0))
            }
            let location = min(range.location, utf16Length)
            let length = min(range.length, utf16Length - location)
            return NSValue(range: NSRange(location: location, length: length))
        }
    }
}
