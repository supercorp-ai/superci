// Where SuperCI's menu opens. Under its icon, while that is on a screen. An icon can have no place there: kept out of the
// menu bar (macOS's own "Allow in the Menu Bar", and the menu bar managers that use it), pushed off by the others' (a full
// menu bar, a notch, a manager's wide item), or on a display that was taken away. Pressed all the same (by such a manager,
// or a screen reader), its menu opens under the menu bar of the screen the pointer is on, where whoever pressed it looks.
import AppKit

enum MenuPlace {
    /// A screen: all of it, what of it is not the menu bar's nor the Dock's, and how much of its top is a notch's.
    struct Screen: Equatable { let frame: NSRect, visible: NSRect, notch: CGFloat }

    /// The least a menu bar takes of a screen: it says nothing of itself where it hides until the pointer is there.
    static let bar: CGFloat = 24

    static func menuBar(_ s: Screen) -> CGFloat { max(s.frame.maxY - s.visible.maxY, s.notch, bar) }

    /// Whether an icon there is in a screen's menu bar.
    static func seen(_ icon: NSRect?, _ screens: [Screen]) -> Bool {
        guard let icon, icon.width > 0 else { return false }
        return screens.contains { s in
            icon.minX >= s.frame.minX && icon.maxX <= s.frame.maxX && icon.midY <= s.frame.maxY && icon.midY >= s.frame.maxY - menuBar(s)
        }
    }

    /// How its icon was pressed: by a click on it; whether macOS says it is drawn; and whether that can be believed.
    struct Pressed { let clicked, drawn, sure: Bool }

    /// How far below a menu bar what hangs from one reaches, as a menu bar manager's panel with the icons it keeps.
    static let reach: CGFloat = 200

    /// Whether its menu opens under its icon. An icon that macOS does not draw keeps the place it had: pressed there by a
    /// menu bar manager, its menu opened under nothing, away from where it was pressed. Where macOS does not say so, a press
    /// with no click, the pointer just under a menu bar, is taken for such a one.
    static func underIcon(_ icon: NSRect?, _ how: Pressed, _ pointer: NSPoint, _ screens: [Screen]) -> Bool {
        guard seen(icon, screens) else { return false }
        if how.clicked { return true }
        let near = screens.contains { NSMouseInRect(pointer, $0.frame, false) && pointer.y >= $0.frame.maxY - menuBar($0) - reach }
        return how.drawn && (how.sure || !near)
    }

    /// Half of the menu's width, and a little room to the screen's edge.
    static let half: CGFloat = 178

    /// What the menu hangs from where its icon is not seen: a point of the menu bar's lower edge, near the pointer.
    static func peg(_ pointer: NSPoint, _ screens: [Screen]) -> NSRect? {
        guard let s = screens.first(where: { NSMouseInRect(pointer, $0.frame, false) }) ?? screens.first else { return nil }
        let x = min(max(pointer.x, s.frame.minX + half), s.frame.maxX - half)
        return NSRect(x: x.rounded(), y: s.frame.maxY - menuBar(s), width: 1, height: 1)
    }

    static func screens() -> [Screen] { NSScreen.screens.map { Screen(frame: $0.frame, visible: $0.visibleFrame, notch: $0.safeAreaInsets.top) } }

    /// The point itself: a window nobody sees, on every desktop and over an app that has the whole screen.
    static func window() -> NSWindow {
        let w = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 1, height: 1), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        w.isOpaque = false
        w.backgroundColor = .clear
        w.hasShadow = false
        w.level = .statusBar
        w.ignoresMouseEvents = true
        w.isReleasedWhenClosed = false
        w.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle, .fullScreenAuxiliary]
        return w
    }
}
