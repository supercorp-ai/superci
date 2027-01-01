import SwiftUI
import XCTest
@testable import SuperCI

/// What is left until a workspace's jobs come to this Mac, as its control plane says it (issue 336); and what SuperCI
/// takes on its disk, with the way to have some of it back (issue 339).
final class LeftToDoTests: XCTestCase {
    let github = #"{"what":"github","title":"Acme is not connected to GitHub yet","detail":"No jobs can come until it is.","button":"Connect GitHub","page":"https://ci.acme.dev/connect"}"#
    let arch = #"{"what":"arch","title":"Jobs with runs-on: superci wait","detail":"They ask for an x64 machine, and this Mac runs arm64 ones.","button":"Run x64 jobs too"}"#
    let order = #"{"what":"order","title":"GitHub comes first","detail":"Jobs that GitHub can take go there before this Mac.","button":"Change the order","page":"https://ci.acme.dev/?p=routing"}"#
    // (A person who may not do it: no button, and its words say where it is done.)
    let off = #"{"what":"off","title":"No jobs are sent to this Mac","detail":"Your computers are not in the order that jobs go by. It is done in Acme's dashboard."}"#

    func status(_ rest: String, state: String = "on") throws -> Status { try JSONDecoder().decode(Status.self, from: Data(#"{"state":"\#(state)",\#(rest)}"#.utf8)) }
    func ci(_ plane: String, _ rest: String = "", state: String = "on") -> String { #"{"plane":"\#(plane)","host":"h","runner":"computers","state":"\#(state)"\#(rest)}"# }
    func said(_ s: Status, paused: Bool = false) -> String {
        let m = MenuModel()
        (m.joined, m.fresh, m.status, m.paused) = (true, true, s, paused)
        return MenuPopover(model: m, act: MenuActions(pause: {}, start: {}, copyCode: {}, showLog: {}, quit: {}, history: {}, settings: {}, join: {})).state.0
    }

    func testAMacWhoseWorkspacesHearOfNoJobsIsNotSaidToBeReady() throws {
        let making = #","image":{"state":"making","said":"Unpacking."}"#
        for l in [github, off] {
            let s = try status(#""joins":[\#(ci("https://ci.acme.dev", #","name":"Acme","lacks":[\#(l),\#(order)]"#))]"#)
            XCTAssertTrue(s.unheard)
            XCTAssertEqual(said(s), "No jobs can come yet")
            XCTAssertEqual(noJobs(s), "None can come yet")
        }
        // (Before what this Mac does by itself, as it is a person's to do.)
        XCTAssertEqual(said(try status(#""joins":[\#(ci("https://ci.acme.dev", #","lacks":[\#(github)]"#))]\#(making)"#)), "No jobs can come yet")
        // Jobs of some kind still come; another workspace's do; one of an older version says nothing of it.
        for joins in [ci("https://ci.acme.dev", #","lacks":[\#(arch),\#(order)]"#), ci("https://ci.acme.dev", #","lacks":[\#(github)]"#) + "," + ci("https://b.dev", #","lacks":[]"#), ci("https://ci.acme.dev"), ci("https://ci.acme.dev", #","lacks":null"#)] {
            let s = try status(#""joins":[\#(joins)]"#)
            XCTAssertFalse(s.unheard, joins)
            XCTAssertEqual(said(s), "Ready for jobs")
            XCTAssertEqual(noJobs(s), "Idle · waiting for a compatible job")
        }
        // Being made: getting ready; not on, or with a job running: something else is said.
        let ready = try status(#""joins":[\#(ci("https://ci.acme.dev"))]\#(making)"#)
        XCTAssertEqual(said(ready), "Getting ready")
        XCTAssertEqual(noJobs(ready), "None yet: their image is being made")
        XCTAssertEqual(noJobs(try status(#""joins":[]"#, state: "paused")), "No jobs running")
        let joins = #""joins":[\#(ci("https://ci.acme.dev", #","lacks":[\#(github)]"#))]"#
        XCTAssertFalse(try status(joins, state: "paused").unheard)
        XCTAssertFalse(try status(joins + #","running":[{"name":"a","os":"linux","cpu":2,"memory_mb":8192}]"#).unheard)
    }

    func testWhatIsLeftIsOfTheWorkspacesThatAnswerAndEachGoesByItsName() throws {
        let s = try status(#""joins":[\#(ci("https://ci.acme.dev", #","name":"Acme","lacks":[\#(arch),\#(order)]"#)),\#(ci("https://b.dev", #","name":"","lacks":[\#(off)]"#)),\#(ci("https://gone.dev", #","name":"Gone","lacks":[\#(github)]"#, state: "off"))]"#)
        XCTAssertEqual(s.lacks.map(\.what), ["arch", "order", "off"])
        XCTAssertEqual(s.lacks.filter(\.bad).map(\.what), ["arch", "off"])
        XCTAssertEqual(s.joins!.map(\.title), ["Acme", "computers", "Gone"])
        XCTAssertEqual(s.joins!.map(\.answers), [true, true, false])
        XCTAssertEqual(planeProvider("https://superci.dev/cloud/u1"), "superci.dev")
    }

    /// Its button opens a page of the web's, or this app's own; nothing else is opened for what a control plane says.
    func testItsButtonOpensAPageOfTheWebOrThisAppsOwnAndNothingElse() throws {
        func lack(_ rest: String, what: String = "arch") throws -> Lack { try JSONDecoder().decode(Lack.self, from: Data(#"{"what":"\#(what)","title":"t","detail":"d"\#(rest)}"#.utf8)) }
        func way(_ rest: String) throws -> Lack.Way? { try lack(rest).way }
        XCTAssertEqual(try way(#","button":"Go","page":"https://ci.acme.dev/connect""#), .page(URL(string: "https://ci.acme.dev/connect")!))
        XCTAssertEqual(try way(#","button":"Go","page":"HTTP://localhost:8976/""#), .page(URL(string: "HTTP://localhost:8976/")!))
        XCTAssertEqual(try way(#","button":"Run x64 jobs too""#), .here(.images))
        // (What a job gets here is set in Resources; more than the Mac has, in the dashboard.)
        let more = try lack(#","button":"Give jobs more""#, what: "size")
        XCTAssertEqual(more.way, .here(.resources))
        XCTAssertFalse(more.out)
        XCTAssertTrue(more.bad)
        XCTAssertTrue(try lack(#","button":"Fix this","page":"https://ci.acme.dev/?p=provider""#, what: "size").out)
        XCTAssertFalse(try lack("", what: "size").out)
        for none in ["", #","button":"""#, #","page":"https://ci.acme.dev""#] { XCTAssertNil(try way(none), none) }
        for page in ["file:///System/Applications/Calculator.app", "superci://xcode?version=26.3", "javascript:alert(1)", "https://", "/Applications", "x-apple.systempreferences:", ""] { XCTAssertNil(try way(#","button":"Go","page":"\#(page)""#), page) }
    }

    /// What a person pastes for a control plane's address, however it was copied (issue 344); and which workspace a join
    /// ended in, by what this Mac is called there, when its own address is another than what was pasted.
    func testAnAddressIsTakenAsItWasCopiedAndTheWorkspaceJoinedIsKnownByThisMac() throws {
        for yes in ["https://ci.acme.dev", " https://ci.acme.dev/a/?p=planes#x ", "ci.acme.dev/a", "ci.acme.dev:8443", "localhost:8976/?p=planes", "http://127.0.0.1:8976", "http://localhost"] { XCTAssertTrue(isAddress(yes), yes) }
        for no in ["", "https://", "http://ci.acme.dev", "ftp://ci.acme.dev", "acmeci", "my control plane.", "http://localhost.acme.dev"] { XCTAssertFalse(isAddress(no), no) }
        XCTAssertEqual(["This computer is h1 in office.", "This computer is h1 in office already.", "ok", ""].map(joinedAs), ["h1", "h1", "", ""])
        let s = try status(#""joins":[\#(ci("https://ci.acme.dev/ci/b", #","name":"B""#))]"#)
        XCTAssertEqual(JustIn(s, plane: "https://ci.acme.dev/b/?p=planes", host: "h").title, "B")
        XCTAssertNil(JustIn(s, plane: "https://ci.acme.dev/b/?p=planes", host: "").title)
    }

    func testAWorkspaceJustJoinedSaysWhatIsLeftOnceItKnows() throws {
        let plane = "https://ci.acme.dev"
        let before = JustIn(nil, plane: plane)
        XCTAssertEqual([before.head, before.now], ["This Mac is paired", "Its jobs can run here now."])
        XCTAssertFalse(before.said)
        // Asked for, not said yet; then what is left first; then nothing is.
        let asked = JustIn(try status(#""joins":[\#(ci(plane + "/")),\#(ci("https://b.dev", #","name":"B","lacks":[\#(off)]"#))]"#), plane: plane)
        XCTAssertEqual([asked.said, asked.left == nil], [false, true])
        let left = JustIn(try status(#""joins":[\#(ci(plane + "/", #","name":"Acme","lacks":[\#(order),\#(arch)]"#))]"#), plane: " " + plane)
        XCTAssertEqual(left.head, "This Mac is in Acme")
        XCTAssertEqual(left.left?.what, "arch")
        XCTAssertTrue(left.said)
        let making = JustIn(try status(#""joins":[\#(ci(plane, #","name":"Acme","lacks":[\#(order)]"#))],"image":{"state":"making","said":null}"#), plane: plane)
        XCTAssertEqual([making.said, making.left == nil], [true, true])
        XCTAssertEqual(making.now, "Its jobs can run here once the image they start from is made. That happens once, by itself, and takes a while.")
    }

    func testWhatItTakesOnTheDiskIsSaidPartByPart() throws {
        let g = 1 << 30
        let s = try status(#""takes":{"linux":\#(32 * g),"macos":\#(61 * g + g / 2),"caches":\#(g * 2 / 5),"registry":9,"jobs":\#(40 << 20),"all":\#(94 * g)}"#)
        XCTAssertEqual(s.takes!.parts.map { "\($0.name): \(gb($0.bytes))" }, ["Linux image: 32 GB", "macOS image: 62 GB", "Caches and artifacts: 0.4 GB"])
        XCTAssertEqual(onDisk(s.takes, free: 67), "SuperCI takes 94 GB · 67 GB free")
        XCTAssertEqual(onDisk(nil, free: 67), "67 GB free")
        XCTAssertEqual(onDisk(s.takes, free: nil), "SuperCI takes 94 GB")
        XCTAssertNil(try status(#""version":"0.33.1""#).takes)
        XCTAssertEqual([0, 1, g / 10, g, 3 * g / 2, 10 * g - g / 50, 99 * g / 10, 12 * g + g / 2].map(gb), ["0 GB", "under 0.1 GB", "0.1 GB", "1 GB", "1.5 GB", "10 GB", "9.9 GB", "13 GB"])
    }

    /// The image of jobs turned off is offered to be deleted: not while they are on, are being turned on, or may be made.
    func testTheRoomOfJobsTurnedOffCanBeHadBack() throws {
        let g = 1 << 30
        var off = Settings(jobs: 0, cpus: 4, memoryGB: 12, diskGB: 14, macosJobs: 0, slim: false, total: Resources(cpus: 4, memoryGB: 12), totalDiskGB: 20)
        let s = try status(#""takes":{"macos":\#(61 * g),"x64":\#(32 * g),"all":\#(93 * g)}"#)
        XCTAssertEqual(WindowModel.left(.macos, s, saved: off, draft: off), 61 * g)
        XCTAssertEqual(WindowModel.left(.x64, s, saved: off, draft: off), 32 * g)
        var on = off
        (on.macosOn, on.x64Jobs) = (true, true)
        for (saved, draft) in [(on, on), (on, off), (off, on)] { for k in [WindowModel.Kind.macos, .x64] { XCTAssertNil(WindowModel.left(k, s, saved: saved, draft: draft)) } }
        let made = try status(#""macos_image":{"state":"made"},"x64_image":{"state":"making"},"takes":{"macos":\#(61 * g),"x64":\#(32 * g),"all":\#(93 * g)}"#)
        let little = try status(#""takes":{"macos":4096,"x64":0,"all":4096}"#)
        for s in [made, little, try status(#""version":"0.33.1""#), nil] { for k in [WindowModel.Kind.macos, .x64] { XCTAssertNil(WindowModel.left(k, s, saved: off, draft: off)) } }
        off.x64Jobs = true
        XCTAssertEqual(WindowModel.left(.macos, s, saved: off, draft: off), 61 * g, "each by itself")
    }
}
