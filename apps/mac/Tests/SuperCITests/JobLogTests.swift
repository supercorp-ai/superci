import XCTest
@testable import SuperCI

final class JobLogTests: XCTestCase {
    private var folder: URL!
    private let first = "\u{feff}2026-12-22T16:20:10.48Z Runner\n2026-12-22T16:20:10.49Z \n2026-12-22T16:20:10.50Z\n"
    private let make = "2026-12-22T16:20:11.1Z ##[group]Run make\n2026-12-22T16:20:11.2Z \u{1b}[36;1mmake\u{1b}[0m\n2026-12-22T16:20:11.3Z ##[endgroup]\n2026-12-22T16:20:11.4Z [command]/usr/bin/make\r\n2026-12-22T16:20:11.5Z ##[warning]old\nno time\n2026-12-22T16:20:12.1Z ##[error]Exit 2\n"

    /// A job's log as its host keeps it: its console and, beside it, its steps' lines.
    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("superci-joblog-\(UUID().uuidString)")
        let steps = folder.appendingPathComponent("job.steps")
        try FileManager.default.createDirectory(at: steps, withIntermediateDirectories: true)
        try "superci-init up\nListening for Jobs\n".write(to: folder.appendingPathComponent("job.log"), atomically: true, encoding: .utf8)
        try (first + make).write(to: steps.appendingPathComponent("log.txt"), atomically: true, encoding: .utf8)
        let a = first.utf8.count, b = a + make.utf8.count
        try #"{"steps":[{"name":"Set up job","state":"success","ms":420,"from":0,"to":\#(a)},{"name":"Run make","state":"failure","ms":72400,"from":\#(a),"to":\#(b)},{"name":"Lint","state":"skipped","ms":null,"from":0,"to":0}],"cut":false}"#
            .write(to: steps.appendingPathComponent("steps.json"), atomically: true, encoding: .utf8)
    }
    override func tearDownWithError() throws { try FileManager.default.removeItem(at: folder) }

    private func ended() throws -> LogOf {
        let console = "2026-12-22 16:20:10Z: Running job: build\n2026-12-22 16:20:30Z: Job build completed with result: Failed\n"
        return .ended(try XCTUnwrap(RecentJob(log: folder.appendingPathComponent("job.log"), console: console)))
    }

    func testAJobsStepsAndWhatItsMachineSaid() throws {
        let of = try ended()
        let steps = JobLogFile.steps(of)
        XCTAssertEqual(steps.map(\.name), ["Set up job", "Run make", "Lint", "Machine"])
        XCTAssertEqual(steps.map(\.time), ["0.4s", took(72), "", ""])
        XCTAssertEqual(JobLogFile.lines(of, steps[0]).lines.map(\.text), ["Runner", "", ""])
        XCTAssertEqual(JobLogFile.lines(of, steps[3]).lines.map(\.text), ["superci-init up", "Listening for Jobs"])
        let made = JobLogFile.lines(of, steps[1]).lines
        XCTAssertEqual(made.map(\.text), ["Run make", "make", "/usr/bin/make", "old", "no time", "Exit 2"])
        XCTAssertEqual(made.map(\.kind), [.group, .plain, .command, .warning, .plain, .error])
        XCTAssertEqual(made.map(\.n), [1, 2, 3, 4, 5, 6])
        XCTAssertEqual(made[0].time, "16:20:11")
        XCTAssertEqual(made[4].time, "")
        XCTAssertEqual(made[1].pieces, [LogLine.Piece(text: "make", color: 6, bold: true)])
    }

    func testARunningJobIsReadFromItsFolderAndAnOlderHostsHasNoLog() throws {
        let json = #"{"name":"j1","os":"linux","cpu":4,"memory_mb":8192,"repo":"acme/app","title":"build","started_ms":1,"steps":"\#(folder.path)/job.steps"}"#
        let of = try XCTUnwrap(LogOf.running(try JSONDecoder().decode(Job.self, from: Data(json.utf8))))
        XCTAssertEqual(of.title, "build")
        XCTAssertEqual(JobLogFile.steps(of).count, 3)
        XCTAssertNil(LogOf.running(try JSONDecoder().decode(Job.self, from: Data(#"{"name":"j1","os":"linux","cpu":4,"memory_mb":8192}"#.utf8))))
    }

    func testColoursAreTheTerminalsEightAndOtherControlsAreLeftOut() {
        let of = { (raw: String) in LogLine.colours(Substring(raw)).map { "\($0.text)|\($0.color ?? -1)|\($0.bold)" } }
        XCTAssertEqual(of("a\u{1b}[31mb\u{1b}[1mc\u{1b}[22;92md\u{1b}[39me"), ["a|-1|false", "b|1|false", "c|1|true", "d|2|false", "e|-1|false"])
        XCTAssertEqual(of("\u{1b}[38;5;31mx\u{1b}[38;2;31;32;33my\u{1b}[48;5;1;34mz"), ["x|-1|false", "y|-1|false", "z|4|false"])
        XCTAssertEqual(of("\u{1b}[2Ka\tb\u{7}c"), ["a\tbc|-1|false"])
        XCTAssertEqual(of("\u{1b}[3"), [])
    }

    func testOnlyTheLastLinesOfALongStepShow() throws {
        let of = try ended()
        let long = (1...JobLogFile.shown + 7).map { "line \($0)\n" }.joined()
        try long.write(to: folder.appendingPathComponent("job.log"), atomically: true, encoding: .utf8)
        let (lines, left) = JobLogFile.lines(of, LogStep(name: "Machine", state: "console", ms: nil, from: 0, to: long.utf8.count))
        XCTAssertEqual(left, 7)
        XCTAssertEqual(lines.count, JobLogFile.shown)
        XCTAssertEqual(lines.first?.text, "line 8")
        XCTAssertEqual(lines.first?.n, 8)
    }

    @MainActor func testTheFailedStepIsOpenUntilItIsClosedAndFindShowsOnlyItsLines() async throws {
        let log = JobLogModel(try ended())
        XCTAssertEqual(log.open, [1])
        for _ in 0..<100 where log.lines[1] == nil { try await Task.sleep(nanoseconds: 20_000_000) }
        XCTAssertEqual(log.errors(1), 1)
        XCTAssertEqual(log.rows.count, 4 + 6)
        log.find = "EXIT"
        for _ in 0..<100 where log.lines.count < 4 { try await Task.sleep(nanoseconds: 20_000_000) }
        XCTAssertEqual(log.rows.map(\.id), ["s1", "l1-6"])
        log.find = ""
        log.toggle(1)
        log.look()
        XCTAssertEqual(log.rows.count, 4)
    }
}
