import Foundation
#if canImport(UIKit)
import UIKit
#endif
#if canImport(WebKit)
import WebKit
#endif
#if canImport(Capacitor)
import Capacitor
#else
@objc open class CAPPlugin: NSObject {
    public weak var bridge: CAPBridgeProtocol?
    @objc open func load() {}
    @objc open func notifyListeners(_ eventName: String, data: [String: Any]?) {}
}

public protocol CAPBridgedPlugin {
    var identifier: String { get }
    var jsName: String { get }
    var pluginMethods: [CAPPluginMethod] { get }
}

public let CAPPluginReturnPromise = "promise"
public let CAPPluginReturnNone = "none"

public final class CAPPluginMethod: NSObject {
    public let name: String
    public let returnType: String
    public init(name: String, returnType: String) {
        self.name = name
        self.returnType = returnType
    }
}

public protocol CAPBridgeProtocol: AnyObject {
    #if canImport(UIKit)
    var viewController: UIViewController? { get }
    #endif
    #if canImport(WebKit)
    var webView: WKWebView? { get }
    #endif
}

#if canImport(UIKit)
open class CAPBridgeViewController: UIViewController {
    @objc open func setServerBasePath(path: String) {}
}
#endif

@objc public final class CAPPluginCall: NSObject {
    private let options: [String: Any]
    private let onResolve: ([String: Any]?) -> Void
    private let onReject: (String, String?, Error?, [String: Any]?) -> Void

    public init(
        options: [String: Any] = [:],
        onResolve: @escaping ([String: Any]?) -> Void = { _ in },
        onReject: @escaping (String, String?, Error?, [String: Any]?) -> Void = { _, _, _, _ in }
    ) {
        self.options = options
        self.onResolve = onResolve
        self.onReject = onReject
    }

    public func getString(_ key: String) -> String? { options[key] as? String }
    public func getInt(_ key: String) -> Int? { options[key] as? Int }
    public func getBool(_ key: String) -> Bool? { options[key] as? Bool }
    public func getDouble(_ key: String) -> Double? { options[key] as? Double }
    public func getObject(_ key: String) -> [String: Any]? { options[key] as? [String: Any] }
    public func getAny(_ key: String) -> Any? { options[key] }
    public func getArray<T>(_ key: String, _ type: T.Type) -> [T]? { options[key] as? [T] }
    public func resolve() { onResolve(nil) }
    public func resolve(_ data: [String: Any]) { onResolve(data) }
    public func reject(_ message: String, _ code: String? = nil, _ error: Error? = nil, _ data: [String: Any]? = nil) {
        onReject(message, code, error, data)
    }
}
#endif

public struct KxedManifestPackage: Codable {
    public let url: String
    public let sha256: String
    public let size: UInt64
    public let build: UInt64
    public let minRuntime: String
    public let releaseKeyId: String?
}

/// The delivery server serializes runtime platform assets and patches with snake_case fields.
public struct KxedPatchAsset: Codable {
    public let url: String
    public let sha256: String
    public let sizeBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case url, sha256
        case sizeBytes = "size_bytes"
    }
}

public struct KxedPlatformAsset: Codable {
    public let url: String
    public let sha256: String?
    public let sizeBytes: UInt64?
    public let patches: [String: KxedPatchAsset]?

    enum CodingKeys: String, CodingKey {
        case url, sha256, patches
        case sizeBytes = "size_bytes"
    }
}

public struct KxedDeliveryManifest: Codable {
    public let version: String
    public let build: UInt64
    public let notes: String?
    public let package: KxedManifestPackage?
    public let platforms: [String: KxedPlatformAsset]?
    public let publishedAt: Int64
}

/// Wire shape of the server's `revocations.json` (snake_case); decoded only from bytes whose signature verified.
public struct KxedRevocationList: Codable, Equatable {
    public let appId: String
    public let sequence: UInt64
    public let revokedKeys: [String]
    public let revokedPackages: [String]
    public let revokedPacks: [String]?
    public let updatedAtMs: Int64

    enum CodingKeys: String, CodingKey {
        case sequence
        case appId = "app_id"
        case revokedKeys = "revoked_keys"
        case revokedPackages = "revoked_packages"
        case revokedPacks = "revoked_packs"
        case updatedAtMs = "updated_at_ms"
    }
}

public struct KxedAssetManifestEntry: Codable {
    public let path: String
    public let sha256: String
    public let size: UInt64
}

public struct KxedAssetManifest: Codable {
    public let build: UInt64
    public let version: String?
    public let minRuntime: String?
    public let files: [KxedAssetManifestEntry]
}

/// The server's `pack.json`; `permissions` is omitted when empty. `files` is recorded locally after install.
public struct KxedPackManifest: Codable {
    public let id: String
    public let version: String
    public let minShellBuild: UInt64
    public let sha256: String
    public let url: String?
    public let size: UInt64?
    public let releaseKeyId: String?
    public let entry: String?
    public let permissions: [String]?
    public let connectSrc: [String]?
    public var files: [KxedAssetManifestEntry]?
}

public func kxedRejectError(
    _ call: CAPPluginCall,
    status: Int,
    code: String,
    message: String,
    details: [String: String]? = nil
) {
    var payload: [String: Any] = [
        "status": status,
        "error": code,
        "code": code,
        "message": message,
    ]
    if let details {
        payload["details"] = details
    }
    call.reject(message, code, nil, payload)
}
