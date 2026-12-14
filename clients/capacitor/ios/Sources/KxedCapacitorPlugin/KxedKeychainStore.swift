import Foundation
import Security

public enum KxedKeychainError: Error, LocalizedError {
    case unavailable(OSStatus)
    case encodingFailed
    case decodingFailed

    public var errorDescription: String? {
        switch self {
        case .unavailable(let status):
            return "iOS Keychain unavailable (OSStatus \(status)); refusing plaintext fallback"
        case .encodingFailed:
            return "Failed to encode credential for iOS Keychain"
        case .decodingFailed:
            return "Failed to decode credential from iOS Keychain"
        }
    }
}

/// Manages bearer tokens exclusively in iOS Keychain.
/// Never falls back to UserDefaults or plaintext disk files when Keychain is unavailable.
public final class KxedKeychainStore {
    private let service: String
    private let account: String

    public init(service: String = "dev.kxed.capacitor.auth", account: String = "bearer_token") {
        self.service = service
        self.account = account
    }

    public func isAvailable() -> Bool {
        let probeAccount = "\(account).availability_probe"
        guard let probeData = "1".data(using: .utf8) else { return false }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: probeAccount,
        ]
        SecItemDelete(query as CFDictionary)
        var addQuery = query
        addQuery[kSecValueData as String] = probeData
        addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(addQuery as CFDictionary, nil)
        if status == errSecSuccess {
            SecItemDelete(query as CFDictionary)
            return true
        }
        return false
    }

    public func saveToken(_ token: String) throws {
        guard let data = token.data(using: .utf8) else {
            throw KxedKeychainError.encodingFailed
        }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let attributes: [String: Any] = [
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]

        let updateStatus = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if updateStatus == errSecSuccess {
            return
        }
        if updateStatus != errSecItemNotFound {
            throw KxedKeychainError.unavailable(updateStatus)
        }

        var addQuery = query
        addQuery[kSecValueData as String] = data
        addQuery[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        guard addStatus == errSecSuccess else {
            throw KxedKeychainError.unavailable(addStatus)
        }
    }

    public func loadToken() throws -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: AnyObject?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound {
            return nil
        }
        guard status == errSecSuccess else {
            throw KxedKeychainError.unavailable(status)
        }
        guard let data = result as? Data, let token = String(data: data, encoding: .utf8) else {
            throw KxedKeychainError.decodingFailed
        }
        return token
    }

    public func clearToken() throws {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw KxedKeychainError.unavailable(status)
        }
    }
}
