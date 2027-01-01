// Pairing this Mac with a workspace, in a compact panel of its own: the control plane's address (the dashboard's
// superci://join link fills it) and this Mac's name; then the code to approve on the dashboard (or with
// `superci hosts approve`), until it is approved, refused, cancelled or expires; then, let in, the one thing that is left
// until its jobs come here, or that nothing is. Pairing another workspace leaves the ones it is in serving.
import AppKit
import SwiftUI

extension Notification.Name {
    /// The dashboard's "Open in SuperCI" while the pairing window is open: its control plane's address.
    static let pairLink = Notification.Name("dev.superci.pairLink")
}

/// What is known of a workspace just joined, at `plane`: what it is called and the first thing left to do there, once it
/// said so (one of an older version says nothing), and whether the image its jobs start from is still being made.
struct JustIn: Equatable {
    /// How long it is waited for to say so.
    static let says = 8.0
    var title: String?
    var left: Lack?
    var said = false
    var making = false

    /// (This Mac is `host` there; else the one at `plane`, as typed: its own address may be another, see `superci-host join`.)
    init(_ s: Status?, plane: String, host: String = "") {
        let at = { (p: String) in p.trimmingCharacters(in: CharacterSet(charactersIn: "/ ")) }
        let ci = (s?.joins ?? []).first { $0.host == host || at($0.plane) == at(plane) }
        title = ci?.name.flatMap { $0.isEmpty ? nil : $0 }
        said = ci?.lacks != nil
        left = ci?.lacks?.first(where: \.bad)
        making = s?.gettingReady == true
    }

    var head: String { title.map { "This Mac is in \($0)" } ?? "This Mac is paired" }
    var now: String { making ? "Its jobs can run here once the image they start from is made. That happens once, by itself, and takes a while." : "Its jobs can run here now." }
}

/// Whether a control plane can be asked for at what was typed, as `superci-host join` takes it: an https address, its
/// `https://` left out as a browser shows it too, or one on this Mac.
func isAddress(_ typed: String) -> Bool {
    let t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    let cut = t.range(of: "://")
    let scheme = cut.map { String(t[..<$0.lowerBound]) }, rest = String(cut.map { t[$0.upperBound...] } ?? t[...])
    let here = ["127.0.0.1", "localhost"].contains(rest.split(omittingEmptySubsequences: false, whereSeparator: { ":/?#".contains($0) }).first.map(String.init) ?? "")
    guard !t.contains(where: \.isWhitespace) else { return false }
    switch scheme {
    case "https": return !rest.isEmpty
    case "http": return here
    case nil: return here || rest.contains(".")
    default: return false
    }
}

/// What this Mac is called in the workspace `superci-host join` ended in, of what that said ("This computer is h1 in office.").
func joinedAs(_ said: String) -> String {
    let words = said.split(separator: " ")
    return said.hasPrefix("This computer is ") && words.count > 3 ? String(words[3]) : ""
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
    /// Since when this Mac is in the workspace it asked for; and what is left to do there, once that is known.
    @Kept var paired: Date?
    @Kept var just: JustIn?
    /// What this Mac is called there.
    @Kept var host = ""
    /// Does what is left (its page in the browser, or this app's own).
    var settle: (Lack) -> Void = { _ in }
    let close: () -> Void
    let timer = Timer.publish(every: 1, on: .main, in: .common).autoconnect()
    @Kept private var now = Date()
    @Environment(\.accessibilityReduceMotion) private var still
    @Kept private var march = false

    var body: some View {
        VStack(spacing: 0) {
            tiles.padding(.top, 30)
            if let just {
                done(just)
            } else if paired != nil {
                Text("This Mac is paired").font(.inter(19, .semibold)).padding(.top, 16)
                HStack(spacing: 7) { Spinner(size: 12); Text("Asking what is left to do…") }.font(.inter(12)).foregroundStyle(.secondary).padding(.top, 10)
            } else if let code {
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
                Text("Paste its address from your dashboard: Providers, Your computers, Add a computer. On SuperCI Cloud, the address of any page of your workspace works.").foregroundStyle(.secondary).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true).padding(.top, 6)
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
                    .disabled(!isAddress(plane) || joining != nil)
                    .opacity(isAddress(plane) ? 1 : 0.5)
                    .padding(.top, 18)
                if !isAddress(plane) {
                    Button("Open SuperCI Cloud ↗") { NSWorkspace.shared.open(URL(string: "https://superci.dev/cloud")!) }.buttonStyle(QuietButton()).padding(.top, 12)
                }
                Button("Cancel") { joining?.terminate(); close() }.buttonStyle(QuietButton()).padding(.top, 12)
            }
        }
        .padding(.horizontal, 26).padding(.bottom, 22)
        .frame(width: 380)
        .background(Color.page)
        .font(.inter(12.5))
        .animation(still ? nil : .float, value: code)
        .animation(still ? nil : .float, value: just)
        .onReceive(NotificationCenter.default.publisher(for: .pairLink)) { n in
            (plane, name) = PairView.linked(plane: plane, name: name, link: n.object as? String, busy: joining != nil || code != nil)
        }
        .onReceive(timer) { t in
            now = t
            if let paired, just == nil {
                let (s, fresh) = HostProgram.status(), known = JustIn(fresh ? s : nil, plane: plane, host: host)
                if known.said || t.timeIntervalSince(paired) > JustIn.says { just = known }
            }
            if joining != nil, let j = HostProgram.joining(), j.plane == plane.trimmingCharacters(in: .whitespaces) { code = j.code; startedMs = j.at_ms }
        }
    }

    /// Let in: the one thing left until its jobs come here, with what does it; or that nothing is.
    @ViewBuilder func done(_ now: JustIn) -> some View {
        Text(now.head).font(.inter(19, .semibold)).multilineTextAlignment(.center).padding(.top, 16)
        if let l = now.left {
            Text("One thing is left to set up.").foregroundStyle(.secondary).padding(.top, 6)
            VStack(alignment: .leading, spacing: 4) {
                Text(l.title).font(.inter(13, .semibold)).fixedSize(horizontal: false, vertical: true)
                Text(l.detail).font(.inter(12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.vertical, 13)
            .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Color.card))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.line))
            .padding(.top, 18)
            if l.way != nil {
                Button { close(); settle(l) } label: { l.label }.buttonStyle(SoftButton(primary: true, wide: true)).keyboardShortcut(.defaultAction).padding(.top, 18)
                Button("Later") { close() }.buttonStyle(QuietButton()).padding(.top, 12)
            } else {
                Button("Done") { close() }.buttonStyle(SoftButton(primary: true, wide: true)).keyboardShortcut(.defaultAction).padding(.top, 18)
            }
        } else {
            Text(now.now).foregroundStyle(.secondary).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true).padding(.top, 6)
            Button("Done") { close() }.buttonStyle(SoftButton(primary: true, wide: true)).keyboardShortcut(.defaultAction).padding(.top, 18)
        }
    }

    /// This Mac and SuperCI, a dashed line between them (moving while it waits).
    var tiles: some View {
        HStack(spacing: 8) {
            RoundedRectangle(cornerRadius: 10, style: .continuous).fill(LinearGradient(colors: [.white, Color(white: 0.86)], startPoint: .top, endPoint: .bottom))
                .overlay(Image(systemName: "apple.logo").font(.system(size: 22)).foregroundStyle(.black))
                .frame(width: 46, height: 46).shadow(color: .black.opacity(0.25), radius: 4, y: 2)
            Line().stroke(Color.secondary.opacity(0.7), style: StrokeStyle(lineWidth: 1, dash: [3, 3], dashPhase: march ? -12 : 0)).frame(width: 52, height: 1)
                // (The line's alone: with `withAnimation`, what the window lays out at that moment would go on moving with it.)
                .animation(still || paired != nil ? nil : .linear(duration: 0.8).repeatForever(autoreverses: false), value: march)
                .onAppear { march = true }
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
            (paired, host) = (Date(), joinedAs(out))
            // (Served already: that serve takes this workspace on.)
            if HostProgram.status().1 { return }
            Task { @MainActor in
                let (served, why) = await Task.detached { HostProgram.serve(Settings.saved) }.value
                if !served { (paired, said) = (nil, why) }
            }
        }
    }
}

extension HostProgram {
    /// This Mac's name, as Sharing says it.
    static var machineName: String { Host.current().localizedName ?? "" }
}
