package dev.kxed.capacitor

import org.json.JSONArray
import org.json.JSONObject
import java.net.URI

/** Trust decisions for delivery documents; mirrors `updater-verify.ts` and `clients/core/src/ota`. */
internal object KxedUpdaterTrust {
    /** Upper bound for JSON documents and detached signatures, which are small and unsigned in size. */
    const val MAX_DOCUMENT_BYTES = 4L * 1024 * 1024
    const val MAX_SIGNATURE_BYTES = 4L * 1024
    /** APK assets without a published `size_bytes` still get a ceiling so a hostile CDN cannot exhaust memory. */
    const val MAX_APK_BYTES = 512L * 1024 * 1024

    sealed class RevocationCheck {
        /** `list` is null while the server has never published one (HTTP 404). */
        data class Accepted(val list: JSONObject?) : RevocationCheck()
        data class Rejected(val reason: String) : RevocationCheck()
    }

    // Verifies `revocations.json` bytes against `revocations.json.sig` before anything in them is trusted.
    // `bytes == null` means the server answered 404; once a list was recorded, losing it would un-revoke packages.
    fun verifyRevocations(
        publicKeyBase64: String,
        appId: String,
        bytes: ByteArray?,
        signatureBase64: String?,
        lastSequence: Long?
    ): RevocationCheck {
        if (bytes == null) {
            return if (lastSequence == null) RevocationCheck.Accepted(null) else RevocationCheck.Rejected("revocation_list_missing")
        }
        val signed = runCatching { KxedCryptoVerifier.verifyEd25519(publicKeyBase64, bytes, signatureBase64 ?: "") }
        if (signed.isFailure) return RevocationCheck.Rejected("invalid_revocation_signature")
        val list = runCatching { JSONObject(bytes.toString(Charsets.UTF_8)) }.getOrNull()
            ?: return RevocationCheck.Rejected("invalid_revocation_list")
        // One release key may sign lists for several apps; another app's higher sequence must not lock this one out.
        if (list.optString("app_id") != appId) return RevocationCheck.Rejected("revocation_app_mismatch")
        val sequence = list.optLong("sequence", -1)
        if (sequence < 0) return RevocationCheck.Rejected("invalid_revocation_list")
        if (lastSequence != null && sequence < lastSequence) return RevocationCheck.Rejected("revocation_sequence_rollback")
        return RevocationCheck.Accepted(list)
    }

    // Persisted sequence of the last list whose signature verified; absent means no list was ever seen.
    // Older builds wrote an unverified `revocationSequence` (default 0); a new key keeps that from blocking
    // every update while the server publishes no list.
    private const val VERIFIED_REVOCATION_SEQUENCE = "verifiedRevocationSequence"

    fun verifiedRevocationSequence(state: JSONObject): Long? =
        if (state.has(VERIFIED_REVOCATION_SEQUENCE)) state.getLong(VERIFIED_REVOCATION_SEQUENCE) else null

    /** Only an accepted (verified) list moves the marker; a 404 before any list leaves the state untouched. */
    fun recordVerifiedRevocations(state: JSONObject, list: JSONObject?) {
        if (list != null) state.put(VERIFIED_REVOCATION_SEQUENCE, list.getLong("sequence"))
    }

    /** Field names follow the server's snake_case `RevocationList`. */
    fun isRevoked(sha256: String, keyId: String, list: JSONObject?): Boolean {
        if (list == null) return false
        return (sha256.isNotEmpty() && containsIgnoreCase(list.optJSONArray("revoked_packages"), sha256)) ||
            (keyId.isNotEmpty() && containsIgnoreCase(list.optJSONArray("revoked_keys"), keyId))
    }

    /** Same rule as the server's `is_pack_revoked`: `revoked_packs` matches a pack id or digest. */
    fun isPackRevoked(packId: String, sha256: String, keyId: String, list: JSONObject?): Boolean {
        if (list == null) return false
        val packs = list.optJSONArray("revoked_packs") ?: JSONArray()
        for (i in 0 until packs.length()) {
            val item = packs.optString(i)
            if (item == packId || (sha256.isNotEmpty() && item.equals(sha256, ignoreCase = true))) return true
        }
        return isRevoked(sha256, keyId, list)
    }

    /** Plain HTTP is only accepted for loopback development servers (including the emulator's host alias). */
    fun isAllowedBaseUrl(raw: String): Boolean {
        val uri = runCatching { URI(raw) }.getOrNull() ?: return false
        return when (uri.scheme?.lowercase()) {
            "https" -> !uri.host.isNullOrEmpty()
            "http" -> uri.host in setOf("localhost", "127.0.0.1", "[::1]", "::1", "10.0.2.2")
            else -> false
        }
    }

    private fun containsIgnoreCase(arr: JSONArray?, value: String): Boolean {
        if (arr == null) return false
        for (i in 0 until arr.length()) {
            if (arr.optString(i).equals(value, ignoreCase = true)) return true
        }
        return false
    }
}
