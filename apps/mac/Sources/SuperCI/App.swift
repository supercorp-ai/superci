// SuperCI for Mac: a popover from the menu bar saying where this Mac stands as a runner of a SuperCI CI, with
// Pause, Settings and joining. superci-host does the work (as a LaunchAgent the app makes): it runs while the app does,
// and quitting stops it once the jobs running here finish (Lifecycle). One made from the command line goes on.
import AppKit
import ServiceManagement
import SwiftUI
import UserNotifications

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

final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate, NSPopoverDelegate {
    /// Pictures of its pages written to this folder, then it quits (`SUPERCI_APP_SNAP`, for looking at the design).
    let snap = ProcessInfo.processInfo.environment["SUPERCI_APP_SNAP"].flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0) }
    lazy var item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    let popover = NSPopover()
    /// What the menu hangs from while its icon has no place on a screen (see `MenuPlace`).
    lazy var peg = MenuPlace.window()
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
        registerInter()
        let close = { [weak self] (f: @escaping () -> Void) in { self?.popover.performClose(nil); f() } }
        act = MenuActions(pause: { [weak self] in self?.pause() }, start: { [weak self] in self?.start() }, copyCode: { [weak self] in self?.copyCode() },
                          showLog: close { [weak self] in self?.showLog() }, quit: { NSApp.terminate(nil) },
                          history: close { [weak self] in self?.open(.recent) }, settings: close { [weak self] in self?.open(.general) }, join: close { [weak self] in self?.pair() }, images: close { [weak self] in self?.open(.images) }, resources: close { [weak self] in self?.open(.resources) },
                          thisMac: close { [weak self] in self?.open(.thisMac) }, memory: close { [weak self] in self?.open(.thisMac); self?.window.showMemory() }, keepRunning: { [weak self] in self?.keepRunning() },
                          getXcode: { [weak self] v in self?.getXcode(v) })
        if let snap { pictures(to: snap); return }
        popover.contentViewController = NSHostingController(rootView: MenuPopover(model: model, act: act).font(.inter(13)))
        popover.behavior = .transient
        popover.delegate = self
        if Bundle.main.bundleIdentifier != nil { UNUserNotificationCenter.current().delegate = self }
        item.button?.target = self
        item.button?.action = #selector(toggle)
        item.button?.imagePosition = .imageLeading
        let timer = Timer(timeInterval: 2, repeats: true) { [weak self] _ in self?.refresh(); self?.quitWhenFinished() }
        RunLoop.main.add(timer, forMode: .common)
        // (Before the host is asked anything, which can take a few seconds: a person sees at once that it opened.)
        refresh()
        if opensWindow() { open(.thisMac) }
        opened()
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
        // (Seen while a window is open, when it is an app as any other: its text's keys, and its window's.)
        func more(_ title: String, _ items: [(String, Selector, String)]) -> NSMenu {
            let top = NSMenuItem(), m = NSMenu(title: title)
            items.forEach { m.addItem(withTitle: $0.0, action: $0.1, keyEquivalent: $0.2) }
            top.submenu = m
            menu.addItem(top)
            return m
        }
        _ = more("Edit", [("Cut", #selector(NSText.cut(_:)), "x"), ("Copy", #selector(NSText.copy(_:)), "c"), ("Paste", #selector(NSText.paste(_:)), "v"), ("Select All", #selector(NSText.selectAll(_:)), "a")])
        NSApp.windowsMenu = more("Window", [("Close", #selector(NSWindow.performClose(_:)), "w"), ("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m")])
        NSApp.mainMenu = menu
    }
    /// Whether a person opened it, who is to see that: not macOS at sign-in, nor a link with a window of its own.
    func opensWindow() -> Bool {
        guard windows.isEmpty, ProcessInfo.processInfo.environment["SUPERCI_APP_OPEN"] == nil else { return false }
        let first = NSAppleEventManager.shared().currentAppleEvent
        let signIn = first?.eventID == AEEventID(kAEOpenApplication) && first?.paramDescriptor(forKeyword: AEKeyword(keyAEPropData))?.enumCodeValue == OSType(keyAELaunchedAsLogInItem)
        // (The desktop's own Dock starts as the person signs in.)
        let session = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.dock").first?.launchDate.map { Date().timeIntervalSince($0) }
        return Lifecycle.opensWindow(signIn: signIn, atLogin: SMAppService.mainApp.status == .enabled, session: session)
    }
    /// Opened again (from the Finder, Spotlight, its Dock icon): the window it has comes forward, or its first one opens.
    /// Its icon may be where nobody sees it, so this always shows something.
    func applicationShouldHandleReopen(_ app: NSApplication, hasVisibleWindows: Bool) -> Bool {
        if let w = windows["main"] ?? windows["join"] ?? windows.values.first { forward(w) } else { open(.thisMac) }
        return false
    }
    /// A window in front: out of the Dock, and on a screen that is there.
    func forward(_ w: NSWindow) {
        if w.isMiniaturized { w.deminiaturize(nil) }
        if !NSScreen.screens.contains(where: { $0.visibleFrame.intersects(w.frame) }) { w.center() }
        comesForward(w)
    }
    /// Above every other app's windows, and what is typed goes to it: a person just asked for it. macOS may leave an app
    /// behind the one in front all the same: asked as it becomes an app with a Dock icon, or from its menu while it is not
    /// in front itself, it only notes that it would like to be. So the window is put above the others whoever is in front,
    /// and macOS is asked again until SuperCI is in front, for a second at most (after that, the person may have moved on).
    func comesForward(_ w: NSWindow, _ left: Int = 10) {
        if left == 10 { w.orderFrontRegardless() }
        NSApp.activate(ignoringOtherApps: true)
        w.makeKeyAndOrderFront(nil)
        guard left > 0 else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            probe("front \(left) active \(NSApp.isActive) key \(w.isKeyWindow) frontmost \(NSWorkspace.shared.frontmostApplication?.localizedName ?? "none")") // PROBE
            if w.isVisible, !NSApp.isActive || !w.isKeyWindow { self?.comesForward(w, left - 1) }
        }
    }
    @objc func settings() { open(.general) }

    /// superci://join?plane=https://… (the dashboard's "Add a computer"): the join window, its control plane given.
    /// superci://xcode?version=26.3 (that Xcode's page on superci.dev): the window that helps to get it.
    /// superci://x64 (the dashboard's, where jobs ask for x64 and this Mac runs none): where x64 jobs are turned on.
    /// superci://resources (the same, where jobs ask for more than one gets here): where that is set.
    @objc func url(_ event: NSAppleEventDescriptor, with reply: NSAppleEventDescriptor) {
        guard let s = event.paramDescriptor(forKeyword: keyDirectObject)?.stringValue, let u = URLComponents(string: s) else { return }
        if u.host == "xcode", let v = u.queryItems?.first(where: { $0.name == "version" })?.value, XcodeList.valid(v) { getXcode(v); return }
        if u.host == "x64" { open(.images); return }
        if u.host == "resources" { open(.resources); return }
        guard u.host == "join" else { return }
        linked = u.queryItems?.first { $0.name == "plane" }?.value
        // (A pairing window already open takes the link's control plane too: made before, it had none or another.)
        if windows["join"] != nil { NotificationCenter.default.post(name: .pairLink, object: linked) }
        pair()
    }

    /// The popover, opened under the icon, or where it can be used while the icon has no place on a screen (reading the
    /// last finished job as it opens), or closed.
    @objc func toggle() {
        if popover.isShown { popover.performClose(nil); return }
        refresh()
        let screens = MenuPlace.screens()
        if let b = item.button?.window { // PROBE
            probe("frame \(b.frame) visible \(b.isVisible) occluded \(!b.occlusionState.contains(.visible)) item \(item.isVisible) screen \(b.screen?.frame.debugDescription ?? "none") seen \(MenuPlace.seen(b.frame, screens)) pointer \(NSEvent.mouseLocation) active \(NSApp.isActive) level \(b.level.rawValue) alpha \(b.alphaValue)")
            let e = NSApp.currentEvent
            probe("  event \(e.map { "\($0.type.rawValue) in \($0.windowNumber) age \(ProcessInfo.processInfo.systemUptime - $0.timestamp)" } ?? "none") its \(b.windowNumber) onActiveSpace \(b.isOnActiveSpace)")
            let top = NSScreen.screens.first?.frame.maxY ?? 0, r = CGRect(x: b.frame.minX, y: top - b.frame.maxY, width: b.frame.width, height: b.frame.height)
            for x in CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? [] {
                let bounds = (x[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) } ?? .zero, layer = x[kCGWindowLayer as String] as? Int ?? 0
                if x[kCGWindowNumber as String] as? Int == b.windowNumber || (layer > 20 && layer < 1000 && bounds.intersects(r)) { probe("  window \(x[kCGWindowNumber as String] ?? 0) of \(x[kCGWindowOwnerName as String] ?? "?") layer \(layer) on \(x[kCGWindowIsOnscreen as String] ?? "no") alpha \(x[kCGWindowAlpha as String] ?? "?") memory \(x[kCGWindowMemoryUsage as String] ?? "?") \(bounds)") }
            }
        }
        if let button = item.button, MenuPlace.seen(button.window?.frame, screens) {
            popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        } else if let at = MenuPlace.peg(NSEvent.mouseLocation, screens), let from = peg.contentView {
            peg.setFrame(at, display: false)
            peg.orderFrontRegardless()
            popover.show(relativeTo: from.bounds, of: from, preferredEdge: .minY)
        } else { open(.thisMac); return }
        // (A click on the wallpaper has macOS move every window past the edges of the screen: macOS 26 and 27 this one too,
        // where it is still there as that begins, and from then on it opened there, where nobody sees it. It stands still.)
        popover.contentViewController?.view.window?.collectionBehavior.insert(.stationary)
        popover.contentViewController?.view.window?.makeKey()
        if let w = popover.contentViewController?.view.window { staysHung(w) }
        let folder = hostFolder.appendingPathComponent("logs")
        // Reading up to 20 VM logs must never delay opening it.
        Task { @MainActor in
            model.lastFinished = await Task.detached { RecentJob.lastFinished(RecentJob.read(from: folder)) }.value
        }
    }

    func popoverDidClose(_ note: Notification) {
        if peg.isVisible { peg.orderOut(nil) }
        if let hung { NotificationCenter.default.removeObserver(hung); self.hung = nil }
    }

    /// What is in the menu gets shorter and longer while it is open, and at once as it opens (what was read since it was
    /// last drawn). macOS 26 then keeps its lower edge where it was, and the menu hung in the air, far below the menu bar.
    func staysHung(_ w: NSWindow) {
        let top = w.frame.maxY
        probe("menu opens at \(w.frame)") // PROBE
        hung = NotificationCenter.default.addObserver(forName: NSWindow.didResizeNotification, object: w, queue: nil) { [weak w] _ in
            guard let w else { return }
            probe("menu is \(w.frame)") // PROBE
            if w.frame.maxY != top { w.setFrameOrigin(NSPoint(x: w.frame.minX, y: top - w.frame.height)) }
        }
    }
    var hung: NSObjectProtocol?

    func refresh() {
        model.refresh()
        let s = model.status, fresh = model.fresh
        if fresh, snap == nil, let x = s?.xcodes { XcodeNews.tell(x.missing) }
        let look: Mark.Look
        switch (model.joined, s?.state, fresh) {
        case (false, _, _) where model.joining != nil: look = .joining
        case (false, _, _): look = .out
        case (true, "paused", true): look = .paused
        case (true, "on", true) where !(s?.room?.notes ?? []).isEmpty: look = .attention
        // (With jobs running, what some others lack here is no alarm.)
        case (true, "on", true) where (s?.running ?? []).isEmpty && s?.lacks.contains(where: \.bad) == true: look = .attention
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

    // MARK: The host follows the app

    /// Defaults: the service found unmarked was taken as the app's once (`adopted`); the app paused it only to quit
    /// (`pausedToQuit`: not paused by the person, so not paused when it opens again).
    let defaults = UserDefaults.standard

    /// As the app opens: a pause made only to quit taken back, then its service started, or taken as the app's.
    func opened() {
        guard snap == nil else { return }
        if defaults.bool(forKey: "pausedToQuit") { HostProgram.paused = false; defaults.removeObject(forKey: "pausedToQuit") }
        let service = HostProgram.joined ? HostProgram.service() : nil
        switch Lifecycle.launch(joined: HostProgram.joined, service: service, adopted: defaults.bool(forKey: "adopted"),
                                oneMacosJob: Settings.keptOneMacosJob(defaults, joined: HostProgram.joined)) {
        case .start, .adopt:
            let settings = Settings.saved, (ok, said) = HostProgram.serve(settings)
            if ok { settings.save() } else { alert("Not started", said) }
        case .nothing: break
        }
        defaults.set(true, forKey: "adopted")
    }

    /// Waiting to quit until the jobs running here finish (none: not waiting).
    var waitingToQuit = false

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if waitingToQuit { return .terminateNow }
        let running = model.fresh ? (model.status?.running ?? []).count : 0
        switch Lifecycle.quit(service: HostProgram.joined && !AppVersion.restarting ? HostProgram.service() : nil, running: running, restarting: AppVersion.restarting) {
        case .now(let stop):
            if stop { HostProgram.stop() }
            return .terminateNow
        case .ask(let n):
            let q = Lifecycle.question(running: n)
            let a = NSAlert()
            a.messageText = q.title
            a.informativeText = q.detail
            q.buttons.forEach { a.addButton(withTitle: $0) }
            switch asks(a) {
            case .alertFirstButtonReturn:
                // (No new jobs; quit once the running ones end, checked as the menu is read again.)
                if !HostProgram.paused { HostProgram.paused = true; defaults.set(true, forKey: "pausedToQuit") }
                waitingToQuit = true
                model.quitting = true
                refresh()
                return .terminateLater
            case .alertSecondButtonReturn:
                HostProgram.stop(endJobs: true)
                return .terminateNow
            default:
                return .terminateCancel
            }
        }
    }

    /// While waiting to quit: once no job runs here, the service stopped and the app gone.
    func quitWhenFinished() {
        guard waitingToQuit else { return }
        let running = model.fresh ? (model.status?.running ?? []).count : 0
        guard running == 0 else { return }
        HostProgram.stop()
        if defaults.bool(forKey: "pausedToQuit") { HostProgram.paused = false; defaults.removeObject(forKey: "pausedToQuit") }
        NSApp.reply(toApplicationShouldTerminate: true)
    }

    /// Waiting to quit no more: it keeps running, taking jobs again unless the person paused it.
    @objc func keepRunning() {
        guard waitingToQuit else { return }
        waitingToQuit = false
        model.quitting = false
        if defaults.bool(forKey: "pausedToQuit") { HostProgram.paused = false; defaults.removeObject(forKey: "pausedToQuit") }
        NSApp.reply(toApplicationShouldTerminate: false)
        refresh()
    }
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
        _ = asks(a)
    }
    /// A question, in front of every other app, and what was answered.
    func asks(_ a: NSAlert) -> NSApplication.ModalResponse {
        DispatchQueue.main.async { self.comesForward(a.window) }
        return a.runModal()
    }

    /// The window, at a page (brought forward when open).
    func open(_ page: Page) {
        window.page = page
        if let w = windows["main"] { window.reload(); forward(w); return }
        let w = NSWindow(contentViewController: NSHostingController(rootView: MainView(model: model, w: window, act: act).font(.inter(13))))
        w.title = "SuperCI"
        w.styleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]
        // (As tall as its longest page of settings, where the screen has it.)
        w.setContentSize(NSSize(width: 734, height: 620))
        w.contentMinSize = NSSize(width: 734, height: 538)
        w.titlebarAppearsTransparent = true
        w.titleVisibility = .hidden
        w.isMovableByWindowBackground = true
        w.isReleasedWhenClosed = false
        w.center()
        show(w, as: "main")
    }

    /// Pairing, in a panel of its own (joining another workspace leaves the ones it is in serving).
    func pair() {
        if let w = windows["join"] { forward(w); return }
        let w = NSWindow(contentViewController: NSHostingController(rootView: PairView(plane: linked ?? "", settle: { [weak self] l in if let act = self?.act { l.settle(act) } }, close: { [weak self] in self?.windows["join"]?.close() }).font(.inter(13))))
        w.title = HostProgram.joined ? "Add a Workspace" : "Pair this Mac"
        w.styleMask = [.titled, .closable, .fullSizeContentView]
        w.titlebarAppearsTransparent = true
        w.titleVisibility = .hidden
        w.isMovableByWindowBackground = true
        w.isReleasedWhenClosed = false
        w.center()
        show(w, as: "join")
    }

    /// Getting an Xcode this Mac lacks, in a window of its own (one per version).
    func getXcode(_ version: String) {
        if let w = windows["xcode-\(version)"] { forward(w); return }
        let w = NSWindow(contentViewController: NSHostingController(rootView: XcodeGuide(g: GuideModel(version), model: model, close: { [weak self] in self?.windows["xcode-\(version)"]?.close() }).font(.inter(13))))
        w.title = "Get Xcode \(version)"
        w.styleMask = [.titled, .closable, .fullSizeContentView]
        w.titlebarAppearsTransparent = true
        w.titleVisibility = .hidden
        w.isMovableByWindowBackground = true
        w.isReleasedWhenClosed = false
        w.center()
        show(w, as: "xcode-\(version)")
    }

    /// A notification clicked: the window for its Xcode.
    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive r: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
        if let v = r.notification.request.content.userInfo["xcode"] as? String, XcodeList.valid(v) { getXcode(v) }
        done()
    }

    func show(_ w: NSWindow, as which: String) {
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: w, queue: .main) { [weak self] _ in
            self?.windows[which] = nil
            if self?.windows.isEmpty == true { NSApp.setActivationPolicy(.accessory) }
        }
        windows[which] = w
        // (In the Dock and the app switcher while a window is open, as other apps are; in the menu bar alone after.)
        NSApp.setActivationPolicy(.regular)
        comesForward(w)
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
            w.contentView = NSHostingView(rootView: view.font(.inter(13)))
            w.setFrameOrigin(NSPoint(x: -4000, y: 0))
            w.orderFront(nil)
            return w
        }
        let main = host(MainView(model: model, w: window, act: act), NSSize(width: 734, height: 620))
        let menu = host(MenuPopover(model: model, act: act).background(Color.page), NSSize(width: 334, height: 560))
        let guide = host(XcodeGuide(g: GuideModel((model.status?.xcodes?.missing.first?.version) ?? "26.3"), model: model, close: {}), NSSize(width: 440, height: 420))
        let join = host(PairView(plane: linked ?? "https://2al4f2hwekqga77ypv6keqrvui0ahhjw.lambda-url.us-east-1.on.aws", close: {}), NSSize(width: 380, height: 420))
        let at = model.status?.joins?.first?.plane ?? ""
        let paired = host(PairView(plane: at, just: JustIn(model.status, plane: at), close: {}), NSSize(width: 380, height: 420))
        let cost = host(GitHubCost(jobs: RecentJob.read(from: hostFolder.appendingPathComponent("logs"))).background(Color.page), NSSize(width: 300, height: 300))
        var pages = Page.allCases
        // (Then a job's log: one running, when its host keeps its steps, and the latest that failed, else the latest.)
        var logs = (model.status?.running ?? []).compactMap(LogOf.running).prefix(1).map { ("Log-running", $0) }
        let ran = RecentJob.read(from: hostFolder.appendingPathComponent("logs"))
        if let j = ran.first(where: { $0.result == .failed }) ?? ran.first { logs.append(("Log", .ended(j))) }
        var memory = true
        func next() {
            guard !pages.isEmpty else {
                if memory {
                    memory = false
                    window.showMemory()
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { if let v = main.contentView { picture(v, "Memory") }; next() }
                    return
                }
                if !logs.isEmpty {
                    let (name, of) = logs.removeFirst()
                    window.show(of)
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1.4) { if let v = main.contentView { picture(v, name) }; next() }
                    return
                }
                if let v = menu.contentView { v.setFrameSize(v.fittingSize); picture(v, "menu") }
                if let v = join.contentView { v.setFrameSize(v.fittingSize); picture(v, "pair") }
                if let v = paired.contentView { v.setFrameSize(v.fittingSize); picture(v, "paired") }
                if let v = cost.contentView { v.setFrameSize(v.fittingSize); picture(v, "github-cost") }
                if let v = guide.contentView { v.setFrameSize(v.fittingSize); picture(v, "xcode") }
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

func probe(_ s: String) { // PROBE
    let at = URL(fileURLWithPath: ProcessInfo.processInfo.environment["SUPERCI_HOME"] ?? "/tmp").appendingPathComponent("menu.txt")
    try? ((try? String(contentsOf: at, encoding: .utf8)) ?? "").appending(s + "\n").write(to: at, atomically: true, encoding: .utf8)
}
