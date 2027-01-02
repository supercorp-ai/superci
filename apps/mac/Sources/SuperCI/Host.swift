// What the app knows of superci-host: its folder, its status file, its settings, and running it.
import Foundation

/// Where superci-host keeps its key and status, as superci-host finds it: the folder it last served from (`host-at`
/// in SuperCI's folder, as from its command line before this app), where it joined; else `host` in SuperCI's folder
/// (SUPERCI_HOME, else ~/.superci).
let hostFolder: URL = {
    if let at = try? String(contentsOf: superciHome.appendingPathComponent("host-at"), encoding: .utf8) {
        let folder = URL(fileURLWithPath: at.trimmingCharacters(in: .newlines))
        if FileManager.default.fileExists(atPath: folder.appendingPathComponent("host.json").path) { return folder }
    }
    return superciHome.appendingPathComponent("host")
}()

/// SuperCI's folder: SUPERCI_HOME, else ~/.superci.
let superciHome: URL = {
    if let h = ProcessInfo.processInfo.environment["SUPERCI_HOME"], !h.isEmpty { return URL(fileURLWithPath: h) }
    return FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".superci")
}()

/// The program: SUPERCI_HOST_PROGRAM (a build of it, for a preview), else a copy of the one inside the app in SuperCI's
/// folder (it updates itself to its control plane's version, which it could not inside the signed app), installed once. A joined host follows the control plane, including a rollback.
func installHost(current: [Int], bundled: [Int], joined: Bool) -> Bool {
    current.isEmpty || (!joined && current.lexicographicallyPrecedes(bundled))
}

let hostProgram: URL? = {
    if let p = ProcessInfo.processInfo.environment["SUPERCI_HOST_PROGRAM"], !p.isEmpty { return URL(fileURLWithPath: p) }
    guard let inside = Bundle.main.url(forResource: "superci-host", withExtension: nil) else { return nil }
    let copy = superciHome.appendingPathComponent("bin/superci-host")
    if installHost(current: version(of: copy), bundled: version(of: inside), joined: HostProgram.joined) {
        let fm = FileManager.default
        try? fm.createDirectory(at: copy.deletingLastPathComponent(), withIntermediateDirectories: true)
        let part = copy.appendingPathExtension("part")
        try? fm.removeItem(at: part)
        guard (try? fm.copyItem(at: inside, to: part)) != nil, rename(part.path, copy.path) == 0 else { return inside }
    }
    return copy
}()

/// A program's version (`--version`) as numbers, none when it does not run: a release's, then 1 for a release and 0
/// for one of its candidates (`0.22.0-rc.1` before `0.22.0`), then the candidate's (`-rc.1` before `-rc.2`).
func version(of program: URL) -> [Int] {
    let p = Process()
    p.executableURL = program
    p.arguments = ["--version"]
    let out = Pipe()
    p.standardOutput = out
    p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { return [] }
    let said = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    p.waitUntilExit()
    let v = (said.split(separator: " ").last ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    let parts = v.split(separator: "-", maxSplits: 1)
    let numbers = { (s: Substring) in s.split(separator: ".").map { Int($0.drop { !$0.isNumber }.prefix { $0.isNumber }) ?? 0 } }
    // (Never run: none, before any.)
    if parts.isEmpty { return [] }
    return numbers(parts[0]) + [parts.count == 1 ? 1 : 0] + (parts.count > 1 ? numbers(parts[1]) : [])
}

/// A job running here, as its status says it.
struct Job: Decodable {
    let name: String
    /// Its CI's runner of computers.
    let runner: String?
    let os: String
    let cpu: Int
    let memory_mb: Int
    let repo: String?
    let title: String?
    let started_ms: Int?
    /// The folder its steps' lines come to as it runs (a host that keeps them).
    var steps: String? = nil
    var own_image: OwnImage? = nil

    /// Its image, while that is being made: "Making ios · line 2 of 4".
    var making: String? {
        guard let i = own_image, i.state == "making" else { return nil }
        let name = i.progress?.image.flatMap { $0.isEmpty ? nil : $0 } ?? i.image ?? "its image"
        if let p = i.progress, let of = p.of, of > 0, let line = p.line { return "Making \(name) · line \(line) of \(of)" }
        // (Before its first line: what it is made on, as macOS downloaded from Apple.)
        guard let said = i.progress?.said, !said.isEmpty else { return "Making \(name)" }
        return "Making \(name) · \(said.hasSuffix(".") ? String(said.dropLast()) : said)"
    }
}

/// How a job's image stands here: the image its label names, and the one being made for it (itself, or one it is on).
struct OwnImage: Decodable {
    struct Making: Decodable { let image: String?; let line: Int?; let of: Int?; var said: String? = nil }
    let state: String
    let image: String?
    let progress: Making?
}

/// An image being made, made, or not made (why).
struct Making: Decodable { let state: String; let said: String? }

/// How far an image being made has got, read from what the host says: a share when it says one (a download's
/// percent, or the layer it pulls and how much of it), and a short line saying what it does.
struct ImageProgress: Equatable {
    let fraction: Double?
    let words: String

    init(_ said: String?) {
        let said = (said ?? "").trimmingCharacters(in: .whitespaces)
        func nums(_ pattern: String) -> [Double]? {
            guard let re = try? NSRegularExpression(pattern: pattern), let m = re.firstMatch(in: said, range: NSRange(said.startIndex..., in: said)) else { return nil }
            return (1..<m.numberOfRanges).map { Range(m.range(at: $0), in: said).flatMap { Double(said[$0]) } ?? -1 }
        }
        if let n = nums(#"(\d+)% of ([\d.]+) GB"#), n[0] >= 0 {
            fraction = min(1, n[0] / 100)
            words = said.hasPrefix("Downloading macOS") ? "Downloading macOS from Apple · \(Int(n[1])) GB" : "Downloading · \(Int(n[1])) GB"
        } else if let n = nums(#"^([^:]+): (\d+)%\.?$"#), n[1] >= 0 {
            // ("Installing macOS: 28%.": a step's own percent.)
            fraction = min(1, n[1] / 100)
            words = String(said.prefix { $0 != ":" })
        } else if let n = nums(#"layer (\d+) of (\d+)(?:, (\d+) of (\d+) MB)?"#), n[0] >= 1, n[1] >= 1 {
            let part = n[2] >= 0 && n[3] > 0 ? min(1, n[2] / n[3]) : 0
            fraction = min(1, (n[0] - 1 + part) / n[1])
            words = "Downloading the image · layer \(Int(n[0])) of \(Int(n[1]))"
        } else {
            fraction = nil
            words = said.isEmpty ? "Preparing the image…" : said
        }
    }
}

/// The line under a Mac's room: how many more jobs fit, or, while the jobs' image is still being made (nothing fits
/// until it is), that it is getting ready, not that it is full.
func roomWords(free: Int, image: Making?) -> String {
    if free > 0 { return "Room for \(free) more" }
    return image?.state == "making" ? "Getting ready: making the jobs' image" : "No free slots"
}

struct Room: Decodable {
    let jobs: Int
    let linux_jobs: Int?
    let macos_jobs: Int?
    let cpus: Int
    let memory_mb: Int
    let job_cpus: Int
    let job_memory_mb: Int
    let github_sizing: Bool?
    let grows: Bool?
    let free_disk_gb: Int?
    let notes: [String]?

    /// What jobs take of what this Mac gives them (`cpus` and `memory_mb` are what is left of it). Memory is what their
    /// VMs keep now: they give back what their jobs do not use.
    func taken(of total: Resources) -> Resources {
        Resources(cpus: max(0, total.cpus - cpus), memoryGB: max(0, total.memoryGB - memory_mb / 1024))
    }

    // The host has already taken running VMs, free disk and the slot limit into account.
    private var capacity: Capacity { capacity(grows: grows == true) }
    private func capacity(grows: Bool) -> Capacity {
        Capacity(slots: jobs, available: Resources(cpus: cpus, memoryGB: memory_mb / 1024),
                 perJob: Resources(cpus: job_cpus, memoryGB: job_memory_mb / 1024), grows: grows)
    }
    var linuxCount: Int { min(linux_jobs ?? jobs, capacity.jobs) }
    func githubCount(publicRepo: Bool) -> Int {
        min(linux_jobs ?? jobs, capacity.githubJobs(publicRepo: publicRepo))
    }
    // (A macOS VM keeps all it is given.)
    var macCount: Int? { macos_jobs.map { min($0, capacity(grows: false).jobs) } }
}

/// A CI this Mac joined: its control plane, this Mac's id and runner there, whether it answers (on, off), and, as its
/// control plane says them (one of an older version says neither), its name and what is left until its jobs come here.
struct CI: Decodable {
    let plane: String
    let host: String
    let runner: String
    let state: String
    var name: String? = nil
    var lacks: [Lack]? = nil

    /// What it is called here: its own name, else this Mac's runner there.
    var title: String { name.flatMap { $0.isEmpty ? nil : $0 } ?? runner }
    var answers: Bool { state != "off" }
}

/// Something that keeps a CI's jobs from this Mac: in a line and a few words more, and what does away with it. (Its button
/// can be missing: one that only a person let into the dashboard can do says so in its words.)
struct Lack: Decodable, Hashable {
    /// `github` (no jobs reach it yet), `off` (none are sent to this Mac), `arch` (they ask for another kind of machine),
    /// `size` (for more than a job gets here), `order` (another place is asked first).
    let what: String
    let title: String
    let detail: String
    var button: String? = nil
    var page: String? = nil

    /// Whether no job of its CI's can come at all until it is done.
    var all: Bool { what == "github" || what == "off" }
    /// Whether it wants doing: one that only says who is asked first does not.
    var bad: Bool { what != "order" }

    /// Where its button leads: a page of the web's, or, with no page, this app's own (Resources for what a job gets, else
    /// Images & cache). (Nothing but a page of the web is opened for what a control plane says.)
    enum Way: Hashable { case page(URL), here(Page) }
    var way: Way? {
        guard let button, !button.isEmpty else { return nil }
        guard let page else { return .here(what == "size" ? .resources : .images) }
        guard let u = URL(string: page), ["https", "http"].contains(u.scheme?.lowercased() ?? ""), u.host?.isEmpty == false else { return nil }
        return .page(u)
    }
    /// Whether it leads to the browser.
    var out: Bool { if case .page = way { return true } else { return false } }
}

/// What SuperCI takes on this Mac's disk, in bytes, by what it is.
struct Takes: Decodable, Equatable {
    var linux = 0, x64 = 0, macos = 0, own_images = 0, downloads = 0, caches = 0, jobs = 0, all = 0

    private enum Key: String, CodingKey { case linux, x64, macos, own_images, downloads, caches, jobs, all }
    init(from d: Decoder) throws {
        let c = try d.container(keyedBy: Key.self), of = { (k: Key) in (try? c.decodeIfPresent(Int.self, forKey: k)) ?? 0 }
        (linux, x64, macos, own_images) = (of(.linux), of(.x64), of(.macos), of(.own_images))
        (downloads, caches, jobs, all) = (of(.downloads), of(.caches), of(.jobs), of(.all))
    }

    /// Each part that takes room worth a word.
    var parts: [(name: String, bytes: Int)] {
        [("Linux image", linux), ("x64 Linux image", x64), ("macOS image", macos), ("Your own images", own_images), ("Downloads, until the image is made", downloads),
         ("Caches and artifacts", caches), ("Running jobs", jobs)].filter { $0.1 >= 50 << 20 }
    }
}

/// Room on a disk, in GB as everything else here is said: tenths under 10.
func gb(_ bytes: Int) -> String {
    let tenths = Int((Double(bytes) / Double(1 << 30) * 10).rounded())
    if tenths == 0 && bytes > 0 { return "under 0.1 GB" }
    return tenths < 100 && tenths % 10 != 0 ? "\(tenths / 10).\(tenths % 10) GB" : "\((tenths + 5) / 10) GB"
}

/// `status.json`: where superci-host stands (it writes it every few seconds while it serves): on, paused, off (no
/// control plane answers) or removed, for the CIs it joined.
struct Status: Decodable {
    let version: String?
    let state: String
    let at_ms: Int?
    let joins: [CI]?
    let room: Room?
    let running: [Job]?
    let image: Making?
    let macos_image: Making?
    let x64_image: Making?
    var xcodes: Xcodes? = nil
    /// What it takes on this Mac's disk (measured once a minute).
    var takes: Takes? = nil
}

extension Status {
    /// On, nothing running, and its jobs' image still being made: no job fits until it is, which is not a fault.
    var gettingReady: Bool { state == "on" && (running ?? []).isEmpty && image?.state == "making" }
    /// What is left, in the CIs that answer, until their jobs come here.
    var lacks: [Lack] { (joins ?? []).filter(\.answers).flatMap { $0.lacks ?? [] } }
    /// On, nothing running, and no job can come from any CI that answers: something is left to do in each.
    var unheard: Bool {
        let heard = (joins ?? []).filter(\.answers)
        return state == "on" && (running ?? []).isEmpty && !heard.isEmpty && heard.allSatisfy { ($0.lacks ?? []).contains(where: \.all) }
    }
    /// On, nothing running, and no room for a job for a reason the host gives (not pausing: that is said apart).
    var blocked: Bool {
        state == "on" && (running ?? []).isEmpty && room.map { $0.linuxCount == 0 && ($0.notes ?? []).contains { !$0.hasPrefix("Paused") } } == true
    }
}

/// `joining.json`: a join under way (its code) or refused (why), as superci-host writes it.
struct Joining: Decodable {
    let state: String
    let plane: String?
    let code: String?
    let said: String?
    let at_ms: Int?
}

func versions(app: String? = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String, host: String?) -> String {
    let name = "SuperCI \(app ?? "Development")"
    guard let host, host != app else { return name }
    return "\(name) · Host \(host)"
}

enum HostProgram {
    /// A join waiting for its approval (its code lasts ten minutes), if one is.
    static func joining() -> Joining? {
        guard let data = try? Data(contentsOf: hostFolder.appendingPathComponent("joining.json")),
              let j = try? JSONDecoder().decode(Joining.self, from: data), j.state == "joining" else { return nil }
        let now = Int(Date().timeIntervalSince1970 * 1000)
        return now - (j.at_ms ?? 0) < 600_000 ? j : nil
    }

    /// Its status, and whether it is fresh (written in the last 20 s: serve runs).
    static func status() -> (Status?, Bool) {
        guard let data = try? Data(contentsOf: hostFolder.appendingPathComponent("status.json")),
              let s = try? JSONDecoder().decode(Status.self, from: data) else { return (nil, false) }
        let now = Int(Date().timeIntervalSince1970 * 1000)
        return (s, now - (s.at_ms ?? 0) < 20_000)
    }

    /// Whether this Mac has joined a CI (its keys kept).
    static var joined: Bool { FileManager.default.fileExists(atPath: hostFolder.appendingPathComponent("host.json").path) }

    static var paused: Bool {
        get { FileManager.default.fileExists(atPath: hostFolder.appendingPathComponent("paused").path) }
        set {
            let f = hostFolder.appendingPathComponent("paused")
            if newValue { try? FileManager.default.createDirectory(at: hostFolder, withIntermediateDirectories: true); FileManager.default.createFile(atPath: f.path, contents: Data()) }
            else { try? FileManager.default.removeItem(at: f) }
        }
    }

    /// Runs superci-host with these words; what it said, and whether it succeeded.
    @discardableResult
    static func run(_ args: [String]) -> (Bool, String) {
        guard let program = hostProgram else { return (false, "superci-host is missing from this app.") }
        let p = Process()
        p.executableURL = program
        p.arguments = args
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        do { try p.run() } catch { return (false, error.localizedDescription) }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return (p.terminationStatus == 0, String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// Starts superci-host joining in the background (its code then in `joining.json`); ends with it. A serve running
    /// serves that CI too.
    static func join(plane: String, name: String, done: @escaping (Bool, String) -> Void) -> Process? {
        guard let program = hostProgram else { done(false, "superci-host is missing from this app."); return nil }
        let p = Process()
        p.executableURL = program
        p.arguments = ["join", "--plane=\(plane)"] + (name.isEmpty ? [] : ["--name=\(name)"])
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        p.terminationHandler = { p in
            let said = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
            DispatchQueue.main.async { done(p.terminationStatus == 0, said.components(separatedBy: "\n").last ?? said) }
        }
        do { try p.run() } catch { done(false, error.localizedDescription); return nil }
        return p
    }

    /// Serves with this Mac (a LaunchAgent, started at once and when it starts), with these settings: the app's, unless
    /// the command line made the one running (then it stays the command line's, its settings now these).
    static func serve(_ s: Settings) -> (Bool, String) {
        let cli = service().map { $0.service && !$0.byApp } ?? false
        return run(["service", "create"] + s.flags + (cli ? [] : ["--by-app"]))
    }
}

struct Resources: Equatable {
    var cpus: Int
    var memoryGB: Int

    static let machine = Resources(cpus: ProcessInfo.processInfo.activeProcessorCount,
                                   memoryGB: Int(ProcessInfo.processInfo.physicalMemory >> 30))
    var half: Resources { Resources(cpus: max(1, cpus / 2), memoryGB: max(2, memoryGB / 2)) }

    /// GitHub's standard machine: what a job that names no size gets, by its repository.
    static func github(publicRepo: Bool) -> Resources { publicRepo ? Resources(cpus: 4, memoryGB: 16) : Resources(cpus: 2, memoryGB: 8) }
    func fits(_ job: Resources) -> Bool { cpus >= job.cpus && memoryGB >= job.memoryGB }
}

struct Capacity {
    let slots: Int
    let available: Resources
    let perJob: Resources
    /// Whether its Linux VMs give back the memory their jobs don't use (a Mac's do): then a job is counted at half the
    /// memory it gets, as the control plane counts one whose runs never said their peak (`Room::counted_mb` in
    /// crates/core/src/hosts.rs). Each job still gets all of it.
    var grows = false

    private func counted(_ memoryGB: Int) -> Int { grows ? max(1, memoryGB / 2) : memoryGB }

    // Match Host::capacity in crates/core/src/hosts.rs. Never divide the budget among all slots.
    var standard: Resources { Resources(cpus: min(4, perJob.cpus), memoryGB: min(16, perJob.memoryGB)) }
    var jobs: Int {
        guard standard.cpus > 0, standard.memoryGB > 0 else { return 0 }
        return min(slots, available.cpus / standard.cpus, available.memoryGB / counted(standard.memoryGB))
    }
    func githubJobs(publicRepo: Bool) -> Int {
        let job = Resources.github(publicRepo: publicRepo)
        guard perJob.fits(job) else { return 0 }
        return min(slots, available.cpus / job.cpus, available.memoryGB / counted(job.memoryGB))
    }
    /// The same by the CPUs and memory alone: what there would be room for with nothing else in the way.
    func roomFor(publicRepo: Bool) -> Int {
        let job = Resources.github(publicRepo: publicRepo)
        guard available.memoryGB >= job.memoryGB else { return 0 }
        return min(available.cpus / job.cpus, available.memoryGB / counted(job.memoryGB))
    }
    // Upper bounds for jobs with explicit resource requests, which can differ in size.
    var peak: Resources {
        Resources(cpus: min(available.cpus, slots * perJob.cpus),
                  memoryGB: min(available.memoryGB, slots * perJob.memoryGB))
    }
}

/// What this Mac gives jobs: superci-host serve's flags, kept in the app's defaults.
struct Settings: Equatable {
    /// The most jobs at once, where one was set; 0: as many as what they are given has room for.
    var jobs: Int
    var cpus: Int
    var memoryGB: Int
    var diskGB: Int
    var macosJobs: Int
    var slim: Bool

    var total: Resources
    var totalDiskGB: Int
    /// How large a Linux job's disk may grow while there is room: it is counted at `diskGB`. (No more than that: it
    /// does not grow.)
    var growGB: Int = 0
    /// The most jobs' caches and artifacts may keep, in GB; 0: automatic (up to half the free disk, 30 GB left free).
    var cacheGB: Int = 0
    /// x64 Linux jobs too, run by Rosetta, on the image's x64 build (a disk of its own).
    var x64Jobs: Bool = false

    var valid: Bool { cpus <= total.cpus && memoryGB <= total.memoryGB && (14...16000).contains(totalDiskGB) }
    /// macOS jobs, on or off: on, as many as there is room for, up to the two at once Apple allows.
    var macosOn: Bool { get { macosJobs > 0 } set { macosJobs = newValue ? 2 : 0 } }

    /// How many macOS jobs there is room for at once: each keeps all its memory and a disk of 100 GB.
    func macosRoom(freeGB: Int?) -> Int {
        let each = capacity(freeGB: freeGB).standard
        return min(macosJobs, diskRoom(freeGB: freeGB) / 100, total.cpus / max(1, each.cpus), total.memoryGB / max(1, each.memoryGB))
    }

    var linuxDiskGB: Int { min(diskGB, max(14, totalDiskGB)) }
    var linuxDiskMostGB: Int { max(growGB, linuxDiskGB) }
    /// (superci-host takes 64 at most.)
    private var slots: Int { jobs == 0 ? 64 : jobs }

    /// The disk jobs may take now. Like Give::room, 10 GB stay free beyond the job disks.
    func diskRoom(freeGB: Int?) -> Int { max(0, min(totalDiskGB, freeGB.map { $0 - 10 } ?? totalDiskGB)) }

    /// How many Linux jobs' disks there is room for.
    func disks(freeGB: Int?) -> Int { diskRoom(freeGB: freeGB) / linuxDiskGB }

    /// What the job disks' limit is, said under it.
    static let jobDisks = "The most disk space all running jobs can use together. Each job's disk is created when it starts and deleted when it ends."
    /// What the kinds of job are, and what each count is of, said over them.
    static let githubSizes = "Linux jobs get the same size as on GitHub, unless their workflow sets another. Each count is for that kind of job alone."

    /// What keeps Linux jobs from using all the CPUs and memory given, with its numbers; nil when nothing does.
    func held(freeGB: Int?) -> String? {
        let plan = capacity(freeGB: freeGB), disks = disks(freeGB: freeGB)
        guard disks > 0, [false, true].contains(where: { plan.githubJobs(publicRepo: $0) == plan.slots && plan.roomFor(publicRepo: $0) > plan.slots }) else { return nil }
        if jobsHold(freeGB: freeGB) { return "Limited to \(jobs) job\(jobs == 1 ? "" : "s") at once." }
        let fits = "That fits \(disks) job\(disks == 1 ? "" : "s"): each needs \(linuxDiskGB) GB"
        if let free = freeGB, free - 10 < totalDiskGB { return "\(free) GB is free on this disk. \(fits), and 10 GB stays free." }
        return "Job disks are limited to \(totalDiskGB) GB. \(fits)."
    }

    /// Whether the jobs-at-once limit is what does, before the disk.
    func jobsHold(freeGB: Int?) -> Bool { jobs > 0 && jobs <= disks(freeGB: freeGB) }

    /// The limit on job disks with which as many jobs fit as the CPUs and memory given have room for, or as this disk has;
    /// nil where raising it lets no more in.
    func diskForAll(freeGB: Int?) -> Int? {
        guard held(freeGB: freeGB) != nil, !jobsHold(freeGB: freeGB) else { return nil }
        let plan = capacity(freeGB: freeGB), most = max(plan.roomFor(publicRepo: false), plan.roomFor(publicRepo: true))
        let room = min(16000, freeGB.map { $0 - 10 } ?? 16000)
        let whole = min((jobs == 0 ? most : min(most, jobs)) * diskGB, room / diskGB * diskGB)
        return whole > totalDiskGB ? min(room, (whole + 9) / 10 * 10) : nil
    }

    func capacity(freeGB: Int?) -> Capacity {
        let slots = min(slots, disks(freeGB: freeGB))
        // Even a custom request needs at least one CPU and one GB per VM.
        return Capacity(slots: min(slots, total.cpus, total.memoryGB), available: total, perJob: Resources(cpus: cpus, memoryGB: memoryGB), grows: true)
    }

    /// Raises only the limits that a job of GitHub's size needs (a private repository's, or a public one's), on a Mac that
    /// has them.
    mutating func allowJob(publicRepo: Bool, on machine: Resources) {
        let job = Resources.github(publicRepo: publicRepo)
        guard machine.fits(job) else { return }
        total.cpus = max(job.cpus, total.cpus)
        total.memoryGB = max(job.memoryGB, total.memoryGB)
        cpus = max(job.cpus, cpus)
        memoryGB = max(job.memoryGB, memoryGB)
    }

    /// Why no job of GitHub's size from a public repository, or a private one, gets room by the cores and memory given; and
    /// the words of what allows it (`allowJob`), on a Mac that has enough. Nil where one does.
    struct Short: Equatable { let why: String; let allow: String? }
    func short(publicRepo: Bool, on machine: Resources) -> Short? {
        let job = Resources.github(publicRepo: publicRepo)
        let each = Resources(cpus: min(cpus, total.cpus), memoryGB: min(memoryGB, total.memoryGB))
        guard !each.fits(job) else { return nil }
        let enough = machine.fits(job), has = enough ? each : machine
        // (Only what there is too little of.)
        func said(_ r: Resources, _ of: String = "") -> String {
            [job.cpus > has.cpus ? "\(r.cpus) core\(r.cpus == 1 ? "" : "s")" : nil, job.memoryGB > has.memoryGB ? "\(r.memoryGB) GB\(of)" : nil].compactMap { $0 }.joined(separator: " and ")
        }
        return Short(why: "Needs \(said(job, " of memory")). \(enough ? "You allow \(said(has)) per job." : "This Mac has \(said(has)).")", allow: enough ? "Allow \(said(job)) per job" : nil)
    }

    static var saved: Settings { load(.standard, machine: .machine, joined: HostProgram.joined) }

    /// The settings kept; for those never set, what a Mac starts with: no limit on jobs at once, each counted at the
    /// 14 GB of disk GitHub promises, which grows to 60 GB while there is room. A Mac that `joined` before those were
    /// so keeps what it had: two jobs at once, 60 GB each, that do not grow.
    static func load(_ d: UserDefaults, machine: Resources, joined: Bool = true) -> Settings {
        func int(_ k: String, _ v: Int) -> Int { d.object(forKey: k) == nil ? v : d.integer(forKey: k) }
        let total = Resources(cpus: min(machine.cpus, max(1, int("totalCPUs", machine.half.cpus))),
                              memoryGB: min(machine.memoryGB, max(2, int("totalMemoryGB", machine.half.memoryGB))))
        let jobs = min(16, max(0, int("jobs", joined ? 2 : 0)))
        let disk = min(1000, max(14, int("diskGB", joined ? 60 : 14)))
        let grow = min(1000, max(disk, int("growGB", joined || d.object(forKey: "diskGB") != nil ? disk : 60)))
        // (One at once is what a Mac set up before may have kept: on, like any other, as there is no such limit now.)
        let macos = min(2, max(0, int("macosJobs", joined ? 1 : 2)))
        // Preserve the old maximum across all possible concurrent VMs on first use.
        let slots = min(jobs, total.cpus, total.memoryGB)
        let shared = jobs == 0 ? 160 : slots * disk + min(slots, macos) * max(0, 100 - disk)
        return Settings(jobs: jobs,
                        cpus: min(total.cpus, max(1, int("cpus", 4))),
                        memoryGB: min(total.memoryGB, max(2, int("memoryGB", 16))),
                        diskGB: disk, macosJobs: macos > 0 ? 2 : 0, slim: d.bool(forKey: "slim"), total: total,
                        totalDiskGB: min(16000, max(14, int("totalDiskGB", shared))), growGB: grow,
                        cacheGB: min(1000, max(0, int("cacheGB", 0))), x64Jobs: d.bool(forKey: "x64Jobs"))
    }

    /// Whether what is kept is still one macOS job at once, as a Mac set up before had: its service was started so.
    static func keptOneMacosJob(_ d: UserDefaults, joined: Bool) -> Bool { joined && (d.object(forKey: "macosJobs") == nil || d.integer(forKey: "macosJobs") == 1) }

    func save(_ d: UserDefaults = .standard) {
        d.set(totalDiskGB, forKey: "totalDiskGB")
        d.set(growGB, forKey: "growGB")
        d.set(total.cpus, forKey: "totalCPUs")
        d.set(total.memoryGB, forKey: "totalMemoryGB")
        d.set(jobs, forKey: "jobs"); d.set(cpus, forKey: "cpus"); d.set(memoryGB, forKey: "memoryGB"); d.set(diskGB, forKey: "diskGB"); d.set(macosJobs, forKey: "macosJobs"); d.set(slim, forKey: "slim"); d.set(cacheGB, forKey: "cacheGB"); d.set(x64Jobs, forKey: "x64Jobs")
    }

    var flags: [String] {
        // A service rolled back before shared limits ignores the newer flags. Its legacy slot count
        // must be safe even when every job uses its largest allowed CPU, memory and disk allocation.
        let macSlots = min(macosJobs, totalDiskGB / 100)
        let disk = max(linuxDiskGB, macSlots > 0 ? 100 : 0)
        let legacy = max(1, min(slots, total.cpus / cpus, total.memoryGB / memoryGB, totalDiskGB / disk))
        return ["--github-sizing=true", "--total-cpus=\(total.cpus)", "--total-memory-gb=\(total.memoryGB)",
                "--total-disk-gb=\(totalDiskGB)", "--jobs=\(legacy)", "--shared-jobs=\(slots)",
                "--cpus=\(cpus)", "--memory-gb=\(memoryGB)", "--disk-gb=\(linuxDiskGB)",
                "--macos-jobs=\(macSlots)", "--image=\(slim ? "slim" : "full")"] + (linuxDiskMostGB > linuxDiskGB ? ["--disk-grow-gb=\(linuxDiskMostGB)"] : []) + (cacheGB > 0 ? ["--cache-gb=\(cacheGB)"] : []) + (x64Jobs ? ["--x64-jobs=true"] : [])
    }
}
