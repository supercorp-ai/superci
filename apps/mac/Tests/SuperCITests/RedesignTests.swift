import XCTest
@testable import SuperCI

/// The redesign's own sayings: host notes made short, the app's update against the host, job times.
final class RedesignTests: XCTestCase {
    let x64 = "No x64 jobs: GitHub's full image needs about 66 GB and a job 20 GB, with 10 GB kept free; 91 GB is free here. Free some room, lower --disk-gb, or use --image=slim (fewer tools, about 3 GB)."

    func testDiskNotesSayTheShortfallAgainstTheDiskFreeNow() {
        let i = Issue(x64, free: 68)
        XCTAssertEqual(i.title, "No x64 jobs")
        XCTAssertEqual(i.detail, "Needs 28 GB more disk")
        XCTAssertEqual(i.fixes, [.resources, .images])
        // (Without the figure now, the note's own; with room freed since, no number that could be wrong.)
        XCTAssertEqual(Issue(x64).detail, "Needs 5 GB more disk")
        XCTAssertEqual(Issue(x64, free: 200).detail, "Not enough disk")
    }

    func testMacosNotesPointToImagesOnly() {
        let i = Issue("No macOS jobs: their image needs about 60 GB here while it is made, with 10 GB kept free, and 41 GB is free. Free some room, or --macos-jobs=0.", free: 41)
        XCTAssertEqual(i.title, "No macOS jobs")
        XCTAssertEqual(i.detail, "Needs 29 GB more disk")
        XCTAssertEqual(i.fixes, [.images])
    }

    func testOtherNotesKeepTheirFirstClauseAndOfferNoPage() {
        let memory = Issue("No further jobs while this Mac is short of memory.")
        XCTAssertEqual(memory.title, "No further jobs while this Mac is short of memory")
        XCTAssertEqual(memory.detail, "")
        XCTAssertEqual(memory.fixes, [])
        let failed = Issue("No Linux jobs: could not get superci-image 0.25.3 from ghcr.io. It is tried again in an hour.")
        XCTAssertEqual(failed.detail, "Could not get superci-image 0.25.3 from ghcr.io")
        XCTAssertEqual(failed.fixes, [])
    }

    func testTheAppRestartsForANewerOneOnDiskAndIsOfferedTheHostsVersion() {
        XCTAssertEqual(AppVersion.state(host: "0.25.3", running: "0.25.3", onDisk: "0.25.3"), .current)
        XCTAssertEqual(AppVersion.state(host: "0.25.4", running: "0.25.3", onDisk: "0.25.4"), .restart("0.25.4"))
        XCTAssertEqual(AppVersion.state(host: "0.25.10", running: "0.25.9", onDisk: "0.25.9"), .available("0.25.10"))
        // (An older app put on disk is no restart; a host behind the app offers nothing; a build with no version is current.)
        XCTAssertEqual(AppVersion.state(host: "0.25.3", running: "0.25.4", onDisk: "0.25.3"), .current)
        XCTAssertEqual(AppVersion.state(host: nil, running: "0.25.3", onDisk: nil), .current)
        XCTAssertEqual(AppVersion.state(host: "0.26.0", running: nil, onDisk: nil), .current)
    }

    func testJobTimesSaySecondsMinutesAndHours() {
        XCTAssertEqual(took(0), "0s")
        XCTAssertEqual(took(59), "59s")
        XCTAssertEqual(took(73), "1m 13s")
        XCTAssertEqual(took(3600), "1h 00m")
        XCTAssertEqual(took(4385), "1h 13m")
        let now = Date(timeIntervalSince1970: 1_000)
        XCTAssertEqual(since(990_000, now: now), "10s")
        // (A clock behind the host's start says no time, not a negative one.)
        XCTAssertEqual(since(1_005_000, now: now), "0s")
    }
}
