import AppKit
import XCTest
@testable import SuperCI

/// The app's icon: each size macOS asks for, the white mark on its blue tile, nothing outside the tile.
final class IconTests: XCTestCase {
    func testTheIconSetHasEachSizeAtOneAndTwoTimes() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("superci-icons-\(UUID().uuidString)/AppIcon.iconset")
        defer { try? FileManager.default.removeItem(at: folder.deletingLastPathComponent()) }
        let names = try Mark.writeIconSet(to: folder)
        XCTAssertEqual(names.count, 10)
        for size in [16, 32, 128, 256, 512] {
            for (scale, tail) in [(1, ""), (2, "@2x")] {
                let image = try XCTUnwrap(NSBitmapImageRep(data: Data(contentsOf: folder.appendingPathComponent("icon_\(size)x\(size)\(tail).png"))))
                XCTAssertEqual(image.pixelsWide, size * scale)
                XCTAssertEqual(image.pixelsHigh, size * scale)
            }
        }
    }

    func testTheMarkIsWhiteOnTheBlueTileAndTheCornersAreClear() throws {
        let image = NSBitmapImageRep(cgImage: try XCTUnwrap(Mark.appIcon(pixels: 1024)))
        let at = { (x: Int, y: Int) in try XCTUnwrap(image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)) }
        // (The mark's middle: white.)
        let middle = try at(512, 512)
        XCTAssertGreaterThan(middle.redComponent, 0.98)
        XCTAssertGreaterThan(middle.blueComponent, 0.98)
        // (The tile beside it: blue, near its top-left and bottom-right corners too (inside their curves, 185 of 1024), as
        // the gradient reaches past its ends.)
        for (x, y) in [(150, 512), (200, 200), (800, 800)] {
            let tile = try at(x, y)
            XCTAssertGreaterThan(tile.blueComponent, 0.95, "\(x),\(y)")
            XCTAssertLessThan(tile.redComponent, 0.3, "\(x),\(y)")
        }
        // (Outside the tile: clear.)
        XCTAssertLessThan(try at(4, 4).alphaComponent, 0.01)
    }
}
