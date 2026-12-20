// SuperCI for Mac: a popover from the menu bar saying where this Mac stands as a runner of a SuperCI CI, with
// Pause, Settings and joining. superci-host does the work (as a LaunchAgent): quitting the app leaves jobs running.
import AppKit
import ServiceManagement
import SwiftUI

@main
enum Main {
    static func main() {
        // (`--write-iconset FOLDER`: the app's icon, for build.sh to make AppIcon.icns from; nothing else.)
        let args = CommandLine.arguments
        if let at = args.firstIndex(of: "--write-iconset"), at + 1 < args.count {
            do { try Mark.writeIconSet(to: URL(fileURLWithPath: args[at + 1])); exit(0) } catch { FileHandle.standardError.write(Data("\(error)\n".utf8)); exit(1) }
        }
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.accessory)
        app.run()
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    /// Pictures of its pages written to this folder, then it quits (`SUPERCI_APP_SNAP`, for looking at the design).
    let snap = ProcessInfo.processInfo.environment["SUPERCI_APP_SNAP"].flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0) }
    lazy var item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    let popover = NSPopover()
    let model = MenuModel()
    let window = WindowModel()
    var act: MenuActions!
    var windows: [String: NSWindow] = [:]
    /// A control plane a superci://join link named, for the join window.
    var linked: String?

    // (Before launching ends: a superci:// link that launches the app arrives then.)
    func applicationWillFinishLaunching(_ note: Notification) {
        NSAppleEventManager.shared().setEventHandler(self, andSelector: #selector(url(_:with:)), forEventClass: AEEventClass(kInternetEventClass), andEventID: AEEventID(kAEGetURL))
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        let close = { [weak self] (f: @escaping () -> Void) in { self?.popover.performClose(nil); f() } }
        act = MenuActions(pause: { [weak self] in self?.pause() }, start: { [weak self] in self?.start() }, copyCode: { [weak self] in self?.copyCode() },
                          showLog: close { [weak self] in self?.showLog() }, quit: { NSApp.terminate(nil) },
                          history: close { [weak self] in self?.open(.recent) }, settings: close { [weak self] in self?.open(.general) }, join: close { [weak self] in self?.pair() },
                          thisMac: close { [weak self] in self?.open(.thisMac) })
        if let snap { pictures(to: snap); return }
        popover.contentViewController = NSHostingController(rootView: MenuPopover(model: model, act: act))
        popover.behavior = .transient
        item.button?.target = self
        item.button?.action = #selector(toggle)
        item.button?.imagePosition = .imageLeading
        let timer = Timer(timeInterval: 2, repeats: true) { [weak self] _ in self?.refresh() }
        RunLoop.main.add(timer, forMode: .common)
        refresh()
        // (A preview: the popover opened at once, to be seen.)
        if ProcessInfo.processInfo.environment["SUPERCI_APP_OPEN"] == "menu" { DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { self.toggle() } }
        if let w = ProcessInfo.processInfo.environment["SUPERCI_APP_OPEN"], w != "menu" {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { if w == "join" { self.pair() } else { self.open(Page.allCases.first { $0.rawValue == w } ?? .thisMac) } }
        }
        // (Its menu: Settings… with ⌘, opens General, as the design's.)
        let menu = NSMenu(), app = NSMenuItem()
        menu.addItem(app)
        let sub = NSMenu()
        sub.addItem(withTitle: "Settings…", action: #selector(settings), keyEquivalent: ",")
        sub.addItem(.separator())
        sub.addItem(withTitle: "Quit SuperCI", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        app.submenu = sub
        NSApp.mainMenu = menu
    }
    @objc func settings() { open(.general) }

    /// superci://join?plane=https://… (the dashboard's "Add a computer"): the join window, its control plane given.
    @objc func url(_ event: NSAppleEventDescriptor, with reply: NSAppleEventDescriptor) {
        guard let s = event.paramDescriptor(forKeyword: keyDirectObject)?.stringValue, let u = URLComponents(string: s), u.host == "join" else { return }
        linked = u.queryItems?.first { $0.name == "plane" }?.value
        pair()
    }

    /// The popover, opened under the icon (reading the last finished job as it opens) or closed.
    @objc func toggle() {
        guard let button = item.button else { return }
        if popover.isShown { popover.performClose(nil); return }
        refresh()
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        popover.contentViewController?.view.window?.makeKey()
        let folder = hostFolder.appendingPathComponent("logs")
        // Reading up to 20 VM logs must never delay opening it.
        Task { @MainActor in
            model.lastFinished = await Task.detached { RecentJob.lastFinished(RecentJob.read(from: folder)) }.value
        }
    }

    func refresh() {
        model.refresh()
        let s = model.status, fresh = model.fresh
        let look: Mark.Look
        switch (model.joined, s?.state, fresh) {
        case (false, _, _) where model.joining != nil: look = .joining
        case (false, _, _): look = .out
        case (true, "paused", true): look = .paused
        case (true, "on", true) where !(s?.room?.notes ?? []).isEmpty: look = .attention
        case (true, "on", true): look = (s?.running ?? []).isEmpty ? .idle : .running
        default: look = .attention
        }
        if look != shown { item.button?.image = Mark.image(look); shown = look }
        // The jobs running on this Mac beside the mark, across its CIs (none when idle, out or not fresh).
        let n = model.joined && fresh ? (s?.running ?? []).count : 0
        let said = n > 0 ? "\(n)" : ""
        if item.button?.title != said {
            item.button?.attributedTitle = NSAttributedString(string: said, attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .semibold), .baselineOffset: -0.5])
            item.button?.setAccessibilityLabel(n > 0 ? "SuperCI, \(n) job\(n == 1 ? "" : "s") running" : "SuperCI")
        }
    }
    /// The icon's look now (drawn again only when it changes).
    var shown: Mark.Look?

    // MARK: Actions

    @objc func pause() { HostProgram.paused.toggle(); refresh() }
    @objc func start() { let (ok, said) = HostProgram.serve(Settings.saved); if !ok { alert("Not started", said) } }
    @objc func copyCode() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(HostProgram.joining()?.code ?? "", forType: .string)
    }
    @objc func showLog() { NSWorkspace.shared.open(hostFolder.appendingPathComponent("serve.log")) }

    func alert(_ title: String, _ text: String) {
        let a = NSAlert()
        a.messageText = title
        a.informativeText = text
        NSApp.activate()
        a.runModal()
    }

    /// The window, at a page (brought forward when open).
    func open(_ page: Page) {
        window.page = page
        if let w = windows["main"] { w.makeKeyAndOrderFront(nil); NSApp.activate(); return }
        let w = NSWindow(contentViewController: NSHostingController(rootView: MainView(model: model, w: window, act: act)))
        w.title = "SuperCI"
        w.styleMask = [.titled, .closable, .miniaturizable, .fullSizeContentView]
        w.titlebarAppearsTransparent = true
        w.titleVisibility = .hidden
        w.isMovableByWindowBackground = true
        w.isReleasedWhenClosed = false
        w.center()
        show(w, as: "main")
    }

    /// Pairing, in a panel of its own (joining another workspace leaves the ones it is in serving).
    func pair() {
        if let w = windows["join"] { w.makeKeyAndOrderFront(nil); NSApp.activate(); return }
        let w = NSWindow(contentViewController: NSHostingController(rootView: PairView(plane: linked ?? "", close: { [weak self] in self?.windows["join"]?.close() })))
        w.title = HostProgram.joined ? "Add a Workspace" : "Pair this Mac"
        w.styleMask = [.titled, .closable, .fullSizeContentView]
        w.titlebarAppearsTransparent = true
        w.titleVisibility = .hidden
        w.isMovableByWindowBackground = true
        w.isReleasedWhenClosed = false
        w.center()
        show(w, as: "join")
    }

    func show(_ w: NSWindow, as which: String) {
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: w, queue: .main) { [weak self] _ in self?.windows[which] = nil }
        windows[which] = w
        w.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    /// Each page, the popover and pairing as pictures (in the appearance SUPERCI_APP_LOOK names, light or dark), then
    /// quits: what they look like from this Mac's own host, without the menu bar.
    func pictures(to folder: URL) {
        if let look = ProcessInfo.processInfo.environment["SUPERCI_APP_LOOK"] { NSApp.appearance = NSAppearance(named: look == "dark" ? .darkAqua : .aqua) }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        refresh()
        window.reload()
        func picture(_ v: NSView, _ name: String) {
            v.layoutSubtreeIfNeeded()
            guard let rep = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { return }
            v.cacheDisplay(in: v.bounds, to: rep)
            try? rep.representation(using: .png, properties: [:])?.write(to: folder.appendingPathComponent(name + ".png"))
        }
        func host<V: View>(_ view: V, _ size: NSSize) -> NSWindow {
            let w = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.borderless], backing: .buffered, defer: false)
            w.contentView = NSHostingView(rootView: view)
            w.setFrameOrigin(NSPoint(x: -4000, y: 0))
            w.orderFront(nil)
            return w
        }
        let main = host(MainView(model: model, w: window, act: act), NSSize(width: 734, height: 538))
        let menu = host(MenuPopover(model: model, act: act).background(Color.page), NSSize(width: 334, height: 560))
        let join = host(PairView(plane: linked ?? "https://2al4f2hwekqga77ypv6keqrvui0ahhjw.lambda-url.us-east-1.on.aws", close: {}), NSSize(width: 380, height: 420))
        var pages = Page.allCases
        func next() {
            guard !pages.isEmpty else {
                if let v = menu.contentView { v.setFrameSize(v.fittingSize); picture(v, "menu") }
                if let v = join.contentView { v.setFrameSize(v.fittingSize); picture(v, "pair") }
                NSApp.terminate(nil)
                return
            }
            let p = pages.removeFirst()
            window.page = p
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.9) {
                if let v = main.contentView { picture(v, p.rawValue.replacingOccurrences(of: " ", with: "-").replacingOccurrences(of: "&", with: "and")) }
                next()
            }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { next() }
    }
}

extension NSFont {
    var bold: NSFont { NSFontManager.shared.convert(self, toHaveTrait: .boldFontMask) }
}
