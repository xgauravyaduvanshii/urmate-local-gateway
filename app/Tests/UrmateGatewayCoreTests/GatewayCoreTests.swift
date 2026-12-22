// MIT (c) Gaurav Kumar Yadav, urmate.tech
import XCTest
@testable import UrmateGatewayCore

final class GatewayCoreTests: XCTestCase {
    func testHealthOwnershipProof() throws {
        let json = """
        {"ok":true,"name":"Urmate Local Gateway","owner":"Gaurav Kumar Yadav",
         "version":"0.3.0","providers":3,"enabledProviders":2,"models":42,
         "uptimeSeconds":3600,"authEnabled":false}
        """
        let health = try JSONDecoder().decode(GatewayHealth.self, from: Data(json.utf8))
        XCTAssertTrue(health.isOurs)
        XCTAssertEqual(health.enabledProviders, 2)

        let foreign = try JSONDecoder().decode(
            GatewayHealth.self,
            from: Data(#"{"ok":true,"name":"something else"}"#.utf8)
        )
        XCTAssertFalse(foreign.isOurs)
    }

    func testOverviewDecoding() throws {
        let json = """
        {"usage":{"requests":128,"totalTokens":98000,"costUsd":0.42},
         "providers":[{"enabled":true},{"enabled":false}],
         "models":[{"id":"a/b"},{"id":"c/d"}]}
        """
        let overview = try JSONDecoder().decode(GatewayOverview.self, from: Data(json.utf8))
        XCTAssertEqual(overview.usage?.requests, 128)
        XCTAssertEqual(overview.providers?.filter { $0.enabled == true }.count, 1)
        XCTAssertEqual(overview.models?.count, 2)
    }

    func testSnapshotFormatting() {
        XCTAssertEqual(GatewaySnapshot.formatTokens(999), "999")
        XCTAssertEqual(GatewaySnapshot.formatTokens(98_000), "98.0k")
        XCTAssertEqual(GatewaySnapshot.formatTokens(2_500_000), "2.50M")
        let snapshot = GatewaySnapshot.placeholder
        XCTAssertTrue(snapshot.statusLine.contains("127.0.0.1:20200"))
        XCTAssertEqual(snapshot.usageLine, "128 requests · 98.0k tokens · $0.4200")
        XCTAssertNil(GatewaySnapshot.offline.usageLine)
    }

    func testSnapshotCodableRoundtrip() throws {
        let original = GatewaySnapshot.placeholder
        let data = try JSONEncoder().encode(original)
        let decoded = try JSONDecoder().decode(GatewaySnapshot.self, from: data)
        XCTAssertEqual(decoded.healthy, original.healthy)
        XCTAssertEqual(decoded.modelCount, original.modelCount)
        XCTAssertEqual(decoded.costUSD, original.costUSD)
    }
}
