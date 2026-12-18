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

    func refresh() {
        let (s, f) = HostProgram.status()
        status = s; fresh = f
        joined = HostProgram.joined; joining = HostProgram.joining(); paused = HostProgram.paused
    }
}

/// What the popover's buttons do (the app's own actions).
struct MenuActions {
    let pause: () -> Void, start: () -> Void, copyCode: () -> Void, showLog: () -> Void, quit: () -> Void
    let history: () -> Void, settings: () -> Void, join: () -> Void
    /// The window at This Mac (SuperCI's name in the popover, and its Resources).
    var thisMac: () -> Void = {}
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
                if let r = s.room { Divider(); resources(r, s.running ?? []).padding(.vertical, 12) }
                if let notes = s.room?.notes?.filter({ !$0.hasPrefix("Paused") }), !notes.isEmpty {
                    ForEach(notes, id: \.self) { n in
                        Label(inApp(n), systemImage: "exclamationmark.circle").font(.system(size: 11.5)).foregroundStyle(.orange).padding(.bottom, 8)
                    }
                }
                let cis = s.joins ?? []
                if !cis.isEmpty { Divider(); workspaces(cis, all: s.state).padding(.vertical, 10) }
            } else if let code = model.joining?.code {
                Divider()
                VStack(alignment: .leading, spacing: 8) {
                    Text("Approve this code on the dashboard").font(.system(size: 12)).foregroundStyle(.secondary)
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
        .font(.system(size: 12.5))
    }

    // MARK: Parts

    /// SuperCI, how it stands (a dot and a word), and its one button.
    var head: some View {
        HStack(spacing: 10) {
            Button(action: act.thisMac) {
                HStack(spacing: 10) {
                    AppTile(size: 34)
                    VStack(alignment: .leading, spacing: 1) {
                Text("SuperCI").font(.system(size: 14, weight: .semibold))
                HStack(spacing: 5) {
                    Circle().fill(state.1).frame(width: 7, height: 7)
                    Text(state.0).font(.system(size: 11.5)).foregroundStyle(.secondary)
                }
                    }
                }.contentShape(Rectangle())
            }.buttonStyle(.plain).help("Open SuperCI")
            Spacer()
            if model.joined && model.fresh {
                Button(action: act.pause) { Label(model.paused ? "Resume" : "Pause", systemImage: model.paused ? "play.fill" : "pause.fill") }.buttonStyle(SoftButton())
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
        switch s.state {
        case "paused": return (n > 0 ? "Paused, finishing \(n)" : "Paused", .secondary)
        case "off": return ("Can't reach its control plane", .warn)
        default: return (n > 0 ? "Running" : "Ready for jobs", .good)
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
            }.font(.system(size: 11.5))
            if running.isEmpty {
                Text(s.state == "on" ? "Idle · waiting for a compatible job" : "No jobs running").foregroundStyle(.secondary)
                if let last = model.lastFinished {
                    Button(action: act.history) { Label(last.menuText(now: Date()), systemImage: last.result.icon).foregroundStyle(.secondary) }.buttonStyle(.plain)
                }
            }
            ForEach(Array(running.enumerated()), id: \.offset) { _, j in
                HStack(alignment: .top, spacing: 8) {
                    Spinner(size: 12).padding(.top, 2)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(j.title?.isEmpty == false ? j.title! : j.name).fontWeight(.semibold).lineLimit(1)
                        Text([j.repo, j.os == "macos" ? "macOS" : "Linux", "\(j.cpu) CPU", "\(j.memory_mb / 1024) GB"].compactMap { $0 }.joined(separator: " · "))
                            .font(.system(size: 11.5)).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer()
                    if let st = j.started_ms { Text(since(st)).monospacedDigit().foregroundStyle(.secondary) }
                }
            }
        }
    }

    /// What running jobs take of what this Mac gives them: CPU and memory, as bars.
    func resources(_ r: Room, _ running: [Job]) -> some View {
        let cpu = running.reduce(0) { $0 + $1.cpu }, ram = running.reduce(0) { $0 + $1.memory_mb } / 1024
        let free = r.linuxCount
        return VStack(alignment: .leading, spacing: 8) {
            Button(action: act.thisMac) { HStack { Text("Resources"); Spacer(); Image(systemName: "arrow.right") }.contentShape(Rectangle()) }
                .buttonStyle(.plain).font(.system(size: 11.5)).foregroundStyle(.secondary)
            HStack(spacing: 16) {
                meter("CPU", cpu, r.cpus, "")
                meter("RAM", ram, r.memory_mb / 1024, " GB")
            }
            HStack {
                Text(free == 0 ? "No free slots" : "Room for \(free) more").foregroundStyle(.secondary)
                Spacer()
                if let f = r.free_disk_gb { Text("\(f) GB free").foregroundStyle(.secondary) }
            }.font(.system(size: 11.5))
        }
    }

    func meter(_ name: String, _ used: Int, _ all: Int, _ unit: String) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(name).font(.system(size: 11.5))
                Spacer()
                (Text("\(used)").fontWeight(.semibold) + Text(" / \(all)\(unit)").foregroundColor(.secondary)).font(.system(size: 11.5)).monospacedDigit()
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
                    Text(ci.runner).fontWeight(.semibold)
                    if let p = planeProvider(ci.plane) { Text(p).foregroundStyle(.secondary) }
                    Spacer()
                    let up = ci.state != "off"
                    Text(up ? "Connected" : "Can't reach it").font(.system(size: 11.5)).foregroundStyle(.secondary)
                    Dot(color: up ? .good : .warn)
                }
            }
        }
    }

    /// Its version, and the rest under More.
    var foot: some View {
        HStack {
            switch AppVersion.state(host: model.fresh ? model.status?.version : nil) {
            case .restart(let v): Button { AppVersion.relaunch() } label: { Label("Restart for \(v)", systemImage: "arrow.clockwise.circle") }.buttonStyle(.plain).foregroundStyle(superBlue).font(.system(size: 11.5, weight: .medium))
            case .available(let v): Button(action: act.settings) { Label("SuperCI \(v) available", systemImage: "arrow.up.circle") }.buttonStyle(.plain).font(.system(size: 11.5)).foregroundStyle(.secondary)
            case .current: EmptyView()
            }
            Text(versions(host: model.fresh ? model.status?.version : nil)).font(.system(size: 11.5)).foregroundStyle(.secondary)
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
                trail.font(.system(size: 11.5)).foregroundStyle(.secondary)
            }.contentShape(Rectangle()).padding(.vertical, 5)
        }.buttonStyle(.plain)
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

/// What superci-host says, with its flags said as the app's Settings.
func inApp(_ note: String) -> String {
    note.replacingOccurrences(of: "or --macos-jobs=0", with: "or macOS jobs off in Images & cache")
        .replacingOccurrences(of: "lower --disk-gb", with: "a smaller job disk in Advanced limits")
        .replacingOccurrences(of: "use --image=slim", with: "Slim in Images & cache")
}
