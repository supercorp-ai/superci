import SwiftUI

/// The host keeps the latest 20 VM consoles. Only a runner announcement proves which job ran.
struct RecentJob: Identifiable {
    enum Result: String {
        case passed = "Passed", failed = "Failed", cancelled = "Cancelled", unknown = "Result unavailable"
        var icon: String {
            switch self {
            case .passed: return "checkmark.circle.fill"
            case .failed: return "xmark.circle.fill"
            case .cancelled: return "minus.circle"
            case .unknown: return "questionmark.circle"
            }
        }
        var color: Color {
            switch self {
            case .passed: return .green
            case .failed: return .red
            default: return .secondary
            }
        }
    }

    let id: URL
    let name: String
    let started: Date
    let seconds: Int?
    let result: Result
    var run: URL?
    var source: String?
    var allocation: String?
    private var standardPrivate = false
    private var isPrivate = false

    // The standard Linux arm64 list rate, before included minutes. Never infer visibility from VM size.
    var githubEstimate: Double? {
        guard standardPrivate, isPrivate, let seconds else { return nil }
        return max(1, ceil(Double(seconds) / 60)) * 0.005
    }

    init?(log: URL, console: String) {
        let clock = DateFormatter()
        clock.locale = Locale(identifier: "en_US_POSIX")
        clock.timeZone = TimeZone(secondsFromGMT: 0)
        clock.dateFormat = "yyyy-MM-dd HH:mm:ss'Z'"
        var assigned: (String, Date)?
        var elapsed: Int?
        var outcome = Result.unknown
        let lines = console.split(whereSeparator: \.isNewline)
        if let header = lines.first, header.hasPrefix("SuperCI allocation ") {
            let values = header.dropFirst("SuperCI allocation ".count).split(separator: " ").compactMap { UInt($0) }
            if values.count == 3 {
                standardPrivate = values[0] == 2 && values[1] == 8192
                allocation = "\(values[0]) cores · \(values[1] / 1024) GB memory · \(values[2]) GB disk limit"
            }
        }
        if let marker = lines.first(where: { $0.hasPrefix("SuperCI run ") }) {
            let fields = marker.dropFirst("SuperCI run ".count).split(separator: " ")
            if fields.count >= 2, fields[0].wholeMatch(of: #/[a-zA-Z0-9_-]+\/[a-zA-Z0-9_.-]+/#) != nil,
               !fields[0].hasSuffix("/.."), !fields[0].hasSuffix("/."), let number = UInt64(fields[1]), number > 0 {
                run = URL(string: "https://github.com/\(fields[0])/actions/runs/\(number)")
                source = String(fields[0])
                isPrivate = fields.count == 4 && fields[3] == "true"
                if fields.count >= 3, let data = Data(base64Encoded: String(fields[2])),
                   let workflow = String(data: data, encoding: .utf8), !workflow.isEmpty {
                    source = "\(fields[0]) · \(workflow)"
                }
            }
        }
        for line in lines {
            guard line.dropFirst(20).hasPrefix(": "), let time = clock.date(from: String(line.prefix(20))) else { continue }
            let message = line.dropFirst(22)
            let prefix = "Running job: "
            guard let (title, start) = assigned else {
                if message.hasPrefix(prefix), message.count > prefix.count {
                    assigned = (String(message.dropFirst(prefix.count)), time)
                }
                continue
            }
            let done = "Job \(title) completed with result: "
            guard message.hasPrefix(done), time >= start else { continue }
            elapsed = Int(time.timeIntervalSince(start))
            switch message.dropFirst(done.count) {
            case "Succeeded": outcome = .passed
            case "Failed": outcome = .failed
            case "Canceled", "Cancelled": outcome = .cancelled
            default: break
            }
            break
        }
        guard let (title, start) = assigned else { return nil }
        (id, name, started, seconds, result) = (log, title, start, elapsed, outcome)
    }

    // Use completion time. Two jobs can finish in the opposite order from their starts.
    static func lastFinished(_ jobs: [RecentJob]) -> RecentJob? {
        jobs.filter { $0.result != .unknown }.max { $0.finished < $1.finished }
    }

    private var finished: Date { started.addingTimeInterval(Double(seconds ?? 0)) }

    func menuText(now: Date) -> String {
        let time = RelativeDateTimeFormatter().localizedString(for: finished, relativeTo: now)
        let short = name.count > 36 ? String(name.prefix(35)) + "…" : name
        return "Last job · \(short) · \(result.rawValue) \(time)"
    }

    static func read(from folder: URL) -> [RecentJob] {
        let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.isRegularFileKey, .isSymbolicLinkKey])) ?? []
        return files.compactMap { file -> RecentJob? in
            guard file.pathExtension == "log",
                  let info = try? file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]),
                  info.isRegularFile == true, info.isSymbolicLink != true,
                  let handle = try? FileHandle(forReadingFrom: file) else { return nil }
            defer { try? handle.close() }
            guard let bytes = try? handle.read(upToCount: 1 << 20) else { return nil }
            return RecentJob(log: file, console: String(decoding: bytes, as: UTF8.self))
        }.sorted { $0.started > $1.started }
    }
}

/// What the jobs here would have cost on GitHub, and which of them that counts.
struct GitHubCost: View {
    let jobs: [RecentJob]
    static let prices = URL(string: "https://docs.github.com/en/billing/reference/actions-runner-pricing")!
    static func said(_ usd: Double) -> String { usd.formatted(.currency(code: "USD").precision(.fractionLength(3))) }
    /// How many of the jobs the cost is of.
    static func counted(_ jobs: [RecentJob]) -> String {
        let n = jobs.filter { $0.githubEstimate != nil }.count
        return "For \(n) of the \(jobs.count) job\(jobs.count == 1 ? "" : "s") here"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Up to \(Self.said(jobs.compactMap(\.githubEstimate).reduce(0, +))) on GitHub").font(.inter(13, .semibold))
            Text(Self.counted(jobs)).font(.inter(12, .medium))
            Text("Counts Linux jobs from private repositories with 2 cores and 8 GB of memory, at GitHub's price for the same arm64 machine: \(Self.said(0.005)) a minute. While your GitHub plan has free minutes left, they would cost nothing there.")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Text("Not counted: public repositories, and jobs of other sizes.")
                .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Button { NSWorkspace.shared.open(Self.prices) } label: {
                HStack(spacing: 5) { Text("GitHub's prices"); Image(systemName: "arrow.up.right").font(.system(size: 10, weight: .semibold)) }
            }.buttonStyle(SoftButton()).padding(.top, 4)
        }.font(.inter(12)).padding(16).frame(width: 300, alignment: .leading)
    }
}

/// Recent jobs: those running here, then the latest finished ones the host kept logs of, to search and open.
struct RecentJobsPage: View {
    @ObservedObject var model: MenuModel
    @ObservedObject var w: WindowModel
    @Kept private var find = ""
    @Kept private var showsCost = false

    var body: some View {
        if let of = w.log { JobLogPage(of: of) { w.log = nil }.id(of.steps) } else { list }
    }

    private var list: some View {
        PageFrame(title: "Recent jobs") {
            HStack(alignment: .firstTextBaseline) {
                Text("\(w.jobs.compactMap(\.seconds).reduce(0, +) / 60) min").font(.inter(14, .semibold)) + Text(" on this Mac").foregroundColor(.secondary)
                Spacer()
                let estimate = w.jobs.compactMap(\.githubEstimate).reduce(0, +)
                if estimate > 0 {
                    Button { showsCost.toggle() } label: {
                        HStack(spacing: 5) {
                            Text("Up to \(GitHubCost.said(estimate)) on GitHub")
                            Image(systemName: "info.circle").foregroundStyle(.secondary)
                        }.contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).help("How this is counted")
                    .popover(isPresented: $showsCost, arrowEdge: .bottom) { GitHubCost(jobs: w.jobs).font(.inter(12.5)) }
                }
            }.padding(.bottom, 12)
            HStack(spacing: 7) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Search jobs, repositories or results", text: $find).textFieldStyle(.plain)
            }
            .padding(.horizontal, 10).frame(height: 30)
            .background(RoundedRectangle(cornerRadius: 8, style: .continuous).fill(Color.card))
            .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.line))
            .padding(.bottom, 6)
            let running = (model.fresh ? model.status?.running ?? [] : []).filter { matches([$0.title ?? $0.name, $0.repo ?? "", "running"]) }
            let done = w.jobs.filter { matches([$0.name, $0.source ?? "", $0.result.rawValue]) }
            if running.isEmpty && done.isEmpty {
                VStack(spacing: 6) {
                    Image(systemName: "play.circle").font(.system(size: 22)).foregroundStyle(.secondary)
                    Text(find.isEmpty ? "No recent jobs" : "No jobs match").font(.inter(13, .semibold))
                    Text(find.isEmpty ? "Jobs show here once this Mac runs them." : "Try other words.").foregroundStyle(.secondary)
                }.frame(maxWidth: .infinity).padding(.vertical, 50)
            }
            TimelineView(.periodic(from: .now, by: 1)) { t in
                VStack(spacing: 0) {
                    ForEach(Array(running.enumerated()), id: \.offset) { _, j in
                        row(icon: AnyView(Spinner()), title: j.title?.isEmpty == false ? j.title! : j.name, sub: j.repo ?? "", os: j.os == "macos" ? "macOS" : "Linux",
                            time: j.started_ms.map { since($0, now: t.date) } ?? "", when: "Running", run: nil, log: LogOf.running(j))
                        Divider()
                    }
                    ForEach(done) { job in
                        row(icon: AnyView(ResultMark(result: job.result)), title: job.name, sub: job.source ?? job.allocation ?? "", os: "",
                            time: job.seconds.map(took) ?? "—", when: job.result == .unknown ? job.result.rawValue : RelativeDateTimeFormatter().localizedString(for: job.started, relativeTo: t.date), run: job.run, log: .ended(job))
                        Divider()
                    }
                }
            }
        }
    }

    private func matches(_ words: [String]) -> Bool {
        let q = find.trimmingCharacters(in: .whitespaces)
        return q.isEmpty || words.contains { $0.localizedCaseInsensitiveContains(q) }
    }

    /// A job: its mark, name and where from; its time and when; its log a press away, its GitHub run beside it.
    func row(icon: AnyView, title: String, sub: String, os: String, time: String, when: String, run: URL?, log: LogOf?) -> some View {
        HStack(spacing: 11) {
            icon.frame(width: 16)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.inter(13, .semibold)).lineLimit(1).help(title)
                Text(sub).font(.inter(12)).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 10)
            if !os.isEmpty { Text(os).font(.inter(12)).foregroundStyle(.secondary) }
            if let run {
                Button { NSWorkspace.shared.open(run) } label: { Image(systemName: "arrow.up.right.square") }.buttonStyle(.plain).foregroundStyle(.secondary).help("Open its run on GitHub")
            }
            VStack(alignment: .trailing, spacing: 2) {
                Text(time).font(.inter(12.5, .semibold)).monospacedDigit()
                Text(when).font(.inter(11.5)).foregroundStyle(.secondary)
            }.frame(minWidth: 70, alignment: .trailing)
            Image(systemName: "arrow.right").font(.system(size: 11)).foregroundStyle(.secondary).opacity(log == nil ? 0 : 1)
        }
        .padding(.vertical, 9).contentShape(Rectangle())
        .onTapGesture { if let log { w.log = log } }
        .help(log == nil ? "" : "Show its log")
    }
}
