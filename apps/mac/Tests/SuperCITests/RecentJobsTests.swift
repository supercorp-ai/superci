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

    func testAppAndHostVersionsAreDistinct() {
        XCTAssertEqual(versions(app: "0.22.0", host: "0.23.5"), "SuperCI 0.22.0 · Host 0.23.5")
        XCTAssertEqual(versions(app: "0.23.5", host: "0.23.5"), "SuperCI 0.23.5")
        XCTAssertEqual(versions(app: "0.23.5", host: nil), "SuperCI 0.23.5")
    }
}
