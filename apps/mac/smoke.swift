// SuperCI for Mac, used as a person uses it, on a Mac with a screen (never your own: it opens and quits SuperCI, moves the
// pointer and clicks): opened and opened again, with its window closed or in the Dock; opened at sign-in; its icon pressed
// where it is seen, and while a menu bar manager, macOS or a full menu bar keeps it off the screen; a link of the
// dashboard's followed, and this Mac let in. Each time what must be there is: a window or a menu wholly on a screen, that
// takes a click; and what is left to do until jobs come, with the button that does it.
//   swift apps/mac/smoke.swift PATH/TO/SuperCI.app [FOLDER FOR PICTURES]
// (Pressing and clicking needs Accessibility: what runs this must be let, as GitHub's machines let their shells.)
import AppKit
import ApplicationServices

let id = "dev.superci.mac"
let app = URL(fileURLWithPath: CommandLine.arguments[1])
let snaps = URL(fileURLWithPath: CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "snaps")
let host = app.appendingPathComponent("Contents/Resources/superci-host").path
let home = FileManager.default.temporaryDirectory.appendingPathComponent("superci-smoke-\(ProcessInfo.processInfo.processIdentifier)")
var failed: [String] = [], at = ""

// MARK: What there is to see

struct Seen { let id: Int, layer: Int, frame: CGRect }

/// The menu bar's height and the screens, from the top left as windows are said.
func screens() -> [CGRect] {
    let top = NSScreen.screens.first?.frame.maxY ?? 0
    return NSScreen.screens.map { CGRect(x: $0.frame.minX, y: top - $0.frame.maxY, width: $0.frame.width, height: $0.frame.height) }
}
func running() -> pid_t? { NSRunningApplication.runningApplications(withBundleIdentifier: id).first { !$0.isTerminated }?.processIdentifier }
func seen() -> [Seen] {
    guard let p = running(), let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] else { return [] }
    return all.compactMap { w in
        guard w[kCGWindowOwnerPID as String] as? Int == Int(p), let b = w[kCGWindowBounds as String] as? NSDictionary, let r = CGRect(dictionaryRepresentation: b) else { return nil }
        return Seen(id: w[kCGWindowNumber as String] as? Int ?? 0, layer: w[kCGWindowLayer as String] as? Int ?? 0, frame: r)
    }
}
/// Its window, and its menu (a popover, or the panel in its place: above other windows, and larger than an icon).
func window() -> Seen? { seen().first { $0.layer == 0 && $0.frame.width > 300 } }
func menu() -> Seen? { seen().first { $0.layer > 0 && $0.frame.width > 300 } }
/// Its icon, where it says it is (macOS 26 and later draw icons themselves, in no window of the app's), when that is in a menu bar.
func icon() -> CGRect? { extra().flatMap(frame).flatMap { i in i.width > 0 && screens().contains { $0.contains(i) && i.minY - $0.minY < 24 } ? i : nil } }
/// What shows of a window: a popover's frame has a margin round it for its shadow.
func whole(_ w: Seen) -> Bool { let shown = w.layer > 0 ? w.frame.insetBy(dx: 13, dy: 13) : w.frame; return screens().contains { $0.contains(shown) } }
/// Whether a menu hangs from the menu bar of the screen it is on, as every menu there does.
func hangs(_ w: Seen) -> Bool { screens().contains { $0.intersects(w.frame) && w.frame.minY - $0.minY < 60 } }

func wait(_ seconds: Double = 12, _ until: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(seconds)
    while Date() < end { if until() { return true }; RunLoop.current.run(until: Date().addingTimeInterval(0.1)) }
    return until()
}
func rest(_ s: Double) { RunLoop.current.run(until: Date().addingTimeInterval(s)) }
func say(_ what: String) { at = what; print("\n\(what)") }
func must(_ what: String, _ ok: Bool) {
    print("  \(ok ? "ok  " : "NOT ") \(what)")
    if ok { return }
    failed.append("\(at): \(what)")
    for w in seen() { print("       a window at \(w.frame), layer \(w.layer)") }
}
var pictures = 0
func picture(_ name: String) {
    pictures += 1
    let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture"); p.arguments = ["-x", snaps.appendingPathComponent("\(pictures)-\(name).png").path]
    try? p.run(); p.waitUntilExit()
}

// MARK: What a person does

/// Opens SuperCI, as the Finder, Spotlight and `open` do; or as macOS does at sign-in, which says so in its first event.
func open(signIn: Bool = false, _ more: [String: String] = [:]) {
    let c = NSWorkspace.OpenConfiguration()
    c.environment = ["SUPERCI_HOME": home.path, "SUPERCI_HOST_PROGRAM": host].merging(more) { $1 }
    c.activates = !signIn
    if signIn {
        let e = NSAppleEventDescriptor(eventClass: AEEventClass(kCoreEventClass), eventID: AEEventID(kAEOpenApplication), targetDescriptor: nil, returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        e.setParam(NSAppleEventDescriptor(enumCode: OSType(keyAELaunchedAsLogInItem)), forKeyword: AEKeyword(keyAEPropData))
        c.appleEvent = e
    }
    var done = false
    NSWorkspace.shared.openApplication(at: app, configuration: c) { _, e in if let e { print("  not opened: \(e.localizedDescription)") }; done = true }
    _ = wait(20) { done }
}
/// A link of the dashboard's followed, as a browser hands it on.
func follow(_ link: String, with program: String = host) {
    let c = NSWorkspace.OpenConfiguration()
    c.environment = ["SUPERCI_HOME": home.path, "SUPERCI_HOST_PROGRAM": program]
    var done = false
    NSWorkspace.shared.open([URL(string: link)!], withApplicationAt: app, configuration: c) { _, e in if let e { print("  not opened: \(e.localizedDescription)") }; done = true }
    _ = wait(20) { done }
}
func quit() {
    guard let p = running() else { return }
    kill(p, SIGTERM)
    if !wait(5, { running() == nil }) { kill(p, SIGKILL); _ = wait(5) { running() == nil } }
    rest(0.5)
}
func value(_ e: AXUIElement, _ name: String) -> AnyObject? { var v: AnyObject?; return AXUIElementCopyAttributeValue(e, name as CFString, &v) == .success ? v : nil }
func frame(_ e: AXUIElement) -> CGRect? {
    guard let a = value(e, kAXPositionAttribute), let b = value(e, kAXSizeAttribute) else { return nil }
    var o = CGPoint.zero, s = CGSize.zero
    AXValueGetValue(a as! AXValue, .cgPoint, &o); AXValueGetValue(b as! AXValue, .cgSize, &s)
    return CGRect(origin: o, size: s)
}
/// What the app shows that has this said of it (its title, or what a screen reader says): not its own menus' items.
/// By how it begins, or `within` (a button is said with all that is on it).
func find(_ words: String, within: Bool = false, in root: AXUIElement? = nil, depth: Int = 0) -> AXUIElement? {
    guard let root else { return running().map(AXUIElementCreateApplication).flatMap { find(words, within: within, in: $0, depth: 0) } ?? extra().flatMap { find(words, within: within, in: $0, depth: 0) } }
    if value(root, kAXRoleAttribute) as? String == kAXMenuBarRole { return nil }
    for n in [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute] { if let s = value(root, n) as? String, within ? s.contains(words) : s.hasPrefix(words) { return root } }
    guard depth < 14 else { return nil }
    for k in value(root, kAXChildrenAttribute) as? [AXUIElement] ?? [] { if let f = find(words, within: within, in: k, depth: depth + 1) { return f } }
    return nil
}
/// Its icon, as macOS tells other programs of it: it is there while the icon is off the screen too.
func extra() -> AXUIElement? { running().flatMap { value(AXUIElementCreateApplication($0), "AXExtrasMenuBar") }.flatMap { (value($0 as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement])?.first } }
/// Its icon pressed, as a menu bar manager presses one it keeps off the screen (and a screen reader any).
func press() -> Bool { extra().map { AXUIElementPerformAction($0, kAXPressAction as CFString) == .success } ?? false }
/// macOS 27's own switch (System Settings, Menu Bar, "Allow in the Menu Bar"), as a person or a menu bar manager turns it:
/// macOS keeps it in a list of its own, each app followed by what it may. False: this macOS has none, or not SuperCI in it.
func allow(_ on: Bool) -> Bool {
    let list = NSHomeDirectory() + "/Library/Group Containers/group.com.apple.controlcenter/Library/Preferences/group.com.apple.controlcenter" as CFString, key = "trackedApplications" as CFString
    CFPreferencesSynchronize(list, kCFPreferencesCurrentUser, kCFPreferencesAnyHost)
    var format = PropertyListSerialization.PropertyListFormat.binary
    guard let d = CFPreferencesCopyValue(key, list, kCFPreferencesCurrentUser, kCFPreferencesAnyHost) as? Data,
          var all = try? PropertyListSerialization.propertyList(from: d, options: [.mutableContainersAndLeaves], format: &format) as? [Any] else { return false }
    var found = false
    for i in stride(from: 0, to: all.count - 1, by: 2) where "\(all[i])".contains(id) {
        guard let e = all[i + 1] as? NSMutableDictionary else { continue }
        e["isAllowed"] = on; all[i + 1] = e; found = true
    }
    guard found, let out = try? PropertyListSerialization.data(fromPropertyList: all, format: format, options: 0) else { return false }
    CFPreferencesSetValue(key, out as CFData, list, kCFPreferencesCurrentUser, kCFPreferencesAnyHost)
    return CFPreferencesSynchronize(list, kCFPreferencesCurrentUser, kCFPreferencesAnyHost)
}
/// A button of its pressed, found by its words.
func push(_ words: String) -> Bool { find(words).map { AXUIElementPerformAction($0, kAXPressAction as CFString) == .success } ?? false }
func move(_ to: CGPoint) { CGEvent(mouseEventSource: nil, mouseType: .mouseMoved, mouseCursorPosition: to, mouseButton: .left)?.post(tap: .cghidEventTap); rest(0.15) }
func click(_ at: CGPoint) {
    move(at)
    for t in [CGEventType.leftMouseDown, .leftMouseUp] { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: at, mouseButton: .left)?.post(tap: .cghidEventTap); rest(0.08) }
}
/// Its menu is where it can be used: wholly on a screen, under the menu bar, and a click on its Settings opens them.
func usable(_ name: String) {
    must("its menu shows", wait { menu() != nil })
    rest(0.8)
    picture(name)
    guard let m = menu() else { must("and stays", false); return }
    must("wholly on a screen", whole(m))
    must("under the menu bar", hangs(m))
    guard let row = find("Settings").flatMap(frame) else { must("its Settings are found", false); return }
    print("       (its Settings at \(row), a click there)")
    click(CGPoint(x: row.midX, y: row.midY))
    must("a click on its Settings opens them", wait(6) { window().map(whole) ?? false })
    must("and closes the menu", wait(4) { menu() == nil })
    picture(name + "-clicked")
}

/// A row of its menu, by its words: where it is. (Its window says the same words elsewhere.)
func inMenu(_ words: String) -> CGRect? {
    guard let m = menu(), let p = running() else { return nil }
    func look(_ e: AXUIElement, _ depth: Int) -> CGRect? {
        if value(e, kAXRoleAttribute) as? String == kAXMenuBarRole { return nil }
        if let f = frame(e), m.frame.contains(CGPoint(x: f.midX, y: f.midY)), f.height < 60, [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute].contains(where: { (value(e, $0) as? String)?.hasPrefix(words) ?? false }) { return f }
        guard depth < 14 else { return nil }
        for k in value(e, kAXChildrenAttribute) as? [AXUIElement] ?? [] { if let f = look(k, depth + 1) { return f } }
        return nil
    }
    return extra().flatMap { look($0, 0) } ?? look(AXUIElementCreateApplication(p), 0)
}
/// Another app, its window over the whole screen, as somebody at work has one: clicked, it is the one in front.
let other = Process()
func atWork() {
    if !other.isRunning {
        other.executableURL = URL(fileURLWithPath: "/usr/bin/swift")
        let code = home.appendingPathComponent("other.swift")
        try? "import AppKit\nlet a = NSApplication.shared; a.setActivationPolicy(.regular)\nlet w = NSWindow(contentRect: NSScreen.main!.visibleFrame, styleMask: [.titled, .resizable], backing: .buffered, defer: false); w.title = \"Work\"; w.makeKeyAndOrderFront(nil)\na.activate()\na.run()\n".write(to: code, atomically: true, encoding: .utf8)
        other.arguments = [code.path]
        try? other.run()
        _ = wait(40) { front() != nil && front() != running() }
        rest(1)
    }
    if let s = screens().first { click(CGPoint(x: s.minX + 12, y: s.midY)) }
    must("another app is in front", wait(6) { front() != nil && front() != running() && NSWorkspace.shared.frontmostApplication?.processIdentifier != running() })
    rest(0.5)
}
/// Whose ordinary window is above all others.
func front() -> pid_t? {
    (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]])?
        .first { $0[kCGWindowLayer as String] as? Int == 0 && (($0[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) }?.width ?? 0) > 300 }?[kCGWindowOwnerPID as String] as? pid_t
}
/// Its window is where it is seen: above every other app's, and what is typed goes to it.
func inFront(_ name: String) {
    must("its window is in front of the other app's", wait(6) { running() != nil && front() == running() })
    must("and is what is typed in", wait(3) { NSWorkspace.shared.frontmostApplication?.processIdentifier == running() })
    picture(name)
}
func told() { let at = home.appendingPathComponent("menu.txt"); print("       app: " + ((try? String(contentsOf: at, encoding: .utf8)) ?? "nothing").replacingOccurrences(of: "\n", with: "\n       app: ")); try? FileManager.default.removeItem(at: at) }

// MARK: Used

guard running() == nil else { print("SuperCI runs on this Mac already: not on a computer of somebody's."); exit(2) }
guard AXIsProcessTrusted() else { print("What runs this has no Accessibility permission: nothing can be pressed."); exit(2) }
try? FileManager.default.createDirectory(at: snaps, withIntermediateDirectories: true)
try? FileManager.default.createDirectory(at: home.appendingPathComponent("host"), withIntermediateDirectories: true)
print("macOS \(ProcessInfo.processInfo.operatingSystemVersionString), screens \(screens())")

// (Issue 337: its window was there, behind the app in front, until somebody went to it with Command-Tab.)
say("Opened while another app is in front")
atWork()
open()
inFront("opened-over")
told()
say("Opened again, its window behind another app's")
atWork()
open()
inFront("again-over")
told()
say("A link of the dashboard's followed, its window behind another app's")
atWork()
follow("superci://resources")
inFront("link-over")
told()
quit()
say("Its Settings from its menu, another app in front")
open(signIn: true)
_ = wait { icon() != nil }
rest(1)
for n in 1...3 {
    atWork()
    _ = press()
    must("its menu shows (\(n))", wait { menu() != nil })
    rest(0.8)
    must("the menu is over the other app (\(n))", wait(2) { menu().map { whole($0) && hangs($0) } ?? false })
    if let row = inMenu("Settings") { click(CGPoint(x: row.midX, y: row.midY)) } else { must("its Settings are found", false) }
    inFront("settings-over-\(n)")
    told()
}
quit()

// (As menu bar managers of macOS 27 do it: an icon switched off is pressed where it is, or switched on for the press and
// off again, with its menu open.)
say("Its icon clicked, another app in front")
open(signIn: true)
_ = wait { icon() != nil }
rest(2)
for n in 1...2 {
    atWork()
    if let i = icon() { click(CGPoint(x: i.midX, y: i.midY)) }
    must("its menu hangs under it (\(n))", wait { if let m = menu(), let i = icon() { return m.frame.minX < i.midX && i.midX < m.frame.maxX && whole(m) && hangs(m) }; return false })
    rest(0.5)
    must("and stays there (\(n))", menu().map { whole($0) && hangs($0) } ?? false)
    picture("clicked-\(n)")
    told()
    atWork()
    must("a click elsewhere closes it (\(n))", wait(4) { menu() == nil })
}
say("Its icon switched off, pressed from elsewhere")
if let was = icon(), allow(false) {
    print("       (its icon was at \(was))")
    rest(3)
    for (n, x) in [(1, 0.2), (2, 0.5), (3, 0.97)] {
        atWork()
        guard let s = screens().first else { break }
        let p = CGPoint(x: s.minX + s.width * x, y: 120)
        move(p)
        _ = press()
        must("its menu shows (\(n))", wait { menu() != nil })
        rest(0.8)
        picture("off-\(n)")
        must("where the pointer is (\(n): \(p))", menu().map { $0.frame.minX <= p.x && p.x <= $0.frame.maxX && whole($0) && hangs($0) } ?? false)
        if let m = menu() { print("       (the menu at \(m.frame))") }
        if let row = inMenu("Settings") { click(CGPoint(x: row.midX, y: row.midY)) } else { must("its Settings are found", false) }
        inFront("off-settings-\(n)")
        told()
    }
    say("Its icon switched on for a press, and off with its menu open")
    for n in 1...3 {
        atWork()
        must("switched on, it shows (\(n))", allow(true) && wait(8) { icon() != nil })
        var last: CGRect?, same = 0
        _ = wait(4) { let i = icon(); same = i == last ? same + 1 : 0; last = i; return same >= 2 && i != nil }
        _ = press()
        must("its menu shows (\(n))", wait { menu() != nil })
        rest(0.5)
        let i = icon()
        must("under its icon (\(n): \(i.map { "\($0)" } ?? "none"))", menu().map { m in i.map { m.frame.minX < $0.midX && $0.midX < m.frame.maxX } ?? false } ?? false)
        if let m = menu() { print("       (the menu at \(m.frame))") }
        picture("lent-\(n)")
        _ = allow(false)
        rest(2.5)
        must("and stays, usable (\(n))", menu().map { whole($0) && hangs($0) } ?? false)
        if let m = menu() { print("       (the menu at \(m.frame))") }
        picture("lent-off-\(n)")
        if let row = inMenu("Settings") { click(CGPoint(x: row.midX, y: row.midY)); inFront("lent-settings-\(n)") }
        told()
    }
    _ = allow(true)
} else { print("  (This macOS keeps no such list.)") }
quit()
other.terminate()

try? FileManager.default.removeItem(at: home)
print("\n\(failed.isEmpty ? "SuperCI for Mac opened every time, and its menu could be used every time." : "\(failed.count) not as it must be:\n  " + failed.joined(separator: "\n  "))")
exit(failed.isEmpty ? 0 : 1)
