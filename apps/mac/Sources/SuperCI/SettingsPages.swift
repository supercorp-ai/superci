// The settings pages: Resources (what this Mac gives all jobs together, and what that makes room for), Images &
// cache, Workspaces (the CIs it is in, adding and leaving), General (login, the app's updates, the background host).
// Resources and Images & cache edit one draft of superci-host serve's settings, saved from either.
import AppKit
import ServiceManagement
import SwiftUI

private func number(_ b: Binding<Int>, step: Int) -> Binding<Double> { Binding(get: { Double(b.wrappedValue) }, set: { b.wrappedValue = Int(($0 / Double(step)).rounded()) * step }) }

struct ResourcesPage: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    private let mac = Resources.machine
    private var freeGB: Int? { model.freeGB }

    var body: some View {
        PageFrame(title: "Resources") {
            Button { w.advanced = true } label: { Label("Advanced limits", systemImage: "gauge.with.dots.needle.33percent") }.buttonStyle(SoftButton())
        } content: {
            let plan = w.draft.capacity(freeGB: freeGB)
            hero(w.draft)
            VStack(spacing: 14) {
                slider("CPU", "cpu", $w.draft.total.cpus, 1...max(1, mac.cpus), "of \(mac.cpus) cores")
                slider("Memory", "memorychip", $w.draft.total.memoryGB, 2...max(2, mac.memoryGB), "of \(mac.memoryGB) GB")
                slider("Job disks", "internaldrive", $w.draft.totalDiskGB, 14...max(w.draft.totalDiskGB, min(16000, max(100, (freeGB ?? 990) - 10))), "GB", step: 10)
            }.padding(.top, 16)
            Text("\(freeGB.map { "\($0) GB is free now. " } ?? "")A job's disk is created when it starts and deleted when it ends.").font(.inter(12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 8)
            warnings(plan).padding(.top, 10)
            Divider().padding(.top, 14)
            Text("How many jobs fit at once").font(.inter(14, .semibold)).padding(.top, 14)
            Text(Settings.githubSizes).font(.inter(12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 4).padding(.bottom, 6)
            ForEach([false, true], id: \.self) { of in
                let job = Resources.github(publicRepo: of)
                capacityRow("\(of ? "Public" : "Private") GitHub repository", "\(job.cpus) cores · \(job.memoryGB) GB memory", plan.githubJobs(publicRepo: of), of: plan.roomFor(publicRepo: of), linux: true)
                if w.draft.valid, let s = w.draft.short(publicRepo: of, on: mac) { lacks(s) { w.draft.allowJob(publicRepo: of, on: mac) } }
            }
            capacityRow("macOS", "\(plan.standard.cpus) cores · \(plan.standard.memoryGB) GB · 100 GB disk", w.draft.macosRoom(freeGB: freeGB), linux: false, off: !w.draft.macosOn)
            if let held = w.draft.held(freeGB: freeGB) {
                HStack(spacing: 5) {
                    RoundedRectangle(cornerRadius: 2.5).strokeBorder(superBlue.opacity(0.6), lineWidth: 1).frame(width: 11, height: 11)
                    Text(held).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if w.draft.jobsHold(freeGB: freeGB) { Button("Remove this limit") { w.draft.jobs = 0 }.buttonStyle(.link) }
                    else if let more = w.draft.diskForAll(freeGB: freeGB) { Button("Raise it to \(more) GB") { w.draft.totalDiskGB = more }.buttonStyle(.link) }
                    else if w.draft.diskGB > 14 { Button("Advanced limits") { w.advanced = true }.buttonStyle(.link).help("Give each job less disk space, and more of them fit.") }
                }.font(.inter(12)).padding(.top, 8)
            }
        } foot: {
            SaveFoot(w: w, fresh: model.status?.room?.github_sizing == true)
        }
        .sheet(isPresented: $w.advanced) { advanced }
    }

    /// What the handles below give all running jobs together, beside the notebook.
    func hero(_ d: Settings) -> some View {
        let all: [(n: String, of: String)] = [("\(d.total.cpus)", d.total.cpus == 1 ? "core" : "cores"), ("\(d.total.memoryGB) GB", "memory"), ("\(d.totalDiskGB) GB", "disk space")]
        return ZStack(alignment: .leading) {
            RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.hero)
            DotField().clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            HStack {
                VStack(alignment: .leading, spacing: 7) {
                    Text("All running jobs together can use up to").font(.inter(12)).foregroundStyle(.secondary)
                    HStack(alignment: .top, spacing: 26) {
                        ForEach(all.indices, id: \.self) { i in
                            VStack(alignment: .leading, spacing: 1) {
                                Text(all[i].n).font(.inter(19, .semibold)).contentTransition(.numericText()).offset(x: -1)
                                Text(all[i].of).font(.inter(11.5)).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                Spacer()
                Notebook().frame(width: 136, height: 80)
            }.padding(.leading, 18).padding(.trailing, 16)
        }
        .frame(height: 92)
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.line, lineWidth: 1))
        .animation(.quick, value: [d.total.cpus, d.total.memoryGB, d.totalDiskGB])
    }

    func slider(_ name: String, _ symbol: String, _ value: Binding<Int>, _ range: ClosedRange<Int>, _ unit: String, step: Int = 1) -> some View {
        HStack(spacing: 12) {
            Label(name, systemImage: symbol).frame(width: 96, alignment: .leading)
            // (No step given the slider: it would draw a tick for each; the value rounds to its step instead.)
            Slider(value: number(value, step: step), in: Double(range.lowerBound)...Double(range.upperBound)).tint(superBlue)
            HStack(spacing: 4) {
                TextField(name, value: value, format: .number.grouping(.never)).textFieldStyle(.plain).multilineTextAlignment(.trailing).font(.inter(13, .semibold)).monospacedDigit()
                Text(unit).font(.inter(11.5)).foregroundStyle(.secondary).fixedSize()
            }
            .padding(.horizontal, 9).frame(width: 112, height: 28)
            .background(RoundedRectangle(cornerRadius: 7, style: .continuous).fill(Color.card))
            .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(Color.line))
        }
    }

    /// What is wrong with the numbers, or worth knowing about them.
    @ViewBuilder func warnings(_ plan: Capacity) -> some View {
        let d = w.draft
        VStack(alignment: .leading, spacing: 5) {
            if !(14...16000).contains(d.totalDiskGB) {
                warn("Choose between 14 and 16,000 GB for job disks.")
            } else if !d.valid {
                warn("One job can use more than all of them together. Raise the limits above, or lower the ones per job in Advanced limits.")
            } else {
                if plan.slots == 0 { warn("Free at least \(d.linuxDiskGB + 10) GB to start a Linux job.") }
                let peak = plan.peak, all = [peak.cpus == mac.cpus ? "cores" : nil, peak.memoryGB == mac.memoryGB ? "memory" : nil].compactMap { $0 }
                if !all.isEmpty { warn("Jobs can use all of this Mac's \(all.joined(separator: " and ")), so it may be slow while they run.") }
                if d.macosJobs > 0 && d.totalDiskGB < 100 { warn("A macOS job needs 100 GB of disk space. Raise Job disks to run one.") }
            }
        }.font(.inter(12))
    }
    func warn(_ s: String) -> some View { Label(s, systemImage: "exclamationmark.triangle").foregroundStyle(Color.warn) }

    /// A kind of job, its size, and how many fit at once (a square each); in outline, those the CPUs and memory have
    /// room for (`of`) that something else keeps out.
    func capacityRow(_ name: String, _ size: String, _ n: Int, of room: Int = 0, linux: Bool, off: Bool = false) -> some View {
        HStack(spacing: 10) {
            Image(systemName: linux ? "terminal" : "apple.logo").frame(width: 16).foregroundStyle(.secondary)
            Text(name).frame(width: 164, alignment: .leading)
            Text(size).foregroundStyle(.secondary).lineLimit(1)
            Spacer(minLength: 0)
            HStack(spacing: 3) { ForEach(0..<min(max(n, room), 8), id: \.self) { i in
                RoundedRectangle(cornerRadius: 2.5).fill(i < n ? superBlue : .clear)
                    .overlay(RoundedRectangle(cornerRadius: 2.5).strokeBorder(superBlue.opacity(i < n ? 0 : 0.6), lineWidth: 1))
                    .frame(width: 11, height: 11).transition(.scale.combined(with: .opacity))
            } }
            Text(off ? "Off" : n == 0 ? "None" : "\(n) job\(n == 1 ? "" : "s")").font(.inter(12.5, .semibold)).monospacedDigit().fixedSize().frame(minWidth: 46, alignment: .trailing)
        }
        .padding(.vertical, 6)
        .animation(.quick, value: [n, room])
    }

    /// Why none of that kind fits, right under its row, with what allows it; beneath each other where a line has no room
    /// for both.
    func lacks(_ s: Settings.Short, allow: @escaping () -> Void) -> some View {
        let why = Text(s.why).foregroundStyle(.secondary)
        let button = s.allow.map { Button($0, action: allow).buttonStyle(.link).help("Raises the limits it needs. Nothing changes until you save.") }
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: 7) { why; button }.fixedSize(horizontal: true, vertical: false)
            VStack(alignment: .leading, spacing: 3) { why.fixedSize(horizontal: false, vertical: true); button }
        }
        .font(.inter(12)).padding(.leading, 26).padding(.bottom, 6)
    }

    /// Advanced limits: each job's CPUs, memory and Linux disk; and how many at once, where that was limited before.
    var advanced: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Advanced limits").font(.inter(15, .semibold)).padding(.bottom, 4)
            Text("The most one job can use.").foregroundStyle(.secondary).padding(.bottom, 14)
            Card {
                VStack(spacing: 10) {
                    if w.draft.jobs > 0 {
                        limit("Jobs at once", "\(w.draft.jobs)", $w.draft.jobs, 1...16) {
                            Button("Remove") { w.draft.jobs = 0 }.buttonStyle(.link).help("Run as many jobs as the cores, memory and disk have room for.")
                        }
                        Divider()
                    }
                    limit("Cores per job", "\(w.draft.cpus)", $w.draft.cpus, 1...max(1, mac.cpus))
                    Divider()
                    limit("Memory per job", "\(w.draft.memoryGB) GB", $w.draft.memoryGB, 2...max(2, mac.memoryGB))
                    Divider()
                    limit("Linux disk per job", "\(w.draft.diskGB) GB", $w.draft.diskGB, 14...1000)
                    Divider()
                    limit("Can grow to", w.draft.linuxDiskMostGB > w.draft.linuxDiskGB ? "\(w.draft.linuxDiskMostGB) GB" : "Doesn't grow",
                          Binding(get: { w.draft.linuxDiskMostGB }, set: { w.draft.growGB = $0 }), w.draft.linuxDiskGB...1000, step: 10)
                }.monospacedDigit()
            }
            Text("A job's disk can grow while this Mac has space. With less than 10 GB left, the job that grew the most is stopped.")
                .font(.inter(12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 10)
            HStack { Spacer(); Button("Done") { w.advanced = false }.buttonStyle(SoftButton(primary: true)).keyboardShortcut(.defaultAction) }.padding(.top, 14)
        }
        .padding(20).frame(width: 380)
    }

    /// A limit's row: its name, then its value with the arrows that change it.
    func limit(_ name: String, _ said: String, _ value: Binding<Int>, _ range: ClosedRange<Int>, step: Int = 1, @ViewBuilder _ also: () -> some View = { EmptyView() }) -> some View {
        HStack(spacing: 8) {
            Text(name)
            Spacer()
            also()
            Text(said).font(.inter(12.5, .semibold))
            Stepper(name, value: value, in: range, step: step).labelsHidden()
        }
    }
}

/// A switch that is blue when on, whichever window is in front: macOS greys its own in every window but that one, and on
/// then looks as off does. (A screen reader and the keyboard have macOS's.)
struct OnOff: ToggleStyle {
    func makeBody(configuration c: Configuration) -> some View {
        Button { c.isOn.toggle() } label: {
            Capsule().fill(c.isOn ? superBlue : Color.primary.opacity(0.16)).frame(width: 40, height: 23)
                .overlay(alignment: c.isOn ? .trailing : .leading) { Circle().fill(.white).padding(2).shadow(color: .black.opacity(0.25), radius: 1, y: 0.5) }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain).animation(.easeOut(duration: 0.15), value: c.isOn)
        .accessibilityRepresentation { Toggle(isOn: c.$isOn) { c.label } }
    }
}

/// What SuperCI takes on this Mac's disk and what is free there, as far as each is known.
func onDisk(_ t: Takes?, free: Int?) -> String {
    [t.flatMap { $0.all > 0 ? "SuperCI takes \(gb($0.all))" : nil }, free.map { "\($0) GB free" }].compactMap { $0 }.joined(separator: " · ")
}

struct ImagesPage: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    var getXcode: (String) -> Void = { _ in }

    var body: some View {
        PageFrame(title: "Images & cache") {
            EmptyView()
        } content: {
            let s = model.fresh ? model.status : nil, t = s?.takes
            Card {
                // (Whatever it is, a job has another by naming it: `image=ubuntu-slim`, or one of its repository's.)
                // (What it takes: once made, as it is; until then, or for the other one picked, about how much.)
                let here = w.draft.slim == Settings.saved.slim && s?.image?.state == "made" ? t?.linux ?? 0 : 0
                row("Default Linux image", "For jobs that don't set their own. All of them share it · \(w.draft.slim ? "Fewer tools" : "GitHub’s tools") · \(here > 0 ? "takes \(gb(here))" : w.draft.slim ? "about 3 GB" : "about 32 GB")\(w.draft.slim ? " · Your own images need Full" : "")", s?.image) {
                    Picker("", selection: $w.draft.slim) { Text("Full").tag(false); Text("Slim").tag(true) }.pickerStyle(.segmented).labelsHidden().frame(width: 110, alignment: .trailing)
                }
                Divider().padding(.vertical, 10)
                row("Run x64 Linux jobs", "With Rosetta · Needs a second image, for x64 · \(takes(w.draft.x64Jobs, s?.x64_image, t?.x64, "about \(w.draft.slim ? 3 : 55) GB"))", w.draft.x64Jobs ? s?.x64_image : nil, left: .x64) {
                    Toggle("", isOn: $w.draft.x64Jobs).toggleStyle(OnOff())
                }
                Divider().padding(.vertical, 10)
                row("macOS jobs", "Image: \(takes(w.draft.macosOn, s?.macos_image, t?.macos, "about 60 GB")) · Each running job: up to 100 GB, deleted when it ends", w.draft.macosJobs > 0 ? s?.macos_image : nil, left: .macos) {
                    Toggle("", isOn: $w.draft.macosOn).toggleStyle(OnOff())
                }
            }
            if let t, t.all > 0 {
                SectionHead(title: "On this disk now") { Text(onDisk(t, free: s?.room?.free_disk_gb)).font(.inter(12)).foregroundStyle(.secondary) }
                Card {
                    VStack(spacing: 8) {
                        ForEach(t.parts, id: \.name) { p in
                            HStack { Text(p.name); Spacer(); Text(gb(p.bytes)).font(.inter(12.5, .semibold)).monospacedDigit() }
                        }
                    }
                }
            }
            if w.draft.macosJobs > 0, let x = s?.xcodes {
                SectionHead("Xcodes")
                XcodesCard(xcodes: x, get: getXcode)
            }
            SectionHead("Caches & artifacts")
            HStack(spacing: 8) {
                Picker("", selection: $w.draft.cacheGB) {
                    Text("Automatic").tag(0)
                    ForEach([10, 25, 50, 100, 250], id: \.self) { Text("\($0)").tag($0) }
                }.pickerStyle(.segmented).labelsHidden()
                Text("GB").foregroundStyle(.secondary)
            }
            Text("The most disk space they can use. Automatic uses up to half the free space and leaves at least 30 GB.").font(.inter(12)).foregroundStyle(.secondary).padding(.top, 8)
        } foot: {
            SaveFoot(w: w, fresh: model.status?.room?.github_sizing == true)
        }
        .confirmationDialog(w.deleting == .macos ? "Delete the macOS image?" : "Delete the x64 image?", isPresented: Binding(get: { w.deleting != nil }, set: { if !$0 { w.deleting = nil } }), presenting: w.deleting) { k in
            Button("Delete", role: .destructive) { w.delete(k) }
        } message: { k in
            Text("It frees \(w.left(k, model.status).map(gb) ?? "its room"). Turned on again, \(k == .macos ? "macOS" : "x64") jobs need it made anew\(k == .macos ? ", from about 25 GB downloaded from Apple" : "").\(k == .macos && (model.status?.takes?.own_images ?? 0) > 0 ? " Your own macOS images, made from it, are deleted too." : "")")
        }
    }

    /// What the image of a kind of jobs takes: as it is, once made and on; else about how much.
    func takes(_ on: Bool, _ image: Making?, _ bytes: Int?, _ about: String) -> String {
        guard on, image?.state == "made", let bytes, bytes > 0 else { return about }
        return gb(bytes)
    }

    /// A setting's row: what it is, what it takes, how its image stands (being made, made, or why not), its control; and,
    /// once it is off, the room its image still takes (`left`), with the way to have that back.
    func row<C: View>(_ title: String, _ sub: String, _ image: Making?, left kind: WindowModel.Kind? = nil, @ViewBuilder control: () -> C) -> some View {
        HStack(alignment: .center) {
            VStack(alignment: .leading, spacing: 3) {
                RowText(title: title, sub: sub)
                if let kind, let bytes = w.left(kind, model.fresh ? model.status : nil) {
                    HStack(spacing: 6) {
                        Text("Its image still takes \(gb(bytes)).").foregroundStyle(.secondary)
                        Button("Delete it") { w.deleting = kind }.buttonStyle(.link)
                    }.font(.inter(11.5)).padding(.top, 2)
                }
                switch image?.state {
                case "making": Progress(ImageProgress(image?.said)).padding(.top, 3)
                case "failed": Label(image?.said.map { Issue.reason($0, free: model.status?.room?.free_disk_gb) } ?? "Not made", systemImage: "exclamationmark.triangle.fill").font(.inter(11.5)).foregroundStyle(Color.warn).lineLimit(1)
                default: EmptyView()
                }
            }
            Spacer(minLength: 16)
            control()
        }
    }
}

struct WorkspacesPage: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    let act: MenuActions

    var body: some View {
        PageFrame(title: "Workspaces") {
            Button(action: act.join) { Label("Add workspace", systemImage: "powerplug") }.buttonStyle(SoftButton())
        } content: {
            let cis = model.fresh ? model.status?.joins ?? [] : []
            if cis.isEmpty {
                Card {
                    RowText(title: model.joined ? "No workspace answers yet" : "Not in a workspace", sub: model.joined ? "The host lists them once it runs." : "Pair this Mac to take a workspace's jobs.")
                }
            }
            VStack(spacing: 10) {
                ForEach(Array(cis.enumerated()), id: \.offset) { _, ci in
                    Card {
                        HStack(spacing: 9) {
                            ProviderTile(provider: planeProvider(ci.plane))
                            Text(ci.title).font(.inter(14, .semibold))
                            Spacer()
                            Dot(color: ci.answers ? .good : .warn)
                            Text(ci.answers ? "Paired" : "Can't reach it").foregroundStyle(ci.answers ? Color.good : Color.warn)
                        }
                        Text([HostProgram.machineName, planeProvider(ci.plane)].compactMap { $0 }.joined(separator: " · ")).foregroundStyle(.secondary).padding(.top, 6)
                        HStack(spacing: 6) {
                            Text(ci.plane).font(.system(size: 12, design: .monospaced)).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
                            Button { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(ci.plane, forType: .string) } label: { Image(systemName: "doc.on.doc") }
                                .buttonStyle(.plain).foregroundStyle(.secondary).help("Copy its address")
                        }.padding(.top, 6)
                        // (What is left there, in a line each: with its numbers and its button on This Mac.)
                        ForEach((ci.answers ? ci.lacks ?? [] : []).filter(\.bad), id: \.self) { l in
                            Button { l.settle(act, else: act.thisMac) } label: {
                                HStack(spacing: 6) {
                                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Color.warn).font(.system(size: 11))
                                    Text(l.title)
                                    if l.way != nil { l.label.foregroundStyle(superBlue) }
                                }.font(.inter(12)).contentShape(Rectangle())
                            }.buttonStyle(.plain).padding(.top, 8)
                        }
                    }
                }
            }
            if !cis.isEmpty {
                Text("All workspaces share this Mac's limits and pause state.").font(.inter(12)).foregroundStyle(.secondary).padding(.top, 10)
            }
            if HostProgram.joined {
                Divider().padding(.vertical, 16)
                Button(cis.count > 1 ? "Leave all workspaces…" : "Leave workspace…") { w.leaving = true }.buttonStyle(SoftButton()).foregroundStyle(Color.bad)
            }
            if !w.said.isEmpty { Text(w.said).font(.inter(12)).foregroundStyle(.secondary).padding(.top, 8) }
        }
        .confirmationDialog("Leave \((model.status?.joins ?? []).count > 1 ? "every workspace" : "this workspace")?", isPresented: $w.leaving) {
            Button("Leave", role: .destructive) {
                let (ok, out) = HostProgram.run(["delete", "--confirm"])
                w.said = ok ? "This Mac left. Its images and caches were removed." : out
            }
        } message: {
            Text("Its jobs stop and this Mac's key, images and caches are removed.")
        }
    }
}

struct GeneralPage: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    let act: MenuActions

    var body: some View {
        PageFrame(title: "General") {
            Card {
                HStack {
                    RowText(title: "Open SuperCI at login")
                    Spacer()
                    Toggle("", isOn: $w.atLogin).toggleStyle(OnOff())
                        .onChange(of: w.atLogin) { _, on in
                            do { if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() } } catch { w.said = error.localizedDescription }
                        }
                }
            }
            SectionHead("Software Update")
            Card {
                update
                Divider().padding(.vertical, 12)
                HStack {
                    RowText(title: "Automatic app updates", sub: "Install the host's version when this Mac is idle.")
                    Spacer()
                    Toggle("", isOn: Binding(get: { w.autoUpdate }, set: { setAuto($0) })).toggleStyle(OnOff())
                }
            }
            SectionHead("Background Service")
            Card {
                HStack {
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 7) {
                            Text("SuperCI Host\(model.fresh ? model.status?.version.map { " " + $0 } ?? "" : "")").font(.inter(13, .semibold))
                            Dot(color: model.fresh ? .good : .warn)
                            Text(model.fresh ? "Running" : "Stopped").font(.inter(12, .medium)).foregroundStyle(model.fresh ? Color.good : Color.warn)
                        }
                        Text("Updates itself with your control plane.").font(.inter(11.5)).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if !model.fresh && model.joined { Button(action: act.start) { Label("Start", systemImage: "play.fill") }.buttonStyle(SoftButton(primary: true)) }
                    Button(action: act.showLog) { Label("Show log", systemImage: "terminal") }.buttonStyle(SoftButton())
                }
            }
            HStack {
                Text(w.said.isEmpty ? "The host keeps running when you quit." : w.said).font(.inter(12)).foregroundStyle(.secondary)
                Spacer()
                Button(action: act.quit) { Label("Quit SuperCI", systemImage: "power") }.buttonStyle(SoftButton())
            }.padding(.top, 16)
        }
    }

    /// The app against the host: up to date, a newer one installed (restart it), or one the host runs (it installs
    /// when idle, or once on asking when automatic updates are off; asking can be taken back).
    @ViewBuilder var update: some View {
        let state = AppVersion.state(host: model.fresh ? model.status?.version : nil)
        HStack(spacing: 11) {
            AppTile(size: 34)
            switch state {
            case .restart(let v):
                RowText(title: "SuperCI \(v) installed", sub: "Restart the app. Jobs keep running.")
                Spacer()
                Button("Restart SuperCI") { AppVersion.relaunch() }.buttonStyle(SoftButton(primary: true))
            case .available(let v):
                RowText(title: "SuperCI \(v) available", sub: w.autoUpdate ? "Installs when this Mac is idle." : w.updateAsked ? "Queued · installs when this Mac is idle." : "Automatic updates are off.")
                Spacer()
                if !w.autoUpdate {
                    if w.updateAsked { Button("Cancel") { ask(false) }.buttonStyle(SoftButton()) }
                    else { Button("Update Now") { ask(true) }.buttonStyle(SoftButton(primary: true)) }
                }
            case .current:
                RowText(title: "SuperCI \(AppVersion.running ?? "")", sub: "Up to date.")
                Spacer()
            }
        }
        .animation(.quick, value: state)
    }

    func setAuto(_ on: Bool) {
        do {
            if on { try? FileManager.default.removeItem(at: AppVersion.optOut); ask(false) }
            else { try FileManager.default.createDirectory(at: superciHome, withIntermediateDirectories: true); try Data().write(to: AppVersion.optOut, options: .atomic) }
            w.autoUpdate = on
        } catch { w.said = error.localizedDescription }
    }

    /// Asks the host to install the app once though automatic updates are off (`app-update-once`), or takes it back.
    func ask(_ yes: Bool) {
        if yes { try? FileManager.default.createDirectory(at: superciHome, withIntermediateDirectories: true); FileManager.default.createFile(atPath: AppVersion.once.path, contents: Data()) }
        else { try? FileManager.default.removeItem(at: AppVersion.once) }
        w.updateAsked = FileManager.default.fileExists(atPath: AppVersion.once.path)
    }
}
