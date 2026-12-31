import XCTest
@testable import SuperCI

/// Where the menu opens, and when a window does: an icon nobody sees leaves neither where it cannot be used (issue 337).
/// (The app itself is used so in smoke.swift.)
final class MenuPlaceTests: XCTestCase {
    /// A notebook with a notch, and a display right of it, higher.
    let notebook = MenuPlace.Screen(frame: NSRect(x: 0, y: 0, width: 1512, height: 982), visible: NSRect(x: 0, y: 90, width: 1512, height: 854), notch: 38)
    let display = MenuPlace.Screen(frame: NSRect(x: 1512, y: 200, width: 1920, height: 1080), visible: NSRect(x: 1512, y: 200, width: 1920, height: 1055), notch: 0)
    /// One whose menu bar hides until the pointer is there.
    let hides = MenuPlace.Screen(frame: NSRect(x: 0, y: 0, width: 1512, height: 982), visible: NSRect(x: 0, y: 0, width: 1512, height: 982), notch: 0)

    func icon(_ x: CGFloat, _ y: CGFloat) -> NSRect { NSRect(x: x, y: y, width: 34, height: 24) }

    func testAnIconIsSeenOnlyInAMenuBarOfAScreenThatIsThere() {
        let both = [notebook, display]
        XCTAssertTrue(MenuPlace.seen(icon(1100, 951), both))
        XCTAssertTrue(MenuPlace.seen(icon(3000, 1256), both))
        XCTAssertTrue(MenuPlace.seen(icon(900, 958), [hides]))
        // (The bottom left, where macOS leaves one it never drew; none at all; pushed off to the left.)
        XCTAssertFalse(MenuPlace.seen(icon(0, 0), both))
        XCTAssertFalse(MenuPlace.seen(nil, both))
        XCTAssertFalse(MenuPlace.seen(NSRect(x: 900, y: 951, width: 0, height: 24), both))
        XCTAssertFalse(MenuPlace.seen(icon(-2900, 951), both))
        XCTAssertFalse(MenuPlace.seen(icon(-10, 951), both))
        // (Above the screen, as a menu bar that hides puts it; on a display taken away; and with no screen.)
        XCTAssertFalse(MenuPlace.seen(icon(900, 982), [hides]))
        XCTAssertFalse(MenuPlace.seen(icon(3000, 1256), [notebook]))
        XCTAssertFalse(MenuPlace.seen(icon(900, 951), []))
    }

    func testWithNoIconSeenTheMenuHangsUnderTheMenuBarNearThePointer() {
        let both = [notebook, display]
        // (Where whoever pressed it looks: the manager's own window, right under the menu bar.)
        XCTAssertEqual(MenuPlace.peg(NSPoint(x: 700, y: 900), both), NSRect(x: 700, y: 944, width: 1, height: 1))
        XCTAssertEqual(MenuPlace.peg(NSPoint(x: 2000, y: 300), both), NSRect(x: 2000, y: 1255, width: 1, height: 1))
        // (Never so near a screen's edge that part of it is beyond, nor above a menu bar that hides.)
        XCTAssertEqual(MenuPlace.peg(NSPoint(x: 1511, y: 500), both), NSRect(x: 1334, y: 944, width: 1, height: 1))
        XCTAssertEqual(MenuPlace.peg(NSPoint(x: 1, y: 500), [hides]), NSRect(x: 178, y: 958, width: 1, height: 1))
        // (A pointer on no screen: on the first one; no screen: nowhere.)
        XCTAssertEqual(MenuPlace.peg(NSPoint(x: -900, y: 5000), both), NSRect(x: 178, y: 944, width: 1, height: 1))
        XCTAssertNil(MenuPlace.peg(NSPoint(x: 0, y: 0), []))
    }

    func testOpenedByAPersonItShowsItsWindowAndAtSignInOnlyItsIcon() {
        XCTAssertTrue(Lifecycle.opensWindow(signIn: false, atLogin: false, session: 5))
        XCTAssertTrue(Lifecycle.opensWindow(signIn: false, atLogin: true, session: 3600))
        XCTAssertTrue(Lifecycle.opensWindow(signIn: false, atLogin: true, session: nil))
        XCTAssertFalse(Lifecycle.opensWindow(signIn: true, atLogin: true, session: 3600))
        XCTAssertFalse(Lifecycle.opensWindow(signIn: true, atLogin: false, session: nil))
        // (macOS opened it as the session began, and did not say so.)
        XCTAssertFalse(Lifecycle.opensWindow(signIn: false, atLogin: true, session: 20))
    }
}
