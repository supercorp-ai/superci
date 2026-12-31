// The host follows the app: a service the app made (`service create --by-app`) runs while the app does. Quitting stops
// it, after the jobs running here finish (or ends them, when asked); opening the app starts it again. A service made
// from the command line is not the app's: the app leaves it running, as it found it.
import AppKit

/// Whether superci-host is kept running as a service for this Mac's folder, and whose it is.
struct HostService: Equatable, Decodable {
    let service: Bool
    let byApp: Bool
    enum CodingKeys: String, CodingKey { case service, byApp = "by_app" }
}

enum Lifecycle {
    /// What opening the app does to the service: start it (not running: it was stopped as the app quit, or never
    /// made), take it as the app's (the first start since the host followed the app, of a Mac the app was serving
    /// with before: its service then had no mark), or nothing (the app's already, or the command line's). The app's own
    /// that was started with one macOS job at once (`oneMacosJob`) is started again, with as many as fit.
    enum Launch: Equatable { case start, adopt, nothing }

    static func launch(joined: Bool, service: HostService?, adopted: Bool, oneMacosJob: Bool = false) -> Launch {
        guard joined, let service else { return .nothing }
        if !service.service { return .start }
        if !service.byApp && !adopted { return .adopt }
        if service.byApp && oneMacosJob { return .start }
        return .nothing
    }

    /// Whether opening the app shows its window: when a person opened it, not when macOS did at sign-in (`signIn`: it said
    /// so). Should macOS not say it: SuperCI opens at login (`atLogin`), and the session (`session`, seconds) just began.
    static func opensWindow(signIn: Bool, atLogin: Bool, session: TimeInterval?) -> Bool {
        !signIn && !(atLogin && session.map { $0 < 60 } == true)
    }

    /// What quitting does: quit at once (not the app's to stop, or nothing running: its service stopped then), or ask
    /// about the jobs running here first. The app that starts again (`AppVersion.relaunch`) leaves its service as it is.
    enum Quit: Equatable { case now(stop: Bool), ask(running: Int) }

    static func quit(service: HostService?, running: Int, restarting: Bool = false) -> Quit {
        guard !restarting, let service, service.service, service.byApp else { return .now(stop: false) }
        return running > 0 ? .ask(running: running) : .now(stop: true)
    }

    /// The question asked, in its words: its title, what it says, and its buttons (the first the default).
    static func question(running n: Int) -> (title: String, detail: String, buttons: [String]) {
        let jobs = n == 1 ? "1 job is" : "\(n) jobs are"
        return ("\(jobs) running on this Mac",
                "SuperCI stops when you quit. It can take no new jobs and quit when \(n == 1 ? "this one finishes" : "these finish"), or stop \(n == 1 ? "it" : "them") now: a stopped job fails.",
                ["Quit When Finished", "Stop Jobs and Quit", "Cancel"])
    }

    /// How it stands while it waits to quit: the words the menu and its window show.
    static func quitting(running n: Int) -> String { n == 1 ? "Quitting after 1 job" : "Quitting after \(n) jobs" }
}

extension HostProgram {
    /// Its service for this Mac's folder, as `service retrieve` says it (none when it cannot say).
    static func service() -> HostService? {
        let (ok, said) = run(["service", "retrieve"])
        return ok ? try? JSONDecoder().decode(HostService.self, from: Data(said.utf8)) : nil
    }

    /// Stops its service (and its jobs, when `endJobs`).
    @discardableResult
    static func stop(endJobs: Bool = false) -> (Bool, String) { run(["service", "delete"] + (endJobs ? ["--end-jobs"] : [])) }
}
