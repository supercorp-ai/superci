import XCTest
@testable import SuperCI

final class XcodesTests: XCTestCase {
    func status(_ json: String) throws -> Xcodes { try JSONDecoder().decode(Xcodes.self, from: Data(json.utf8)) }

    func testWhatIsMissingIsSaidOnceWithAllItHoldsUp() throws {
        let x = try status("""
        {"here":[{"version":"27.3","at":"/Applications/Xcode.app"}],"skipped":[],"wanted":[
          {"version":"26.3","page":"p","went_week":8,"waiting":[{"job":"job:1","repo":"acme/app","name":"ios"}],"stopped":[],"runner":"macs","plane":"https://a"},
          {"version":"26.3","page":"p","went_week":1,"waiting":[],"stopped":[{"job":"job:2","repo":"acme/app","name":"ios","at_ms":1}],"runner":"macs","plane":"https://b"},
          {"version":"26.1","went_week":1,"waiting":[],"stopped":[]},
          {"version":"27.3","went_week":0,"waiting":[],"stopped":[{},{}]}]}
        """)
        XCTAssertEqual(x.missing.map(\.version), ["26.3", "26.1"])
        XCTAssertEqual(x.missing[0].held, "1 job waiting · 1 job stopped · 9 jobs ran elsewhere this week")
        XCTAssertEqual(x.missing.map(\.pressing), [true, false])
        // (One it has now: nothing missing, and its stopped jobs are still to be run again.)
        XCTAssertEqual([x.stopped("27.3"), x.stopped("26.1")], [2, 0])
        XCTAssertEqual(try status("{}").missing, [])
        // A status from a host before this says none.
        XCTAssertNil(try JSONDecoder().decode(Status.self, from: Data(#"{"state":"on"}"#.utf8)).xcodes)
    }

    func testOneOtherMacsHaveIsSaidQuietlyAndTheFirstIsOffered() throws {
        let x = try status("""
        {"here":[{"version":"27.3","at":"/Applications/Xcode.app"}],"wanted":[{"version":"26.3","went_week":1}],"behind":[
          {"version":"27.4","on":["Mac studio"],"stays":"27.3"},{"version":"27.4","on":["b"],"stays":"27.3"},{"version":"26.3","on":["b"]},{"version":"27.3","on":["b"]}]}
        """)
        XCTAssertEqual(x.late.map(\.version), ["27.4"])
        XCTAssertEqual(x.late[0].said, "Mac studio has it. Jobs that name no number stay on 27.3 until this Mac has it too.")
        XCTAssertEqual(BehindXcode(version: "27.4", on: ["a", "b"], stays: nil).said, "2 Macs have it.")
        XCTAssertFalse(x.first)
        XCTAssertTrue(try status(#"{"here":[],"wanted":[]}"#).first)
        XCTAssertFalse(try status(#"{"here":[],"wanted":[{"version":"26.3","went_week":1}]}"#).first)
    }

    func testOneInApplicationsIsFoundWhicheverWayItCameAndForANameWithNoNumber() throws {
        let x = try status("""
        {"here":[{"version":"27.9","at":"a"},{"version":"27.10","at":"b"},{"version":"27.11_beta","at":"c"},{"version":"26.3","at":"d"},{"version":"28.0_beta","at":"e"}],"wanted":[
          {"version":"27","went_week":2,"waiting":[],"stopped":[{},{}]},{"version":"27","waiting":[],"stopped":[{}]},{"version":"26.3","waiting":[],"stopped":[{}]},
          {"version":"26","went_week":1,"waiting":[],"stopped":[]},{"version":"28","waiting":[{}],"stopped":[]},{"version":"26.4","waiting":[],"stopped":[{}]}]}
        """)
        XCTAssertEqual(["27", "26", "26.3", "26.4", "28", "2", "27.11_beta"].map(x.on), ["27.10", "26.3", "26.3", nil, nil, nil, "27.11_beta"])
        XCTAssertEqual(x.missing.map(\.version), ["28", "26.4"], "a beta is asked for by its name")
        XCTAssertEqual(x.ready.map(\.version), ["27", "26.3"])
        XCTAssertEqual([x.ready[0].stopped?.count, x.stopped("27")], [3, 3])
        XCTAssertNil(try status("{}").on("27"))
        XCTAssertEqual([1, 3].map(runStopped), ["Run the stopped job", "Run the 3 stopped jobs"])
    }

    func testTheFileIsKnownByApplesNameForItsVersion() {
        for name in ["Xcode_26.3.xip", "Xcode_26.3_Apple_silicon.xip", "Xcode_26.3_Universal.xip", "Xcode_26.3 (1).xip", "Xcode_26.3-1.xip", "Xcode_26.3_Release_Candidate.xip"] { XCTAssertTrue(XcodeList.isFile(name, of: "26.3"), name) }
        for name in ["Xcode_26.3.1.xip", "Xcode_26.31.xip", "Xcode_26.3_beta_2.xip", "Xcode_26.3.xip.download", "Xcode_26.3.dmg", "Xcode_27.3.xip", "notes.txt"] { XCTAssertFalse(XcodeList.isFile(name, of: "26.3"), name) }
        XCTAssertTrue(XcodeList.isFile("Xcode_27.4_beta_2.xip", of: "27.4_beta_2"))
        XCTAssertEqual(["Xcode_27.xip", "Xcode_27_Apple_silicon.xip", "Xcode_27.0.xip", "Xcode_27.1.xip", "Xcode_27_beta_2.xip"].map { XcodeList.isFile($0, of: "27.0") }, [true, true, true, false, false])
    }

    func testADownloadIsTakenOnceItIsWhole() throws {
        let fm = FileManager.default, at = fm.temporaryDirectory.appendingPathComponent("superci-downloads-\(UUID())")
        try fm.createDirectory(at: at, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: at) }
        let file = at.appendingPathComponent("Xcode_26.3.xip")
        XCTAssertNil(XcodeList.found("26.3", bytes: 5, in: at))
        // (Firefox makes the file empty first, and fills another beside it.)
        try Data().write(to: file)
        XCTAssertNil(XcodeList.found("26.3", bytes: 5, in: at))
        XCTAssertNil(XcodeList.found("26.3", bytes: nil, in: at))
        try Data("whole".utf8).write(to: file)
        XCTAssertEqual(XcodeList.found("26.3", bytes: 5, in: at)?.lastPathComponent, "Xcode_26.3.xip")
        XCTAssertNil(XcodeList.found("26.3", bytes: nil, in: at), "too small to be one, where its size is not known")
        // Unpacked by Safari already: the app itself, of that version alone.
        try fm.removeItem(at: file)
        let app = at.appendingPathComponent("Xcode.app/Contents")
        try fm.createDirectory(at: app.appendingPathComponent("Developer/usr/bin"), withIntermediateDirectories: true)
        try (["CFBundleShortVersionString": "26.3"] as NSDictionary).write(to: app.appendingPathComponent("version.plist"))
        XCTAssertNil(XcodeList.found("26.3", bytes: 5, in: at), "not all of it there yet")
        fm.createFile(atPath: app.appendingPathComponent("Developer/usr/bin/xcodebuild").path, contents: Data())
        XCTAssertEqual(XcodeList.found("26.3", bytes: 5, in: at)?.lastPathComponent, "Xcode.app")
        XCTAssertNil(XcodeList.found("26.4", bytes: 5, in: at))
    }

    func testAReleaseSaysItsSizeWhatItNeedsAndWhereItIs() {
        let of = { (v: String, macos: String?, store: Bool?) in XcodeRelease(version: v, bytes: 2_070_000_000, macos: macos, url: "https://download.developer.apple.com/x.xip", store: store) }
        XCTAssertEqual(of("27.3", "26.6", nil).words(own: "27.2.1"), "2.1 GB. Apple asks you to sign in with your Apple Account.")
        XCTAssertEqual(of("28.0", "27.4", nil).words(own: "27.2.1"), "Needs macOS 27.4 or newer. This Mac has 27.2.1: update it first.")
        XCTAssertTrue(of("28.0", "27.4", nil).tooNew(own: "27.2.1"))
        XCTAssertEqual(of("27.3", nil, true).words(own: "27.2.1"), "It is in the App Store.")
        // A major version alone: the newest of it, no beta.
        let all = ["27.1", "27.10", "27.11_beta", "26.6"].map { of($0, nil, nil) }
        XCTAssertEqual([XcodeList.find("27", in: all)?.version, XcodeList.find("27.1", in: all)?.version, XcodeList.find("27.2", in: all)?.version], ["27.10", "27.1", nil])
        XCTAssertEqual(["26.3", "27.4_beta_2", "27", "26.3/../x", "", "x"].map(XcodeList.valid), [true, true, true, false, false, false])
    }

    func testAJobSaysHowFarItsImageIs() throws {
        let j = { (own: String) in try JSONDecoder().decode(Job.self, from: Data(#"{"name":"r","os":"macos","cpu":4,"memory_mb":8192,"own_image":\#(own)}"#.utf8)).making }
        XCTAssertEqual(try j(#"{"title":"ios","state":"making","image":"ios","progress":{"image":"xcode-27","line":2,"of":5,"said":"RUN x"}}"#), "Making xcode-27 · line 2 of 5")
        XCTAssertEqual(try j(#"{"title":"ios","state":"making","image":"ios","progress":{"image":"","line":0,"of":0,"said":""}}"#), "Making ios")
        XCTAssertEqual(try j(#"{"title":"ios","state":"making","image":"ios","progress":{"image":"macos-26","line":0,"of":0,"said":"Downloading macOS from Apple: 16% of 19 GB."}}"#), "Making macos-26 · Downloading macOS from Apple: 16% of 19 GB")
        XCTAssertEqual([try j(#"{"title":"ios","state":"running","image":"ios"}"#), try j("null")], [nil, nil])
    }

    func testAStoppedJobIsToldOfOnceUntilItIsRunAgain() {
        let w = { (v: String, n: Int) in WantedXcode(version: v, went_week: 3, waiting: [], stopped: Array(repeating: HeldJob(repo: "acme/app", name: "ios"), count: n), runner: nil) }
        var d = XcodeNews.due([w("26.3", 1), w("26.1", 0)], told: [])
        XCTAssertEqual([d.say.map(\.version), d.told], [["26.3"], ["26.3"]])
        d = XcodeNews.due([w("26.3", 2)], told: d.told)
        XCTAssertEqual([d.say.map(\.version), d.told], [[], ["26.3"]])
        d = XcodeNews.due([], told: d.told)
        XCTAssertEqual(d.told, [])
        XCTAssertEqual(XcodeNews.words(w("26.3", 1)).body, "This Mac stopped ios in acme/app. Get it, then run it again.")
        XCTAssertEqual(XcodeNews.words(w("26.3", 2)).body, "This Mac stopped 2 jobs. Get it, then run them again.")
        XCTAssertEqual(XcodeNews.words(w("26.3", 1)).title, "A job needs Xcode 26.3")
    }
}
