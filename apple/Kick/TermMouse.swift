#if os(macOS)
import AppKit
import SwiftTerm

// Chuột như Terminal của macOS: kéo là bôi đen, ⌘ bấm là mở link.
// Bấm thường thì app trong terminal (tmux, vim) vẫn nhận; giữ ⌥ thì cả cú kéo cũng gửi cho nó.
final class MouseTerminalView: TerminalView {
    private enum Gesture { case select, app }
    private var gesture = Gesture.select
    private var press: NSEvent?
    private var dragging = false

    private func local(_ run: () -> Void) {
        allowMouseReporting = false
        run()
        allowMouseReporting = true
    }

    // tmux coi ⌥ + kéo là lệnh khác, nên bỏ cờ ⌥ trước khi gửi
    private func plain(_ e: NSEvent) -> NSEvent {
        NSEvent.mouseEvent(with: e.type, location: e.locationInWindow, modifierFlags: e.modifierFlags.subtracting(.option),
                           timestamp: e.timestamp, windowNumber: e.windowNumber, context: nil,
                           eventNumber: e.eventNumber, clickCount: e.clickCount, pressure: e.pressure) ?? e
    }

    override func mouseDown(with e: NSEvent) {
        press = nil
        dragging = false
        if e.modifierFlags.contains(.option), getTerminal().mouseMode != .off {
            gesture = .app
            selectNone()
            super.mouseDown(with: plain(e))
            return
        }
        gesture = .select
        if e.clickCount == 1, e.modifierFlags.isDisjoint(with: [.command, .shift]) { press = e }
        local { super.mouseDown(with: e) }
    }

    override func mouseDragged(with e: NSEvent) {
        if gesture == .app { return super.mouseDragged(with: plain(e)) }
        press = nil
        dragging = true
        local { super.mouseDragged(with: e) }
    }

    override func mouseUp(with e: NSEvent) {
        if gesture == .app {
            gesture = .select
            return super.mouseUp(with: plain(e))
        }
        dragging = false
        local { super.mouseUp(with: e) }
        guard let p = press, getTerminal().mouseMode != .off else { return }
        press = nil
        super.mouseDown(with: p)
        super.mouseUp(with: e)
    }

    // Giữ vùng bôi đen khi máy chủ in thêm; chữ bên dưới đổi (tmux vẽ lại, cuộn đi) thì bỏ
    func show(_ bytes: [UInt8]) {
        let old = selectionActive ? getSelection() : nil
        local { feed(byteArray: bytes[...]) }
        if let old, !dragging, getSelection() != old { selectNone() }
    }
}
#endif
