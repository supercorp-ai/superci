// Pairing this Mac with a workspace, in a compact panel of its own: the control plane's address (the dashboard's
// superci://join link fills it) and this Mac's name; then the code to approve on the dashboard (or with
// `superci hosts approve`), until it is approved, refused, cancelled or expires. Pairing another workspace leaves the
// ones it is in serving.
import AppKit
import SwiftUI

extension Notification.Name {
    /// The dashboard's "Open in SuperCI" while the pairing window is open: its control plane's address.
    static let pairLink = Notification.Name("dev.superci.pairLink")
}

struct PairView: View {
    /// What the pairing window holds once a link from the dashboard comes in: the link's control plane, and this
    /// Mac's name if the field is empty. One asking for a code, or showing one, is left as it is.
    static func linked(plane: String, name: String, link: String?, busy: Bool, machine: String = HostProgram.machineName) -> (String, String) {
        guard !busy, let link, !link.isEmpty else { return (plane, name) }
        return (link, name.trimmingCharacters(in: .whitespaces).isEmpty ? machine : name)
    }


    @Kept var plane: String
    @Kept var name = HostProgram.machineName
    @Kept var joining: Process?
    @Kept var code: String?
    @Kept var startedMs: Int?
    @Kept var said = ""
    let close: () -> Void
    let timer = Timer.publish(every: 1, on: .main, in: .common).autoconnect()
    @Kept private var now = Date()
    @Environment(\.accessibilityReduceMotion) private var still
    @Kept private var march = false

    var body: some View {
        VStack(spacing: 0) {
            tiles.padding(.top, 30)
            if let code {
                Text("Approve on your dashboard").font(.inter(19, .semibold)).padding(.top, 16)
                Text("Providers → Your computers, or superci hosts approve.").foregroundStyle(.secondary).padding(.top, 6).multilineTextAlignment(.center)
                HStack {
                    Text(code).font(.system(size: 26, weight: .semibold, design: .monospaced)).textSelection(.enabled).tracking(1)
                    Spacer()
                    Button { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(code, forType: .string) } label: { Label("Copy", systemImage: "doc.on.doc") }.buttonStyle(SoftButton())
                }
                .padding(.horizontal, 16).frame(height: 62)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.card))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.line))
                .padding(.top, 18)
                HStack(spacing: 7) {
                    Spinner(size: 12)
                    Text("Waiting for approval\(left.map { " · expires in \($0)" } ?? "")").monospacedDigit()
                }.font(.inter(12)).foregroundStyle(.secondary).padding(.top, 14)
                Button("Cancel") { joining?.terminate(); close() }.buttonStyle(QuietButton()).padding(.top, 14)
            } else {
                Text("Pair this Mac").font(.inter(19, .semibold)).padding(.top, 16)
                Text("Check the details from your dashboard.").foregroundStyle(.secondary).padding(.top, 6)
                VStack(alignment: .leading, spacing: 6) {
                    Text("Control plane address").font(.inter(12.5, .semibold))
                    field("https://…", $plane)
                    Text("Computer name").font(.inter(12.5, .semibold)).padding(.top, 10)
                    field("This Mac", $name)
                }.padding(.top, 20)
                if !said.isEmpty {
                    Label(said, systemImage: "exclamationmark.circle").font(.inter(12)).foregroundStyle(Color.warn).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10)
                }
                Button { join() } label: { HStack(spacing: 6) { Text(joining == nil ? "Get pairing code" : "Asking…"); Image(systemName: "arrow.right") } }
                    .buttonStyle(SoftButton(primary: true, wide: true)).keyboardShortcut(.defaultAction)
                    .disabled(!plane.trimmingCharacters(in: .whitespaces).hasPrefix("https://") || joining != nil)
                    .opacity(!plane.trimmingCharacters(in: .whitespaces).hasPrefix("https://") ? 0.5 : 1)
                    .padding(.top, 18)
                Button("Cancel") { joining?.terminate(); close() }.buttonStyle(QuietButton()).padding(.top, 12)
            }
        }
        .padding(.horizontal, 26).padding(.bottom, 22)
        .frame(width: 380)
        .background(Color.page)
        .font(.inter(12.5))
        .animation(still ? nil : .float, value: code)
        .onReceive(NotificationCenter.default.publisher(for: .pairLink)) { n in
            (plane, name) = PairView.linked(plane: plane, name: name, link: n.object as? String, busy: joining != nil || code != nil)
        }
        .onReceive(timer) { t in
            now = t
            if joining != nil, let j = HostProgram.joining(), j.plane == plane.trimmingCharacters(in: .whitespaces) { code = j.code; startedMs = j.at_ms }
        }
    }

    /// This Mac and SuperCI, a dashed line between them (moving while it waits).
    var tiles: some View {
        HStack(spacing: 8) {
            RoundedRectangle(cornerRadius: 10, style: .continuous).fill(LinearGradient(colors: [.white, Color(white: 0.86)], startPoint: .top, endPoint: .bottom))
                .overlay(Image(systemName: "apple.logo").font(.system(size: 22)).foregroundStyle(.black))
                .frame(width: 46, height: 46).shadow(color: .black.opacity(0.25), radius: 4, y: 2)
            Line().stroke(Color.secondary.opacity(0.7), style: StrokeStyle(lineWidth: 1, dash: [3, 3], dashPhase: march ? -12 : 0)).frame(width: 52, height: 1)
                .onAppear { if !still { withAnimation(.linear(duration: 0.8).repeatForever(autoreverses: false)) { march = true } } }
            AppTile(size: 46)
        }
    }

    struct Line: Shape { func path(in r: CGRect) -> Path { var p = Path(); p.move(to: CGPoint(x: r.minX, y: r.midY)); p.addLine(to: CGPoint(x: r.maxX, y: r.midY)); return p } }

    func field(_ prompt: String, _ text: Binding<String>) -> some View {
        TextField("", text: text, prompt: Text(prompt)).textFieldStyle(.plain)
            .padding(.horizontal, 11).frame(height: 32)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.card))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.line))
    }

    /// The code's time left (it lasts ten minutes), as m:ss.
    var left: String? {
        guard let at = startedMs else { return nil }
        let s = max(0, (at + 600_000 - Int(now.timeIntervalSince1970 * 1000)) / 1000)
        return "\(s / 60):\(String(format: "%02d", s % 60))"
    }

    func join() {
        said = ""
        // (What a Mac starts with, kept before it is in any workspace: see `Settings.load`.)
        if !HostProgram.joined { Settings.saved.save() }
        joining = HostProgram.join(plane: plane.trimmingCharacters(in: .whitespaces), name: name) { ok, out in
            joining = nil
            code = nil
            guard ok else { said = out; return }
            // (Served already: that serve takes this workspace on.)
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
