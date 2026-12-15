// swift-tools-version:5.9
// SuperCI for Mac: a menu bar app over superci-host (this Mac as a runner of a SuperCI CI).
import PackageDescription

let package = Package(
    name: "SuperCI",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "SuperCI", path: "Sources/SuperCI"),
        .testTarget(name: "SuperCITests", dependencies: ["SuperCI"])
    ]
)
