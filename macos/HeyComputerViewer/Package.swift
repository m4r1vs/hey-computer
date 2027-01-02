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
            path: "Sources/Shared",
            // In the code, because `flake.nix` copies the program alone into the app.
            resources: [.embedInCode("copy.json")]
        ),
        // One part of an answer in a web view. It knows neither the app's state nor
        // its socket, so that its tests can run it alone.
        .target(
            name: "ViewerMarkdown",
            path: "Sources/Markdown"
        ),
        // The cards of an answer, drawn with the system's controls. What a control does
        // is up to the owner.
        .target(
            name: "ViewerCards",
            dependencies: ["ViewerShared"],
            path: "Sources/Cards"
        ),
        // A conversation from parts of both kinds. It is no part of the app, so that
        // its tests can run it alone.
        .target(
            name: "ViewerConversation",
            dependencies: ["ViewerShared", "ViewerMarkdown", "ViewerCards", "ViewerLook"],
            path: "Sources/Conversation"
        ),
        // The face of Computer and the wave of the composer.
        .target(
            name: "ViewerLook",
            path: "Sources/Look",
            resources: [.embedInCode("face.json"), .embedInCode("turn.json")]
        ),
        // The key to hold, listening, and reading aloud. It knows neither the app's state nor its
        // socket, and draws nothing.
        .target(
            name: "ViewerVoice",
            path: "Sources/Voice"
        ),
        .executableTarget(
            name: "HeyComputerViewer",
            dependencies: ["ViewerShared", "ViewerCards", "ViewerConversation", "ViewerMarkdown", "ViewerVoice", "ViewerLook"],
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
            path: "Tests/ViewerCoreTests",
            // Read from the source tree, as the tests read `assets/`.
            exclude: ["Fixtures"]
        ),
        .testTarget(
            name: "ViewerMarkdownTests",
            dependencies: ["ViewerMarkdown"],
            path: "Tests/ViewerMarkdownTests"
        ),
        .testTarget(
            name: "ViewerCardsTests",
            dependencies: ["ViewerCards"],
            path: "Tests/ViewerCardsTests"
        ),
        .testTarget(
            name: "ViewerConversationTests",
            dependencies: ["ViewerConversation", "ViewerMarkdown"],
            path: "Tests/ViewerConversationTests"
        ),
        .testTarget(
            name: "ViewerVoiceTests",
            dependencies: ["ViewerVoice"],
            path: "Tests/ViewerVoiceTests"
        ),
        .testTarget(
            name: "ViewerLookTests",
            dependencies: ["ViewerLook"],
            path: "Tests/ViewerLookTests"
        ),
        // The app with the real bridge and a daemon of its own. See `ScratchDaemon`.
        .testTarget(
            name: "ViewerAppTests",
            dependencies: ["HeyComputerViewer", "ViewerConversation", "ViewerMarkdown", "ViewerCards", "ViewerShared", "ViewerVoice", "ViewerLook"],
            path: "Tests/ViewerAppTests"
        ),
    ]
)
