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

    init?(log: URL, console: String) {
        let clock = DateFormatter()
        clock.locale = Locale(identifier: "en_US_POSIX")
        clock.timeZone = TimeZone(secondsFromGMT: 0)
        clock.dateFormat = "yyyy-MM-dd HH:mm:ss'Z'"
        var assigned: (String, Date)?
        var elapsed: Int?
        var outcome = Result.unknown
        for line in console.split(whereSeparator: \.isNewline) {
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
                Text("Jobs recorded in the last 20 VM logs on this Mac.").foregroundStyle(.secondary).font(.caption)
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
