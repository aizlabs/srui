// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "SRUIClient",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .library(name: "TransportSSH", targets: ["TransportSSH"]),
        .library(name: "Protocol", targets: ["Protocol"]),
        .library(name: "SemanticModel", targets: ["SemanticModel"]),
        .library(name: "Session", targets: ["Session"]),
        .library(name: "ConnectionManager", targets: ["ConnectionManager"]),
        .library(name: "RendererAppKit", targets: ["RendererAppKit"]),
        .library(name: "Collections", targets: ["Collections"]),
        .library(name: "Text", targets: ["Text"]),
        .library(name: "Terminal", targets: ["Terminal"]),
        .library(name: "Resources", targets: ["Resources"]),
        .library(name: "Accessibility", targets: ["Accessibility"]),
        .library(name: "Metrics", targets: ["Metrics"]),
        .library(name: "Export", targets: ["Export"]),
        .executable(name: "RendererDemoApp", targets: ["RendererDemoApp"]),
    ],
    dependencies: [
        .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.28.2"),
        .package(path: "LogicalChannelScheduling"),
    ],
    targets: [
        .target(
            name: "TransportSSH",
            dependencies: [
                .product(name: "LogicalChannelScheduling", package: "LogicalChannelScheduling"),
            ],
            path: "TransportSSH"
        ),
        .target(
            name: "SemanticModel",
            path: "SemanticModel"
        ),
        .target(
            name: "Protocol",
            dependencies: [
                "SemanticModel",
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            path: "Protocol"
        ),
        .target(
            name: "Resources",
            dependencies: [
                "SemanticModel",
            ],
            path: "Resources"
        ),
        // The `io.github.aizlabs.srui.metrics/1` profile's AppKit-free half (PX-073): validation,
        // formatting and presentation geometry. RendererAppKit draws; this target never imports AppKit.
        .target(
            name: "Metrics",
            dependencies: [
                "SemanticModel",
            ],
            path: "Metrics"
        ),
        // Local, user-initiated collection export (PX-094): the document, its CSV and JSON
        // encodings, the suggested file name and the write to the chosen destination. AppKit-free;
        // the Save panel and the command live in ConnectionManager.
        .target(
            name: "Export",
            dependencies: [
                "SemanticModel",
            ],
            path: "Export"
        ),
        .target(
            name: "RendererAppKit",
            dependencies: [
                "SemanticModel",
                "Resources",
                "Collections",
                "Text",
                "Terminal",
                "Metrics",
            ],
            path: "RendererAppKit"
        ),
        .target(
            name: "Session",
            dependencies: [
                "TransportSSH",
                "Protocol",
                "SemanticModel",
                "Accessibility",
                "RendererAppKit",
                "Resources",
                "Collections",
                "Text",
                "Terminal",
                "Metrics",
                "Export",
            ],
            path: "Session"
        ),
        .target(
            name: "ConnectionManager",
            dependencies: [
                "Session",
                "RendererAppKit",
                "TransportSSH",
                "SemanticModel",
                "Resources",
                "Export",
            ],
            path: "ConnectionManager"
        ),
        .executableTarget(
            name: "RendererDemoApp",
            dependencies: [
                "ConnectionManager",
                "Session",
                "RendererAppKit",
                "TransportSSH",
                "Protocol",
                "SemanticModel",
                "Resources",
            ],
            path: "RendererDemoApp"
        ),
        .target(
            name: "Collections",
            dependencies: [
                "SemanticModel",
            ],
            path: "Collections"
        ),
        .target(
            name: "Text",
            dependencies: [
                "SemanticModel",
            ],
            path: "Text"
        ),
        .target(
            name: "Terminal",
            dependencies: [
                "SemanticModel",
            ],
            path: "Terminal"
        ),
        .target(
            name: "Accessibility",
            dependencies: [
                "SemanticModel",
            ],
            path: "Accessibility"
        ),
        .testTarget(
            name: "SemanticModelTests",
            dependencies: [
                "SemanticModel",
                "Protocol",
            ],
            path: "Tests/SemanticModelTests"
        ),
        // Test-only reader of the PX-071 golden-fixture notation, shared by three test targets.
        .target(
            name: "MetricsFixtureSupport",
            dependencies: [
                "Metrics",
                "SemanticModel",
            ],
            path: "Tests/MetricsFixtureSupport"
        ),
        .testTarget(
            name: "MetricsTests",
            dependencies: [
                "Metrics",
                "MetricsFixtureSupport",
                "SemanticModel",
            ],
            path: "Tests/MetricsTests"
        ),
        .testTarget(
            name: "RendererAppKitTests",
            dependencies: [
                "RendererAppKit",
                "SemanticModel",
                "Resources",
                "Collections",
                "Text",
                "Terminal",
                "Metrics",
                "MetricsFixtureSupport",
            ],
            path: "Tests/RendererAppKitTests"
        ),
        .testTarget(
            name: "TerminalTests",
            dependencies: [
                "Terminal",
                "SemanticModel",
            ],
            path: "Tests/TerminalTests"
        ),
        .testTarget(
            name: "TextTests",
            dependencies: [
                "Text",
                "SemanticModel",
            ],
            path: "Tests/TextTests"
        ),
        .testTarget(
            name: "ResourcesTests",
            dependencies: [
                "Resources",
                "SemanticModel",
            ],
            path: "Tests/ResourcesTests"
        ),
        .testTarget(
            name: "AccessibilityTests",
            dependencies: [
                "Accessibility",
                "SemanticModel",
            ],
            path: "Tests/AccessibilityTests"
        ),
        .testTarget(
            name: "ExportTests",
            dependencies: [
                "Export",
                "SemanticModel",
            ],
            path: "Tests/ExportTests"
        ),
        .testTarget(
            name: "SRUITests",
            dependencies: [
                "TransportSSH",
                "Protocol",
                "SemanticModel",
                "Session",
                "ConnectionManager",
                "RendererAppKit",
                "Collections",
                "Text",
                "Terminal",
                "Resources",
                "Accessibility",
                "Metrics",
                "MetricsFixtureSupport",
                "Export",
            ],
            path: "Tests/SRUITests"
        ),
    ]
)
