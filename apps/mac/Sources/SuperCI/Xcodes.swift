// The Xcodes of this Mac: those it has, those jobs ask for that it lacks, and the window that helps to get one. Apple
// gives an Xcode to a person who signs in: that is done in their own browser, on Apple's site, and nothing of it is seen
// here. This app opens the right download, finds the file once it is there, and has superci-host check that Apple signed
// it and put it in Applications beside the others.
import AppKit
import SwiftUI
import UserNotifications

/// A job that waits for an Xcode, or that this Mac stopped for want of one.
struct HeldJob: Decodable, Equatable { let repo: String?; let name: String? }

/// An Xcode jobs ask for that this Mac lacks, as its control plane said it a minute ago at most.
struct WantedXcode: Decodable, Equatable {
    let version: String
    let went_week: Int?
    let waiting: [HeldJob]?
    let stopped: [HeldJob]?
    let runner: String?

    /// What it holds up: "2 jobs waiting · 1 job stopped · 8 jobs ran elsewhere this week".
    var held: String {
        [((waiting ?? []).count, "waiting"), ((stopped ?? []).count, "stopped"), (went_week ?? 0, "ran elsewhere this week")]
            .filter { $0.0 > 0 }.map { "\(jobsSaid($0.0)) \($0.1)" }.joined(separator: " · ")
    }
    /// Whether a job is held up by it now (one that went elsewhere is not).
    var pressing: Bool { !(waiting ?? []).isEmpty || !(stopped ?? []).isEmpty }
}

func jobsSaid(_ n: Int) -> String { "\(n) job\(n == 1 ? "" : "s")" }
/// What the button says that runs them again.
func runStopped(_ n: Int) -> String { n == 1 ? "Run the stopped job" : "Run the \(n) stopped jobs" }

/// An Xcode other Macs of the CI have and this one has not: jobs that name no number stay on the one before for it.
struct BehindXcode: Decodable, Equatable {
    let version: String
    let on: [String]?
    let stays: String?

    var said: String {
        let on = on ?? []
        let who = on.count == 1 ? "\(on[0]) has it" : on.count > 1 ? "\(on.count) Macs have it" : "Another Mac has it"
        return stays.map { "\(who). Jobs that name no number stay on \($0) until this Mac has it too." } ?? "\(who)."
    }
}

struct XcodeHere: Decodable, Equatable { let version: String; let at: String }

struct Xcodes: Decodable, Equatable {
    let here: [XcodeHere]?
    let wanted: [WantedXcode]?
    var behind: [BehindXcode]? = nil

    /// Those other Macs have that no job here is held up for: a quiet line each.
    var late: [BehindXcode] {
        var all: [BehindXcode] = []
        for b in behind ?? [] where self.on(b.version) == nil && !missing.contains(where: { $0.version == b.version }) && !all.contains(where: { $0.version == b.version }) { all.append(b) }
        return all
    }

    /// The one here that is what is asked for: that very one, or for a major version alone ("27", as xcode-27 asks) the
    /// newest of it that is no beta.
    func on(_ version: String) -> String? {
        let all = (here ?? []).map(\.version)
        if all.contains(version) { return version }
        guard !version.contains(".") else { return nil }
        return all.filter { !$0.contains("_") && $0.split(separator: ".").first.map(String.init) == version }.max { $0.compare($1, options: .numeric) == .orderedAscending }
    }

    /// Those jobs ask for and this Mac has not, each once (this Mac may be in several workspaces).
    var missing: [WantedXcode] { each { on($0.version) == nil } }
    /// Those it has now (put in Applications by any way), with jobs it stopped before that are still to be run again.
    var ready: [WantedXcode] { each { on($0.version) != nil && !($0.stopped ?? []).isEmpty } }

    private func each(_ which: (WantedXcode) -> Bool) -> [WantedXcode] {
        var all: [WantedXcode] = []
        for w in wanted ?? [] where which(w) {
            if let i = all.firstIndex(where: { $0.version == w.version }) {
                let a = all[i]
                all[i] = WantedXcode(version: a.version, went_week: (a.went_week ?? 0) + (w.went_week ?? 0), waiting: (a.waiting ?? []) + (w.waiting ?? []), stopped: (a.stopped ?? []) + (w.stopped ?? []), runner: a.runner)
            } else { all.append(w) }
        }
        return all
    }
    /// None here, and none asked for yet.
    var first: Bool { (here ?? []).isEmpty && missing.isEmpty }
    /// Jobs this Mac stopped for want of one it has now.
    func stopped(_ version: String) -> Int { (wanted ?? []).filter { $0.version == version }.reduce(0) { $0 + ($1.stopped ?? []).count } }
}

/// One of Apple's, from the list on superci.dev: where its file is, how large it is, and the macOS it needs.
struct XcodeRelease: Decodable, Equatable {
    let version: String
    let bytes: Int?
    let macos: String?
    let url: String?
    /// The App Store has this very one now.
    let store: Bool?

    /// "2.9 GB from Apple", and the macOS it needs where this Mac's is older.
    func words(own: String) -> String {
        if let m = macos, m.compare(own, options: .numeric) == .orderedDescending { return "Needs macOS \(m) or newer. This Mac has \(own): update it first." }
        if store == true { return "It is in the App Store." }
        return (bytes.map { String(format: "%.1f GB. ", Double($0) / 1e9) } ?? "") + "Apple asks you to sign in with your Apple Account."
    }
    func tooNew(own: String) -> Bool { macos.map { $0.compare(own, options: .numeric) == .orderedDescending } ?? false }
}

enum XcodeList {
    static let list = URL(string: ProcessInfo.processInfo.environment["SUPERCI_XCODES"] ?? "https://superci.dev/xcodes.json")!
    static func page(_ version: String) -> URL { URL(string: "https://superci.dev/xcode/\(version)")! }
    static let store = URL(string: "macappstore://apps.apple.com/app/id497799835")!

    /// A version as a link or a label may say it, and nothing else.
    static func valid(_ v: String) -> Bool { v.range(of: #"^[0-9][a-z0-9._]{0,19}$"#, options: .regularExpression) != nil }

    static func release(_ version: String) async -> XcodeRelease? {
        struct All: Decodable { let xcodes: [XcodeRelease] }
        guard let (data, _) = try? await URLSession.shared.data(for: URLRequest(url: list, timeoutInterval: 8)), let all = try? JSONDecoder().decode(All.self, from: data) else { return nil }
        return find(version, in: all.xcodes)
    }
    /// The one of that version; of a major version alone, the newest release.
    static func find(_ version: String, in all: [XcodeRelease]) -> XcodeRelease? {
        if let x = all.first(where: { $0.version == version }) { return x }
        guard !version.contains(".") else { return nil }
        return all.filter { !$0.version.contains("_") && $0.version.split(separator: ".").first.map(String.init) == version }.max { $0.version.compare($1.version, options: .numeric) == .orderedAscending }
    }

    /// Whether a file's name is Apple's for that version: Xcode_26.3.xip, Xcode_26.3_Apple_silicon.xip, or the same
    /// downloaded twice (Xcode_26.3 (1).xip). (Apple's file of 27.0 says 27.)
    static func isFile(_ name: String, of version: String) -> Bool {
        if version.hasSuffix(".0"), isFile(name, of: String(version.dropLast(2))) { return true }
        guard name.hasPrefix("Xcode_\(version)"), name.lowercased().hasSuffix(".xip") else { return false }
        let rest = name.dropFirst("Xcode_\(version)".count).dropLast(4)
        // (26.3 is not 26.31 or 26.3.1, nor a beta of 26.3.)
        return !(rest.first?.isNumber ?? false) && !rest.hasPrefix(".") && !(rest.lowercased().hasPrefix("_beta"))
    }

    /// The download, once it is whole: its size is Apple's, or it is large and written no more (a browser gives one
    /// still coming another name, or an empty file). Safari may have unpacked it already: then the app itself.
    static func found(_ version: String, bytes: Int?, in folder: URL) -> URL? {
        let all = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.fileSizeKey, .contentModificationDateKey])) ?? []
        for f in all where isFile(f.lastPathComponent, of: version) {
            let v = try? f.resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey])
            let size = v?.fileSize ?? 0
            if let bytes, size == bytes { return f }
            if size > 500_000_000, let t = v?.contentModificationDate, Date().timeIntervalSince(t) > 5 { return f }
        }
        let number = version.split(separator: "_").first.map(String.init) ?? version
        return all.first { f in
            guard f.pathExtension == "app", f.lastPathComponent.hasPrefix("Xcode"), let p = NSDictionary(contentsOf: f.appendingPathComponent("Contents/version.plist")) else { return false }
            return p["CFBundleShortVersionString"] as? String == number && FileManager.default.fileExists(atPath: f.appendingPathComponent("Contents/Developer/usr/bin/xcodebuild").path)
        }
    }
}

extension HostProgram {
    /// Runs superci-host with these words, each line it says given as it comes; then whether it went well.
    static func follow(_ args: [String], line: @escaping (String) -> Void, done: @escaping (Bool, String) -> Void) {
        guard let program = hostProgram else { done(false, "superci-host is missing from this app."); return }
        let p = Process(), out = Pipe()
        p.executableURL = program
        p.arguments = args + ["--folder=\(hostFolder.path)"]
        p.standardOutput = out
        p.standardError = out
        DispatchQueue.global().async {
            do { try p.run() } catch { DispatchQueue.main.async { done(false, error.localizedDescription) }; return }
            var last = "", rest = Data()
            while true {
                let more = out.fileHandleForReading.availableData
                if more.isEmpty { break }
                rest.append(more)
                while let n = rest.firstIndex(of: 10) {
                    let said = String(decoding: rest[rest.startIndex..<n], as: UTF8.self)
                    rest = Data(rest[rest.index(after: n)...])
                    last = said
                    DispatchQueue.main.async { line(said) }
                }
            }
            if !rest.isEmpty { last = String(decoding: rest, as: UTF8.self) }
            p.waitUntilExit()
            let ok = p.terminationStatus == 0
            DispatchQueue.main.async { done(ok, last) }
        }
    }
}

/// How far getting one is.
final class GuideModel: ObservableObject {
    enum Phase: Equatable { case start, looking, adding(String), done, failed(String) }

    let version: String
    @Published var phase = Phase.start
    @Published var release: XcodeRelease?
    @Published var file: URL?
    /// What running its stopped jobs again came to.
    @Published var again: String?
    @Published var asking = false
    let downloads: URL
    static let own = { let v = ProcessInfo.processInfo.operatingSystemVersion; return "\(v.majorVersion).\(v.minorVersion)" + (v.patchVersion > 0 ? ".\(v.patchVersion)" : "") }()

    init(_ version: String, downloads: URL = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Downloads")) { self.version = version; self.downloads = downloads }

    /// The version whose file is looked for: a major version alone stands for the newest of it.
    var exact: String { release?.version ?? version }
    var tooNew: Bool { release?.tooNew(own: Self.own) ?? false }

    @MainActor func load() async { if release == nil { release = await XcodeList.release(version) } }

    /// Apple's page opened: the file itself (the browser asks for the sign-in), the App Store, or our page of it.
    func open() {
        let to = release?.store == true ? XcodeList.store : release?.url.flatMap(URL.init(string:)) ?? XcodeList.page(version)
        NSWorkspace.shared.open(to)
        if release?.store != true { phase = .looking }
    }

    /// Looks into Downloads (macOS asks the first time whether it may).
    func look() {
        guard phase == .looking else { return }
        let (v, bytes, folder) = (exact, release?.bytes, downloads)
        DispatchQueue.global().async {
            guard let f = XcodeList.found(v, bytes: bytes, in: folder) else { return }
            DispatchQueue.main.async { if self.phase == .looking { self.add(f) } }
        }
    }

    func add(_ f: URL) {
        if case .adding = phase { return }
        file = f
        phase = .adding("Reading \(f.lastPathComponent)…")
        HostProgram.follow(["xcodes", "add", f.path], line: { self.phase = .adding($0) }, done: { ok, said in self.phase = ok ? .done : .failed(said) })
    }

    func retry() {
        asking = true
        HostProgram.follow(["xcodes", "retry", version], line: { _ in }, done: { _, said in self.asking = false; self.again = said })
    }
}

/// "Get Xcode 26.3": download it from Apple, have it found or drop it here, and it is put in Applications.
struct XcodeGuide: View {
    @ObservedObject var g: GuideModel
    @ObservedObject var model: MenuModel
    let close: () -> Void
    let timer = Timer.publish(every: 2, on: .main, in: .common).autoconnect()
    @Kept private var over = false

    /// It is in Applications, by whatever way it came there: the same as done here.
    private var here: String? { model.status?.xcodes.flatMap { $0.on(g.exact) ?? $0.on(g.version) } }
    private var done: Bool { g.phase == .done || here != nil }
    private var stopped: Int { model.status?.xcodes?.stopped(g.version) ?? 0 }
    private var wanted: WantedXcode? { model.status?.xcodes?.missing.first { $0.version == g.version } }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(done ? "Xcode \(here ?? g.exact) is on this Mac" : "Get Xcode \(g.exact)").font(.inter(19, .semibold)).tracking(-0.3).padding(.top, 34)
            Text(done ? "Jobs that need it run here from now on." : why).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.top, 6)
            if done { finished.padding(.top, 20) } else { steps.padding(.top, 20) }
        }
        .padding(.horizontal, 26).padding(.bottom, 22)
        .frame(width: 440, alignment: .leading)
        .background(Color.page)
        .font(.inter(12.5))
        .task { await g.load() }
        .onReceive(timer) { _ in g.look(); model.refresh() }
        .onDrop(of: [.fileURL], isTargeted: $over) { items in
            _ = items.first?.loadObject(ofClass: URL.self) { u, _ in if let u { DispatchQueue.main.async { g.add(u) } } }
            return true
        }
    }

    private var why: String {
        guard let w = wanted, !w.held.isEmpty else { return "Jobs on this Mac use the Xcodes in Applications." }
        return "This Mac lacks it: \(w.held)."
    }

    private var steps: some View {
        VStack(alignment: .leading, spacing: 0) {
            Card {
                step(1, "Download it from Apple", g.release?.words(own: GuideModel.own) ?? "Apple asks you to sign in with your Apple Account.", state: g.phase == .start ? .now : .done) {
                    Button { g.open() } label: { HStack(spacing: 5) { Text(g.release?.store == true ? "App Store" : g.phase == .start ? "Download" : "Again"); Image(systemName: "arrow.up.right") } }
                        .buttonStyle(SoftButton(primary: g.phase == .start && !g.tooNew)).disabled(g.tooNew).opacity(g.tooNew ? 0.5 : 1)
                }
                Divider().padding(.vertical, 12)
                step(2, "SuperCI finds it", found, state: { switch g.phase { case .start: return .later; case .looking: return .now; default: return g.file == nil ? .later : .done } }()) {
                    Button("Choose…", action: choose).buttonStyle(SoftButton()).disabled(adding)
                }
                Divider().padding(.vertical, 12)
                step(3, "It goes in Applications", placed, state: adding ? .now : .later) { EmptyView() }
            }
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(superBlue, lineWidth: over ? 2 : 0))
            if case .failed(let why) = g.phase {
                Label(why, systemImage: "exclamationmark.circle").font(.inter(12)).foregroundStyle(Color.warn).fixedSize(horizontal: false, vertical: true).padding(.top, 12)
            }
            HStack {
                Button("Don't use it on this Mac") { HostProgram.follow(["xcodes", "skip", g.version], line: { _ in }, done: { _, _ in close() }) }.buttonStyle(QuietButton()).disabled(adding)
                Spacer()
                Button(adding ? "Close" : "Later", action: close).buttonStyle(SoftButton())
            }.padding(.top, 16)
        }
    }

    private var adding: Bool { if case .adding = g.phase { return true }; return false }
    private var found: String {
        switch g.phase {
        case .start: return "In Downloads or Applications. Or drop the file here."
        case .looking: return "Looking in Downloads and Applications. Leave this window open, or drop the file here."
        default: return g.file?.lastPathComponent ?? "Or drop the file on this window."
        }
    }
    private var placed: String { if case .adding(let said) = g.phase { return said }; return "Checked first that it is Apple's. As Xcode_\(g.exact).app, beside the others." }

    private var finished: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let said = g.again {
                Label(said, systemImage: "checkmark.circle").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true).padding(.bottom, 14)
            }
            HStack(spacing: 8) {
                if stopped > 0, g.again == nil {
                    Button(g.asking ? "Asking…" : runStopped(stopped)) { g.retry() }.buttonStyle(SoftButton(primary: true)).disabled(g.asking)
                }
                if let f = g.file, FileManager.default.fileExists(atPath: f.path) {
                    Button("Move the download to the Trash") { NSWorkspace.shared.recycle([f]) { _, _ in DispatchQueue.main.async { g.file = nil } } }.buttonStyle(SoftButton())
                }
                Spacer()
                Button("Done", action: close).buttonStyle(SoftButton(primary: stopped == 0 || g.again != nil)).keyboardShortcut(.defaultAction)
            }
        }
    }

    enum StepState { case later, now, done }

    private func step<C: View>(_ n: Int, _ title: String, _ sub: String, state: StepState, @ViewBuilder control: () -> C) -> some View {
        HStack(alignment: .center, spacing: 12) {
            ZStack {
                Circle().fill(state == .now ? AnyShapeStyle(superBlue) : AnyShapeStyle(Color.selection))
                if state == .done { Image(systemName: "checkmark").font(.system(size: 10, weight: .bold)).foregroundStyle(.secondary) }
                else if n == 3, state == .now { Spinner(size: 11) }
                else { Text("\(n)").font(.inter(11.5, .semibold)).foregroundStyle(state == .now ? AnyShapeStyle(.white) : AnyShapeStyle(.secondary)) }
            }.frame(width: 22, height: 22)
            RowText(title: title, sub: sub)
            Spacer(minLength: 12)
            control()
        }
    }

    private func choose() {
        let p = NSOpenPanel()
        p.message = "The file from Apple, such as Xcode_\(g.exact).xip, or an Xcode"
        p.directoryURL = g.downloads
        p.canChooseDirectories = false
        if p.runModal() == .OK, let u = p.url { g.add(u) }
    }
}

/// The Xcodes on the Images page: those this Mac lacks that jobs ask for, then those it has.
struct XcodesCard: View {
    let xcodes: Xcodes?
    let get: (String) -> Void

    var body: some View {
        let missing = xcodes?.missing ?? [], here = xcodes?.here ?? []
        Card {
            ForEach(Array(missing.enumerated()), id: \.offset) { i, w in
                if i > 0 { Divider().padding(.vertical, 10) }
                HStack {
                    RowText(title: "Xcode \(w.version)", sub: "Missing" + (w.held.isEmpty ? "" : " · \(w.held)"))
                    Spacer(minLength: 16)
                    Button("Get it") { get(w.version) }.buttonStyle(SoftButton(primary: w.pressing))
                }
            }
            if !missing.isEmpty { Divider().padding(.vertical, 10) }
            ForEach(xcodes?.late ?? [], id: \.version) { b in
                HStack {
                    RowText(title: "Xcode \(b.version)", sub: b.said)
                    Spacer(minLength: 16)
                    Button("Get it") { get(b.version) }.buttonStyle(SoftButton())
                }
                Divider().padding(.vertical, 10)
            }
            if here.isEmpty {
                HStack {
                    RowText(title: "No Xcode", sub: "macOS jobs run without one. Those that need one go elsewhere, or wait.")
                    Spacer(minLength: 16)
                    if missing.isEmpty { Button("App Store") { NSWorkspace.shared.open(XcodeList.store) }.buttonStyle(SoftButton()) }
                }
            } else {
                RowText(title: "Xcode " + here.map(\.version).joined(separator: ", "), sub: "In Applications. Images on this Mac are made with these.")
            }
        }
    }
}

/// One notification for an Xcode that stopped a job here, and no more of them until its jobs are run again.
enum XcodeNews {
    static let key = "xcodesSaid"

    /// Those to tell of now, and what is remembered as told. (One with nothing stopped any more is forgotten: the next
    /// job it stops is news again.)
    static func due(_ missing: [WantedXcode], told: [String]) -> (say: [WantedXcode], told: [String]) {
        let stopped = missing.filter { !($0.stopped ?? []).isEmpty }
        return (stopped.filter { !told.contains($0.version) }, stopped.map(\.version))
    }

    static func words(_ w: WantedXcode) -> (title: String, body: String) {
        let first = (w.stopped ?? []).first
        let n = (w.stopped ?? []).count
        let what = n == 1 ? [first?.name, first?.repo].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " in ") : jobsSaid(n)
        return ("A job needs Xcode \(w.version)", "This Mac stopped \(what.isEmpty ? jobsSaid(n) : what). Get it, then run \(n == 1 ? "it" : "them") again.")
    }

    static func tell(_ missing: [WantedXcode], defaults: UserDefaults = .standard) {
        let d = due(missing, told: defaults.stringArray(forKey: key) ?? [])
        if d.told != defaults.stringArray(forKey: key) ?? [] { defaults.set(d.told, forKey: key) }
        // (Only an app in a bundle has notifications.)
        guard !d.say.isEmpty, Bundle.main.bundleIdentifier != nil else { return }
        let center = UNUserNotificationCenter.current()
        center.requestAuthorization(options: [.alert, .sound]) { ok, _ in
            guard ok else { return }
            for w in d.say {
                let c = UNMutableNotificationContent()
                (c.title, c.body) = words(w)
                c.userInfo = ["xcode": w.version]
                center.add(UNNotificationRequest(identifier: "xcode-\(w.version)", content: c, trigger: nil))
            }
        }
    }
}
