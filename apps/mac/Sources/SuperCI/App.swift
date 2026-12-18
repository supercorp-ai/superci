// SuperCI for Mac: a popover from the menu bar saying where this Mac stands as a runner of a SuperCI CI, with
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

final class AppDelegate: NSObject, NSApplicationDelegate {
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    let popover = NSPopover()
    let model = MenuModel()
    var windows: [String: NSWindow] = [:]
    /// A control plane a superci://join link named, for the join window.
    var linked: String?

    // (Before launching ends: a superci:// link that launches the app arrives then.)
    func applicationWillFinishLaunching(_ note: Notification) {
        NSAppleEventManager.shared().setEventHandler(self, andSelector: #selector(url(_:with:)), forEventClass: AEEventClass(kInternetEventClass), andEventID: AEEventID(kAEGetURL))
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        let close = { [weak self] (f: @escaping () -> Void) in { self?.popover.performClose(nil); f() } }
        let act = MenuActions(pause: { [weak self] in self?.pause() }, start: { [weak self] in self?.start() }, copyCode: { [weak self] in self?.copyCode() },
                              showLog: close { [weak self] in self?.showLog() }, quit: { NSApp.terminate(nil) },
                              history: close { [weak self] in self?.open("history") }, settings: close { [weak self] in self?.open("settings") }, join: close { [weak self] in self?.open("join") })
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
        if let w = ProcessInfo.processInfo.environment["SUPERCI_APP_OPEN"], w != "menu" { DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { self.open(w) } }
    }

    /// superci://join?plane=https://… (the dashboard's "Add a computer"): the join window, its control plane given.
    @objc func url(_ event: NSAppleEventDescriptor, with reply: NSAppleEventDescriptor) {
        guard let s = event.paramDescriptor(forKeyword: keyDirectObject)?.stringValue, let u = URLComponents(string: s), u.host == "join" else { return }
        linked = u.queryItems?.first { $0.name == "plane" }?.value
        open("join")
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
