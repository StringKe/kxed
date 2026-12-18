import CryptoKit
import Foundation
import JavaScriptCore
import XCTest
@testable import KxedCapacitorPlugin

final class KxedUpdaterTrustTests: XCTestCase {
    private let appId = "dev.kxed.app"

    /// Exactly what the delivery server serializes for `revocations.json`: snake_case, empty `revoked_packs` omitted.
    private func body(appId: String? = nil, sequence: UInt64, packages: [String] = [], keys: [String] = []) -> Data {
        let object: [String: Any] = [
            "app_id": appId ?? self.appId,
            "sequence": sequence,
            "revoked_keys": keys,
            "revoked_packages": packages,
            "updated_at_ms": 1000,
        ]
        return try! JSONSerialization.data(withJSONObject: object)
    }

    private func sign(_ key: Curve25519.Signing.PrivateKey, _ payload: Data) -> String {
        try! key.signature(for: payload).base64EncodedString()
    }

    func testRejectsForgedForeignAndRolledBackRevocationLists() {
        let key = Curve25519.Signing.PrivateKey()
        let attacker = Curve25519.Signing.PrivateKey()
        let pub = key.publicKey.rawRepresentation.base64EncodedString()
        func verify(_ bytes: Data?, _ sig: String?, _ last: UInt64?) -> KxedRevocationCheck {
            KxedUpdaterTrust.verifyRevocations(publicKeyBase64: pub, appId: appId, bytes: bytes, signatureBase64: sig, lastSequence: last)
        }

        // A huge sequence would lock out every later list if it were trusted.
        let hugeSequence = UInt64(1) << 53
        let huge = body(sequence: hugeSequence)
        XCTAssertEqual(verify(huge, sign(attacker, huge), nil), .rejected("invalid_revocation_signature"))
        XCTAssertEqual(verify(huge, nil, nil), .rejected("invalid_revocation_signature"))

        let foreign = body(appId: "other.app", sequence: hugeSequence)
        XCTAssertEqual(verify(foreign, sign(key, foreign), nil), .rejected("revocation_app_mismatch"))

        let genuine = body(sequence: 3)
        XCTAssertEqual(verify(genuine, sign(key, genuine), 4), .rejected("revocation_sequence_rollback"))
        guard case .accepted(let list) = verify(genuine, sign(key, genuine), 3) else { return XCTFail("genuine list rejected") }
        XCTAssertEqual(list?.sequence, 3)

        XCTAssertEqual(verify(nil, nil, nil), .accepted(nil))
        XCTAssertEqual(verify(nil, nil, 0), .rejected("revocation_list_missing"))
    }

    func testFreshOrLegacyStateKeepsUpdatingWhileNoListIsPublished() throws {
        let pub = Curve25519.Signing.PrivateKey().publicKey.rawRepresentation.base64EncodedString()
        // Older builds persisted an unverified `revocationSequence: 0`; it must not count as a seen list.
        var legacy = try JSONSerialization.jsonObject(with: JSONEncoder().encode(KxedUpdaterPersistedState())) as! [String: Any]
        legacy["revocationSequence"] = 0
        let legacyState = try JSONDecoder().decode(KxedUpdaterPersistedState.self, from: JSONSerialization.data(withJSONObject: legacy))

        for state in [KxedUpdaterPersistedState(), legacyState] {
            XCTAssertNil(state.verifiedRevocationSequence)
            XCTAssertEqual(
                KxedUpdaterTrust.verifyRevocations(publicKeyBase64: pub, appId: appId, bytes: nil, signatureBase64: nil, lastSequence: state.verifiedRevocationSequence),
                .accepted(nil)
            )
        }
    }

    func testDecodesServerSnakeCaseAndRevokesBundlesAndPacks() throws {
        let sha = String(repeating: "ab", count: 32)
        var object = try JSONSerialization.jsonObject(with: body(sequence: 1, packages: [sha.uppercased()], keys: ["K-2025"])) as! [String: Any]
        object["revoked_packs"] = ["mini-game"]
        let list = try JSONDecoder().decode(KxedRevocationList.self, from: JSONSerialization.data(withJSONObject: object))

        XCTAssertTrue(KxedUpdaterTrust.isRevoked(sha256: sha, keyId: nil, list: list))
        XCTAssertTrue(KxedUpdaterTrust.isRevoked(sha256: nil, keyId: "k-2025", list: list))
        XCTAssertFalse(KxedUpdaterTrust.isRevoked(sha256: sha, keyId: "k-2025", list: nil))
        XCTAssertTrue(KxedUpdaterTrust.isPackRevoked(packId: "mini-game", sha256: nil, keyId: nil, list: list))
        XCTAssertTrue(KxedUpdaterTrust.isPackRevoked(packId: "other", sha256: nil, keyId: "K-2025", list: list))
        XCTAssertFalse(KxedUpdaterTrust.isPackRevoked(packId: "other", sha256: String(repeating: "cd", count: 32), keyId: nil, list: list))

        // The server omits an empty `permissions` array and writes runtime asset sizes as `size_bytes`.
        let pack = try JSONDecoder().decode(KxedPackManifest.self, from: Data(#"{"id":"p","version":"1","build":1,"minShellBuild":0,"url":"assets/p.zip","sha256":"aa","size":3,"publishedAt":1}"#.utf8))
        XCTAssertNil(pack.permissions)
        XCTAssertEqual(pack.size, 3)
        let asset = try JSONDecoder().decode(KxedPlatformAsset.self, from: Data(#"{"url":"https://x/a.ipa","size_bytes":7,"patches":{"1.0.0":{"url":"p","sha256":"bb","size_bytes":2}}}"#.utf8))
        XCTAssertEqual(asset.sizeBytes, 7)
        XCTAssertEqual(asset.patches?["1.0.0"]?.sizeBytes, 2)
    }

    func testBundleUrlKeepsTheChannelSegmentAndConfigureRequiresHttps() {
        let channelDir = URL(string: "https://api.example.com/_delivery/updates/dev.kxed.app/stable")!
        XCTAssertEqual(
            KxedUpdaterTrust.resolve("assets/bundle-2.zip", under: channelDir)?.absoluteString,
            "https://api.example.com/_delivery/updates/dev.kxed.app/stable/assets/bundle-2.zip"
        )
        XCTAssertTrue(KxedUpdaterTrust.isAllowedBaseUrl(URL(string: "https://api.example.com")!))
        XCTAssertTrue(KxedUpdaterTrust.isAllowedBaseUrl(URL(string: "http://localhost:3000")!))
        XCTAssertFalse(KxedUpdaterTrust.isAllowedBaseUrl(URL(string: "http://api.example.com")!))
        XCTAssertFalse(KxedUpdaterTrust.isAllowedBaseUrl(URL(string: "file:///tmp/updates")!))
    }

    /// Runs the injected `$kxedSubApp` script with manual timers, as the TypeScript copy is tested in a VM.
    private func bootstrapContext(callTimeoutMs: Double?) -> JSContext {
        let ctx = JSContext()!
        ctx.evaluateScript("""
        var window = this;
        var document = { readyState: 'complete', documentElement: null };
        var timers = [];
        function setTimeout(fn, ms) { timers.push({ fn: fn, ms: ms, cleared: false }); return timers.length; }
        function clearTimeout(id) { if (timers[id - 1]) timers[id - 1].cleared = true; }
        var posted = [];
        window.kxedSubBridge = { postMessage: function (m) { posted.push(JSON.parse(m)); } };
        var outcome = {};
        function track(promise) {
          promise.then(function (v) { outcome.value = v; }, function (e) { outcome.status = e.status; outcome.code = e.code; });
        }
        """)
        ctx.evaluateScript(KxedSubWebViewHelpers.buildBootstrapScript(
            appId: "mini-game", permissions: ["game.progress"], safeArea: nil, volume: 1, callTimeoutMs: callTimeoutMs
        ))
        return ctx
    }

    func testInjectedCallTimesOutAndDropsTheLateReply() {
        let ctx = bootstrapContext(callTimeoutMs: 25)
        ctx.evaluateScript("track($kxedSubApp.call('game.progress', { level: 1 }));")
        XCTAssertEqual(ctx.evaluateScript("timers[0].ms").toDouble(), 25)
        ctx.evaluateScript("timers[0].fn();")
        XCTAssertEqual(ctx.evaluateScript("outcome.status").toInt32(), 504)
        XCTAssertEqual(ctx.evaluateScript("outcome.code").toString(), "sub_rpc_timeout")

        ctx.evaluateScript("$kxedSubApp.__resolveHostResponse({ requestId: posted[0].requestId, ok: true, result: 1 });")
        XCTAssertTrue(ctx.evaluateScript("outcome.value").isUndefined)
        XCTAssertEqual(ctx.evaluateScript("outcome.status").toInt32(), 504)
    }

    func testInjectedCallHonoursAbortAndDefaultDeadline() {
        let ctx = bootstrapContext(callTimeoutMs: nil)
        ctx.evaluateScript("""
        var listeners = [];
        var signal = { aborted: false, addEventListener: function (t, f) { listeners.push(f); }, removeEventListener: function () {} };
        track($kxedSubApp.call('game.progress', null, { signal: signal }));
        signal.aborted = true;
        listeners.forEach(function (f) { f(); });
        """)
        XCTAssertEqual(ctx.evaluateScript("timers[0].ms").toDouble(), 30_000)
        XCTAssertEqual(ctx.evaluateScript("outcome.status").toInt32(), 499)
        XCTAssertEqual(ctx.evaluateScript("outcome.code").toString(), "rpc_cancelled")
        XCTAssertTrue(ctx.evaluateScript("timers[0].cleared").toBool())
    }
}
