import XCTest
@testable import SuperCI

final class RecentJobsTests: XCTestCase {
    let log = URL(fileURLWithPath: "/tmp/runner.log")

    func testOnlyTheAssignedJobAndItsOwnResultCount() throws {
        let start = "2026-12-12 04:12:10Z: Running job: release-checks\r\n"
        let end = "2026-12-12 04:14:15Z: Job release-checks completed with result: Succeeded\r\n"
        let record = try XCTUnwrap(RecentJob(log: log, console: start + end + "superci-init ended: exit status: 1\n"))
        XCTAssertEqual(record.name, "release-checks")
        XCTAssertEqual(record.seconds, 125)
        XCTAssertEqual(record.result, .passed)
        XCTAssertEqual(RecentJob(log: log, console: start + end.replacingOccurrences(of: "Succeeded", with: "Failed"))?.result, .failed)
        XCTAssertEqual(RecentJob(log: log, console: start + end.replacingOccurrences(of: "Succeeded", with: "Canceled"))?.result, .cancelled)
        XCTAssertEqual(RecentJob(log: log, console: start + end.replacingOccurrences(of: "release-checks", with: "build"))?.result, .unknown)
        XCTAssertNil(RecentJob(log: log, console: "2026-12-12 04:12:07Z: Listening for Jobs\nRunner stopped."))
        XCTAssertNil(RecentJob(log: log, console: end))
    }

    func testHistoryLinksOnlyToTheAssignedGithubRun() throws {
        let start = "SuperCI allocation 4 16384 20\n2026-12-12 04:12:10Z: Running job: build\n"
        let job = try XCTUnwrap(RecentJob(log: log, console: start + "SuperCI run acme/tools 42 VGVzdA==\n"))
        XCTAssertEqual(job.source, "acme/tools · Test")
        XCTAssertEqual(job.run?.absoluteString, "https://github.com/acme/tools/actions/runs/42")
        XCTAssertEqual(job.allocation, "4 cores · 16 GB memory · 20 GB disk limit")
        for bad in ["acme/.. 12", "https://example.org 1", "acme/tools 0", "a/b/c 12", "a/b nope"] {
            XCTAssertNil(RecentJob(log: log, console: start + "SuperCI run " + bad)?.run)
        }
    }

    func testOnlyKnownPrivateStandardJobsGetAnEstimate() {
        let start = "SuperCI allocation 2 8192 20\n2026-12-12 04:12:10Z: Running job: build\n"
        let done = "2026-12-12 04:13:11Z: Job build completed with result: Succeeded\n"
        let run = "SuperCI run acme/tools 42 VGVzdA=="
        let record = { (text: String) in RecentJob(log: self.log, console: text)?.githubEstimate }
        XCTAssertEqual(record(start + done + run + " true"), 0.01)
        XCTAssertNil(record(start + done + run + " false"))
        XCTAssertNil(record(start + done + run))
        XCTAssertNil(record(start + run + " true"))
        XCTAssertNil(record(start.replacingOccurrences(of: "2 8192", with: "4 16384") + done + run + " true"))
    }

    func testTheCostSaysHowManyOfTheJobsItIsOf() throws {
        let job = { (size: String) in try XCTUnwrap(RecentJob(log: self.log, console: "SuperCI allocation \(size) 14\n2026-12-12 04:12:10Z: Running job: build\n2026-12-12 04:13:11Z: Job build completed with result: Succeeded\nSuperCI run acme/tools 42 VGVzdA== true")) }
        XCTAssertEqual(GitHubCost.counted([try job("2 8192"), try job("4 12288"), try job("4 12288")]), "For 1 of the 3 jobs here")
        XCTAssertEqual(GitHubCost.counted([try job("2 8192")]), "For 1 of the 1 job here")
    }

    func testIdleMenuUsesTheMostRecentCompletionAndSkipsUnfinishedJobs() throws {
        let start = "2026-12-12 04:12:10Z: Running job: build\n"
        let end = "2026-12-12 04:14:15Z: Job build completed with result: Succeeded\n"
        let build = try XCTUnwrap(RecentJob(log: log, console: start + end))
        let later = try XCTUnwrap(RecentJob(log: log, console: start.replacingOccurrences(of: "12:10", with: "13:10") +
            end.replacingOccurrences(of: "14:15", with: "13:15")))
        let unfinished = try XCTUnwrap(RecentJob(log: log, console: start))
        XCTAssertNil(RecentJob.lastFinished([unfinished]))
        let last = try XCTUnwrap(RecentJob.lastFinished([later, unfinished, build]))
        XCTAssertEqual(last.seconds, 125)
        XCTAssertTrue(last.menuText(now: last.started.addingTimeInterval(185)).hasPrefix("Last job · build · Passed "))
    }

    func testAppAndHostVersionsAreDistinct() {
        XCTAssertEqual(versions(app: "0.22.0", host: "0.23.5"), "SuperCI 0.22.0 · Host 0.23.5")
        XCTAssertEqual(versions(app: "0.23.5", host: "0.23.5"), "SuperCI 0.23.5")
        XCTAssertEqual(versions(app: "0.23.5", host: nil), "SuperCI 0.23.5")
    }

    func testHistoryReadsOnlyLocalJobLogsAndOrdersByActualStart() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        func write(_ name: String, _ text: String) throws {
            try Data(text.utf8).write(to: folder.appendingPathComponent(name))
        }
        try write("early.log", "2026-12-12 03:56:18Z: Running job: changes\r\n")
        try write("unassigned.log", "Process terminated before connecting.\n")
        try write("late.log", "2026-12-12 04:12:10Z: Running job: release-checks\r\n")
        try write("ignore.txt", "2026-12-12 05:12:10Z: Running job: ignore\n")
        try FileManager.default.createSymbolicLink(at: folder.appendingPathComponent("link.log"),
                                                   withDestinationURL: folder.appendingPathComponent("early.log"))
        XCTAssertEqual(RecentJob.read(from: folder).map(\.name), ["release-checks", "changes"])
    }
}
