// The app's two windows: Settings (superci-host serve's flags) and joining a CI (the code to approve).
import Combine
import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @State var s = Settings.saved
    @State var said = ""
    @State var atLogin = SMAppService.mainApp.status == .enabled
    @State var leaving = false
    private static let optOut = superciHome.appendingPathComponent("no-app-updates")
    @State private var autoUpdate = !FileManager.default.fileExists(atPath: SettingsView.optOut.path)

    private let mac = Resources.machine
    @State private var host = HostProgram.status()
    private var freeGB: Int? { host.1 ? host.0?.room?.free_disk_gb : nil }

    private func budget(_ label: String, _ amount: Binding<Int>, _ range: ClosedRange<Int>, unit: String = "") -> some View {
        let n = amount.wrappedValue
        let limit = range.upperBound
        return Stepper(value: amount, in: range) {
            HStack {
                Text(label)
                Spacer()
                Text("\(n) of \(limit)\(unit)").monospacedDigit()
                Text("\((n * 100 + limit / 2) / limit)%").foregroundStyle(.secondary).monospacedDigit().frame(width: 46, alignment: .trailing)
            }
        }
    }

    private var preview: some View {
        let plan = s.capacity(freeGB: freeGB)
        let peak = plan.peak
        return VStack(alignment: .leading, spacing: 5) {
            if !(14...16000).contains(s.totalDiskGB) {
                Label("Choose between 14 and 16,000 GB for job disks.", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
            } else if !s.valid {
                Label("Raise the total or lower the per-job limit in Advanced limits.", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
            } else {
                Text("GitHub Linux jobs at once after saving").fontWeight(.medium).foregroundStyle(.primary)
                Text("Public · \(plan.githubJobs(publicRepo: true)) at 4 CPUs and up to 16 GB each")
                Text("Private · \(plan.githubJobs(publicRepo: false)) at 2 CPUs and up to 8 GB each")
                if plan.slots > 0 && plan.githubJobs(publicRepo: true) == 0 {
                    if mac.cpus >= 4 && mac.memoryGB >= 16 {
                        Button("Allow public jobs at 4 CPUs and 16 GB") { s.allowPublicJob(on: mac) }
                            .buttonStyle(.link)
                            .help("Raise the total and per-job limits as needed. Review them before saving.")
                    } else {
                        Text("Public jobs need more resources than this Mac has.").foregroundStyle(.orange)
                    }
                }
                Text("Jobs can use up to \(peak.cpus) CPUs and \(peak.memoryGB) GB of memory.")
                Text("Disks grow as needed. Images and caches are separate.")
                if let freeGB {
                    Text("With 10 GB kept free, disks can use up to \(min(s.totalDiskGB, max(0, freeGB - 10))) GB in total.")
                }
                if s.macosJobs > 0 {
                    Text("Each macOS job counts as 100 GB toward the disk limit.")
                        .foregroundStyle(s.totalDiskGB < 100 ? Color.orange : Color.secondary)
                }
                if plan.slots == 0 {
                    Text("Free at least \(s.linuxDiskGB + 10) GB to start a Linux job.").foregroundStyle(.orange)
                }
                if peak.cpus == mac.cpus || peak.memoryGB == mac.memoryGB {
                    Label("Using all CPUs or memory can slow down this Mac and its jobs.", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                } else {
                    Text("At least \(mac.cpus - peak.cpus) CPUs and \(mac.memoryGB - peak.memoryGB) GB left for this Mac.")
                }
            }
        }
        .font(.callout).monospacedDigit().fixedSize(horizontal: false, vertical: true)
    }

    var body: some View {
        VStack(spacing: 0) {
            settings
            Divider()
            HStack {
                Text(said.isEmpty ? versions(host: host.1 ? host.0?.version : nil) : said).foregroundStyle(.secondary).font(.caption).lineLimit(3)
                Spacer()
                Button("Save") { save() }.keyboardShortcut(.defaultAction).disabled(!s.valid || (s == Settings.saved && host.0?.room?.github_sizing == true))
            }.padding().background(.bar)
        }
        .frame(width: 510, height: min(775, (NSScreen.main?.visibleFrame.height ?? 800) - 60))
        .onChange(of: s) { _, _ in said = "" }
        .onReceive(Timer.publish(every: 5, on: .main, in: .common).autoconnect()) { _ in
            host = HostProgram.status()
        }
        .confirmationDialog("Leave this CI?", isPresented: $leaving) {
            Button("Leave", role: .destructive) {
                let (ok, out) = HostProgram.run(["delete", "--confirm"])
                said = ok ? "This Mac left its CI. Its images and caches were removed." : out
            }
        } message: {
            Text("Its jobs stop and this Mac's key, images and caches are removed.")
        }
    }

    private var settings: some View {
        Form {
            Section {
                budget("CPUs", $s.total.cpus, 1...mac.cpus)
                budget("Memory", $s.total.memoryGB, 2...mac.memoryGB, unit: " GB")
                Stepper(value: $s.totalDiskGB, in: 14...16000, step: 10) {
                    HStack {
                        Text("Disk for jobs")
                        Spacer()
                        if let freeGB { Text("\(freeGB) GB free").foregroundStyle(.secondary) }
                        TextField("Disk for jobs in GB", value: $s.totalDiskGB, format: .number.grouping(.never))
                            .labelsHidden().multilineTextAlignment(.trailing).frame(width: 65).textFieldStyle(.roundedBorder)
                        Text("GB")
                    }
                }
            } header: {
                Text("All jobs together")
            } footer: {
                preview
            }
            Section {
                DisclosureGroup("Advanced limits") {
                    Stepper("Jobs at once: \(s.jobs)", value: $s.jobs, in: 1...16)
                    Stepper("CPUs per job: \(s.cpus)", value: $s.cpus, in: 1...mac.cpus)
                    Stepper("Memory per job: \(s.memoryGB) GB", value: $s.memoryGB, in: 2...mac.memoryGB)
                    Stepper("Linux disk per job: \(s.diskGB) GB", value: $s.diskGB, in: 14...1000)
                }
            }
            Section {
                Picker("macOS jobs", selection: $s.macosJobs) {
                    Text("None").tag(0)
                    Text("1").tag(1)
                    Text("2").tag(2)
                }.pickerStyle(.segmented)
                Picker("Linux image", selection: $s.slim) {
                    Text("Full, like GitHub · about 32 GB").tag(false)
                    Text("Slim, fewer tools · about 3 GB").tag(true)
                }
                Toggle("x64 Linux jobs too, run by Rosetta", isOn: $s.x64Jobs)
            } footer: {
                Text("Creating the macOS image needs about 60 GB. Apple allows two VMs. x64 jobs need the Linux image again, built for x64.").foregroundStyle(.secondary).font(.caption)
            }
            Section {
                Picker("Caches and artifacts", selection: $s.cacheGB) {
                    Text("Automatic").tag(0)
                    ForEach([10, 25, 50, 100, 250], id: \.self) { Text("Up to \($0) GB").tag($0) }
                }
            } footer: {
                Text("Automatic: up to half the free disk, always leaving 30 GB free.").foregroundStyle(.secondary).font(.caption)
            }
            Section {
                Toggle("Update the app with the host", isOn: Binding(get: { autoUpdate }, set: { enabled in
                    do {
                        if enabled { try FileManager.default.removeItem(at: Self.optOut) }
                        else {
                            try FileManager.default.createDirectory(at: superciHome, withIntermediateDirectories: true)
                            try Data().write(to: Self.optOut, options: .atomic)
                        }
                        autoUpdate = enabled
                    } catch { said = error.localizedDescription }
                }))
                Toggle("Open SuperCI when you log in", isOn: $atLogin).onChange(of: atLogin) { _, on in
                    do { if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() } } catch { said = error.localizedDescription }
                }
                if HostProgram.joined {
                    Button("Leave this CI…", role: .destructive) { leaving = true }
                }
            }
        }
        .formStyle(.grouped)
    }

    /// Saved; when it serves already, serving again with them (jobs running go on).
    func save() {
        guard s.valid else { return }
        if HostProgram.joined {
            let (ok, out) = HostProgram.serve(s)
            guard ok else { said = out; return }
        }
        s.save()
        said = "Saved. The new limits apply to future jobs."
    }
}

struct JoinView: View {
    @State var plane: String
    @State var name = HostProgram.machineName
    @State var joining: Process?
    @State var code: String?
    @State var said = ""
    let close: () -> Void
    let timer = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let code {
                Text("Approve this code on the dashboard (Providers → Your own computer), or with `superci hosts approve`.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Text(code).font(.system(size: 30, weight: .semibold, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity).padding(.vertical, 12).background(.quaternary, in: RoundedRectangle(cornerRadius: 10))
                Text("Waiting for its approval…").foregroundStyle(.secondary).frame(maxWidth: .infinity)
                HStack { Spacer(); Button("Cancel") { joining?.terminate(); close() } }
            } else {
                Text("Paste the control plane's address from its dashboard: Providers → Your own computer.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Form {
                    TextField("Control plane", text: $plane, prompt: Text("https://…"))
                    TextField("Name", text: $name)
                }
                if !said.isEmpty { Text(said).foregroundStyle(.orange).font(.caption).fixedSize(horizontal: false, vertical: true) }
                HStack { Spacer(); Button("Cancel") { close() }; Button("Join") { join() }.keyboardShortcut(.defaultAction).disabled(!plane.hasPrefix("https://") || joining != nil) }
            }
        }
        .padding(20)
        .frame(width: 420)
        .onReceive(timer) { _ in
            if joining != nil, let j = HostProgram.joining(), j.plane == plane.trimmingCharacters(in: .whitespaces) { code = j.code }
        }
    }

    func join() {
        said = ""
        joining = HostProgram.join(plane: plane.trimmingCharacters(in: .whitespaces), name: name) { ok, out in
            joining = nil
            code = nil
            guard ok else { said = out; return }
            // (Served already: that serve takes this CI on.)
            if HostProgram.status().1 { close(); return }
            let (served, why) = HostProgram.serve(Settings.saved)
            if served { close() } else { said = why }
        }
    }
}

extension HostProgram {
    /// This Mac's name, as Sharing says it.
    static var machineName: String { Host.current().localizedName ?? "" }
}
