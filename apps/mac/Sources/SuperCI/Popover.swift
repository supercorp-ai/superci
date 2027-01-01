// The menu bar's popover, in the dashboard's look: SuperCI and how it stands, with Pause or Resume; the jobs
// running here; what they take of this Mac; the CIs it is in; recent jobs and settings; its version, and the rest
// under More. It reads what superci-host wrote, as the menu did.
import AppKit
import SwiftUI

/// What the popover shows, read again every two seconds (and as it opens).
final class MenuModel: ObservableObject {
    @Published var status: Status?
    @Published var fresh = false
    @Published var joined = false
    @Published var joining: Joining?
    @Published var paused = false
    @Published var lastFinished: RecentJob?
    /// This Mac's free disk as the host last said it: it says none while it starts again (as after Save), and the
    /// Resources page keeps to this meanwhile.
    @Published var freeGB: Int?
    /// Waiting to quit until the jobs running here finish.
    @Published var quitting = false
    /// What uses this Mac's memory, while it is short of it or its page is open.
    @Published var memory: Memory?
    private var measured = Date.distantPast

    /// Measured again, away from the main thread, at most every two seconds.
    func measure() {
        guard Date().timeIntervalSince(measured) > 2 else { return }
        measured = Date()
        Task { @MainActor in memory = await Task.detached(priority: .utility) { Memory.read() }.value }
    }

    func refresh() {
        let (s, f) = HostProgram.status()
        status = s; fresh = f
        if f, let gb = s?.room?.free_disk_gb { freeGB = gb }
        joined = HostProgram.joined; joining = HostProgram.joining(); paused = HostProgram.paused
        if f, s?.shortOfMemory == true { measure() }
    }
}

/// What the popover's buttons do (the app's own actions).
struct MenuActions {
    let pause: () -> Void, start: () -> Void, copyCode: () -> Void, showLog: () -> Void, quit: () -> Void
    let history: () -> Void, settings: () -> Void, join: () -> Void
    /// The window at Images & cache, and at Resources.
    var images: () -> Void = {}, resources: () -> Void = {}
    /// The window at This Mac (SuperCI's name in the popover, and its Resources).
    var thisMac: () -> Void = {}
    /// The window at what uses this Mac's memory.
    var memory: () -> Void = {}
    /// Waiting to quit no more.
    var keepRunning: () -> Void = {}
    /// The window that helps to get an Xcode.
    var getXcode: (String) -> Void = { _ in }
}


struct MenuPopover: View {
    @ObservedObject var model: MenuModel
    let act: MenuActions

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            head.padding(.bottom, 12)
            if model.joined, model.fresh, let s = model.status {
                Divider()
                jobs(s).padding(.vertical, 12)
                if let r = s.room { Divider(); resources(r, image: s.image).padding(.vertical, 12) }
                if let notes = s.room?.notes?.filter({ !$0.hasPrefix("Paused") }), !notes.isEmpty {
                    // (One line each, to This Mac, where it says what fixes it.)
                    VStack(spacing: 6) {
                        ForEach(notes.map { Issue($0, free: s.room?.free_disk_gb) }, id: \.self) { i in
                            Button(action: i.memory ? act.memory : act.thisMac) {
                                HStack(spacing: 8) {
                                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Color.warn).font(.system(size: 11))
                                    // (Words of a host's own that are long go on under each other, with room around them.)
                                    Text(i.memory ? "Short of memory" : i.title).fontWeight(.medium).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true).layoutPriority(1)
                                    // (Short of memory: whose it is, as soon as it is measured.)
                                    let detail = i.memory ? model.memory?.short ?? "No further jobs" : i.detail
                                    if !detail.isEmpty { Text(detail).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail) }
                                    Spacer(minLength: 4)
                                    Image(systemName: "chevron.right").font(.system(size: 10, weight: .semibold)).foregroundStyle(.tertiary)
                                }.font(.inter(11.5)).padding(.horizontal, 10).padding(.vertical, 7).frame(minHeight: 30)
                                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.warn.opacity(0.1)))
                                .contentShape(Rectangle())
                            }.buttonStyle(.plain)
                        }
                    }.padding(.bottom, 12)
                }
                let lacks = s.lacks.filter(\.bad)
                if !lacks.isEmpty {
                    VStack(spacing: 6) {
                        ForEach(lacks, id: \.self) { l in
                            Button { l.settle(act, else: act.thisMac) } label: {
                                HStack(spacing: 8) {
                                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Color.warn).font(.system(size: 11))
                                    Text(l.title).fontWeight(.medium).multilineTextAlignment(.leading).fixedSize(horizontal: false, vertical: true).layoutPriority(1)
                                    Spacer(minLength: 4)
                                    Image(systemName: l.out ? "arrow.up.right" : "chevron.right").font(.system(size: 10, weight: .semibold)).foregroundStyle(.tertiary)
                                }.font(.inter(11.5)).padding(.horizontal, 10).padding(.vertical, 7).frame(minHeight: 30)
                                .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.warn.opacity(0.1)))
                                .contentShape(Rectangle())
                            }.buttonStyle(.plain).help(l.detail)
                        }
                    }.padding(.bottom, 12)
                }
                if let x = (s.xcodes?.missing ?? []).first(where: \.pressing) {
                    Button { act.getXcode(x.version) } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "hammer.fill").foregroundStyle(Color.warn).font(.system(size: 11))
                            Text("Xcode \(x.version) is missing").fontWeight(.medium).fixedSize()
                            Text(x.held).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                            Spacer(minLength: 4)
                            Image(systemName: "chevron.right").font(.system(size: 10, weight: .semibold)).foregroundStyle(.tertiary)
                        }.font(.inter(11.5)).padding(.horizontal, 9).frame(height: 28)
                        .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.warn.opacity(0.1)))
                        .contentShape(Rectangle())
                    }.buttonStyle(.plain).padding(.bottom, 12)
                }
                let cis = s.joins ?? []
                if !cis.isEmpty { Divider(); workspaces(cis, all: s.state).padding(.vertical, 10) }
            } else if let code = model.joining?.code {
                Divider()
                VStack(alignment: .leading, spacing: 8) {
                    Text("Approve this code on the dashboard").font(.inter(12)).foregroundStyle(.secondary)
                    HStack {
                        Text(code).font(.system(size: 20, weight: .semibold, design: .monospaced))
                        Spacer()
                        Button("Copy", action: act.copyCode).controlSize(.small)
                    }
                }.padding(.vertical, 12)
            }
            Divider()
            VStack(spacing: 2) {
                row("Recent jobs", "play.circle", trail: Image(systemName: "arrow.right"), act.history)
                row("Settings", "gearshape", trail: Text("⌘,").foregroundStyle(.tertiary), act.settings)
            }.padding(.vertical, 6)
            Divider()
            foot.padding(.top, 10)
        }
        .padding(14)
        .frame(width: 334)
        .font(.inter(12.5))
    }

    // MARK: Parts

    /// SuperCI, how it stands (a dot and a word), and its one button.
    var head: some View {
        HStack(spacing: 10) {
            Button(action: act.thisMac) {
                HStack(spacing: 10) {
                    AppTile(size: 34)
                    VStack(alignment: .leading, spacing: 1) {
                Text("SuperCI").font(.inter(14, .semibold))
                HStack(spacing: 5) {
                    Circle().fill(state.1).frame(width: 7, height: 7)
                    Text(state.0).font(.inter(11.5)).foregroundStyle(.secondary)
                }
                    }
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).help("Open SuperCI")
            Spacer()
            if model.joined && model.fresh {
                if model.quitting {
                    Button(action: act.keepRunning) { Label("Keep Running", systemImage: "arrow.uturn.backward") }.buttonStyle(SoftButton())
                } else {
                    Button(action: act.pause) { Label(model.paused ? "Resume" : "Pause", systemImage: model.paused ? "play.fill" : "pause.fill") }.buttonStyle(SoftButton())
                }
            } else if model.joined {
                Button("Start", action: act.start).buttonStyle(SoftButton(primary: true))
            } else if model.joining == nil {
                Button("Pair this Mac…", action: act.join).buttonStyle(SoftButton(primary: true))
            }
        }
    }

    /// How it stands, in a word, and its dot's colour.
    var state: (String, Color) {
        guard model.joined else { return (model.joining != nil ? "Waiting for approval" : "Not paired", .secondary) }
        guard model.fresh, let s = model.status else { return ("Host stopped", .warn) }
        let n = (s.running ?? []).count
        if model.quitting { return (Lifecycle.quitting(running: n), .secondary) }
        switch s.state {
        case "paused": return (n > 0 ? "Paused, finishing \(n)" : "Paused", .secondary)
        case "off": return ("Can't reach its control plane", .warn)
        // (Somebody's to do, so said before what this Mac does by itself.)
        default: return n > 0 ? ("Running", .good) : s.unheard ? ("No jobs can come yet", .warn) : s.gettingReady ? ("Getting ready", .secondary) : s.blocked ? ("Can't take jobs", .warn) : ("Ready for jobs", .good)
        }
    }

    /// The jobs running here, or the last one finished.
    func jobs(_ s: Status) -> some View {
        let running = s.running ?? []
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Active jobs").foregroundStyle(.secondary)
                Spacer()
                Text(running.isEmpty ? "" : "\(running.count) job\(running.count == 1 ? "" : "s")").foregroundStyle(.tertiary)
            }.font(.inter(11.5))
            if running.isEmpty {
                Text(noJobs(s)).foregroundStyle(.secondary)
                if let last = model.lastFinished {
                    Button(action: act.history) { Label(last.menuText(now: Date()), systemImage: last.result.icon).foregroundStyle(.secondary) }.buttonStyle(.plain)
                }
            }
            ForEach(Array(running.enumerated()), id: \.offset) { _, j in
                HStack(alignment: .top, spacing: 8) {
                    Spinner(size: 12).padding(.top, 2)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(j.title?.isEmpty == false ? j.title! : j.name).fontWeight(.semibold).lineLimit(1)
                        Text(j.making ?? [j.repo, j.os == "macos" ? "macOS" : "Linux", "\(j.cpu) CPU", "\(j.memory_mb / 1024) GB"].compactMap { $0 }.joined(separator: " · "))
                            .font(.inter(11.5)).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer()
                    if let st = j.started_ms { Text(since(st)).monospacedDigit().foregroundStyle(.secondary) }
                }
            }
        }
    }

    /// What running jobs take of what this Mac gives them: CPU and memory, as bars.
    func resources(_ r: Room, image: Making? = nil) -> some View {
        let total = Settings.saved.total, taken = r.taken(of: total)
        let free = r.linuxCount
        return VStack(alignment: .leading, spacing: 8) {
            Button(action: act.thisMac) { HStack { Text("Resources"); Spacer(); Image(systemName: "arrow.right") }.contentShape(Rectangle()) }
                .buttonStyle(.plain).font(.inter(11.5)).foregroundStyle(.secondary)
            HStack(spacing: 16) {
                meter("CPU", taken.cpus, total.cpus, "")
                meter("RAM", taken.memoryGB, total.memoryGB, " GB")
            }
            HStack {
                Text(roomWords(free: free, image: image)).foregroundStyle(.secondary)
                Spacer()
                if let f = r.free_disk_gb { Text("\(f) GB free").foregroundStyle(.secondary) }
            }.font(.inter(11.5))
        }
    }

    func meter(_ name: String, _ used: Int, _ all: Int, _ unit: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(name).font(.inter(11.5))
                Spacer()
                (Text("\(used)").fontWeight(.semibold) + Text(" / \(all)\(unit)").foregroundColor(.secondary)).font(.inter(11.5)).monospacedDigit()
            }
            GeometryReader { g in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color.track)
                    Capsule().fill(superBlue).frame(width: all > 0 ? g.size.width * min(1, CGFloat(used) / CGFloat(all)) : 0)
                }
            }.frame(height: 4)
        }
    }

    /// The CIs this Mac is in: its runner there, where the control plane runs, whether it answers.
    func workspaces(_ cis: [CI], all: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(cis.enumerated()), id: \.offset) { _, ci in
                HStack(spacing: 8) {
                    ProviderTile(provider: planeProvider(ci.plane), size: 20)
                    Text(ci.title).fontWeight(.semibold).lineLimit(1)
                    if let p = planeProvider(ci.plane) { Text(p).foregroundStyle(.secondary).lineLimit(1) }
                    Spacer()
                    // (Paired, not connected: whether its jobs reach this Mac is another matter, said above.)
                    Text(ci.answers ? "Paired" : "Can't reach it").font(.inter(11.5)).foregroundStyle(.secondary).fixedSize()
                    Dot(color: ci.answers ? .good : .warn)
                }
            }
        }
    }

    /// Its version, and the rest under More.
    var foot: some View {
        HStack {
            switch AppVersion.state(host: model.fresh ? model.status?.version : nil) {
            case .restart(let v): Button { AppVersion.relaunch() } label: { Label("Restart for \(v)", systemImage: "arrow.clockwise.circle") }.buttonStyle(.plain).foregroundStyle(superBlue).font(.inter(11.5, .medium))
            case .available(let v): Button(action: act.settings) { Label("SuperCI \(v) available", systemImage: "arrow.up.circle") }.buttonStyle(.plain).font(.inter(11.5)).foregroundStyle(.secondary)
            case .current: EmptyView()
            }
            Text(versions(host: model.fresh ? model.status?.version : nil)).font(.inter(11.5)).foregroundStyle(.secondary)
            Spacer()
            Menu {
                Button("Show Host Log", action: act.showLog)
                Button(model.joined ? "Add a Workspace…" : "Pair this Mac…", action: act.join)
                Divider()
                Button("Quit SuperCI", action: act.quit)
            } label: { Image(systemName: "ellipsis") }
            .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        }
    }

    func row<T: View>(_ title: String, _ symbol: String, trail: T, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 9) {
                Image(systemName: symbol).frame(width: 16).foregroundStyle(.secondary)
                Text(title)
                Spacer()
                trail.font(.inter(11.5)).foregroundStyle(.secondary)
            }.contentShape(Rectangle()).padding(.vertical, 5)
        }.buttonStyle(.plain)
    }

}

/// What a list of jobs says with none running.
func noJobs(_ s: Status) -> String {
    if s.unheard { return "None can come yet" }
    if s.gettingReady { return "None yet: their image is being made" }
    return s.blocked ? "No room for a job now" : s.state == "on" ? "Idle · waiting for a compatible job" : "No jobs running"
}

extension Lack {
    /// What its button does: its page opened in the browser, or this app's own; and what is done where it has none.
    func settle(_ act: MenuActions, else other: () -> Void = {}) {
        switch way {
        case .page(let u): NSWorkspace.shared.open(u)
        case .here(let own): (own == .resources ? act.resources : act.images)()
        case nil: other()
        }
    }

    /// Its button: its words, with an arrow out where it leads to the browser.
    @ViewBuilder var label: some View {
        HStack(spacing: 5) {
            Text(button ?? "")
            if out { Image(systemName: "arrow.up.right").font(.system(size: 10, weight: .semibold)) }
        }.fixedSize()
    }
}

/// Where a control plane runs, from its address.
func planeProvider(_ plane: String?) -> String? {
    guard let h = URL(string: plane ?? "")?.host else { return nil }
    if h.hasSuffix(".on.aws") || h.hasSuffix(".amazonaws.com") { return "AWS" }
    if h.hasSuffix(".workers.dev") { return "Cloudflare" }
    if h.hasSuffix(".modal.run") { return "Modal" }
    return h
}

/// A note of superci-host's, said short: what does not run, why in a few words, and the pages that fix it. (The host
/// says it whole, with its sums and its flags, for its log and the command line.)
struct Issue: Hashable {
    let title: String
    let detail: String
    let fixes: [Page]
    /// This Mac short of memory: what uses it is a page of its own.
    let memory: Bool

    /// (`free`: the disk free now, which the shortfall is counted against: the note's own figure is from when it tried.)
    init(_ note: String, free: Int? = nil) {
        // (The Mac short of memory: said as the others are, what stopped and then why.)
        memory = note == Issue.memoryNote
        let note = memory ? "No further jobs: short of memory." : note
        let head = note.range(of: ": ").map { String(note[..<$0.lowerBound]) }
        let rest = note.range(of: ": ").map { String(note[$0.upperBound...]) } ?? note
        title = head ?? note.trimmingCharacters(in: CharacterSet(charactersIn: "."))
        detail = head == nil ? "" : Issue.reason(rest, free: free)
        let disk = rest.contains("GB is free")
        fixes = !disk ? [] : title.hasPrefix("No macOS") ? [.images] : [.resources, .images]
    }

    /// Why, in a few words: how short of disk it is, when its words give the sums; else its first clause.
    static func reason(_ s: String, free now: Int? = nil) -> String {
        let gb = { (pattern: String) -> Int? in
            (try? NSRegularExpression(pattern: pattern)).flatMap { $0.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) }
                .flatMap { Range($0.range(at: 1), in: s) }.flatMap { Int(s[$0]) }
        }
        if let said = gb(#"(\d+) GB is free"#), let kept = gb(#"with (\d+) GB kept free"#) {
            let need = [#"needs about (\d+) GB"#, #"a job (\d+) GB"#, #"a job's disk is (\d+) GB"#, #"the disk of one can grow to (\d+) GB"#].compactMap(gb).reduce(kept, +)
            let free = now ?? said
            return need > free ? "Needs \(need - free) GB more disk" : "Not enough disk"
        }
        // (A download that met the network failing, in any of the ways the system says it: said so, not in the error's own words. Its control planes may still answer: only that download is meant.)
        let offline = ["failed to lookup address", "nodename nor servname", "network is unreachable", "dns error", "could not resolve host", "connection refused", "timed out", "no route to host"]
        if offline.contains(where: { s.lowercased().contains($0) }) { return "Couldn't download its image" }
        // (Its first sentence or clause: a version's dots are not a sentence's end.)
        var first = s.components(separatedBy: "; ")[0].components(separatedBy: ". ")[0]
        if first.hasSuffix(".") { first.removeLast() }
        return first.prefix(1).uppercased() + first.dropFirst()
    }
}

extension Page {
    /// What a page fixes, said on its button under a note.
    var fixing: String {
        switch self {
        case .resources: return "Smaller job disks"
        case .images: return "Image settings"
        default: return rawValue
        }
    }
}
