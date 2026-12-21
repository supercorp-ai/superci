import XCTest
@testable import SuperCI

final class PairLinkTests: XCTestCase {
    func testALinkFillsAnOpenPairingWindowAndItsEmptyName() {
        XCTAssertEqual(PairView.linked(plane: "", name: "", link: "https://plane.example", busy: false, machine: "MacBook Pro").0, "https://plane.example")
        XCTAssertEqual(PairView.linked(plane: "", name: "", link: "https://plane.example", busy: false, machine: "MacBook Pro").1, "MacBook Pro")
        XCTAssertEqual(PairView.linked(plane: "https://old.example", name: "Studio", link: "https://plane.example", busy: false, machine: "MacBook Pro").0, "https://plane.example")
        XCTAssertEqual(PairView.linked(plane: "https://old.example", name: "Studio", link: "https://plane.example", busy: false, machine: "MacBook Pro").1, "Studio")
    }

    func testAWindowAskingForOrShowingACodeKeepsItsPlane() {
        XCTAssertEqual(PairView.linked(plane: "https://old.example", name: "Studio", link: "https://plane.example", busy: true, machine: "MacBook Pro").0, "https://old.example")
        XCTAssertEqual(PairView.linked(plane: "https://old.example", name: "Studio", link: nil, busy: false, machine: "MacBook Pro").0, "https://old.example")
        XCTAssertEqual(PairView.linked(plane: "https://old.example", name: "Studio", link: "", busy: false, machine: "MacBook Pro").0, "https://old.example")
    }

    func testAMacMakingItsImageSaysItIsGettingReadyNotFull() {
        XCTAssertEqual(roomWords(free: 0, image: Making(state: "making", said: "Pulling")), "Getting ready: making the jobs' image")
        XCTAssertEqual(roomWords(free: 0, image: Making(state: "made", said: nil)), "No free slots")
        XCTAssertEqual(roomWords(free: 0, image: nil), "No free slots")
        XCTAssertEqual(roomWords(free: 2, image: Making(state: "making", said: nil)), "Room for 2 more")
    }

    func testImageProgressReadsTheHostsWords() {
        let mac = ImageProgress("Downloading macOS from Apple: 13% of 24 GB.")
        XCTAssertEqual(mac.fraction, 0.13)
        XCTAssertEqual(mac.words, "Downloading macOS from Apple · 24 GB")
        let pulling = ImageProgress("Pulling ghcr.io/supercorp-ai/superci-image:ubuntu26: layer 3 of 16, 86 of 172 MB.")
        XCTAssertEqual(pulling.fraction!, 2.5 / 16, accuracy: 0.0001)
        XCTAssertEqual(pulling.words, "Downloading the image · layer 3 of 16")
        XCTAssertEqual(ImageProgress("Pulling ghcr.io/x: layer 2 of 16 (160 MB).").fraction!, 1.0 / 16, accuracy: 0.0001)
        XCTAssertEqual(ImageProgress("Installing macOS: 28%.").fraction, 0.28)
        XCTAssertEqual(ImageProgress("Installing macOS: 28%.").words, "Installing macOS")
        XCTAssertNil(ImageProgress("Unpacking 36 layers in a VM.").fraction)
        XCTAssertEqual(ImageProgress("Unpacking 36 layers in a VM.").words, "Unpacking 36 layers in a VM.")
        XCTAssertEqual(ImageProgress(nil).words, "Preparing the image…")
    }
}
