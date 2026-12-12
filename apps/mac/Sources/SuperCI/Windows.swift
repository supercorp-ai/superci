// The app's two windows: Settings (superci-host serve's flags) and joining a CI (the code to approve).
import Combine
import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @State var s = Settings.saved
    @State var said = ""
    @State var atLogin = SMAppService.mainApp.status == .enabled
    @State var leaving = false

    private let mac = Resources.machine
    @State private var freeGB = HostProgram.status().0?.room?.free_disk_gb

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
            if !s.valid {
                Label("Raise the total or lower the limit per job before saving.", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.orange)
            } else {
                Text("\(plan.jobs) default \(plan.jobs == 1 ? "job" : "jobs") at once · \(plan.standard.cpus) CPUs and \(plan.standard.memoryGB) GB per job")
                    .fontWeight(.medium).foregroundStyle(.primary)
                Text("At this size · \(plan.jobs * plan.standard.cpus) CPUs, \(plan.jobs * plan.standard.memoryGB) GB memory, \(plan.jobs * s.diskGB) GB disk")
                Text("At most · \(peak.cpus) CPUs, \(peak.memoryGB) GB memory, \(plan.slots * s.diskGB) GB disk across all jobs")
                if plan.slots == 0 {
                    Text("Free at least \(s.diskGB + 10) GB to start a job.").foregroundStyle(.orange)
                }
                if peak.cpus == mac.cpus || peak.memoryGB == mac.memoryGB {
                    Label("Using all CPUs or memory can slow down this Mac and its jobs.", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                } else {
                    Text("At least \(mac.cpus - peak.cpus) CPUs and \(mac.memoryGB - peak.memoryGB) GB left for this Mac.")
                }
                if s.cpus < 4 {
                    Text("Default jobs will run with fewer than 4 CPUs.").foregroundStyle(.orange)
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
                Text(said).foregroundStyle(.secondary).font(.caption).lineLimit(3)
                Spacer()
                Button("Save") { save() }.keyboardShortcut(.defaultAction).disabled(!s.valid || s == Settings.saved)
            }.padding().background(.bar)
        }
        .frame(width: 510, height: min(750, (NSScreen.main?.visibleFrame.height ?? 800) - 60))
        .onChange(of: s) { _, _ in said = "" }
        .onReceive(Timer.publish(every: 5, on: .main, in: .common).autoconnect()) { _ in
            freeGB = HostProgram.status().0?.room?.free_disk_gb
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
            Section("All jobs together") {
                budget("CPUs", $s.total.cpus, 1...mac.cpus)
                budget("Memory", $s.total.memoryGB, 2...mac.memoryGB, unit: " GB")
                Stepper("Jobs at once: \(s.jobs)", value: $s.jobs, in: 1...16)
            }
            Section {
                Stepper("CPUs: \(s.cpus)", value: $s.cpus, in: 1...mac.cpus)
                Stepper("Memory: \(s.memoryGB) GB", value: $s.memoryGB, in: 2...mac.memoryGB)
                Stepper("Disk: \(s.diskGB) GB", value: $s.diskGB, in: 20...1000, step: 10)
            } header: {
                Text("Maximum per job")
            } footer: {
                preview
            }
            Section {
                Picker("macOS jobs", selection: $s.macosJobs) {
                    Text("None").tag(0)
                    Text("1").tag(1)
                    Text("2").tag(2)
                }.pickerStyle(.segmented)
                Picker("Linux image", selection: $s.slim) {
                    Text("Full, like GitHub · about 45 GB").tag(false)
                    Text("Slim, fewer tools · about 3 GB").tag(true)
                }
            } footer: {
                Text("macOS jobs need about 60 GB while their image is made; Apple allows two at once.").foregroundStyle(.secondary).font(.caption)
            }
            Section {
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
