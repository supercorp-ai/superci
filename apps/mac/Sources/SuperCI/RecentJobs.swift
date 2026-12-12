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
                allocation = "\(values[0]) CPUs · \(values[1] / 1024) GB memory · \(values[2]) GB disk limit"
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

struct RecentJobsView: View {
    @State private var jobs: [RecentJob] = []
    private let folder = hostFolder.appendingPathComponent("logs")

    var body: some View {
        VStack(spacing: 0) {
            if jobs.isEmpty {
                ContentUnavailableView("No recent jobs", systemImage: "clock",
                    description: Text("Jobs appear here when the runner records them on this Mac."))
            } else {
                List(jobs) { job in
                    HStack(spacing: 12) {
                        Image(systemName: job.result.icon).foregroundStyle(job.result.color)
                        VStack(alignment: .leading, spacing: 4) {
                            Text(job.name).fontWeight(.medium).lineLimit(1).help(job.name)
                            if let source = job.source, let run = job.run {
                                Link(source, destination: run).lineLimit(1).font(.caption).help("Open run on GitHub")
                            }
                            if let allocation = job.allocation {
                                Text(allocation).font(.caption).foregroundStyle(.secondary)
                            }
                            Text(job.started.formatted(date: .abbreviated, time: .standard))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        VStack(alignment: .trailing, spacing: 4) {
                            Text(job.result.rawValue)
                            if let n = job.seconds {
                                Text(n < 60 ? "\(n)s" : "\(n / 60)m \(n % 60)s").monospacedDigit()
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Button("Show Log", systemImage: "doc.text") { NSWorkspace.shared.open(job.id) }
                            .labelStyle(.iconOnly).buttonStyle(.borderless).help("Show log")
                    }.padding(.vertical, 6)
                }
            }
            Divider()
            HStack {
                VStack(alignment: .leading, spacing: 3) {
                    Text("\(jobs.count) jobs · \(jobs.compactMap(\.seconds).reduce(0, +) / 60) min on this Mac · Last 20 VM logs")
                    let estimate = jobs.compactMap(\.githubEstimate).reduce(0, +)
                    if estimate > 0 {
                        Text("Private Linux jobs · up to \(estimate.formatted(.currency(code: "USD").precision(.fractionLength(3)))) at GitHub rates")
                            .help("Same runtime on standard 2-CPU arm64 at $0.005/min. Included minutes may make savings zero.")
                    }
                }.foregroundStyle(.secondary).font(.caption)
                Spacer()
                Button("Show Logs") { NSWorkspace.shared.open(folder) }
                    .disabled(!FileManager.default.fileExists(atPath: folder.path))
            }.padding().background(.bar)
        }
        .frame(width: 540, height: 420)
        .onAppear { reload() }
        .onReceive(Timer.publish(every: 10, on: .main, in: .common).autoconnect()) { _ in reload() }
    }

    private func reload() {
        let folder = folder
        Task { jobs = await Task.detached(priority: .utility) { RecentJob.read(from: folder) }.value }
    }
}
