import Compression
import CryptoKit
import Foundation

public enum KxedCryptoError: Error, LocalizedError {
    case invalidBase64
    case invalidPublicKey
    case signatureInvalid
    case sha256Mismatch(expected: String, actual: String)
    case unsafeZipPath(String)
    case zipCorrupted(String)

    public var errorDescription: String? {
        switch self {
        case .invalidBase64: return "Invalid base64 key or signature"
        case .invalidPublicKey: return "Invalid Ed25519 public key"
        case .signatureInvalid: return "Ed25519 signature verification failed"
        case .sha256Mismatch(let expected, let actual):
            return "SHA-256 mismatch: expected \(expected), got \(actual)"
        case .unsafeZipPath(let path):
            return "Rejected unsafe archive entry path: \(path)"
        case .zipCorrupted(let detail):
            return "Corrupted ZIP bundle: \(detail)"
        }
    }
}

public enum KxedCryptoVerifier {
    public static func sha256Hex(_ data: Data) -> String {
        let digest = SHA256.hash(data: data)
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func verifySha256(_ data: Data, expectedHex: String) throws {
        let actual = sha256Hex(data)
        let normalized = expectedHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard actual == normalized else {
            throw KxedCryptoError.sha256Mismatch(expected: normalized, actual: actual)
        }
    }

    public static func verifyEd25519(
        publicKeyBase64: String,
        payload: Data,
        signatureBase64: String
    ) throws {
        guard
            let keyData = Data(base64Encoded: publicKeyBase64.trimmingCharacters(in: .whitespacesAndNewlines)),
            let sigData = Data(base64Encoded: signatureBase64.trimmingCharacters(in: .whitespacesAndNewlines))
        else {
            throw KxedCryptoError.invalidBase64
        }
        let publicKey: Curve25519.Signing.PublicKey
        do {
            publicKey = try Curve25519.Signing.PublicKey(rawRepresentation: keyData)
        } catch {
            throw KxedCryptoError.invalidPublicKey
        }
        guard publicKey.isValidSignature(sigData, for: payload) else {
            throw KxedCryptoError.signatureInvalid
        }
    }

    public static func validateSafeRelativePath(_ rawPath: String) throws -> String {
        let trimmed = rawPath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              !trimmed.hasPrefix("/"),
              !trimmed.contains("\\"),
              !trimmed.contains("\0")
        else {
            throw KxedCryptoError.unsafeZipPath(rawPath)
        }
        let components = trimmed.split(separator: "/")
        guard !components.contains(".."), !components.contains(".") else {
            throw KxedCryptoError.unsafeZipPath(rawPath)
        }
        return trimmed
    }

    public static func validateSafeSegment(_ rawSegment: String) throws -> String {
        guard !rawSegment.isEmpty,
              rawSegment.utf8.count <= 128,
              rawSegment != ".",
              rawSegment != "..",
              !rawSegment.contains(where: { $0 == "/" || $0 == "\\" || $0 == ":" || $0 == "\0" || $0.isWhitespace || $0.isNewline || $0.asciiValue.map { $0 < 0x20 } == true })
        else {
            throw KxedCryptoError.unsafeZipPath(rawSegment)
        }
        return rawSegment
    }

    public static func isFileInsideDirectory(_ fileUrl: URL, directoryUrl: URL) -> Bool {
        let resolvedFile = fileUrl.resolvingSymlinksInPath().standardizedFileURL.path
        let resolvedDir = directoryUrl.resolvingSymlinksInPath().standardizedFileURL.path
        let dirPrefix = resolvedDir.hasSuffix("/") ? resolvedDir : resolvedDir + "/"
        return resolvedFile.hasPrefix(dirPrefix)
    }

    /// Minimal pure-Swift ZIP extractor supporting Stored (0) and Deflate (8) via Apple Compression.
    public static func extractZipEntries(from zipData: Data) throws -> [String: Data] {
        var entries: [String: Data] = [:]
        guard zipData.count >= 22 else {
            throw KxedCryptoError.zipCorrupted("archive too small")
        }
        let eocdOffset = findEndOfCentralDirectory(in: zipData)
        guard let eocd = eocdOffset else {
            throw KxedCryptoError.zipCorrupted("missing EOCD")
        }
        let totalEntries = Int(readUInt16LE(zipData, at: eocd + 10))
        var cdOffset = Int(readUInt32LE(zipData, at: eocd + 16))

        for _ in 0..<totalEntries {
            guard cdOffset + 46 <= zipData.count,
                  readUInt32LE(zipData, at: cdOffset) == 0x0201_4B50
            else {
                throw KxedCryptoError.zipCorrupted("invalid central directory header")
            }
            let method = readUInt16LE(zipData, at: cdOffset + 10)
            let compressedSize = Int(readUInt32LE(zipData, at: cdOffset + 20))
            let uncompressedSize = Int(readUInt32LE(zipData, at: cdOffset + 24))
            let nameLen = Int(readUInt16LE(zipData, at: cdOffset + 28))
            let extraLen = Int(readUInt16LE(zipData, at: cdOffset + 30))
            let commentLen = Int(readUInt16LE(zipData, at: cdOffset + 32))
            let localHeaderOffset = Int(readUInt32LE(zipData, at: cdOffset + 42))

            let nameStart = cdOffset + 46
            guard nameStart + nameLen <= zipData.count,
                  let name = String(data: zipData.subdata(in: nameStart..<(nameStart + nameLen)), encoding: .utf8)
            else {
                throw KxedCryptoError.zipCorrupted("invalid entry name")
            }
            cdOffset = nameStart + nameLen + extraLen + commentLen

            if name.hasSuffix("/") { continue }
            let safePath = try validateSafeRelativePath(name)

            guard localHeaderOffset + 30 <= zipData.count,
                  readUInt32LE(zipData, at: localHeaderOffset) == 0x0403_4B50
            else {
                throw KxedCryptoError.zipCorrupted("invalid local file header")
            }
            let localNameLen = Int(readUInt16LE(zipData, at: localHeaderOffset + 26))
            let localExtraLen = Int(readUInt16LE(zipData, at: localHeaderOffset + 28))
            let dataStart = localHeaderOffset + 30 + localNameLen + localExtraLen
            guard dataStart + compressedSize <= zipData.count else {
                throw KxedCryptoError.zipCorrupted("truncated entry payload")
            }
            let payloadSlice = zipData.subdata(in: dataStart..<(dataStart + compressedSize))

            switch method {
            case 0:
                entries[safePath] = payloadSlice
            case 8:
                entries[safePath] = try inflateRawDeflate(payloadSlice, expectedSize: uncompressedSize)
            default:
                throw KxedCryptoError.zipCorrupted("unsupported compression method \(method)")
            }
        }
        return entries
    }

    private static func inflateRawDeflate(_ compressed: Data, expectedSize: Int) throws -> Data {
        let dstCapacity = max(expectedSize, 64)
        var output = Data(count: dstCapacity)
        let decodedCount: Int = compressed.withUnsafeBytes { srcPtr in
            output.withUnsafeMutableBytes { dstPtr in
                guard let srcBase = srcPtr.baseAddress?.assumingMemoryBound(to: UInt8.self),
                      let dstBase = dstPtr.baseAddress?.assumingMemoryBound(to: UInt8.self)
                else { return 0 }
                return compression_decode_buffer(
                    dstBase,
                    dstCapacity,
                    srcBase,
                    compressed.count,
                    nil,
                    COMPRESSION_ZLIB
                )
            }
        }
        guard decodedCount > 0 || expectedSize == 0 else {
            throw KxedCryptoError.zipCorrupted("zlib inflate failed")
        }
        output.count = decodedCount
        return output
    }

    private static func findEndOfCentralDirectory(in data: Data) -> Int? {
        let minOffset = max(0, data.count - 65_557)
        var i = data.count - 22
        while i >= minOffset {
            if readUInt32LE(data, at: i) == 0x0605_4B50 {
                return i
            }
            i -= 1
        }
        return nil
    }

    private static func readUInt16LE(_ data: Data, at offset: Int) -> UInt16 {
        UInt16(data[offset]) | (UInt16(data[offset + 1]) << 8)
    }

    private static func readUInt32LE(_ data: Data, at offset: Int) -> UInt32 {
        UInt32(data[offset])
            | (UInt32(data[offset + 1]) << 8)
            | (UInt32(data[offset + 2]) << 16)
            | (UInt32(data[offset + 3]) << 24)
    }
}
