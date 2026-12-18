import Foundation

enum KxedRevocationCheck: Equatable {
    /// `nil` while the server has never published a list (HTTP 404).
    case accepted(KxedRevocationList?)
    case rejected(String)
}

/// Trust decisions for delivery documents; mirrors `updater-verify.ts` and `clients/core/src/ota`.
enum KxedUpdaterTrust {
    /// Upper bound for JSON documents and detached signatures, which carry no signed size of their own.
    static let maxDocumentBytes: Int64 = 4 * 1024 * 1024
    static let maxSignatureBytes: Int64 = 4 * 1024

    /// Verifies `revocations.json` bytes against `revocations.json.sig` before anything in them is trusted.
    /// `bytes == nil` means HTTP 404; once a list was recorded, losing it would un-revoke packages.
    static func verifyRevocations(
        publicKeyBase64: String,
        appId: String,
        bytes: Data?,
        signatureBase64: String?,
        lastSequence: UInt64?
    ) -> KxedRevocationCheck {
        guard let bytes else {
            return lastSequence == nil ? .accepted(nil) : .rejected("revocation_list_missing")
        }
        guard let signatureBase64,
              (try? KxedCryptoVerifier.verifyEd25519(publicKeyBase64: publicKeyBase64, payload: bytes, signatureBase64: signatureBase64)) != nil
        else { return .rejected("invalid_revocation_signature") }
        guard let list = try? JSONDecoder().decode(KxedRevocationList.self, from: bytes) else {
            return .rejected("invalid_revocation_list")
        }
        // One release key may sign lists for several apps; another app's higher sequence must not lock this one out.
        guard list.appId == appId else { return .rejected("revocation_app_mismatch") }
        if let lastSequence, list.sequence < lastSequence { return .rejected("revocation_sequence_rollback") }
        return .accepted(list)
    }

    static func isRevoked(sha256: String?, keyId: String?, list: KxedRevocationList?) -> Bool {
        guard let list else { return false }
        if let sha256, !sha256.isEmpty, list.revokedPackages.contains(where: { $0.caseInsensitiveCompare(sha256) == .orderedSame }) {
            return true
        }
        if let keyId, !keyId.isEmpty, list.revokedKeys.contains(where: { $0.caseInsensitiveCompare(keyId) == .orderedSame }) {
            return true
        }
        return false
    }

    /// Same rule as the server's `is_pack_revoked`: `revoked_packs` matches a pack id or digest.
    static func isPackRevoked(packId: String, sha256: String?, keyId: String?, list: KxedRevocationList?) -> Bool {
        guard let list else { return false }
        let byPack = (list.revokedPacks ?? []).contains { item in
            item == packId || (sha256.map { item.caseInsensitiveCompare($0) == .orderedSame } ?? false)
        }
        return byPack || isRevoked(sha256: sha256, keyId: keyId, list: list)
    }

    /// Plain HTTP is only accepted for loopback development servers.
    static func isAllowedBaseUrl(_ url: URL) -> Bool {
        switch url.scheme?.lowercased() {
        case "https": return !(url.host ?? "").isEmpty
        case "http": return ["localhost", "127.0.0.1", "::1"].contains(url.host ?? "")
        default: return false
        }
    }

    /// Manifest URLs such as `assets/<file>` are relative to the directory that served the manifest.
    /// Resolving against a base without a trailing slash would replace its last segment (the channel).
    static func resolve(_ raw: String, under directory: URL) -> URL? {
        let base = directory.absoluteString.hasSuffix("/") ? directory : URL(string: directory.absoluteString + "/")
        return base.flatMap { URL(string: raw, relativeTo: $0)?.absoluteURL }
    }
}
