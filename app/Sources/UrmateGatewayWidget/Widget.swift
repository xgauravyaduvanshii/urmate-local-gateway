// MIT (c) Gaurav Kumar Yadav, urmate.tech
// WidgetKit scaffold: shows gateway reachability + model count.
// Requires an app-extension target in Xcode to ship; kept as a plain
// target here so the package builds without signing entitlements.
import Foundation

public struct GatewaySnapshot: Codable, Sendable {
    public let healthy: Bool
    public let modelCount: Int?
    public let updatedAt: Date
    public init(healthy: Bool, modelCount: Int?, updatedAt: Date = Date()) {
        self.healthy = healthy
        self.modelCount = modelCount
        self.updatedAt = updatedAt
    }
}
