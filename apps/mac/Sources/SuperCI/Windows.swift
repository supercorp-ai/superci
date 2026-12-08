// The app's two windows: Settings (superci-host serve's flags) and joining a CI (the code to approve).
import Combine
import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @State var s = Settings.saved
    @State var said = ""
    @State var atLogin = SMAppService.mainApp.status == .enabled
    @State var leaving = false

    var body: some View {
        Form {
            Section {
                Stepper("Jobs at once: \(s.jobs)", value: $s.jobs, in: 1...16)
                Stepper("A job's CPUs: \(s.cpus)", value: $s.cpus, in: 1...Settings.halfCPUs)
                Stepper("A job's memory: \(s.memoryGB) GB", value: $s.memoryGB, in: 2...Settings.halfMemoryGB)
                Stepper("A job's disk: \(s.diskGB) GB", value: $s.diskGB, in: 20...1000, step: 10)
            } footer: {
                Text("All jobs together use at most half this Mac's CPUs and memory.").foregroundStyle(.secondary).font(.caption)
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
            HStack {
                Text(said).foregroundStyle(.secondary).font(.caption).lineLimit(3)
                Spacer()
                Button("Save") { save() }.keyboardShortcut(.defaultAction).disabled(s == Settings.saved)
            }
        }
        .formStyle(.grouped)
        .scrollDisabled(true)
        .frame(width: 460, height: 500)
        .confirmationDialog("Leave this CI?", isPresented: $leaving) {
            Button("Leave", role: .destructive) {
                let (ok, out) = HostProgram.run(["delete", "--confirm"])
                said = ok ? "This Mac left its CI: its images and caches are removed." : out
            }
        } message: {
            Text("Its jobs stop, and this Mac's key, images and caches are removed.")
        }
    }

    /// Saved; when it serves already, serving again with them (jobs running go on).
    func save() {
        s.save()
        guard HostProgram.joined else { said = "Saved: used once this Mac joins a CI."; return }
        let (ok, out) = HostProgram.serve(s)
        said = ok ? "Saved: running jobs go on; the next ones get these." : out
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
