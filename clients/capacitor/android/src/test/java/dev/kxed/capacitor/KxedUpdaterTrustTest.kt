package dev.kxed.capacitor

import org.bouncycastle.crypto.generators.Ed25519KeyPairGenerator
import org.bouncycastle.crypto.params.Ed25519KeyGenerationParameters
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import org.bouncycastle.util.encoders.Base64
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.security.SecureRandom

class KxedUpdaterTrustTest {
    private class Keypair {
        private val priv: Ed25519PrivateKeyParameters
        val publicKeyBase64: String

        init {
            val gen = Ed25519KeyPairGenerator().apply { init(Ed25519KeyGenerationParameters(SecureRandom())) }
            val pair = gen.generateKeyPair()
            priv = pair.private as Ed25519PrivateKeyParameters
            publicKeyBase64 = Base64.toBase64String((pair.public as Ed25519PublicKeyParameters).encoded)
        }

        fun sign(payload: ByteArray): String {
            val signer = Ed25519Signer().apply { init(true, priv) }
            signer.update(payload, 0, payload.size)
            return Base64.toBase64String(signer.generateSignature())
        }
    }

    /** Exactly what the delivery server serializes for `revocations.json`: snake_case, empty `revoked_packs` omitted. */
    private fun body(appId: String = APP_ID, sequence: Long, packages: List<String> = emptyList(), keys: List<String> = emptyList()): ByteArray =
        JSONObject()
            .put("app_id", appId)
            .put("sequence", sequence)
            .put("revoked_keys", JSONArray(keys))
            .put("revoked_packages", JSONArray(packages))
            .put("updated_at_ms", 1000)
            .toString().toByteArray(Charsets.UTF_8)

    private fun verify(kp: Keypair, bytes: ByteArray?, sig: String?, last: Long?) =
        KxedUpdaterTrust.verifyRevocations(kp.publicKeyBase64, APP_ID, bytes, sig, last)

    @Test
    fun rejectsForgedForeignAndRolledBackListsBeforeTrustingTheirSequence() {
        val kp = Keypair()
        val attacker = Keypair()

        val huge = body(sequence = Long.MAX_VALUE)
        assertEquals(KxedUpdaterTrust.RevocationCheck.Rejected("invalid_revocation_signature"), verify(kp, huge, attacker.sign(huge), null))
        assertEquals(KxedUpdaterTrust.RevocationCheck.Rejected("invalid_revocation_signature"), verify(kp, huge, null, null))

        val genuine = body(sequence = 3)
        val tampered = body(sequence = 3, packages = emptyList(), keys = listOf("unrelated"))
        assertEquals(KxedUpdaterTrust.RevocationCheck.Rejected("invalid_revocation_signature"), verify(kp, tampered, kp.sign(genuine), null))

        val foreign = body(appId = "other.app", sequence = Long.MAX_VALUE)
        assertEquals(KxedUpdaterTrust.RevocationCheck.Rejected("revocation_app_mismatch"), verify(kp, foreign, kp.sign(foreign), null))

        assertEquals(KxedUpdaterTrust.RevocationCheck.Rejected("revocation_sequence_rollback"), verify(kp, genuine, kp.sign(genuine), 4))
        val accepted = verify(kp, genuine, kp.sign(genuine), 3) as KxedUpdaterTrust.RevocationCheck.Accepted
        assertEquals(3L, accepted.list?.getLong("sequence"))
    }

    @Test
    fun missingListIsAcceptedOnlyBeforeOneWasRecorded() {
        val kp = Keypair()
        val first = verify(kp, null, null, null) as KxedUpdaterTrust.RevocationCheck.Accepted
        assertNull(first.list)
        assertEquals(KxedUpdaterTrust.RevocationCheck.Rejected("revocation_list_missing"), verify(kp, null, null, 0))
    }

    @Test
    fun freshOrLegacyStateKeepsUpdatingWhileNoListIsPublished() {
        val kp = Keypair()
        // Older builds persisted an unverified `revocationSequence: 0`; it must not count as a seen list.
        for (state in listOf(JSONObject(), JSONObject().put("revocationSequence", 0))) {
            val last = KxedUpdaterTrust.verifiedRevocationSequence(state)
            assertNull(last)
            val check = verify(kp, null, null, last) as KxedUpdaterTrust.RevocationCheck.Accepted
            KxedUpdaterTrust.recordVerifiedRevocations(state, check.list)
            assertNull(KxedUpdaterTrust.verifiedRevocationSequence(state))
        }

        val state = JSONObject()
        val genuine = body(sequence = 2)
        val accepted = verify(kp, genuine, kp.sign(genuine), null) as KxedUpdaterTrust.RevocationCheck.Accepted
        KxedUpdaterTrust.recordVerifiedRevocations(state, accepted.list)
        assertEquals(2L, KxedUpdaterTrust.verifiedRevocationSequence(state))
        assertEquals(
            KxedUpdaterTrust.RevocationCheck.Rejected("revocation_list_missing"),
            verify(kp, null, null, KxedUpdaterTrust.verifiedRevocationSequence(state))
        )
    }

    @Test
    fun readsTheServersSnakeCaseFieldsForBundlesAndPacks() {
        val sha = "ab".repeat(32)
        val list = JSONObject(
            body(sequence = 1, packages = listOf(sha.uppercase()), keys = listOf("K-2025")).toString(Charsets.UTF_8)
        ).put("revoked_packs", JSONArray(listOf("mini-game")))

        assertTrue(KxedUpdaterTrust.isRevoked(sha, "", list))
        assertTrue(KxedUpdaterTrust.isRevoked("", "k-2025", list))
        assertFalse(KxedUpdaterTrust.isRevoked("cd".repeat(32), "other", list))
        assertFalse(KxedUpdaterTrust.isRevoked(sha, "k-2025", null))

        assertTrue(KxedUpdaterTrust.isPackRevoked("mini-game", "", "", list))
        assertTrue(KxedUpdaterTrust.isPackRevoked("other-pack", sha, "", list))
        assertTrue(KxedUpdaterTrust.isPackRevoked("other-pack", "", "K-2025", list))
        assertFalse(KxedUpdaterTrust.isPackRevoked("other-pack", "cd".repeat(32), "", list))
    }

    @Test
    fun configureAcceptsHttpsAndLoopbackHttpOnly() {
        assertTrue(KxedUpdaterTrust.isAllowedBaseUrl("https://api.example.com"))
        assertTrue(KxedUpdaterTrust.isAllowedBaseUrl("http://10.0.2.2:8080"))
        assertTrue(KxedUpdaterTrust.isAllowedBaseUrl("http://localhost:3000"))
        assertFalse(KxedUpdaterTrust.isAllowedBaseUrl("http://api.example.com"))
        assertFalse(KxedUpdaterTrust.isAllowedBaseUrl("file:///sdcard/updates"))
        assertFalse(KxedUpdaterTrust.isAllowedBaseUrl("not a url"))
    }

    @Test
    fun manifestUrlsResolveUnderTheChannelDirectory() {
        val base = "https://api.example.com/_delivery/updates/dev.kxed.app/stable"
        assertEquals("$base/assets/bundle.zip", KxedUpdaterStorage.resolveUrl(base, "assets/bundle.zip"))
        assertEquals("https://cdn.example.com/b.zip", KxedUpdaterStorage.resolveUrl(base, "https://cdn.example.com/b.zip"))
    }

    private companion object {
        const val APP_ID = "dev.kxed.app"
    }
}
