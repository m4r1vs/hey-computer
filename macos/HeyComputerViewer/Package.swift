// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "HeyComputerViewer",
    platforms: [
        .macOS("26.0"),
    ],
    products: [
        .library(
            name: "ViewerShared",
            targets: ["ViewerShared"]
        ),
        .executable(
            name: "HeyComputerViewer",
            targets: ["HeyComputerViewer"]
        ),
        .executable(
            name: "hey-computer-viewer",
            targets: ["hey-computer-viewer"]
        ),
    ],
    targets: [
        .target(
            name: "ViewerShared",
            path: "Sources/Shared"
        ),
        .executableTarget(
            name: "HeyComputerViewer",
            dependencies: ["ViewerShared"],
            path: "Sources/App"
        ),
        .executableTarget(
            name: "hey-computer-viewer",
            dependencies: ["ViewerShared"],
            path: "Sources/CLI"
        ),
        .testTarget(
            name: "ViewerCoreTests",
            dependencies: ["ViewerShared"],
            path: "Tests/ViewerCoreTests"
        ),
    ]
)
