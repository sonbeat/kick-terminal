// mac.swift drag x0 y0 x1 y1 | cmdclick x y
import CoreGraphics
import Foundation
let a = CommandLine.arguments, n = a.dropFirst(2).compactMap(Double.init)
func m(_ t: CGEventType, _ p: CGPoint, _ f: CGEventFlags = []) { let e = CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!; e.flags = f; e.setIntegerValueField(.mouseEventClickState, value: 1); e.post(tap: .cghidEventTap); usleep(60000) }
func k(_ down: Bool) { let e = CGEvent(keyboardEventSource: nil, virtualKey: 55, keyDown: down)!; e.type = .flagsChanged; e.flags = down ? .maskCommand : []; e.post(tap: .cghidEventTap); usleep(300000) }
let p = CGPoint(x: n[0], y: n[1])
if a[1] == "drag" {
    let q = CGPoint(x: n[2], y: n[3]); m(.mouseMoved, p); m(.leftMouseDown, p)
    for i in 1...8 { m(.leftMouseDragged, CGPoint(x: p.x + (q.x - p.x) * Double(i) / 8, y: p.y)) }
    m(.leftMouseUp, q)
} else {
    m(.mouseMoved, p); k(true); m(.mouseMoved, CGPoint(x: p.x + 2, y: p.y), .maskCommand); usleep(400000)
    if a[1] == "cmdhover" { usleep(1500000) } else { m(.leftMouseDown, p, .maskCommand); m(.leftMouseUp, p, .maskCommand) }
    k(false)
}
