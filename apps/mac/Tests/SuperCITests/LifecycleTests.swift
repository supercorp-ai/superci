import XCTest
@testable import SuperCI

/// The host follows the app: what opening and quitting do to the service, by whose it is and what runs.
final class LifecycleTests: XCTestCase {
    let app = HostService(service: true, byApp: true)
    let cli = HostService(service: true, byApp: false)
    let none = HostService(service: false, byApp: false)

    func testOpeningStartsAStoppedServiceAdoptsAnUnmarkedOneOnceAndLeavesTheRest() {
        XCTAssertEqual(Lifecycle.launch(joined: true, service: none, adopted: true), .start)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: none, adopted: false), .start)
        // (The 0.26 app's service had no mark: taken as the app's the first time, then a command line's is left.)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: cli, adopted: false), .adopt)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: cli, adopted: true), .nothing)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: app, adopted: true), .nothing)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: app, adopted: false), .nothing)
        // (Its own, started when one macOS job ran at once: again, with as many as fit. The command line's stays as it is.)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: app, adopted: true, oneMacosJob: true), .start)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: cli, adopted: true, oneMacosJob: true), .nothing)
        // (Not joined, or the host not answering: nothing to start.)
        XCTAssertEqual(Lifecycle.launch(joined: false, service: none, adopted: false), .nothing)
        XCTAssertEqual(Lifecycle.launch(joined: true, service: nil, adopted: false), .nothing)
    }

    func testQuittingStopsOnlyTheAppsServiceAndAsksWhileJobsRun() {
        XCTAssertEqual(Lifecycle.quit(service: app, running: 0), .now(stop: true))
        XCTAssertEqual(Lifecycle.quit(service: app, running: 1), .ask(running: 1))
        XCTAssertEqual(Lifecycle.quit(service: app, running: 3), .ask(running: 3))
        XCTAssertEqual(Lifecycle.quit(service: cli, running: 2), .now(stop: false))
        XCTAssertEqual(Lifecycle.quit(service: none, running: 0), .now(stop: false))
        XCTAssertEqual(Lifecycle.quit(service: HostService(service: false, byApp: true), running: 1), .now(stop: false))
        XCTAssertEqual(Lifecycle.quit(service: nil, running: 1), .now(stop: false))
        // (Started again, for a version just installed: it serves on, and its jobs with it.)
        XCTAssertEqual(Lifecycle.quit(service: app, running: 0, restarting: true), .now(stop: false))
        XCTAssertEqual(Lifecycle.quit(service: app, running: 1, restarting: true), .now(stop: false))
    }

    func testTheQuestionAndTheWaitSayHowManyJobs() {
        let one = Lifecycle.question(running: 1)
        XCTAssertEqual(one.title, "1 job is running on this Mac")
        XCTAssertEqual(one.detail, "SuperCI stops when you quit. It can take no new jobs and quit when this one finishes, or stop it now: a stopped job fails.")
        XCTAssertEqual(one.buttons, ["Quit When Finished", "Stop Jobs and Quit", "Cancel"])
        let two = Lifecycle.question(running: 2)
        XCTAssertEqual(two.title, "2 jobs are running on this Mac")
        XCTAssertEqual(two.detail, "SuperCI stops when you quit. It can take no new jobs and quit when these finish, or stop them now: a stopped job fails.")
        XCTAssertEqual(Lifecycle.quitting(running: 1), "Quitting after 1 job")
        XCTAssertEqual(Lifecycle.quitting(running: 0), "Quitting after 0 jobs")
        XCTAssertEqual(Lifecycle.quitting(running: 4), "Quitting after 4 jobs")
    }

    func testTheServiceIsReadAsTheHostSaysIt() throws {
        XCTAssertEqual(try JSONDecoder().decode(HostService.self, from: Data(#"{"service":true,"by_app":false}"#.utf8)), cli)
        XCTAssertEqual(try JSONDecoder().decode(HostService.self, from: Data(#"{"by_app":true,"service":true}"#.utf8)), app)
        XCTAssertThrowsError(try JSONDecoder().decode(HostService.self, from: Data(#"{"service":true}"#.utf8)))
    }
}
