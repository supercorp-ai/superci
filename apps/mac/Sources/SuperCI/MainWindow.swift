// SuperCI's window, as the 2026-12-17 design's: one window with its pages on the left (This Mac and Recent jobs;
// Settings: Resources, Images & cache, Workspaces, General), how this Mac stands and Pause beneath them, and the page
// on an inset panel. It reads what superci-host writes, as the popover does (the same `MenuModel`).
import AppKit
import ServiceManagement
import SwiftUI

enum Page: String, CaseIterable {
    case thisMac = "This Mac", recent = "Recent jobs", resources = "Resources", images = "Images & cache", workspaces = "Workspaces", general = "General"
    var symbol: String {
        switch self {
        case .thisMac: return "laptopcomputer"
        case .recent: return "play.circle"
        case .resources: return "cpu"
        case .images: return "cube"
        case .workspaces: return "cylinder.split.1x2"
        case .general: return "gearshape"
        }
    }
}

/// What the window keeps while it is open: its page, the settings being edited (kept across pages until saved), what
/// it last said, the recent jobs read from the host's logs.
final class WindowModel: ObservableObject {
    /// (A page picked from the sidebar is its own, not a log left open on it.)
    @Published var page: Page = .thisMac { didSet { log = nil; memory = false } }
    /// What uses this Mac's memory, in This Mac's place.
    @Published var memory = false
    func showMemory() { page = .thisMac; memory = true }
    /// The job whose log Recent jobs shows, in its list's place.
    @Published var log: LogOf?
    func show(_ of: LogOf) { page = .recent; log = of }
    @Published var draft = Settings.saved
    @Published var said = ""
    @Published var jobs: [RecentJob] = []
    @Published var advanced = false
    @Published var leaving = false
    /// The kind of jobs whose image may be deleted, once it is asked for; and those just deleted (the host measures what
    /// it takes once a minute).
    @Published var deleting: Kind?
    @Published var deleted: Set<Kind> = []
    enum Kind: String { case macos, x64 }

    /// What the image of a kind of jobs still takes, in bytes, once they are off: none while they are on (or being turned
    /// on), and where it is not worth a word.
    func left(_ k: Kind, _ s: Status?) -> Int? { deleted.contains(k) ? nil : WindowModel.left(k, s, saved: Settings.saved, draft: draft) }
    static func left(_ k: Kind, _ s: Status?, saved: Settings, draft: Settings) -> Int? {
        let on = k == .macos ? saved.macosOn || draft.macosOn : saved.x64Jobs || draft.x64Jobs
        guard let s, let t = s.takes, !on, (k == .macos ? s.macos_image : s.x64_image) == nil else { return nil }
        let bytes = k == .macos ? t.macos : t.x64
        return bytes >= 1 << 30 ? bytes : nil
    }

    /// The image of a kind of jobs that is off, deleted: what the host says of it.
    func delete(_ k: Kind) {
        Task { @MainActor in
            let (ok, out) = await Task.detached { HostProgram.run(["images", "delete", "--of=\(k.rawValue)", "--folder=\(hostFolder.path)"]) }.value
            if ok { deleted.insert(k) }
            said = out
        }
    }
    @Published var atLogin = SMAppService.mainApp.status == .enabled
    @Published var autoUpdate = !FileManager.default.fileExists(atPath: AppVersion.optOut.path)
    @Published var updateAsked = FileManager.default.fileExists(atPath: AppVersion.once.path)

    /// The recent jobs, read again away from the main thread.
    func reload() {
        let folder = hostFolder.appendingPathComponent("logs")
        // (The host takes `app-update-once` away once it has tried.)
        updateAsked = FileManager.default.fileExists(atPath: AppVersion.once.path)
        Task { @MainActor in jobs = await Task.detached(priority: .utility) { RecentJob.read(from: folder) }.value }
    }

    /// Saved; when it serves already, serving again with them (jobs running go on).
    func save() {
        guard draft.valid else { return }
        if HostProgram.joined {
            let (ok, out) = HostProgram.serve(draft)
            guard ok else { said = out; return }
        }
        draft.save()
        if draft.macosOn { deleted.remove(.macos) }
        if draft.x64Jobs { deleted.remove(.x64) }
        said = "Saved. New jobs get the new limits."
    }
    var unsaved: Bool { draft != Settings.saved }
}

/// The app's versions: running, on disk (the host may have put a newer one there), and the files that say whether the
/// host updates it (`no-app-updates`) and that ask it to once anyway (`app-update-once`).
enum AppVersion {
    static var running: String? { Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String }
    static var onDisk: String? { NSDictionary(contentsOf: Bundle.main.bundleURL.appendingPathComponent("Contents/Info.plist"))?["CFBundleShortVersionString"] as? String }
    static let optOut = superciHome.appendingPathComponent("no-app-updates")
    static let once = superciHome.appendingPathComponent("app-update-once")

    /// Where the app stands against the host: a newer one installed (restart), one the host runs (available), or none.
    enum State: Equatable { case current, restart(String), available(String) }
    static func state(host: String?) -> State { state(host: host, running: running, onDisk: onDisk) }
    /// (A build with no version, run from its folder, is current; so is one older on disk than running.)
    static func state(host: String?, running: String?, onDisk: String?) -> State {
        guard let run = running else { return .current }
        if let disk = onDisk, disk.compare(run, options: .numeric) == .orderedDescending { return .restart(disk) }
        if let host, host.compare(run, options: .numeric) == .orderedDescending { return .available(host) }
        return .current
    }

    /// Opens the app again from its bundle once this one has quit (the host and its jobs go on: see `Lifecycle.quit`).
    static func relaunch() {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        // (Opened while this one still runs, it would only come to the front, and be gone with it.)
        p.arguments = ["-c", "while /bin/kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec /usr/bin/open \"$0\"", Bundle.main.bundlePath, "\(ProcessInfo.processInfo.processIdentifier)"]
        guard (try? p.run()) != nil else { return }
        restarting = true
        NSApp.terminate(nil)
    }
    private(set) static var restarting = false
}

struct MainView: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    let act: MenuActions
    @Namespace private var picked
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        HStack(spacing: 0) {
            sidebar.frame(width: 178)
            ZStack {
                RoundedRectangle(cornerRadius: 11, style: .continuous).fill(Color.page)
                RoundedRectangle(cornerRadius: 11, style: .continuous).strokeBorder(Color.line, lineWidth: 1)
                page.clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
            }
            .padding(.vertical, 8).padding(.trailing, 8)
        }
        .background(Color.sidebar)
        .frame(minWidth: 734, maxWidth: .infinity, minHeight: 538, maxHeight: .infinity)
        .font(.inter(12.5))
        .onAppear { w.reload() }
        .every(10) { w.reload() }
        .onChange(of: w.page) { _, page in if page == .recent { w.reload() } }
    }

    // MARK: Sidebar

    var sidebar: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 7) {
                MarkShape().fill(.primary).frame(width: 19, height: 19)
                Text("SuperCI").font(.inter(17, .semibold)).tracking(-0.3)
            }.padding(.leading, 12).padding(.top, 48).padding(.bottom, 18)
            item(.thisMac); item(.recent)
            Text("Settings").font(.inter(11, .semibold)).foregroundStyle(.secondary).padding(.leading, 12).padding(.top, 16).padding(.bottom, 4)
            item(.resources); item(.images); item(.workspaces); item(.general)
            Spacer()
            Divider().padding(.horizontal, 4)
            HStack(spacing: 6) {
                Dot(color: standing.1)
                Text(standing.0).font(.inter(12)).lineLimit(1)
            }.padding(.leading, 8).padding(.top, 10).padding(.bottom, 8)
            HStack(spacing: 6) {
                if model.joined && model.fresh {
                    if model.quitting {
                        Button(action: act.keepRunning) { Label("Keep Running", systemImage: "arrow.uturn.backward").labelStyle(.titleAndIcon) }
                            .buttonStyle(SoftButton(wide: true))
                    } else {
                        Button(action: act.pause) { Label(model.paused ? "Resume" : "Pause", systemImage: model.paused ? "play.fill" : "pause.fill").labelStyle(.titleAndIcon) }
                            .buttonStyle(SoftButton(wide: true))
                    }
                } else if model.joined {
                    Button(action: act.start) { Label("Start", systemImage: "play.fill") }.buttonStyle(SoftButton(primary: true, wide: true))
                } else {
                    Button(action: act.join) { Text("Pair this Mac") }.buttonStyle(SoftButton(primary: true, wide: true))
                }
                Menu {
                    Button("Show Host Log", action: act.showLog)
                    Button(model.joined ? "Add a Workspace…" : "Pair this Mac…", action: act.join)
                    Divider()
                    Button("Quit SuperCI", action: act.quit)
                } label: { Image(systemName: "ellipsis").frame(width: 30, height: 27).contentShape(Rectangle()) }
                // (Not .borderlessButton: it keeps room for its arrow though hidden, and the dots sit to the left.)
                .menuStyle(.button).buttonStyle(.plain).menuIndicator(.hidden).frame(width: 30, height: 27)
                .background(RoundedRectangle(cornerRadius: 7).fill(Color.selection))
                .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(Color.line))
            }.padding(.horizontal, 4).padding(.bottom, 12)
        }
        .padding(.horizontal, 8)
    }

    /// A page's row in the sidebar, the selection sliding to it.
    func item(_ p: Page) -> some View {
        Button { withAnimation(still ? nil : .quick) { w.page = p } } label: {
            HStack(spacing: 9) {
                Image(systemName: p.symbol).font(.system(size: 13)).frame(width: 17).foregroundStyle(w.page == p ? .primary : .secondary)
                Text(p.rawValue).font(.inter(13, w.page == p ? .semibold : .regular)).lineLimit(1).fixedSize()
                // (No room lost to the row's spacing on both sides of the gap: the pill's word stays on one line.)
                Spacer(minLength: 0).overlay(alignment: .trailing) {
                    if p == .general, let badge = updateBadge {
                        Text(badge).font(.inter(10.5, .semibold)).lineLimit(1).fixedSize().foregroundStyle(.white).padding(.horizontal, 6).padding(.vertical, 2).background(Capsule().fill(superBlue))
                    }
                }
            }
            .padding(.horizontal, 10).frame(height: 32)
            .background { if w.page == p { RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.selection).matchedGeometryEffect(id: "picked", in: picked) } }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    /// The sidebar's word on the app's update: Restart when a newer one is installed, Update when one waits.
    var updateBadge: String? {
        switch AppVersion.state(host: model.fresh ? model.status?.version : nil) {
        case .restart: return "Restart"
        case .available: return w.updateAsked ? "Queued" : (w.autoUpdate ? nil : "Update")
        case .current: return nil
        }
    }

    /// How this Mac stands, in a few words, and its dot's colour.
    var standing: (String, Color) {
        guard model.joined else { return (model.joining != nil ? "Waiting for approval" : "Not paired", .secondary) }
        guard model.fresh, let s = model.status else { return ("Host stopped", .warn) }
        let n = (s.running ?? []).count
        let jobs = "\(n) job\(n == 1 ? "" : "s")"
        if model.quitting { return (Lifecycle.quitting(running: n), .secondary) }
        switch s.state {
        case "paused": return (n > 0 ? "Paused · finishing \(jobs)" : "Paused", .secondary)
        case "off": return ("Can't reach its control plane", .warn)
        // (Somebody's to do, so said before what this Mac does by itself.)
        default: return n > 0 ? ("\(jobs) running", .good) : s.unheard ? ("No jobs can come yet", .warn) : s.gettingReady ? ("Getting ready", .secondary) : s.blocked ? ("Can't take jobs", .warn) : ("Ready for jobs", .good)
        }
    }

    // MARK: The page

    @ViewBuilder var page: some View {
        Group {
            switch w.page {
            case .thisMac: ThisMacPage(model: model, w: w, act: act)
            case .recent: RecentJobsPage(model: model, w: w)
            case .resources: ResourcesPage(model: model, w: w)
            case .images: ImagesPage(model: model, w: w, getXcode: act.getXcode)
            case .workspaces: WorkspacesPage(model: model, w: w, act: act)
            case .general: GeneralPage(model: model, w: w, act: act)
            }
        }
        .id(w.page)
        .transition(still ? .identity : .asymmetric(insertion: .opacity.combined(with: .offset(y: 4)), removal: .opacity))
    }
}

/// A page's frame: its title (and what is on its right), its content scrolling, and a footer when it has one.
struct PageFrame<Tools: View, Content: View, Foot: View>: View {
    let title: String?
    @ViewBuilder var tools: Tools
    @ViewBuilder var content: Content
    @ViewBuilder var foot: Foot
    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if let title {
                        HStack { Text(title).font(.inter(20, .semibold)).tracking(-0.4); Spacer(); tools }.padding(.bottom, 14)
                    }
                    content
                }
                .padding(.horizontal, 22).padding(.top, 20).padding(.bottom, 18)
            }
            .scrollIndicators(.automatic)
            foot
        }
    }
}
extension PageFrame where Foot == EmptyView {
    init(title: String?, @ViewBuilder tools: () -> Tools, @ViewBuilder content: () -> Content) { self.title = title; self.tools = tools(); self.content = content(); foot = EmptyView() }
}
extension PageFrame where Tools == EmptyView, Foot == EmptyView {
    init(title: String?, @ViewBuilder content: () -> Content) { self.title = title; tools = EmptyView(); self.content = content(); foot = EmptyView() }
}

/// The settings pages' footer: they apply to new jobs, and Save (with what saving said).
struct SaveFoot: View {
    @ObservedObject var w: WindowModel
    let fresh: Bool
    var body: some View {
        VStack(spacing: 0) {
            Divider()
            HStack {
                Text(w.said.isEmpty ? "Applies to new jobs only" : w.said).font(.inter(12)).foregroundStyle(.secondary).lineLimit(2)
                Spacer()
                Button("Save") { w.save() }.buttonStyle(SoftButton(primary: w.unsaved && w.draft.valid))
                    .keyboardShortcut(.defaultAction)
                    .disabled(!w.draft.valid || (!w.unsaved && fresh))
                    .opacity(!w.draft.valid || (!w.unsaved && fresh) ? 0.5 : 1)
            }.padding(.horizontal, 22).padding(.vertical, 12)
        }
        .onChange(of: w.draft) { _, _ in w.said = "" }
    }
}
