// swift-tools-version:5.9
// Urmate Local Gateway macOS companion — MIT (c) Gaurav Kumar Yadav, urmate.tech
// Scaffold: builds with Xcode / `swift build` on macOS 13+. Menu-bar app +
// WidgetKit widget reading health/usage from the loopback gateway only.
import PackageDescription

let package = Package(
    name: "UrmateGatewayCompanion",
    platforms: [.macOS(.v13)],
    targets: [
        .executableTarget(name: "UrmateGatewayCompanion", path: "Sources/UrmateGatewayCompanion"),
        .target(name: "UrmateGatewayWidget", path: "Sources/UrmateGatewayWidget"),
    ]
)
