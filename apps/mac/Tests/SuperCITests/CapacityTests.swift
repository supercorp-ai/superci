import XCTest
@testable import SuperCI

final class CapacityTests: XCTestCase {
    let mac = Resources(cpus: 15, memoryGB: 24)

    func testRollbackKeepsTheJoinedHostAndRestoresMissingPrograms() {
        XCTAssertFalse(installHost(current: [0,23,5], bundled: [0,23,6], joined: true))
        XCTAssertTrue(installHost(current: [], bundled: [0,23,6], joined: true))
        XCTAssertTrue(installHost(current: [0,23,5], bundled: [0,23,6], joined: false))
        XCTAssertFalse(installHost(current: [0,23,7], bundled: [0,23,6], joined: false))
    }

    func testGithubDefaultsRespectSharedLimitsAndExplicitCaps() {
        var s = Settings(jobs: 16, cpus: 7, memoryGB: 8, diskGB: 20, macosJobs: 0, slim: true, total: mac.half, totalDiskGB: 120)
        XCTAssertTrue(s.flags.contains("--github-sizing=true"))
        XCTAssertTrue(s.flags.contains("--shared-jobs=16"))
        XCTAssertTrue(s.flags.contains("--jobs=1"))
        s.macosJobs = 2
        XCTAssertTrue(s.flags.contains("--macos-jobs=1"))
        s.totalDiskGB = 99
        XCTAssertTrue(s.flags.contains("--macos-jobs=0"))
        s.totalDiskGB = 120
        s.macosJobs = 0
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: true), 0)
        // (Counted at half the memory each gets: a Mac's Linux VMs give back what their jobs don't use.)
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: false), 3)
        s.total = mac
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: true), 0)
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: false), 6)
        s.memoryGB = 16
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: true), 3)
        XCTAssertEqual(s.capacity(freeGB: 29).githubJobs(publicRepo: false), 0)
        s.cpus = 3
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: true), 0)
    }

    func testCachesAreAutomaticUntilALimitIsChosen() {
        var s = Settings(jobs: 16, cpus: 4, memoryGB: 8, diskGB: 20, macosJobs: 0, slim: true, total: mac, totalDiskGB: 120)
        XCTAssertFalse(s.flags.contains { $0.hasPrefix("--cache-gb") })
        s.cacheGB = 50
        XCTAssertTrue(s.flags.contains("--cache-gb=50"))
    }

    func testRoomForAJobOfGitHubsSizeRaisesOnlyTheLimitsThatNeedIt() {
        var s = Settings(jobs: 16, cpus: 7, memoryGB: 8, diskGB: 20, macosJobs: 0, slim: true, total: mac.half, totalDiskGB: 60)
        let before = s
        s.allowJob(publicRepo: true, on: Resources(cpus: 8, memoryGB: 8))
        XCTAssertEqual(s, before)
        // (Why none fits: what there is too little of, and the limit that is; on a Mac that has less, that.)
        XCTAssertNil(s.short(publicRepo: false, on: mac))
        XCTAssertEqual(s.short(publicRepo: true, on: mac), .init(why: "Needs 16 GB of memory. You allow 8 GB per job.", allow: "Allow 16 GB per job"))
        XCTAssertEqual(s.short(publicRepo: true, on: Resources(cpus: 8, memoryGB: 8)), .init(why: "Needs 16 GB of memory. This Mac has 8 GB.", allow: nil))
        s.allowJob(publicRepo: true, on: mac)
        XCTAssertNil(s.short(publicRepo: true, on: mac))
        XCTAssertEqual(s.total, Resources(cpus: 7, memoryGB: 16))
        XCTAssertEqual(s.cpus, 7)
        XCTAssertEqual(s.memoryGB, 16)
        XCTAssertEqual(s.capacity(freeGB: 151).githubJobs(publicRepo: true), 1)
        XCTAssertEqual(s.totalDiskGB, 60)
        XCTAssertEqual(s.diskGB, 20)
        XCTAssertTrue(s.flags.contains("--jobs=1"))
        // A Mac of 8 GB gives a job half of it at first: too little for a private repository's, and each limit counts.
        var air = Settings(jobs: 0, cpus: 4, memoryGB: 4, diskGB: 14, macosJobs: 0, slim: true, total: Resources(cpus: 4, memoryGB: 4), totalDiskGB: 60)
        let eight = Resources(cpus: 8, memoryGB: 8)
        XCTAssertEqual(air.short(publicRepo: false, on: eight), .init(why: "Needs 8 GB of memory. You allow 4 GB per job.", allow: "Allow 8 GB per job"))
        air.allowJob(publicRepo: false, on: eight)
        XCTAssertEqual([air.total, Resources(cpus: air.cpus, memoryGB: air.memoryGB)], [Resources(cpus: 4, memoryGB: 8), Resources(cpus: 4, memoryGB: 8)])
        XCTAssertNil(air.short(publicRepo: false, on: eight))
        (air.cpus, air.memoryGB) = (1, 8)
        XCTAssertEqual(air.short(publicRepo: false, on: eight), .init(why: "Needs 2 cores. You allow 1 core per job.", allow: "Allow 2 cores per job"))
        (air.cpus, air.total.cpus) = (2, 1)
        XCTAssertEqual(air.short(publicRepo: false, on: eight), .init(why: "Needs 2 cores. You allow 1 core per job.", allow: "Allow 2 cores per job"))
        (air.cpus, air.memoryGB, air.total) = (2, 12, Resources(cpus: 7, memoryGB: 12))
        XCTAssertEqual(air.short(publicRepo: true, on: mac), .init(why: "Needs 4 cores and 16 GB of memory. You allow 2 cores and 12 GB per job.", allow: "Allow 4 cores and 16 GB per job"))
        XCTAssertEqual(air.short(publicRepo: true, on: Resources(cpus: 2, memoryGB: 12)), .init(why: "Needs 4 cores and 16 GB of memory. This Mac has 2 cores and 12 GB.", allow: nil))
    }

    func testExistingSettingsKeepHalfUntilChanged() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(16, forKey: "jobs")
        defaults.set(7, forKey: "cpus")
        defaults.set(8, forKey: "memoryGB")
        defaults.set(20, forKey: "diskGB")
        // One 100 GB macOS VM and six 20 GB Linux VMs, or seven Linux VMs on their own.
        XCTAssertEqual(Settings.load(defaults, machine: mac).totalDiskGB, 220)
        defaults.set(0, forKey: "macosJobs")
        var s = Settings.load(defaults, machine: mac)
        XCTAssertEqual(s.totalDiskGB, 140)
        s.totalDiskGB = 60
        XCTAssertTrue(s.flags.contains("--total-disk-gb=60"))
        XCTAssertEqual(s.total, Resources(cpus: 7, memoryGB: 12))
        XCTAssertEqual(s.capacity(freeGB: 151).jobs, 1)
        s.total = mac
        let full = s.capacity(freeGB: 151)
        XCTAssertEqual(full.jobs, 3)
        XCTAssertEqual(full.standard, Resources(cpus: 4, memoryGB: 8))
        XCTAssertEqual(full.peak, mac)
        XCTAssertTrue(s.flags.contains("--total-cpus=15"))
        XCTAssertTrue(s.flags.contains("--total-memory-gb=24"))
        s.save(defaults)
        XCTAssertEqual(Settings.load(defaults, machine: mac), s)
        s.memoryGB = 16
        XCTAssertEqual(s.capacity(freeGB: 151).jobs, 3)
        s.cpus = 15
        s.memoryGB = 24
        XCTAssertEqual(s.capacity(freeGB: 151).standard, Resources(cpus: 4, memoryGB: 16))
        XCTAssertTrue(s.flags.contains("--cpus=15"))
        XCTAssertTrue(s.flags.contains("--memory-gb=24"))
    }

    /// What CPUs and memory alone have room for, and what keeps jobs from it: the disk, or the jobs at once.
    func testWhatKeepsJobsFromTheCPUsAndMemoryGivenIsSaid() {
        var s = Settings(jobs: 2, cpus: 4, memoryGB: 12, diskGB: 60, macosJobs: 1, slim: false, total: Resources(cpus: 9, memoryGB: 15), totalDiskGB: 160)
        XCTAssertEqual(s.capacity(freeGB: 122).githubJobs(publicRepo: false), 1)
        XCTAssertEqual(s.capacity(freeGB: 122).roomFor(publicRepo: false), 3)
        XCTAssertEqual(s.capacity(freeGB: 122).roomFor(publicRepo: true), 0)
        XCTAssertEqual(s.held(freeGB: 122), "122 GB is free on this disk. That fits 1 job: each needs 60 GB, and 10 GB stays free.")
        XCTAssertNil(s.diskForAll(freeGB: 122), "this disk has no more")
        // (With room on the disk: the limit on what jobs may use of it, and what it would be for as many as the rest has room for.)
        s.totalDiskGB = 100
        XCTAssertEqual(s.held(freeGB: 500), "Job disks are limited to 100 GB. That fits 1 job: each needs 60 GB.")
        XCTAssertEqual(s.diskForAll(freeGB: 500), 120, "two jobs at once, 60 GB each")
        XCTAssertNil(s.diskForAll(freeGB: 125), "no room for a second")
        s.jobs = 0
        XCTAssertEqual(s.diskForAll(freeGB: 500), 180)
        XCTAssertEqual(s.diskForAll(freeGB: 135), 120)
        XCTAssertEqual(s.diskForAll(freeGB: nil), 180)
        s.totalDiskGB = s.diskForAll(freeGB: 500)!
        XCTAssertNil(s.held(freeGB: 500))
        XCTAssertNil(s.diskForAll(freeGB: 500))
        (s.jobs, s.totalDiskGB) = (2, 160)
        s.diskGB = 30
        XCTAssertEqual(s.held(freeGB: 122), "Limited to 2 jobs at once.")
        s.jobs = 3
        XCTAssertNil(s.held(freeGB: 122))
        XCTAssertEqual(s.capacity(freeGB: 122).githubJobs(publicRepo: false), 3)
        s.total = mac
        XCTAssertEqual(s.capacity(freeGB: 122).roomFor(publicRepo: false), 6)
        XCTAssertEqual(s.capacity(freeGB: 122).roomFor(publicRepo: true), 3)
        // (The jobs at once and the disk both let in three: the one a click takes away is said first.)
        XCTAssertEqual(s.held(freeGB: 122), "Limited to 3 jobs at once.")
        s.jobs = 0
        XCTAssertEqual(s.held(freeGB: 122), "122 GB is free on this disk. That fits 3 jobs: each needs 30 GB, and 10 GB stays free.")
        XCTAssertNil(s.diskForAll(freeGB: 122))
        // (No room for one: said apart, as what to free.)
        XCTAssertNil(s.held(freeGB: 20))
    }

    /// No limit on jobs at once: as many as what they are given has room for.
    func testWithNoJobsLimitOnlyWhatTheyAreGivenLimitsThem() {
        var s = Settings(jobs: 0, cpus: 4, memoryGB: 16, diskGB: 14, macosJobs: 0, slim: false, total: mac, totalDiskGB: 160, growGB: 60)
        XCTAssertEqual(s.capacity(freeGB: 122).githubJobs(publicRepo: false), 6)
        XCTAssertEqual(s.capacity(freeGB: 122).githubJobs(publicRepo: true), 3)
        XCTAssertNil(s.held(freeGB: 122))
        XCTAssertTrue(s.flags.contains("--shared-jobs=64"))
        XCTAssertTrue(s.flags.contains("--jobs=1"))
        XCTAssertTrue(s.flags.contains("--disk-gb=14"))
        XCTAssertTrue(s.flags.contains("--disk-grow-gb=60"))
        s.jobs = 2
        XCTAssertTrue(s.jobsHold(freeGB: 122))
        XCTAssertEqual(s.held(freeGB: 122), "Limited to 2 jobs at once.")
        s.jobs = 1
        XCTAssertEqual(s.held(freeGB: 122), "Limited to 1 job at once.")
        s.jobs = 2
        // (A disk that grows no further than what it is counted at does not grow.)
        s.growGB = 14
        XCTAssertFalse(s.flags.contains { $0.hasPrefix("--disk-grow-gb") })
    }

    /// macOS jobs are on or off: on, as many as fit, up to the two Apple allows.
    func testMacosJobsAreOnOrOffAndLimitedByWhatTheyAreGiven() {
        var s = Settings(jobs: 0, cpus: 4, memoryGB: 12, diskGB: 14, macosJobs: 2, slim: false, total: mac, totalDiskGB: 220)
        XCTAssertTrue(s.macosOn)
        s.macosOn = false
        XCTAssertEqual([s.macosJobs, s.macosRoom(freeGB: nil)], [0, 0])
        XCTAssertTrue(s.flags.contains("--macos-jobs=0"))
        s.macosOn = true
        XCTAssertTrue(s.flags.contains("--macos-jobs=2"))
        XCTAssertEqual(s.macosRoom(freeGB: 300), 2)
        // (Each keeps all its memory, 4 CPUs, and 100 GB of the disk given and free.)
        XCTAssertEqual(s.macosRoom(freeGB: 150), 1)
        XCTAssertEqual(s.macosRoom(freeGB: 104), 0)
        s.total = Resources(cpus: 10, memoryGB: 16)
        XCTAssertEqual(s.macosRoom(freeGB: 300), 1)
        s.total = Resources(cpus: 7, memoryGB: 24)
        XCTAssertEqual(s.macosRoom(freeGB: 300), 1)
    }

    /// A Mac not yet in a workspace starts with no jobs limit and disks that grow; one that is keeps what it had.
    func testWhatAMacStartsWithAndWhatOneThatJoinedKeeps() throws {
        let suite = UUID().uuidString
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let old = Settings.load(defaults, machine: mac, joined: true)
        XCTAssertEqual([old.jobs, old.diskGB, old.linuxDiskMostGB, old.totalDiskGB, old.macosJobs], [2, 60, 60, 160, 2])
        XCTAssertTrue(Settings.keptOneMacosJob(defaults, joined: true) && !Settings.keptOneMacosJob(defaults, joined: false))
        let new = Settings.load(defaults, machine: mac, joined: false)
        XCTAssertEqual([new.jobs, new.diskGB, new.linuxDiskMostGB, new.totalDiskGB, new.macosJobs], [0, 14, 60, 160, 2])
        // (Kept as it pairs: the same once it has joined.)
        new.save(defaults)
        XCTAssertFalse(Settings.keptOneMacosJob(defaults, joined: true))
        XCTAssertEqual(Settings.load(defaults, machine: mac, joined: true), new)
        // (One at once, kept before: as many as fit, like any other. None stays none.)
        defaults.set(1, forKey: "macosJobs")
        XCTAssertTrue(Settings.keptOneMacosJob(defaults, joined: true))
        XCTAssertEqual(Settings.load(defaults, machine: mac, joined: true), new)
        defaults.set(0, forKey: "macosJobs")
        XCTAssertFalse(Settings.keptOneMacosJob(defaults, joined: true))
        XCTAssertEqual(Settings.load(defaults, machine: mac, joined: true).macosJobs, 0)
        // (Saved before disks grew: they do not until that is chosen.)
        defaults.removeObject(forKey: "growGB")
        XCTAssertEqual(Settings.load(defaults, machine: mac, joined: false).linuxDiskMostGB, 14)
    }

    func testDiskReserveAndJobCountLimitThePreview() {
        var s = Settings(jobs: 16, cpus: 4, memoryGB: 8, diskGB: 20, macosJobs: 0, slim: true, total: mac, totalDiskGB: 120)
        XCTAssertEqual(s.capacity(freeGB: 29).jobs, 0)
        XCTAssertEqual(s.capacity(freeGB: 50).jobs, 2)
        XCTAssertEqual(s.capacity(freeGB: nil).jobs, 3)
        s.totalDiskGB = 14
        XCTAssertTrue(s.valid)
        XCTAssertTrue(s.flags.contains("--disk-gb=14"))
        XCTAssertEqual(s.capacity(freeGB: 24).jobs, 1)
        s.totalDiskGB = 13
        XCTAssertFalse(s.valid)
        s.totalDiskGB = 39
        XCTAssertEqual(s.capacity(freeGB: 151).jobs, 1)
        s.totalDiskGB = 40
        XCTAssertEqual(s.capacity(freeGB: 151).jobs, 2)
        s.jobs = 1
        XCTAssertEqual(s.capacity(freeGB: 151).peak, Resources(cpus: 4, memoryGB: 8))
        s.total.cpus = 3
        XCTAssertFalse(s.valid)
    }

    func testMenuUsesRemainingResourcesAndImageReadiness() throws {
        func room(_ cpu: Int, _ mb: Int, linux: Int = 7) throws -> Room {
            let json = #"{"jobs":7,"cpus":\#(cpu),"memory_mb":\#(mb),"job_cpus":7,"job_memory_mb":8192,"linux_jobs":\#(linux),"macos_jobs":2}"#
            return try JSONDecoder().decode(Room.self, from: Data(json.utf8))
        }
        XCTAssertEqual(try room(7, 12288).linuxCount, 1)
        XCTAssertEqual(try room(3, 12288).linuxCount, 0)
        XCTAssertEqual(try room(7, 4096).linuxCount, 0)
        XCTAssertEqual(try room(15, 24576, linux: 0).linuxCount, 0)
        XCTAssertEqual(try room(15, 24576).macCount, 2)
        XCTAssertEqual(try room(7, 12288).macCount, 1)
    }

    func testTheBarsAreOfWhatTheMacGivesNotOfWhatIsLeft() throws {
        // A Mac that gives 12 CPUs and 18 GB, with a job of 4 CPUs whose VM keeps 10 GB now: 8 of each are left.
        func room(_ cpu: Int, _ mb: Int) throws -> Room {
            try JSONDecoder().decode(Room.self, from: Data(#"{"jobs":6,"cpus":\#(cpu),"memory_mb":\#(mb),"job_cpus":4,"job_memory_mb":12288}"#.utf8))
        }
        let gives = Resources(cpus: 12, memoryGB: 18)
        XCTAssertEqual(try room(8, 8192).taken(of: gives), Resources(cpus: 4, memoryGB: 10))
        XCTAssertEqual(try room(12, 18432).taken(of: gives), Resources(cpus: 0, memoryGB: 0))
        // (Limits just lowered, not yet read by the host: none taken, never less.)
        XCTAssertEqual(try room(15, 24576).taken(of: gives), Resources(cpus: 0, memoryGB: 0))
    }

    func testAMacsGrowingVMsCountAsTheControlPlaneDoes() throws {
        // His Mac idle: 12 CPUs, 16 GB for jobs, each job given GitHub's size. Linux jobs counted at half (as the
        // control plane counts a job whose runs never said their peak); a macOS VM at all it is given.
        let json = #"{"jobs":16,"cpus":12,"memory_mb":16384,"job_cpus":7,"job_memory_mb":16384,"github_sizing":true,"grows":true,"macos_jobs":1}"#
        let r = try JSONDecoder().decode(Room.self, from: Data(json.utf8))
        XCTAssertEqual(r.githubCount(publicRepo: true), 2)
        XCTAssertEqual(r.githubCount(publicRepo: false), 4)
        XCTAssertEqual(r.linuxCount, 2)
        XCTAssertEqual(r.macCount, 1)
        // One that keeps all it gives: a public job at a time.
        let keeps = try JSONDecoder().decode(Room.self, from: Data(json.replacingOccurrences(of: #""grows":true,"#, with: "").utf8))
        XCTAssertEqual(keeps.githubCount(publicRepo: true), 1)
    }
}
