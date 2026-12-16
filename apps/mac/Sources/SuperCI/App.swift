// SuperCI for Mac: a plain menu in the menu bar saying where this Mac stands as a runner of a SuperCI CI, with
// Pause, Settings and joining. superci-host does the work (as a LaunchAgent): quitting the app leaves jobs running.
import AppKit
import ServiceManagement
import SwiftUI

@main
enum Main {
    static func main() {
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.accessory)
        app.run()
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuDelegate {
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    let menu = NSMenu()
    var windows: [String: NSWindow] = [:]
    /// A control plane a superci://join link named, for the join window.
    var linked: String?

    // (Before launching ends: a superci:// link that launches the app arrives then.)
    func applicationWillFinishLaunching(_ note: Notification) {
        NSAppleEventManager.shared().setEventHandler(self, andSelector: #selector(url(_:with:)), forEventClass: AEEventClass(kInternetEventClass), andEventID: AEEventID(kAEGetURL))
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        menu.delegate = self
        menu.autoenablesItems = false
        item.menu = menu
        let timer = Timer(timeInterval: 2, repeats: true) { [weak self] _ in self?.refresh() }
        RunLoop.main.add(timer, forMode: .common)
        refresh()
        // (A preview: the menu opened at once, to be seen.)
        if ProcessInfo.processInfo.environment["SUPERCI_APP_OPEN"] == "menu" { DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { self.item.button?.performClick(nil) } }
        if let w = ProcessInfo.processInfo.environment["SUPERCI_APP_OPEN"], w != "menu" { DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { self.open(w) } }
    }

    /// superci://join?plane=https://… (the dashboard's "Add a computer"): the join window, its control plane given.
    @objc func url(_ event: NSAppleEventDescriptor, with reply: NSAppleEventDescriptor) {
        guard let s = event.paramDescriptor(forKeyword: keyDirectObject)?.stringValue, let u = URLComponents(string: s), u.host == "join" else { return }
        linked = u.queryItems?.first { $0.name == "plane" }?.value
        open("join")
    }

    func menuNeedsUpdate(_ menu: NSMenu) { build() }

    func refresh() {
        let (s, fresh) = HostProgram.status()
        let look: Mark.Look
        switch (HostProgram.joined, s?.state, fresh) {
        case (false, _, _) where HostProgram.joining() != nil: look = .joining
        case (false, _, _): look = .out
        case (true, "paused", true): look = .paused
        case (true, "on", true) where !(s?.room?.notes ?? []).isEmpty: look = .attention
        case (true, "on", true): look = (s?.running ?? []).isEmpty ? .idle : .running
        default: look = .attention
        }
        if look != shown { item.button?.image = Mark.image(look); shown = look }
        if menu.highlightedItem == nil && isOpen { build() }
    }
    var isOpen = false
    /// The icon's look now (drawn again only when it changes).
    var shown: Mark.Look?
    private var lastFinished: RecentJob?
    func menuWillOpen(_ menu: NSMenu) {
        isOpen = true
        let folder = hostFolder.appendingPathComponent("logs")
        // Reading up to 20 VM logs must never delay opening the menu.
        Task { @MainActor in
            lastFinished = await Task.detached {
                RecentJob.lastFinished(RecentJob.read(from: folder))
            }.value
            if isOpen && menu.highlightedItem == nil { build() }
        }
    }
    func menuDidClose(_ menu: NSMenu) { isOpen = false }

    /// The menu, from the status superci-host wrote.
    func build() {
        menu.removeAllItems()
        let (s, fresh) = HostProgram.status()
        let joining = HostProgram.joining()
        if !HostProgram.joined {
            if let code = joining?.code {
                title("SuperCI: waiting for its approval")
                line("Approve \(code) on the dashboard")
                add("Copy the code", #selector(copyCode))
            } else {
                title("SuperCI: this Mac is in no CI")
                add("Add this Mac to a CI…", #selector(openJoin))
            }
        } else if !fresh {
            title("SuperCI: not running")
            add("Start", #selector(start))
        } else if let s {
            let jobs = s.running ?? []
            let state = switch s.state {
            case "paused": jobs.isEmpty ? "paused" : "paused, finishing \(count(jobs.count, "job"))"
            case "off": (s.joins ?? []).count > 1 ? "can't reach its control planes" : "can't reach its control plane"
            default: jobs.isEmpty ? "on" : "on, running \(count(jobs.count, "job"))"
            }
            title("SuperCI: \(state)")
            // (Each CI it joined: its runner, where its control plane runs, and whether it answers.)
            let cis = s.joins ?? []
            for ci in cis {
                line("In the \(ci.runner) runner" + (provider(ci.plane).map { ", control plane on \($0)" } ?? "") + (ci.state == "off" && s.state != "off" ? " (can't reach it)" : ""))
            }
            if let code = joining?.code { line("Another CI: approve \(code) on its dashboard"); add("Copy the code", #selector(copyCode)) }
            menu.addItem(.separator())
            if jobs.isEmpty {
                line(s.state == "on" ? "Idle · Waiting for a compatible job" : "No jobs running")
                if let lastFinished { add(lastFinished.menuText(now: Date()), #selector(openHistory)) }
            }
            for j in jobs { job(j, runner: cis.count > 1 ? j.runner : nil) }
            menu.addItem(.separator())
            if let r = s.room { line(room(r)) }
            for (what, m) in [("Linux image", s.image), ("macOS image", s.macos_image), ("x64 Linux image", s.x64_image)] {
                if let m, m.state == "making" { line("Making the \(what)" + (m.said.map { ": \($0)" } ?? "")) }
            }
            for n in s.room?.notes ?? [] where !n.hasPrefix("Paused") { line(inApp(n), warn: true) }
        }
        menu.addItem(.separator())
        if HostProgram.joined && fresh {
            add(HostProgram.paused ? "Resume" : "Pause", #selector(pause))
            add("Add this Mac to another CI…", #selector(openJoin))
        }
        add("Recent Jobs…", #selector(openHistory))
        add("Settings…", #selector(openSettings), key: ",")
        add("Show log", #selector(showLog))
        menu.addItem(.separator())
        line(versions(host: fresh ? s?.version : nil))
        let quit = add("Quit SuperCI", #selector(quit), key: "q")
        if HostProgram.joined { quit.toolTip = "Jobs go on: superci-host serves without the app." }
    }

    /// What superci-host says, with its flags said as the app's Settings.
    func inApp(_ note: String) -> String {
        note.replacingOccurrences(of: "or --macos-jobs=0", with: "or no macOS jobs in Settings")
            .replacingOccurrences(of: "lower --disk-gb", with: "a smaller job disk in Settings")
            .replacingOccurrences(of: "use --image=slim", with: "Slim in Settings")
    }

    /// Where its control plane runs, from its address.
    func provider(_ plane: String?) -> String? {
        guard let h = URL(string: plane ?? "")?.host else { return nil }
        if h.hasSuffix(".on.aws") || h.hasSuffix(".amazonaws.com") { return "AWS" }
        if h.hasSuffix(".workers.dev") { return "Cloudflare" }
        if h.hasSuffix(".modal.run") { return "Modal" }
        return h
    }

    func count(_ n: Int, _ what: String) -> String { "\(n) \(what)\(n == 1 ? "" : "s")" }

    func room(_ r: Room) -> String {
        var parts = ["Room: \(count(r.linuxCount, "default Linux job"))"]
        if r.github_sizing == true {
            parts = ["Linux · \(r.githubCount(publicRepo: true)) public or \(r.githubCount(publicRepo: false)) private"]
        }
        if let m = r.macCount { parts[0] += " or \(m) macOS" }
        if let f = r.free_disk_gb { parts.append("\(f) GB free") }
        return parts.joined(separator: " · ")
    }

    // MARK: Items

    func title(_ s: String) {
        let i = NSMenuItem(title: s, action: nil, keyEquivalent: "")
        i.attributedTitle = NSAttributedString(string: s, attributes: [.font: NSFont.menuFont(ofSize: 0).bold])
        i.isEnabled = false
        menu.addItem(i)
    }

    /// A line that says something (greyed, as a menu says facts); a warning wraps and is orange.
    func line(_ s: String, warn: Bool = false) {
        let i = NSMenuItem(title: s, action: nil, keyEquivalent: "")
        i.isEnabled = false
        if warn {
            let p = NSMutableParagraphStyle()
            p.lineBreakMode = .byWordWrapping
            i.attributedTitle = NSAttributedString(string: wrap(s, 52), attributes: [.foregroundColor: NSColor.systemOrange, .font: NSFont.menuFont(ofSize: 12), .paragraphStyle: p])
        }
        menu.addItem(i)
    }

    /// A job: its repository and job, then its system and how long it has run (and its CI's runner, with several).
    func job(_ j: Job, runner: String? = nil) {
        let left = [j.repo, j.title].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
        let minutes = j.started_ms.map { max(0, (Int(Date().timeIntervalSince1970 * 1000) - $0) / 60_000) }
        let right = (runner.map { "\($0) · " } ?? "") + (j.os == "macos" ? "macOS" : "Linux") + (minutes.map { " · \($0) min" } ?? "")
        let s = NSMutableAttributedString(string: left.isEmpty ? j.name : left, attributes: [.font: NSFont.menuFont(ofSize: 0)])
        s.append(NSAttributedString(string: " · " + right, attributes: [.font: NSFont.menuFont(ofSize: 0), .foregroundColor: NSColor.secondaryLabelColor]))
        let i = NSMenuItem(title: left, action: nil, keyEquivalent: "")
        i.attributedTitle = s
        i.isEnabled = false
        menu.addItem(i)
    }

    @discardableResult
    func add(_ s: String, _ action: Selector, key: String = "") -> NSMenuItem {
        let i = NSMenuItem(title: s, action: action, keyEquivalent: key)
        i.target = self
        menu.addItem(i)
        return i
    }

    func wrap(_ s: String, _ width: Int) -> String {
        var lines: [String] = [], line = ""
        for w in s.split(separator: " ") {
            if line.count + w.count + 1 > width && !line.isEmpty { lines.append(line); line = "" }
            line += (line.isEmpty ? "" : " ") + w
        }
        return (lines + [line]).joined(separator: "\n")
    }

    // MARK: Actions

    @objc func pause() { HostProgram.paused.toggle(); refresh() }
    @objc func start() { let (ok, said) = HostProgram.serve(Settings.saved); if !ok { alert("Not started", said) } }
    @objc func copyCode() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(HostProgram.joining()?.code ?? "", forType: .string)
    }
    @objc func showLog() { NSWorkspace.shared.open(hostFolder.appendingPathComponent("serve.log")) }
    @objc func quit() { NSApp.terminate(nil) }
    @objc func openHistory() { open("history") }
    @objc func openSettings() { open("settings") }
    @objc func openJoin() { open("join") }

    func alert(_ title: String, _ text: String) {
        let a = NSAlert()
        a.messageText = title
        a.informativeText = text
        NSApp.activate()
        a.runModal()
    }

    /// A window of its own: Settings or joining (one each, brought forward when open).
    func open(_ which: String) {
        if let w = windows[which] { w.makeKeyAndOrderFront(nil); NSApp.activate(); return }
        let view: AnyView
        let title: String
        switch which {
        case "join":
            view = AnyView(JoinView(plane: linked ?? "", close: { [weak self] in self?.windows["join"]?.close() }))
            title = HostProgram.joined ? "Add this Mac to another CI" : "Add this Mac to a CI"
        case "history":
            view = AnyView(RecentJobsView())
            title = "Recent Jobs"
        default:
            view = AnyView(SettingsView())
            title = "SuperCI Settings"
        }
        let w = NSWindow(contentViewController: NSHostingController(rootView: view))
        w.title = title
        w.styleMask = [.titled, .closable]
        w.isReleasedWhenClosed = false
        w.center()
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: w, queue: .main) { [weak self] _ in self?.windows[which] = nil }
        windows[which] = w
        w.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }
}

extension NSFont {
    var bold: NSFont { NSFontManager.shared.convert(self, toHaveTrait: .boldFontMask) }
}
