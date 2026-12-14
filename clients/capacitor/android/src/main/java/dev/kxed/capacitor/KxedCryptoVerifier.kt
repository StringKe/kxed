package dev.kxed.capacitor

import android.util.Base64
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import org.bouncycastle.crypto.signers.Ed25519Signer
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.security.MessageDigest
import java.util.zip.ZipInputStream

object KxedCryptoVerifier {
    fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        val sb = StringBuilder(digest.size * 2)
        for (b in digest) {
            sb.append(String.format("%02x", b))
        }
        return sb.toString()
    }

    fun verifySha256(bytes: ByteArray, expectedHex: String) {
        val actual = sha256Hex(bytes)
        val expected = expectedHex.trim().lowercase()
        if (actual != expected) {
            throw SecurityException("SHA-256 mismatch: expected $expected, got $actual")
        }
    }

    fun verifyEd25519(publicKeyBase64: String, payload: ByteArray, signatureBase64: String) {
        val pubBytes = Base64.decode(publicKeyBase64.trim(), Base64.DEFAULT)
        val sigBytes = Base64.decode(signatureBase64.trim(), Base64.DEFAULT)
        if (pubBytes.size != 32) {
            throw SecurityException("Invalid Ed25519 public key length: ${pubBytes.size}")
        }
        if (sigBytes.size != 64) {
            throw SecurityException("Invalid Ed25519 signature length: ${sigBytes.size}")
        }
        val verifier = Ed25519Signer()
        verifier.init(false, Ed25519PublicKeyParameters(pubBytes, 0))
        verifier.update(payload, 0, payload.size)
        if (!verifier.verifySignature(sigBytes)) {
            throw SecurityException("Ed25519 signature verification failed")
        }
    }

    fun validateSafeRelativePath(rawPath: String): String {
        val trimmed = rawPath.trim()
        if (trimmed.isEmpty() || trimmed.startsWith("/") || trimmed.contains("\\") || trimmed.contains("\u0000")) {
            throw SecurityException("Rejected unsafe relative path: $rawPath")
        }
        val segments = trimmed.split("/")
        if (segments.any { it == ".." || it == "." }) {
            throw SecurityException("Rejected traversal path: $rawPath")
        }
        return trimmed
    }

    fun validateSafeSegment(rawSegment: String): String {
        if (rawSegment.isEmpty() ||
            rawSegment.toByteArray(Charsets.UTF_8).size > 128 ||
            rawSegment == "." ||
            rawSegment == ".." ||
            rawSegment.any { it == '/' || it == '\\' || it == ':' || it == '\u0000' || it.isWhitespace() || it.code < 0x20 }
        ) {
            throw SecurityException("Rejected unsafe segment: $rawSegment")
        }
        return rawSegment
    }

    fun extractZipEntries(zipBytes: ByteArray): Map<String, ByteArray> {
        val result = linkedMapOf<String, ByteArray>()
        ZipInputStream(ByteArrayInputStream(zipBytes)).use { zis ->
            var entry = zis.nextEntry
            val buffer = ByteArray(8192)
            while (entry != null) {
                if (!entry.isDirectory) {
                    val safePath = validateSafeRelativePath(entry.name)
                    val out = ByteArrayOutputStream()
                    while (true) {
                        val read = zis.read(buffer)
                        if (read <= 0) break
                        out.write(buffer, 0, read)
                    }
                    result[safePath] = out.toByteArray()
                }
                zis.closeEntry()
                entry = zis.nextEntry
            }
        }
        return result
    }
}
