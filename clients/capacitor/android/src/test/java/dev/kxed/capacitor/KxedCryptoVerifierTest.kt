package dev.kxed.capacitor

import org.bouncycastle.crypto.generators.Ed25519KeyPairGenerator
import org.bouncycastle.crypto.params.Ed25519KeyGenerationParameters
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import org.bouncycastle.util.encoders.Base64
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.security.SecureRandom
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

class KxedCryptoVerifierTest {
    private fun generateEd25519Pair(): Pair<String, Ed25519PrivateKeyParameters> {
        val gen = Ed25519KeyPairGenerator()
        gen.init(Ed25519KeyGenerationParameters(SecureRandom()))
        val pair = gen.generateKeyPair()
        val pub = (pair.public as Ed25519PublicKeyParameters).encoded
        val priv = pair.private as Ed25519PrivateKeyParameters
        return Base64.toBase64String(pub) to priv
    }

    private fun signEd25519(priv: Ed25519PrivateKeyParameters, payload: ByteArray): String {
        val signer = Ed25519Signer()
        signer.init(true, priv)
        signer.update(payload, 0, payload.size)
        return Base64.toBase64String(signer.generateSignature())
    }

    @Test
    fun verifiesEd25519AndSha256AndRejectsTampering() {
        val (pubBase64, priv) = generateEd25519Pair()
        val payload = """{"version":"1.2.3","build":42}""".toByteArray(Charsets.UTF_8)
        val sig = signEd25519(priv, payload)

        KxedCryptoVerifier.verifyEd25519(pubBase64, payload, sig)

        val tampered = """{"version":"1.2.3","build":43}""".toByteArray(Charsets.UTF_8)
        assertThrows(SecurityException::class.java) {
            KxedCryptoVerifier.verifyEd25519(pubBase64, tampered, sig)
        }
        assertThrows(SecurityException::class.java) {
            KxedCryptoVerifier.verifyEd25519("AAAA", payload, sig)
        }

        val hex = KxedCryptoVerifier.sha256Hex(payload)
        assertEquals(64, hex.length)
        KxedCryptoVerifier.verifySha256(payload, hex.uppercase())
        assertThrows(SecurityException::class.java) {
            KxedCryptoVerifier.verifySha256(payload, "0000")
        }
    }

    @Test
    fun rejectsTraversalSegmentsAndZipSlip() {
        for (badPath in listOf("../evil.js", "a/../b.js", "/etc/passwd", "a\\b.js", "", "a\u0000b.js")) {
            assertThrows(SecurityException::class.java) {
                KxedCryptoVerifier.validateSafeRelativePath(badPath)
            }
        }
        assertEquals("assets/app.js", KxedCryptoVerifier.validateSafeRelativePath("assets/app.js"))

        for (badSeg in listOf("", ".", "..", "app/1", "app\\1", "app:1", "app 1", "a".repeat(129))) {
            assertThrows(SecurityException::class.java) {
                KxedCryptoVerifier.validateSafeSegment(badSeg)
            }
        }
        assertEquals("mini-app_1", KxedCryptoVerifier.validateSafeSegment("mini-app_1"))

        val zipSlipBytes = ByteArrayOutputStream().apply {
            ZipOutputStream(this).use { zos ->
                zos.putNextEntry(ZipEntry("../../escape.txt"))
                zos.write("pwn".toByteArray())
                zos.closeEntry()
            }
        }.toByteArray()
        assertThrows(SecurityException::class.java) {
            KxedCryptoVerifier.extractZipEntries(zipSlipBytes)
        }

        val validZip = ByteArrayOutputStream().apply {
            ZipOutputStream(this).use { zos ->
                zos.putNextEntry(ZipEntry("index.html"))
                zos.write("<h1>ok</h1>".toByteArray())
                zos.closeEntry()
                zos.putNextEntry(ZipEntry("assets/app.js"))
                zos.write("console.log(1)".toByteArray())
                zos.closeEntry()
            }
        }.toByteArray()
        val extracted = KxedCryptoVerifier.extractZipEntries(validZip)
        assertArrayEquals("<h1>ok</h1>".toByteArray(), extracted["index.html"])
        assertArrayEquals("console.log(1)".toByteArray(), extracted["assets/app.js"])
    }

    @Test
    fun enforcesDirectoryPrefixBoundaryAndSubAppAcl() {
        val tempDir = Files.createTempDirectory("kxed-prefix-test").toFile()
        try {
            val pack1 = File(tempDir, "app1").apply { mkdirs() }
            val pack12 = File(tempDir, "app12").apply { mkdirs() }
            val validFile = File(pack1, "index.html").apply { writeText("ok") }
            val siblingFile = File(pack12, "index.html").apply { writeText("sibling") }

            assertTrue(KxedCryptoVerifier.isFileInsideDirectory(validFile, pack1))
            assertFalse(KxedCryptoVerifier.isFileInsideDirectory(siblingFile, pack1))
        } finally {
            tempDir.deleteRecursively()
        }

        val perms = setOf("auth.profile_readonly", "storage.scoped")
        assertTrue(KxedSubWebViewPlugin.validateCapability("auth.profile_readonly", perms).first)
        assertEquals("sub_capability_denied", KxedSubWebViewPlugin.validateCapability("orders.delete", perms).second)

        val escalated = setOf("kxed_rpc", "auth.token", "keychain.read", "keystore.get")
        for (forbidden in escalated) {
            val (allowed, code) = KxedSubWebViewPlugin.validateCapability(forbidden, escalated)
            assertFalse(allowed)
            assertEquals("sub_host_channel_forbidden", code)
        }
    }
}
