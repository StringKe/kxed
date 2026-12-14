import CryptoKit
import Foundation
import XCTest
@testable import KxedCapacitorPlugin

final class KxedCapacitorPluginTests: XCTestCase {
    func testEd25519AndSha256Verification() throws {
        let priv = Curve25519.Signing.PrivateKey()
        let pubBase64 = priv.publicKey.rawRepresentation.base64EncodedString()
        let payload = Data(#"{"version":"1.2.3","build":42}"#.utf8)
        let sig = try priv.signature(for: payload).base64EncodedString()

        try KxedCryptoVerifier.verifyEd25519(
            publicKeyBase64: pubBase64,
            payload: payload,
            signatureBase64: sig
        )

        let tampered = Data(#"{"version":"1.2.3","build":43}"#.utf8)
        XCTAssertThrowsError(
            try KxedCryptoVerifier.verifyEd25519(
                publicKeyBase64: pubBase64,
                payload: tampered,
                signatureBase64: sig
            )
        )

        let expectedHex = KxedCryptoVerifier.sha256Hex(payload)
        try KxedCryptoVerifier.verifySha256(payload, expectedHex: expectedHex)
        XCTAssertThrowsError(try KxedCryptoVerifier.verifySha256(payload, expectedHex: "0000"))
    }

    func testUnsafeZipPathRejected() {
        XCTAssertThrowsError(try KxedCryptoVerifier.validateSafeRelativePath("../evil.js"))
        XCTAssertThrowsError(try KxedCryptoVerifier.validateSafeRelativePath("/etc/passwd"))
        XCTAssertThrowsError(try KxedCryptoVerifier.validateSafeRelativePath("a\\b.js"))
        XCTAssertEqual(try KxedCryptoVerifier.validateSafeRelativePath("assets/app.js"), "assets/app.js")

        XCTAssertThrowsError(try KxedCryptoVerifier.validateSafeSegment("app/1"))
        XCTAssertThrowsError(try KxedCryptoVerifier.validateSafeSegment(".."))
        XCTAssertThrowsError(try KxedCryptoVerifier.validateSafeSegment("app:1"))
        XCTAssertEqual(try KxedCryptoVerifier.validateSafeSegment("mini-app_1"), "mini-app_1")

        let root = URL(fileURLWithPath: "/tmp/packs/app1", isDirectory: true)
        let sibling = URL(fileURLWithPath: "/tmp/packs/app12/index.html")
        let valid = URL(fileURLWithPath: "/tmp/packs/app1/index.html")
        XCTAssertFalse(KxedCryptoVerifier.isFileInsideDirectory(sibling, directoryUrl: root))
        XCTAssertTrue(KxedCryptoVerifier.isFileInsideDirectory(valid, directoryUrl: root))
    }

    func testSubAppAclAndBootstrapScript() {
        let perms: Set<String> = ["auth.profile_readonly", "storage.scoped"]
        XCTAssertTrue(KxedSubWebViewPlugin.validateCapability(method: "auth.profile_readonly", permissions: perms).allowed)
        XCTAssertFalse(KxedSubWebViewPlugin.validateCapability(method: "orders.delete", permissions: perms).allowed)

        let escalated: Set<String> = ["kxed_rpc", "auth.token", "keychain.read"]
        XCTAssertEqual(
            KxedSubWebViewPlugin.validateCapability(method: "kxed_rpc", permissions: escalated).code,
            "sub_host_channel_forbidden"
        )
        XCTAssertEqual(
            KxedSubWebViewPlugin.validateCapability(method: "keychain.read", permissions: escalated).code,
            "sub_host_channel_forbidden"
        )

        let js = KxedSubWebViewPlugin.buildBootstrapScript(
            appId: "mini-game",
            permissions: ["storage.scoped"],
            safeArea: ["top": 44, "bottom": 34],
            volume: 0.5
        )
        XCTAssertTrue(js.contains("Object.freeze"))
        XCTAssertTrue(js.contains("$kxedSubApp"))
        XCTAssertTrue(js.contains("kxed_sub_rpc"))
    }
}
