// swift-tools-version:5.9
// Urmate Local Gateway macOS companion — MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// SwiftPM layout (macOS 13+):
//   UrmateGatewayCore       shared loopback client + snapshot model
//   UrmateGatewayCompanion  menu-bar app executable
//   UrmateGatewayWidget     WidgetKit widget (library here; the shipping
//                           app-extension is assembled by XcodeGen —
//                           see project.yml)
//   UrmateGatewayCoreTests  decoding/formatting tests
//
// `swift build` / `swift test` work without signing. For the signed
// .app + widget extension, generate the Xcode project: `xcodegen generate`
// (see app/README.md and .github/workflows/desktop-release.yml).
import PackageDescription

let package = Package(
    name: "UrmateGatewayCompanion",
    platforms: [.macOS(.v13)],
    products: [
        .executable(name: "UrmateGatewayCompanion", targets: ["UrmateGatewayCompanion"]),
        .library(name: "UrmateGatewayCore", targets: ["UrmateGatewayCore"]),
        .library(name: "UrmateGatewayWidget", targets: ["UrmateGatewayWidget"]),
    ],
    targets: [
        .target(name: "UrmateGatewayCore", path: "Sources/UrmateGatewayCore"),
        .executableTarget(
            name: "UrmateGatewayCompanion",
            dependencies: ["UrmateGatewayCore"],
            path: "Sources/UrmateGatewayCompanion"
        ),
        .target(
            name: "UrmateGatewayWidget",
            dependencies: ["UrmateGatewayCore"],
            path: "Sources/UrmateGatewayWidget"
        ),
        .testTarget(
            name: "UrmateGatewayCoreTests",
            dependencies: ["UrmateGatewayCore"],
            path: "Tests/UrmateGatewayCoreTests"
        ),
    ]
)
