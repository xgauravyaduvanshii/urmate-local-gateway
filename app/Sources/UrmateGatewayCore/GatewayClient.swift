// Urmate Local Gateway macOS companion core — MIT (c) Gaurav Kumar Yadav, urmate.tech
//
// Shared by the menu-bar companion and the WidgetKit widget. Talks only
// to the loopback gateway on 127.0.0.1:20200; no provider keys are ever
// stored or read here (health/overview are unauthenticated local reads).

import Foundation

/// `GET /healthz` identity payload. `name`/`owner` are the ownership
/// proof that the process on 20200 really is Urmate Local Gateway.
public struct GatewayHealth: Decodable, Sendable, Equatable {
    public let ok: Bool?
    public let name: String?
    public let owner: String?
    public let version: String?
    public let providers: Int?
    public let enabledProviders: Int?
    public let models: Int?
    public let uptimeSeconds: Int?
    public let authEnabled: Bool?

    public var isOurs: Bool {
        ok == true && name == "Urmate Local Gateway" && owner == "Gaurav Kumar Yadav"
    }
}

public struct GatewayOverview: Decodable, Sendable {
    public struct Usage: Decodable, Sendable {
        public let requests: Int?
        public let totalTokens: Int?
        public let costUsd: Double?
    }
    public struct Provider: Decodable, Sendable {
        public let enabled: Bool?
    }
    public let usage: Usage?
    public let providers: [Provider]?
    public let models: [ModelEntry]?

    public struct ModelEntry: Decodable, Sendable {
        public let id: String?
    }
}

/// One point-in-time view of the gateway, shared companion <-> widget via
/// the App Group defaults suite.
public struct GatewaySnapshot: Codable, Sendable, Equatable {
    public var healthy: Bool
    public var version: String?
    public var providersEnabled: Int?
    public var providersTotal: Int?
    public var modelCount: Int?
    public var requests: Int?
    public var totalTokens: Int?
    public var costUSD: Double?
    public var updatedAt: Date

    public init(
        healthy: Bool,
        version: String? = nil,
        providersEnabled: Int? = nil,
        providersTotal: Int? = nil,
        modelCount: Int? = nil,
        requests: Int? = nil,
        totalTokens: Int? = nil,
        costUSD: Double? = nil,
        updatedAt: Date = Date()
    ) {
        self.healthy = healthy
        self.version = version
        self.providersEnabled = providersEnabled
        self.providersTotal = providersTotal
        self.modelCount = modelCount
        self.requests = requests
        self.totalTokens = totalTokens
        self.costUSD = costUSD
        self.updatedAt = updatedAt
    }

    public static let placeholder = GatewaySnapshot(
        healthy: true, version: "0.3.0", providersEnabled: 2, providersTotal: 3,
        modelCount: 42, requests: 128, totalTokens: 98_000, costUSD: 0.42
    )
    public static let offline = GatewaySnapshot(healthy: false)

    public var statusLine: String {
        healthy
            ? "Running on 127.0.0.1:20200\(version.map { " · v\($0)" } ?? "")"
            : "Not reachable — run `ulg start`"
    }

    public var usageLine: String? {
        guard let requests else { return nil }
        var parts = ["\(requests) requests"]
        if let totalTokens { parts.append("\(Self.formatTokens(totalTokens)) tokens") }
        if let costUSD { parts.append(String(format: "$%.4f", costUSD)) }
        return parts.joined(separator: " · ")
    }

    public static func formatTokens(_ n: Int) -> String {
        switch n {
        case ..<1_000: return "\(n)"
        case ..<1_000_000: return String(format: "%.1fk", Double(n) / 1_000)
        default: return String(format: "%.2fM", Double(n) / 1_000_000)
        }
    }
}

/// Persists the latest snapshot in the App Group suite so the widget can
/// render instantly and the companion can seed its first frame.
public struct SnapshotStore: Sendable {
    public static let appGroup = "group.tech.urmate.gateway"
    private static let key = "gatewaySnapshot.v1"

    public init() {}

    private var defaults: UserDefaults {
        UserDefaults(suiteName: Self.appGroup) ?? .standard
    }

    public func save(_ snapshot: GatewaySnapshot) {
        if let data = try? JSONEncoder().encode(snapshot) {
            defaults.set(data, forKey: Self.key)
        }
    }

    public func load() -> GatewaySnapshot? {
        guard let data = defaults.data(forKey: Self.key) else { return nil }
        return try? JSONDecoder().decode(GatewaySnapshot.self, from: data)
    }
}

/// Loopback-only gateway client.
public struct GatewayClient: Sendable {
    public static let shared = GatewayClient()
    public let baseURL: URL
    private let session: URLSession

    public init(baseURL: URL = URL(string: "http://127.0.0.1:20200")!) {
        self.baseURL = baseURL
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 3
        config.timeoutIntervalForResource = 5
        config.waitsForConnectivity = false
        self.session = URLSession(configuration: config)
    }

    private func get<T: Decodable>(_ path: String) async -> T? {
        var request = URLRequest(url: baseURL.appendingPathComponent(path))
        request.timeoutInterval = 3
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        guard let (data, response) = try? await session.data(for: request),
              let http = response as? HTTPURLResponse,
              http.statusCode == 200
        else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    public func health() async -> GatewayHealth? {
        await get("healthz")
    }

    public func overview() async -> GatewayOverview? {
        await get("api/overview")
    }

    /// Health + overview merged into one snapshot. A foreign process on
    /// the port (health payload not identifying as ours) reads as offline.
    public func snapshot() async -> GatewaySnapshot {
        guard let health = await health(), health.isOurs else {
            return .offline
        }
        let overview = await overview()
        return GatewaySnapshot(
            healthy: true,
            version: health.version,
            providersEnabled: overview?.providers?.filter { $0.enabled == true }.count
                ?? health.enabledProviders,
            providersTotal: overview?.providers?.count ?? health.providers,
            modelCount: overview?.models?.count ?? health.models,
            requests: overview?.usage?.requests,
            totalTokens: overview?.usage?.totalTokens,
            costUSD: overview?.usage?.costUsd
        )
    }
}
