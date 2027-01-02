// This Mac: the machine, what running jobs take of what it gives them, its jobs (or the last one finished), what the
// host has to say, and the workspaces it is in.
import AppKit
import SwiftUI

struct ThisMacPage: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    let act: MenuActions
    /// Whether the offer of a first Xcode was put away.
    @AppStorage("xcodeLater") private var xcodeLater = false

    private let mac = Resources.machine

    var body: some View {
        if w.memory { MemoryPage(model: model) { w.memory = false } } else { machine }
    }

    private var machine: some View {
        PageFrame(title: nil) {
            hero
            if model.joined, model.fresh, let s = model.status {
                if let r = s.room { allocated(r, s.running ?? [], image: s.image, takes: s.takes).padding(.top, 12) }
                lacks(s)
                notes(s)
                xcodes(s)
                firstXcode(s)
                SectionHead(title: (s.running ?? []).isEmpty ? "Last job" : "Active jobs") {
                    Button { w.page = .recent } label: { HStack(spacing: 5) { Text("Recent jobs"); Image(systemName: "arrow.right") } }.buttonStyle(QuietButton())
                }
                active(s)
                Divider().padding(.top, 12)
                SectionHead(title: "Workspaces") {
                    Button(action: act.join) { HStack(spacing: 5) { Image(systemName: "powerplug"); Text("Add workspace") } }.buttonStyle(QuietButton())
                }
                ForEach(Array((s.joins ?? []).enumerated()), id: \.offset) { _, ci in workspaceRow(ci) }
            } else {
                notServing.padding(.top, 14)
            }
        }
    }

    /// The machine, its cores and memory, the notebook on its dots.
    var hero: some View {
        ZStack(alignment: .leading) {
            RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.hero)
            DotField().clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text(macModel).font(.inter(19, .semibold)).tracking(-0.3)
                    Text("\(mac.cpus) cores · \(mac.memoryGB) GB RAM").font(.inter(12)).foregroundStyle(.secondary)
                }
                Spacer()
                Notebook().frame(width: 136, height: 80)
            }.padding(.leading, 18).padding(.trailing, 16)
        }
        .frame(height: 92)
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.line, lineWidth: 1))
    }

    /// What running jobs take of what this Mac gives them, and the room left; and what SuperCI takes on the disk.
    func allocated(_ r: Room, _ running: [Job], image: Making? = nil, takes: Takes? = nil) -> some View {
        let saved = Settings.saved, taken = r.taken(of: saved.total)
        let disk = running.reduce(0) { $0 + ($1.os == "macos" ? 100 : saved.linuxDiskGB) }
        let free = r.linuxCount
        return Card {
            HStack {
                Text("Allocated to jobs").font(.inter(13, .semibold))
                Spacer()
                Button { w.page = .resources } label: { HStack(spacing: 5) { Image(systemName: "gauge.with.dots.needle.33percent"); Text("Edit limits") } }.buttonStyle(QuietButton())
            }.padding(.bottom, 12)
            HStack(spacing: 18) {
                Meter(name: "CPU", used: taken.cpus, all: saved.total.cpus)
                Meter(name: "RAM", used: taken.memoryGB, all: saved.total.memoryGB, unit: " GB")
                    .help("What running jobs hold now. They give back memory they don't use.")
                Meter(name: "Job disks", used: disk, all: saved.totalDiskGB, unit: " GB")
                    .help(Settings.jobDisks)
            }
            if free == 0 && running.isEmpty && image?.state == "making" {
                // (Nothing fits until the jobs' image is made: how far that is, not "no free slots".)
                Progress(ImageProgress(image?.said)).padding(.top, 14)
            } else {
                HStack {
                    Text(roomWords(free: free, image: image))
                    Spacer()
                    // (What it takes, and what is free, on the same disk: each part of it on its own page.)
                    Button { w.page = .images } label: { Text(onDisk(takes, free: r.free_disk_gb)) }.buttonStyle(.plain).help("What it takes, part by part")
                }.font(.inter(12)).foregroundStyle(.secondary).padding(.top, 14)
            }
        }
    }

    /// What is left until a workspace's jobs come here, each with the one thing that does it (one that only says who is
    /// asked first: quietly).
    @ViewBuilder func lacks(_ s: Status) -> some View {
        ForEach(s.lacks, id: \.self) { l in
            HStack(spacing: 10) {
                Image(systemName: l.bad ? "exclamationmark.triangle.fill" : "list.number").foregroundStyle(l.bad ? AnyShapeStyle(Color.warn) : AnyShapeStyle(.secondary)).font(.system(size: 13)).frame(width: 16)
                VStack(alignment: .leading, spacing: 2) {
                    Text(l.title).font(.inter(12.5, .semibold)).fixedSize(horizontal: false, vertical: true)
                    Text(l.detail).font(.inter(12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 12)
                if l.way != nil { Button { l.settle(act) } label: { l.label }.buttonStyle(SoftButton(primary: l.all)) }
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(l.bad ? Color.warn.opacity(0.08) : .clear))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(l.bad ? Color.warn.opacity(0.25) : Color.primary.opacity(0.1)))
            .padding(.top, 12)
        }
    }

    /// What the host says needs looking at (not pausing: the sidebar says that).
    @ViewBuilder func notes(_ s: Status) -> some View {
        let notes = (s.room?.notes ?? []).filter { !$0.hasPrefix("Paused") }
        ForEach(notes.map { Issue($0, free: s.room?.free_disk_gb) }, id: \.self) { i in
            let why = i.memory ? model.memory?.why(running: (s.running ?? []).count) : nil
            let title = why?.title ?? i.title, detail = why?.detail ?? i.detail
            let said = HStack(spacing: 10) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Color.warn).font(.system(size: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.inter(12.5, .semibold))
                    if !detail.isEmpty { Text(detail).font(.inter(12)).foregroundStyle(.secondary) }
                }
                Spacer(minLength: 12)
                ForEach(i.fixes, id: \.self) { p in
                    Button(p.fixing) { withAnimation(.quick) { w.page = p } }.buttonStyle(SoftButton())
                }
                if i.memory { Image(systemName: "arrow.right").font(.system(size: 11)).foregroundStyle(.secondary) }
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.warn.opacity(0.08)))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.warn.opacity(0.25)))
            .contentShape(Rectangle())
            Group {
                if i.memory { Button { w.showMemory() } label: { said }.buttonStyle(.plain).help("Show what uses this Mac's memory") } else { said }
            }.padding(.top, 12)
        }
    }

    /// An Xcode that jobs are held up for, and the way to get it. (One whose jobs went elsewhere is on Images & cache.)
    /// One that is here now, with jobs stopped before it was: they are run again when the person says so.
    @ViewBuilder func xcodes(_ s: Status) -> some View {
        ForEach(s.xcodes?.ready ?? [], id: \.version) { x in
            HStack(spacing: 10) {
                Image(systemName: "hammer.fill").foregroundStyle(.secondary).font(.system(size: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text("Xcode \(s.xcodes?.on(x.version) ?? x.version) is on this Mac now").font(.inter(12.5, .semibold))
                    Text("\(jobsSaid((x.stopped ?? []).count)) stopped for want of it").font(.inter(12)).foregroundStyle(.secondary)
                }
                Spacer(minLength: 12)
                Button((x.stopped ?? []).count == 1 ? "Run it…" : "Run them…") { act.getXcode(x.version) }.buttonStyle(SoftButton())
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.1)))
            .padding(.top, 12)
        }
        ForEach((s.xcodes?.missing ?? []).filter(\.pressing), id: \.version) { x in
            HStack(spacing: 10) {
                Image(systemName: "hammer.fill").foregroundStyle(Color.warn).font(.system(size: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text("Xcode \(x.version) is missing").font(.inter(12.5, .semibold))
                    Text(x.held).font(.inter(12)).foregroundStyle(.secondary)
                }
                Spacer(minLength: 12)
                Button("Get Xcode \(x.version)") { act.getXcode(x.version) }.buttonStyle(SoftButton())
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.warn.opacity(0.08)))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.warn.opacity(0.25)))
            .padding(.top, 12)
        }
    }

    /// The first Xcode, offered once macOS jobs are on: they run without one, but nothing is built for Apple's systems.
    @ViewBuilder func firstXcode(_ s: Status) -> some View {
        if let x = s.xcodes, x.first, w.draft.macosJobs > 0, !xcodeLater {
            HStack(spacing: 10) {
                Image(systemName: "hammer").foregroundStyle(.secondary).font(.system(size: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text("No Xcode on this Mac").font(.inter(12.5, .semibold))
                    Text("Jobs that build apps need it. Install the newest from the App Store.").font(.inter(12)).foregroundStyle(.secondary)
                }
                Spacer(minLength: 12)
                Button("Later") { xcodeLater = true }.buttonStyle(QuietButton())
                Button("App Store") { NSWorkspace.shared.open(XcodeList.store) }.buttonStyle(SoftButton())
            }
            .padding(.horizontal, 14).padding(.vertical, 10)
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.1)))
            .padding(.top, 12)
        }
    }

    /// The jobs running here, or the last one finished.
    @ViewBuilder func active(_ s: Status) -> some View {
        let running = s.running ?? []
        if running.isEmpty {
            if let last = model.lastFinished ?? w.jobs.first(where: { $0.result != .unknown }) {
                jobRow(icon: AnyView(ResultMark(result: last.result)), title: last.name, sub: last.source ?? "Last job", spec: last.allocation.map { $0.components(separatedBy: " · ").prefix(2).joined(separator: " · ") } ?? "",
                       time: last.seconds.map(took) ?? last.result.rawValue) { w.show(.ended(last)) }
            } else {
                Text(noJobs(s)).foregroundStyle(.secondary).padding(.vertical, 6)
            }
        } else {
            TimelineView(.periodic(from: .now, by: 1)) { t in
                VStack(spacing: 0) {
                    ForEach(Array(running.enumerated()), id: \.offset) { i, j in
                        if i > 0 { Divider() }
                        jobRow(icon: AnyView(Spinner()), title: j.title?.isEmpty == false ? j.title! : j.name, sub: j.making ?? j.repo ?? j.runner ?? "",
                               spec: "\(j.os == "macos" ? "macOS" : "Linux") · \(j.cpu) core\(j.cpu == 1 ? "" : "s") · \(j.memory_mb / 1024) GB", time: j.started_ms.map { since($0, now: t.date) } ?? "") { if let of = LogOf.running(j) { w.show(of) } else { w.page = .recent } }
                    }
                }
            }
        }
    }

    func jobRow(icon: AnyView, title: String, sub: String, spec: String, time: String, open: @escaping () -> Void) -> some View {
        Button(action: open) {
            HStack(spacing: 11) {
                icon.frame(width: 16)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.inter(13, .semibold)).lineLimit(1)
                    Text(sub).font(.inter(12)).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 12)
                Text(spec).font(.inter(12)).foregroundStyle(.secondary).lineLimit(1)
                Text(time).font(.inter(12.5, .semibold)).monospacedDigit().frame(minWidth: 52, alignment: .trailing)
                Image(systemName: "arrow.right").font(.system(size: 11)).foregroundStyle(.secondary)
            }.padding(.vertical, 9).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    /// A workspace this Mac is in: its control plane's provider, its runner there, whether it answers.
    func workspaceRow(_ ci: CI) -> some View {
        Button { w.page = .workspaces } label: {
            HStack(spacing: 10) {
                ProviderTile(provider: planeProvider(ci.plane))
                Text(ci.title).font(.inter(13, .semibold)).lineLimit(1)
                Text(planeProvider(ci.plane) ?? "").foregroundStyle(.secondary).lineLimit(1)
                Spacer()
                // (Paired, not connected: whether its jobs reach this Mac is another matter, said above.)
                Dot(color: ci.answers ? .good : .warn)
                Text(ci.answers ? "Paired" : "Can't reach it").foregroundStyle(.secondary)
                Image(systemName: "arrow.right").font(.system(size: 11)).foregroundStyle(.secondary)
            }.padding(.vertical, 6).contentShape(Rectangle())
        }.buttonStyle(.plain)
    }

    /// Not serving: not paired yet (pair it), being approved (its code), or paired but the host stopped (start it).
    @ViewBuilder var notServing: some View {
        if let code = model.joining?.code {
            Card {
                RowText(title: "Approve this Mac on your dashboard", sub: "Providers → Your computers, or superci hosts approve.")
                HStack {
                    Text(code).font(.system(size: 22, weight: .semibold, design: .monospaced))
                    Spacer()
                    Button("Copy", action: act.copyCode).buttonStyle(SoftButton())
                }.padding(.top, 10)
            }
        } else if model.joined {
            Card {
                HStack {
                    RowText(title: "The host is stopped", sub: "This Mac takes no jobs until it runs.")
                    Spacer()
                    Button(action: act.start) { Label("Start", systemImage: "play.fill") }.buttonStyle(SoftButton(primary: true))
                }
            }
        } else {
            Card {
                HStack {
                    RowText(title: "Pair this Mac with a workspace", sub: "Its jobs then run here, in clean VMs.")
                    Spacer()
                    Button(action: act.join) { HStack(spacing: 5) { Text("Pair this Mac"); Image(systemName: "arrow.right") } }.buttonStyle(SoftButton(primary: true))
                }
            }
        }
    }
}
