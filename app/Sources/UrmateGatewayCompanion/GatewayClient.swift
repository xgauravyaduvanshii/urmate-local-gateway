// MIT (c) Gaurav Kumar Yadav, urmate.tech
import Foundation

struct GatewayStatus: Decodable {
    let ok: Bool?
    let version: String?
}

/// Loopback-only client for the local gateway. No keys are stored in the
/// companion; usage reads use a gateway key from the Keychain if present.
final class GatewayClient {
    static let shared = GatewayClient()
    let baseURL = URL(string: "http://127.0.0.1:20200")!

    func health() async -> Bool {
        var req = URLRequest(url: baseURL.appendingPathComponent("healthz"))
        req.timeoutInterval = 2
        guard let (_, resp) = try? await URLSession.shared.data(for: req),
              let http = resp as? HTTPURLResponse else { return false }
        return http.statusCode == 200
    }

    func modelCount() async -> Int? {
        var req = URLRequest(url: baseURL.appendingPathComponent("v1/models"))
        req.timeoutInterval = 3
        guard let (data, _) = try? await URLSession.shared.data(for: req),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let models = json["data"] as? [Any] else { return nil }
        return models.count
    }
}
