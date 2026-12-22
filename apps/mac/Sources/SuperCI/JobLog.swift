// A job's log in the window, as the dashboard's job page: its steps, each with how it went, its time and its lines,
// to open, search and copy; followed as they are written while the job runs. Read from what superci-host keeps
// (`steps.json` and `log.txt`: in a running job's folder, then beside its console). A job kept before it did so has
// its console alone.
import AppKit
import SwiftUI

/// The job a log is of: what its row said, and where its log is.
struct LogOf: Equatable {
    let title: String
    let sub: String
    /// How it went; none while it runs.
    var result: RecentJob.Result?
    var run: URL?
    /// Its steps' folder, and its console once it has ended.
    let steps: URL
    var console: URL?
    var startedMs: Int?

    static func ended(_ j: RecentJob, now: Date = Date()) -> LogOf {
        let when = RelativeDateTimeFormatter().localizedString(for: j.started, relativeTo: now)
        return LogOf(title: j.name, sub: [j.source, j.seconds.map(took), when].compactMap { $0 }.joined(separator: " · "), result: j.result, run: j.run,
                     steps: j.id.deletingPathExtension().appendingPathExtension("steps"), console: j.id)
    }
    /// (None from a host that keeps no steps of a running job.)
    static func running(_ j: Job) -> LogOf? {
        guard let steps = j.steps else { return nil }
        return LogOf(title: j.title?.isEmpty == false ? j.title! : j.name, sub: j.repo ?? "", steps: URL(fileURLWithPath: steps), startedMs: j.started_ms)
    }
}

/// One of a job's steps: its name, how it went, its time and where its lines are in the job's.
struct LogStep: Decodable, Equatable {
    let name: String
    /// `success`, `failure`, `cancelled`, `skipped`, `running`; `console`: what the job's machine said.
    let state: String
    let ms: Int?
    let from: Int
    let to: Int
    var time: String { ms.map { $0 < 950 ? String(format: "%.1fs", Double(max(50, $0)) / 1000) : took(($0 + 500) / 1000) } ?? "" }
}

/// A line of a step: its number, its time (hh:mm:ss), what it is, and its text by its colours.
struct LogLine: Equatable {
    enum Kind { case plain, group, error, warning, notice, command }
    struct Piece: Equatable { var text: String; var color: Int?; var bold = false }
    let n: Int
    let time: String
    let kind: Kind
    let pieces: [Piece]
    var text: String { pieces.map(\.text).joined() }

    init(_ n: Int, _ raw: Substring) {
        self.n = n
        var rest: Substring
        (time, rest) = LogLine.split(raw)
        var kind = Kind.plain
        for (mark, k) in [("##[group]", Kind.group), ("##[error]", .error), ("##[warning]", .warning), ("##[notice]", .notice), ("[command]", .command)] where rest.hasPrefix(mark) {
            (kind, rest) = (k, rest.dropFirst(mark.count))
            break
        }
        self.kind = kind
        pieces = LogLine.colours(rest)
    }

    /// Its time, when it begins with one as GitHub's runner writes it, and the rest.
    static func split(_ raw: Substring) -> (String, Substring) {
        let head = raw.utf8.prefix(20)
        guard head.count == 20, head.prefix(4).allSatisfy({ 48...57 ~= $0 }), head.dropFirst(4).first == 45, head.dropFirst(10).first == 84,
              let z = raw.utf8.prefix(40).firstIndex(of: 90) else { return ("", raw) }
        let when = raw[raw.utf8.index(raw.startIndex, offsetBy: 11)..<raw.utf8.index(raw.startIndex, offsetBy: 19)]
        return (String(when), raw[raw.utf8.index(after: z)...].dropFirst())
    }

    /// Its text by its colours (SGR: bold, the terminal's eight); every other control left out.
    static func colours(_ s: Substring) -> [Piece] {
        var out = [Piece(text: "", color: nil)]
        var i = s.unicodeScalars.startIndex
        let u = s.unicodeScalars
        while i < u.endIndex {
            let c = u[i]
            i = u.index(after: i)
            if c == "\u{1b}", i < u.endIndex, u[i] == "[" {
                i = u.index(after: i)
                var code = "", end: Unicode.Scalar = " "
                while i < u.endIndex { let n = u[i]; i = u.index(after: i); if n.properties.isAlphabetic { end = n; break }; code.unicodeScalars.append(n) }
                guard end == "m" else { continue }
                var p = Piece(text: "", color: out.last!.color, bold: out.last!.bold)
                var codes = code.split(separator: ";", omittingEmptySubsequences: false).map { Int($0) ?? 0 }[...]
                while let n = codes.popFirst() {
                    switch n {
                    case 0: p = Piece(text: "", color: nil)
                    case 1: p.bold = true
                    case 22: p.bold = false
                    case 30...37: p.color = n - 30
                    case 90...97: p.color = n - 90
                    case 39: p.color = nil
                    // (One of 256, or its own: not the terminal's eight, so the line's own colour.)
                    case 38, 48: codes = codes.dropFirst(codes.first == 5 ? 2 : 4)
                    default: break
                    }
                }
                out.append(p)
            } else if c == "\t" || c.properties.generalCategory != .control { out[out.count - 1].text.unicodeScalars.append(c) }
        }
        return out.filter { !$0.text.isEmpty }
    }
}

/// Reads a job's steps and their lines.
enum JobLogFile {
    /// The most lines a step shows (its last): the file has them all.
    static let shown = 5000
    private struct Told: Decodable { let steps: [LogStep]; let cut: Bool? }

    static func steps(_ of: LogOf) -> [LogStep] {
        let told = (try? Data(contentsOf: of.steps.appendingPathComponent("steps.json"))).flatMap { try? JSONDecoder().decode(Told.self, from: $0) }
        var steps = told?.steps ?? []
        if let c = of.console, let size = (try? FileManager.default.attributesOfItem(atPath: c.path))?[.size] as? Int {
            steps.append(LogStep(name: "Machine", state: "console", ms: nil, from: 0, to: size))
        }
        return steps
    }

    /// A step's text as it was written.
    static func text(_ of: LogOf, _ s: LogStep) -> String {
        guard let file = s.state == "console" ? of.console : of.steps.appendingPathComponent("log.txt"), let h = try? FileHandle(forReadingFrom: file) else { return "" }
        defer { try? h.close() }
        try? h.seek(toOffset: UInt64(s.from))
        let t = String(decoding: (try? h.read(upToCount: max(0, s.to - s.from))) ?? Data(), as: UTF8.self)
        return t.hasPrefix("\u{feff}") ? String(t.dropFirst()) : t
    }

    /// Its lines, the last `shown`, and how many before them are left out.
    static func lines(_ of: LogOf, _ s: LogStep) -> (lines: [LogLine], left: Int) {
        let all = text(of, s).split(omittingEmptySubsequences: false, whereSeparator: \.isNewline).filter { !LogLine.split($0).1.hasPrefix("##[endgroup]") }
        let kept = all.last?.isEmpty == true ? all.dropLast() : all[...]
        let left = max(0, kept.count - shown)
        return (kept.dropFirst(left).enumerated().map { LogLine(left + $0.offset + 1, $0.element) }, left)
    }
}

/// What the log's page keeps: the steps, which are open, the lines read, what is looked for.
@MainActor final class JobLogModel: ObservableObject {
    let of: LogOf
    @Published var steps: [LogStep] = []
    @Published var open: Set<Int> = []
    @Published var lines: [Int: (lines: [LogLine], left: Int)] = [:]
    @Published var find = "" { didSet { if !find.isEmpty { read(Array(steps.indices)) } } }
    @Published var read = false
    private var size: [Int: Int] = [:]
    /// Steps the person opened or closed: not opened or closed for them again.
    private var touched: Set<Int> = []

    init(_ of: LogOf) { self.of = of; look() }

    /// Its steps now (again each second while it runs), the lines of those open read again when they grew. A failed step
    /// and the one running are open.
    func look() {
        let now = JobLogFile.steps(of)
        if now != steps {
            steps = now
            for (i, s) in now.enumerated() where !touched.contains(i) {
                if s.state == "failure" || s.state == "running" || now.count == 1 { open.insert(i) } else { open.remove(i) }
            }
        }
        read = true
        read(open.union(find.isEmpty ? [] : Set(steps.indices)).sorted())
    }

    func toggle(_ i: Int) {
        touched.insert(i)
        if open.remove(i) == nil { open.insert(i); read([i]) }
    }

    private func read(_ which: [Int]) {
        for i in which where i < steps.count && size[i] != steps[i].to {
            let (s, of) = (steps[i], of)
            size[i] = s.to
            Task { [weak self] in
                let got = await Task.detached(priority: .userInitiated) { JobLogFile.lines(of, s) }.value
                self?.lines[i] = got
            }
        }
    }

    /// What the page lists: each step, and the lines of an open one; while something is looked for, the lines with it
    /// alone, under their steps.
    enum Row: Identifiable {
        case step(Int), left(Int, Int), line(Int, LogLine)
        var id: String { switch self { case .step(let i): "s\(i)"; case .left(let i, _): "m\(i)"; case .line(let i, let l): "l\(i)-\(l.n)" } }
    }
    var rows: [Row] {
        let q = find.trimmingCharacters(in: .whitespaces)
        return steps.indices.flatMap { i -> [Row] in
            let got = lines[i]
            if !q.isEmpty {
                let hits = (got?.lines ?? []).filter { $0.text.localizedCaseInsensitiveContains(q) }
                return hits.isEmpty ? [] : [.step(i)] + hits.map { .line(i, $0) }
            }
            guard open.contains(i), let got else { return [.step(i)] }
            return [.step(i)] + (got.left > 0 ? [.left(i, got.left)] : []) + got.lines.map { .line(i, $0) }
        }
    }
    func errors(_ i: Int) -> Int { lines[i]?.lines.filter { $0.kind == .error }.count ?? 0 }
}

struct JobLogPage: View {
    let of: LogOf
    let back: () -> Void
    @StateObject private var log: JobLogModel
    @AppStorage("logTimes") private var times = false
    @Kept private var copied = false
    /// Whether it was brought to its failed step (once, as it opens).
    @Kept private var placed = false

    init(of: LogOf, back: @escaping () -> Void) {
        self.of = of
        self.back = back
        _log = StateObject(wrappedValue: JobLogModel(of))
    }

    var body: some View {
        let rows = log.rows
        VStack(alignment: .leading, spacing: 0) {
            head.padding(.horizontal, 22).padding(.top, 16).padding(.bottom, 12)
            Divider()
            ScrollViewReader { to in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(rows) { row($0) }
                        if rows.isEmpty { nothing }
                        Color.clear.frame(height: 12).id("end")
                    }.padding(.horizontal, 14).padding(.top, 10)
                }
                // (A failed job opens at the step that failed.)
                .onReceive(log.$lines) { got in
                    guard !placed, of.console != nil, let i = log.steps.firstIndex(where: { $0.state == "failure" }), got[i] != nil else { return }
                    placed = true
                    DispatchQueue.main.async { to.scrollTo("s\(i)", anchor: UnitPoint(x: 0.5, y: 0.12)) }
                }
                // (A running job's newest lines in sight.)
                .onChange(of: rows.count) { _, _ in if of.console == nil && log.find.isEmpty { to.scrollTo("end", anchor: .bottom) } }
            }
        }
        .onReceive(Timer.publish(every: 1, on: .main, in: .common).autoconnect()) { _ in if of.console == nil { log.look() } }
        .onExitCommand(perform: back)
    }

    private var head: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button(action: back) { HStack(spacing: 4) { Image(systemName: "chevron.left").font(.system(size: 10, weight: .semibold)); Text("Recent jobs") } }
                .buttonStyle(QuietButton()).keyboardShortcut("[", modifiers: .command)
            HStack(alignment: .center, spacing: 9) {
                if let r = of.result { Image(systemName: r.icon).font(.system(size: 16)).foregroundStyle(r.color) } else { Spinner(size: 15) }
                VStack(alignment: .leading, spacing: 2) {
                    Text(of.title).font(.inter(17, .semibold)).tracking(-0.3).lineLimit(1).help(of.title)
                    TimelineView(.periodic(from: .now, by: 1)) { t in
                        Text(of.startedMs.map { [of.sub, "Running for \(since($0, now: t.date))"].filter { !$0.isEmpty }.joined(separator: " · ") } ?? of.sub)
                            .font(.inter(12)).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                Spacer(minLength: 12)
                if let run = of.run { Button { NSWorkspace.shared.open(run) } label: { Label("GitHub", systemImage: "arrow.up.right") }.buttonStyle(SoftButton()).help("Open its run on GitHub") }
                Button(action: copy) { Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc") }.buttonStyle(SoftButton()).help("Copy the whole log")
            }
            HStack(spacing: 8) {
                HStack(spacing: 7) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Find in the log", text: $log.find).textFieldStyle(.plain)
                }
                .padding(.horizontal, 10).frame(height: 28)
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.card))
                .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.line))
                Toggle("Times", isOn: $times).toggleStyle(.checkbox).font(.inter(12)).foregroundStyle(.secondary)
            }
        }
    }

    private var nothing: some View {
        Text(!log.find.isEmpty ? "No lines match" : of.console == nil ? "Starting. Its steps show here as they run." : "Nothing was kept of this job.")
            .foregroundStyle(.secondary).frame(maxWidth: .infinity).padding(.vertical, 50)
    }

    @ViewBuilder private func row(_ r: JobLogModel.Row) -> some View {
        switch r {
        case .step(let i): step(i)
        case .left(_, let n):
            Button("\(n.formatted()) earlier lines are in the file") { NSWorkspace.shared.activateFileViewerSelecting([of.steps.appendingPathComponent("log.txt")]) }
                .buttonStyle(QuietButton()).padding(.leading, 46).padding(.vertical, 5)
        case .line(_, let l): LogLineRow(line: l, times: times, find: log.find.trimmingCharacters(in: .whitespaces))
        }
    }

    private func step(_ i: Int) -> some View {
        let s = log.steps[i], has = s.to > s.from, open = has && (log.open.contains(i) || !log.find.isEmpty)
        return Button { if has { log.toggle(i) } } label: {
            HStack(spacing: 9) {
                Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold)).foregroundStyle(.secondary).rotationEffect(.degrees(open ? 90 : 0)).opacity(has ? 1 : 0).frame(width: 10)
                StepMark(state: s.state).frame(width: 15)
                Text(s.name).font(.inter(12.5, .medium)).foregroundStyle(s.state == "skipped" ? .secondary : .primary).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 10)
                let errors = log.errors(i)
                if errors > 0 && s.state != "failure" { Text("\(errors) error\(errors == 1 ? "" : "s")").font(.inter(11.5)).foregroundStyle(Color.bad) }
                Text(s.state == "skipped" ? "Skipped" : s.time).font(.inter(11.5)).monospacedDigit().foregroundStyle(.secondary)
            }
            .padding(.horizontal, 10).frame(height: 32)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.card))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).padding(.vertical, 2.5).id("s\(i)")
        .contextMenu { Button("Copy this step's lines") { put(JobLogFile.text(of, s)) } }
    }

    private func copy() {
        put(log.steps.filter { $0.state != "console" || log.steps.count == 1 }.map { JobLogFile.text(of, $0) }.joined())
        copied = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.6) { copied = false }
    }
    private func put(_ text: String) { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(text, forType: .string) }
}

/// How a step went, in the dashboard's marks.
struct StepMark: View {
    let state: String
    var body: some View {
        switch state {
        case "success": Image(systemName: "checkmark.circle.fill").font(.system(size: 12.5)).foregroundStyle(Color.good)
        case "failure": Image(systemName: "xmark.circle.fill").font(.system(size: 12.5)).foregroundStyle(Color.bad)
        case "running": Spinner(size: 12)
        case "console": Image(systemName: "terminal").font(.system(size: 11)).foregroundStyle(.secondary)
        default: Image(systemName: "minus.circle").font(.system(size: 12.5)).foregroundStyle(.secondary)
        }
    }
}

/// A line: its number, its time when asked, its text in the terminal's colours; an error or a warning on its colour.
struct LogLineRow: View {
    let line: LogLine
    let times: Bool
    let find: String
    /// The terminal's eight, readable on the page in light and in dark.
    static let colours: [Color] = [.secondary, .look(0xC93A3A, 0xF87171), .look(0x1E8A42, 0x4ADE80), .look(0x9A6700, 0xE5B454), .look(0x2563EB, 0x6EA8FF), .look(0x9333EA, 0xC79BFF), .look(0x0E7490, 0x5CCFE6), .primary]

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text("\(line.n)").foregroundStyle(.tertiary).frame(width: 34, alignment: .trailing)
            if times { Text(line.time).foregroundStyle(.tertiary) }
            words.textSelection(.enabled).fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.system(size: 11.5, design: .monospaced))
        .padding(.vertical, 1.5).padding(.trailing, 8)
        .background(RoundedRectangle(cornerRadius: 4).fill(tint.opacity(0.1)))
    }

    private var tint: Color { line.kind == .error ? .bad : line.kind == .warning ? .warn : .clear }
    private var words: Text {
        var all = AttributedString()
        for p in line.pieces {
            var a = AttributedString(p.text)
            a.foregroundColor = p.color.map { LogLineRow.colours[$0] } ?? (line.kind == .error ? .bad : line.kind == .warning ? .warn : line.kind == .command ? LogLineRow.colours[4] : .primary)
            if p.bold || line.kind == .group { a.font = .system(size: 11.5, weight: .semibold, design: .monospaced) }
            all.append(a)
        }
        if !find.isEmpty, let r = all.range(of: find, options: [.caseInsensitive, .diacriticInsensitive]) { all[r].backgroundColor = superBlue.opacity(0.3) }
        return Text(all)
    }
}
