// KeyViewLoopWindow — the window of a Surface or Dialog, whose Tab order is whole whenever it is used.
// Implements §22.5 (Tab follows the semantic tree's order) (PX-073-G18).
//
// RendererAppKit is the only AppKit-touching client layer; SemanticModel must never import AppKit.
import AppKit

/// AppKit links every view of a window into its key-view loop, a table's realized cells among them,
/// and a cell that leaves (its row was reloaded or scrolled away) takes its link with it. macOS 15
/// then leaves the loop cut there until something else makes AppKit rebuild it, so Tab would not get
/// past that table. Tab is rare and rows change all the time, so the loop is rebuilt when it is used.
@MainActor
final class KeyViewLoopWindow: NSWindow {
    override func selectNextKeyView(_ sender: Any?) {
        recalculateKeyViewLoop()
        super.selectNextKeyView(sender)
    }

    override func selectPreviousKeyView(_ sender: Any?) {
        recalculateKeyViewLoop()
        super.selectPreviousKeyView(sender)
    }

    override func selectKeyView(following view: NSView) {
        recalculateKeyViewLoop()
        super.selectKeyView(following: view)
    }

    override func selectKeyView(preceding view: NSView) {
        recalculateKeyViewLoop()
        super.selectKeyView(preceding: view)
    }
}
