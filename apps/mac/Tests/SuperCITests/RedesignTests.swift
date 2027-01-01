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

    /// Its image there, a job's own disk alone may not fit: how much is missing then too (issue 339).
    func testAJobsOwnDiskThatDoesNotFitSaysHowMuchIsMissing() {
        let job = Issue("No further jobs: a job's disk is 60 GB, with 10 GB kept free; 12 GB is free here. Free some room, or lower --disk-gb.", free: 12)
        XCTAssertEqual(job.title, "No further jobs")
        XCTAssertEqual(job.detail, "Needs 58 GB more disk")
        XCTAssertEqual(job.fixes, [.resources, .images])
        let grown = Issue("No macOS jobs: the disk of one can grow to 100 GB, with 10 GB kept free; 41 GB is free here.")
        XCTAssertEqual(grown.detail, "Needs 69 GB more disk")
        XCTAssertEqual(grown.fixes, [.images])
    }

    func testOtherNotesKeepTheirFirstClauseAndOfferNoPage() {
        let memory = Issue("No further jobs while this Mac is short of memory.")
        XCTAssertEqual(memory.title, "No further jobs")
        XCTAssertEqual(memory.detail, "Short of memory")
        XCTAssertEqual(memory.fixes, [])
        let failed = Issue("No Linux jobs: could not get superci-image 0.25.3 from ghcr.io. It is tried again in an hour.")
        XCTAssertEqual(failed.detail, "Could not get superci-image 0.25.3 from ghcr.io")
        XCTAssertEqual(failed.fixes, [])
    }

    func testAMacOnWithNoRoomForAReasonCannotTakeJobsAndOneWithRoomOrPausedIsNotSaidSo() throws {
        func status(_ state: String, linux: Int, notes: [String], running: String = "[]") throws -> Status {
            let room = #"{"jobs":2,"linux_jobs":\#(linux),"cpus":12,"memory_mb":16384,"job_cpus":4,"job_memory_mb":8192,"notes":\#(String(data: try JSONEncoder().encode(notes), encoding: .utf8)!)}"#
            return try JSONDecoder().decode(Status.self, from: Data(#"{"state":"\#(state)","room":\#(room),"running":\#(running)}"#.utf8))
        }
        XCTAssertTrue(try status("on", linux: 0, notes: ["No jobs: ghcr.io: operation timed out."]).blocked)
        XCTAssertFalse(try status("on", linux: 2, notes: ["No x64 jobs: ghcr.io: operation timed out."]).blocked, "room for Linux jobs")
        XCTAssertFalse(try status("on", linux: 0, notes: ["Paused: no new jobs."]).blocked, "paused is said apart")
        XCTAssertFalse(try status("on", linux: 0, notes: []).blocked, "full of its own jobs, with no reason given")
        XCTAssertFalse(try status("paused", linux: 0, notes: ["No jobs: ghcr.io: operation timed out."]).blocked)
    }

    func testANoteFromADownloadTheNetworkFailedSaysSoNotTheErrorsWords() {
        let dns = Issue("No jobs: supercorp-ai/superci-image: io: failed to lookup address information: nodename nor servname provided, or not known.")
        XCTAssertEqual(dns.title, "No jobs")
        XCTAssertEqual(dns.detail, "Couldn't download its image")
        XCTAssertEqual(Issue("No x64 jobs: ghcr.io: operation timed out.").detail, "Couldn't download its image")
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
