// swift-tools-version: 6.0
import PackageDescription

// Gleiche Quelldateien wie in Xcode. Testbar ohne Simulator und ohne TWS.
let package = Package(
    name: "KerzenCore",
    platforms: [.macOS(.v14)],
    targets: [
        .target(name: "KerzenCore", path: "Shared"),
        .testTarget(name: "KerzenCoreTests", dependencies: ["KerzenCore"], path: "Tests")
    ]
)
