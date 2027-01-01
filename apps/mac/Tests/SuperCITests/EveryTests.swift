import SwiftUI
import XCTest
@testable import SuperCI

/// What a view does every so often: it comes however often the view is drawn again, as the app's windows are every two
/// seconds (issue 346: the recent jobs were to be read every ten, and never were).
final class EveryTests: XCTestCase {
    final class Drawn: ObservableObject { @Published var times = 0 }
    struct Busy: View {
        @ObservedObject var drawn: Drawn
        let did: () -> Void
        var body: some View { Text("\(drawn.times)").every(0.4) { did() } }
    }

    @MainActor func testItComesHoweverOftenTheViewIsDrawnAgainAndEndsWithIt() {
        let drawn = Drawn()
        var came = 0
        let w = NSWindow(contentRect: NSRect(x: -4000, y: 0, width: 80, height: 40), styleMask: [.borderless], backing: .buffered, defer: false)
        w.isReleasedWhenClosed = false
        w.contentView = NSHostingView(rootView: Busy(drawn: drawn) { came += 1 })
        w.orderFront(nil)
        let quick = Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { _ in drawn.times += 1 }
        defer { quick.invalidate() }
        func run(_ s: Double, until: () -> Bool = { false }) { let end = Date().addingTimeInterval(s); while Date() < end && !until() { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) } }
        run(15) { came >= 3 }
        XCTAssertGreaterThanOrEqual(came, 3, "drawn again \(drawn.times) times")
        XCTAssertGreaterThan(drawn.times, came * 2, "drawn again more often than it comes")
        w.contentView = nil
        w.close()
        run(1)
        let then = came
        run(1.5)
        XCTAssertEqual(came, then, "gone with its view")
    }

    /// (A timer in a view compiles, and works until something has the view drawn again.)
    func testNoViewHasATimerOfItsOwn() throws {
        let sources = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../Sources/SuperCI").standardizedFileURL
        let files = try FileManager.default.contentsOfDirectory(at: sources, includingPropertiesForKeys: nil).filter { $0.pathExtension == "swift" }
        XCTAssertGreaterThan(files.count, 10)
        for f in files { XCTAssertFalse(try String(contentsOf: f, encoding: .utf8).contains("Timer.publish"), "\(f.lastPathComponent): use .every(seconds)") }
    }
}
