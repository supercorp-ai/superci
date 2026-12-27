// What uses this Mac's memory, by program: why it takes no further jobs while it is short of it (what superci-host's
// note says), and a page that lists it. Read from the system as Activity Monitor does: a program's helpers, a
// browser's pages and what it started count as its own.
import AppKit
import SwiftUI

/// A program and the memory it and its helpers hold, what macOS compressed or moved to disk with it.
struct Program: Identifiable, Equatable {
    enum Kind: Equatable { case app(String), jobs, simulator, other }
    let name: String
    let kind: Kind
    var bytes: UInt64
    var processes: Int
    var id: String { name }
}

struct Memory: Equatable {
    /// The most first.
    var programs: [Program]
    /// What macOS moved to disk, in bytes.
    var swapped: UInt64 = 0

    var total: UInt64 { programs.reduce(0) { $0 + $1.bytes } }

    /// A process: where its program is, where the one it works for is, what it holds.
    struct Process { let path: String, of: String, bytes: UInt64 }

    /// Processes as the programs they belong to. (`home`: SuperCI's folder, whose programs are the host and its VMs.)
    static func programs(_ all: [Process], home: String) -> [Program] {
        var found: [String: Program] = [:]
        for p in all {
            let (name, kind) = whose(p, home: home)
            // (One name is one program: Claude and the claude it keeps in a folder of its own.)
            let key = kind == .jobs ? "" : name.lowercased()
            guard let was = found[key] else { found[key] = Program(name: name, kind: kind, bytes: p.bytes, processes: 1); continue }
            let shown = min(was.name, name) == was.name ? (was.name, was.kind) : (name, kind)
            found[key] = Program(name: shown.0, kind: shown.1, bytes: was.bytes + p.bytes, processes: was.processes + 1)
        }
        return found.values.sorted { ($1.bytes, $0.name) < ($0.bytes, $1.name) }
    }

    private static func whose(_ p: Process, home: String) -> (String, Program.Kind) {
        let of = p.of.isEmpty ? p.path : p.of
        // (A job's VM is a process of macOS's own, working for the host or for the app that started the host.)
        let vm = p.path.hasSuffix("/com.apple.Virtualization.VirtualMachine")
        // (The host by its name too: it may be kept elsewhere, as Homebrew does.)
        if of.hasPrefix(home + "/") || p.path.hasPrefix(home + "/") || of.hasSuffix("/superci-host") || (vm && of.contains("/SuperCI.app/")) { return ("SuperCI's jobs", .jobs) }
        if of.contains("/CoreSimulator.framework/") || of.contains("/Simulator.app/") { return ("Simulator", .simulator) }
        if let app = of.range(of: ".app/") {
            let bundle = String(of[..<app.lowerBound])
            return ((bundle as NSString).lastPathComponent, .app(bundle + ".app"))
        }
        return ((of as NSString).lastPathComponent, .other)
    }

    /// As it is now. (The person's own processes: macOS says nothing of others' without an administrator.)
    static func read() -> Memory {
        var pids = [pid_t](repeating: 0, count: 16384)
        let n = Int(proc_listallpids(&pids, Int32(pids.count * MemoryLayout<pid_t>.size)))
        let all = pids.prefix(max(0, n)).compactMap { pid -> Process? in
            guard pid > 0, let bytes = held(pid) else { return nil }
            let path: String = place(pid), owner: pid_t = responsible?(pid) ?? pid
            let of: String = owner > 0 && owner != pid ? place(owner) : path
            return path.isEmpty && of.isEmpty ? nil : Process(path: path, of: of, bytes: bytes)
        }
        var swap = xsw_usage(), size = MemoryLayout<xsw_usage>.size
        let read = sysctlbyname("vm.swapusage", &swap, &size, nil, 0) == 0
        return Memory(programs: programs(all, home: superciHome.path), swapped: read ? swap.xsu_used : 0)
    }

    private static func held(_ pid: pid_t) -> UInt64? {
        var u = rusage_info_v4()
        let said = withUnsafeMutablePointer(to: &u) { $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) } }
        return said == 0 ? u.ri_phys_footprint : nil
    }

    private static func place(_ pid: pid_t) -> String {
        var b = [UInt8](repeating: 0, count: 4096)
        let n = Int(proc_pidpath(pid, &b, UInt32(b.count)))
        return n > 0 ? String(decoding: b.prefix(n), as: UTF8.self) : ""
    }

    /// The process another works for (Safari, for its pages' processes), as macOS keeps it for its privacy prompts.
    /// (Not in its headers: without it, a process is its own.)
    private static let responsible = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_get_pid_responsible_for_pid")
        .map { unsafeBitCast($0, to: (@convention(c) (pid_t) -> pid_t).self) }

    /// Bytes as people say them: 640 MB, 4.4 GB, 20 GB.
    static func said(_ bytes: UInt64) -> String {
        let gb = Double(bytes) / 1_073_741_824
        if gb < 0.9995 { return "\(Int((gb * 1024).rounded())) MB" }
        return gb < 9.95 ? "\((gb * 10).rounded() / 10) GB".replacingOccurrences(of: ".0 ", with: " ") : "\(Int(gb.rounded())) GB"
    }

    /// How much of a Mac's memory that is, at most all of it (a program can hold more, with what macOS moved to disk).
    static func share(_ bytes: UInt64, of gb: Int) -> Double { gb > 0 ? min(1, Double(bytes) / Double(gb) / 1_073_741_824) : 0 }

    /// Why no further job is taken, in the page's words: whose memory it is, and what comes next.
    func why(running: Int) -> (title: String, detail: String) {
        let next = running > 0 ? "More jobs start once it's free." : "Jobs start again once it's free."
        let jobs = programs.first { $0.kind == .jobs }?.bytes ?? 0
        if running > 0, jobs > total - jobs { return ("Running jobs are using this Mac's memory", "They hold \(Memory.said(jobs)). \(next)") }
        guard let most = programs.first(where: { $0.kind != .jobs }) else { return ("This Mac is short of memory", next) }
        return ("Your other programs are using this Mac's memory", "Most of all \(most.name) (\(Memory.said(most.bytes))). \(next)")
    }
    /// The same in the menu's one line.
    var short: String? { programs.first.map { "\($0.name) \($0.kind == .jobs ? "use" : "uses") \(Memory.said($0.bytes))" } }
}

extension Issue {
    /// superci-host's note of a Mac short of memory.
    static let memoryNote = "No further jobs while this Mac is short of memory."
}
extension Status {
    var shortOfMemory: Bool { room?.notes?.contains(Issue.memoryNote) == true }
}

/// What uses this Mac's memory: how much of it there is and is asked for, then each program, the most first.
struct MemoryPage: View {
    @ObservedObject var model: MenuModel
    let back: () -> Void
    /// Programs listed by name; the smaller ones are one row.
    private static let least: UInt64 = 100 << 20

    var body: some View {
        PageFrame(title: nil) {
            Button(action: back) { HStack(spacing: 4) { Image(systemName: "chevron.left").font(.system(size: 10, weight: .semibold)); Text("This Mac") } }
                .buttonStyle(QuietButton()).keyboardShortcut("[", modifiers: .command)
            HStack {
                Text("Memory").font(.inter(20, .semibold)).tracking(-0.4)
                Spacer()
                Button { NSWorkspace.shared.open(URL(fileURLWithPath: "/System/Applications/Utilities/Activity Monitor.app")) } label: {
                    HStack(spacing: 5) { Text("Activity Monitor"); Image(systemName: "arrow.up.right").font(.system(size: 10, weight: .semibold)) }
                }.buttonStyle(SoftButton())
            }.padding(.top, 10).padding(.bottom, 14)
            if let m = model.memory { summary(m); list(m) } else { Spinner().frame(maxWidth: .infinity).padding(.vertical, 60) }
        }
        .onAppear { model.measure() }
        .onReceive(Timer.publish(every: 3, on: .main, in: .common).autoconnect()) { _ in model.measure() }
        .onExitCommand(perform: back)
    }

    private func summary(_ m: Memory) -> some View {
        let short = model.fresh && model.status?.shortOfMemory == true
        return Card {
            HStack(spacing: 7) {
                Dot(color: short ? .warn : .good)
                Text(short ? "Short of memory: no new jobs" : "Enough memory for now").font(.inter(13, .semibold))
            }
            Text("Programs hold \(Memory.said(m.total)), and this Mac has \(Resources.machine.memoryGB) GB." + (m.swapped >= 1 << 30 ? " macOS has moved \(Memory.said(m.swapped)) to disk." : "")
                 + (short ? " Close what you don't need, and jobs start again by themselves." : ""))
                .font(.inter(12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 5)
        }
    }

    @ViewBuilder private func list(_ m: Memory) -> some View {
        let big = m.programs.filter { $0.bytes >= Self.least }, rest = m.programs.filter { $0.bytes < Self.least }
        VStack(spacing: 0) {
            ForEach(big) { p in
                row(icon: AnyView(ProgramIcon(kind: p.kind)), p.name, "\(p.processes) process\(p.processes == 1 ? "" : "es")", p.bytes)
                Divider()
            }
            if !rest.isEmpty {
                row(icon: AnyView(Image(systemName: "ellipsis").foregroundStyle(.secondary)), "\(rest.count) smaller programs", "Less than 100 MB each", rest.reduce(0) { $0 + $1.bytes })
            }
        }.padding(.top, 10)
        Text("The bars are shares of this Mac's \(Resources.machine.memoryGB) GB. Each program is counted with its helpers and what it started. macOS's own system processes aren't listed.")
            .font(.inter(11.5)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 12)
    }

    private func row(icon: AnyView, _ name: String, _ sub: String, _ bytes: UInt64) -> some View {
        HStack(spacing: 11) {
            icon.frame(width: 26, height: 26)
            VStack(alignment: .leading, spacing: 2) {
                Text(name).font(.inter(13, .semibold)).lineLimit(1).truncationMode(.middle).help(name)
                Text(sub).font(.inter(11.5)).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 12)
            ZStack(alignment: .leading) {
                Capsule().fill(Color.track)
                Capsule().fill(superBlue).frame(width: max(4, 150 * Memory.share(bytes, of: Resources.machine.memoryGB)))
            }.frame(width: 150, height: 4).help("Its share of this Mac's \(Resources.machine.memoryGB) GB")
            Text(Memory.said(bytes)).font(.inter(12.5, .semibold)).monospacedDigit().frame(width: 58, alignment: .trailing)
        }
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
    }
}

/// A program's own icon; SuperCI's mark for its jobs; a plain one for what has none.
struct ProgramIcon: View {
    let kind: Program.Kind
    var body: some View {
        switch kind {
        case .app(let path): Image(nsImage: NSWorkspace.shared.icon(forFile: path)).resizable().interpolation(.high)
        case .jobs: MarkShape().fill(.primary).padding(4)
        // (Xcode 27 has no Simulator app to take an icon from.)
        case .simulator: Image(systemName: "iphone").font(.system(size: 17)).foregroundStyle(.secondary)
        case .other: Image(systemName: "gearshape.2").font(.system(size: 13)).foregroundStyle(.secondary)
        }
    }
}
