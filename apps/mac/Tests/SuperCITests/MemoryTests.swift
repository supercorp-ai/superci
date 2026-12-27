import XCTest
@testable import SuperCI

/// Whose memory it is: processes as the programs a person knows, and what the app says of a Mac short of memory.
final class MemoryTests: XCTestCase {
    private let gb: UInt64 = 1 << 30
    private let home = "/Users/someone/.superci"
    private let page = "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent"
    private let safari = "/System/Volumes/Preboot/Cryptexes/App/System/Applications/Safari.app/Contents/MacOS/Safari"
    private let vm = "/System/Library/Frameworks/Virtualization.framework/Versions/A/XPCServices/com.apple.Virtualization.VirtualMachine.xpc/Contents/MacOS/com.apple.Virtualization.VirtualMachine"

    private func programs(_ all: [(String, String, UInt64)]) -> [Program] {
        Memory.programs(all.map { Memory.Process(path: $0.0, of: $0.1, bytes: $0.2) }, home: home)
    }

    func testABrowsersPagesAndAnAppsHelpersAreTheAppsOwnTheMostFirst() {
        let found = programs([
            ("/Applications/Notes.app/Contents/MacOS/Notes", "", gb),
            (safari, safari, gb), (page, safari, 3 * gb), (page, safari, 2 * gb),
            ("/Applications/Chat.app/Contents/Frameworks/Chat Helper.app/Contents/MacOS/Chat Helper", "", 2 * gb)
        ])
        XCTAssertEqual(found.map(\.name), ["Safari", "Chat", "Notes"])
        XCTAssertEqual(found[0].bytes, 6 * gb)
        XCTAssertEqual(found[0].processes, 3)
        XCTAssertEqual(found[1].kind, .app("/Applications/Chat.app"))
    }

    func testAProgramOfTwoFoldersIsOneAndOneWithNoAppGoesByItsName() {
        let found = programs([
            ("/Users/someone/Library/claude.app/Contents/MacOS/claude", "", 2 * gb), ("/Applications/Claude.app/Contents/MacOS/Claude", "", gb),
            ("/opt/homebrew/bin/watchman", "", gb / 2), ("/Library/Developer/PrivateFrameworks/CoreSimulator.framework/Versions/A/x", "", gb / 4)
        ])
        XCTAssertEqual(found.map(\.name), ["Claude", "watchman", "Simulator"])
        XCTAssertEqual(found[0].kind, .app("/Applications/Claude.app"))
        XCTAssertEqual(found[0].bytes, 3 * gb)
    }

    func testAJobsVMIsSuperCIsAndAnotherProgramsVMIsItsOwn() {
        let found = programs([
            (vm, home + "/bin/superci-host", 8 * gb), (vm, "/Applications/SuperCI.app/Contents/MacOS/SuperCI", 4 * gb), (home + "/bin/superci-host", "", gb),
            (vm, "/Applications/Docker.app/Contents/MacOS/Docker", 2 * gb), ("/Applications/SuperCI.app/Contents/MacOS/SuperCI", "", gb)
        ])
        XCTAssertEqual(found.map(\.name), ["SuperCI's jobs", "Docker", "SuperCI"])
        XCTAssertEqual(found[0].bytes, 13 * gb)
        XCTAssertEqual(found[0].kind, .jobs)
        XCTAssertEqual(programs([(vm, "/opt/homebrew/bin/superci-host", 8 * gb)]).map(\.kind), [.jobs], "a host kept elsewhere")
    }

    func testItSaysWhoseMemoryItIsAndWhatComesNext() {
        let safari = Program(name: "Safari", kind: .app("/Applications/Safari.app"), bytes: 20 * gb, processes: 58)
        let jobs = Program(name: "SuperCI's jobs", kind: .jobs, bytes: 30 * gb, processes: 2)
        let idle = Memory(programs: [safari]).why(running: 0)
        XCTAssertEqual(idle.title, "Your other programs are using this Mac's memory")
        XCTAssertEqual(idle.detail, "Most of all Safari (20 GB). Jobs start again once it's free.")
        XCTAssertEqual(Memory(programs: [safari]).why(running: 1).detail, "Most of all Safari (20 GB). More jobs start once it's free.")
        let busy = Memory(programs: [jobs, safari]).why(running: 2)
        XCTAssertEqual(busy.title, "Running jobs are using this Mac's memory")
        XCTAssertEqual(busy.detail, "They hold 30 GB. More jobs start once it's free.")
        XCTAssertEqual(Memory(programs: []).why(running: 0).title, "This Mac is short of memory")
        XCTAssertEqual(Memory(programs: [safari]).short, "Safari uses 20 GB")
        XCTAssertEqual(Memory(programs: [jobs]).short, "SuperCI's jobs use 30 GB")
        XCTAssertNil(Memory(programs: []).short)
    }

    func testMemoryIsSaidAsPeopleSayIt() {
        XCTAssertEqual(Memory.said(640 << 20), "640 MB")
        XCTAssertEqual(Memory.said(gb), "1 GB")
        XCTAssertEqual(Memory.said(gb * 44 / 10), "4.4 GB")
        XCTAssertEqual(Memory.said(gb * 996 / 100), "10 GB")
        XCTAssertEqual(Memory.said(20 * gb), "20 GB")
    }

    func testABarIsAShareOfTheMacsMemoryNotOfTheBiggestProgram() {
        XCTAssertEqual(Memory.share(6 * gb, of: 24), 0.25)
        XCTAssertEqual(Memory.share(30 * gb, of: 24), 1)
        XCTAssertEqual(Memory.share(gb, of: 0), 0)
    }

    func testThisMacsOwnProcessesAreRead() {
        let m = Memory.read()
        XCTAssertGreaterThan(m.total, 1 << 20)
        XCTAssertEqual(m.programs.map(\.bytes), m.programs.map(\.bytes).sorted(by: >))
        XCTAssertFalse(m.programs.contains { $0.name.isEmpty })
    }

    func testOnlyTheMemoryNoteOpensTheMemoryPage() {
        XCTAssertTrue(Issue("No further jobs while this Mac is short of memory.").memory)
        XCTAssertFalse(Issue("No jobs: ghcr.io: operation timed out.").memory)
    }

    func testTheMemoryListClosesWhenAPageIsPicked() {
        let w = WindowModel()
        w.page = .general
        w.showMemory()
        XCTAssertEqual(w.page, .thisMac)
        XCTAssertTrue(w.memory)
        w.page = .thisMac
        XCTAssertFalse(w.memory)
    }
}
