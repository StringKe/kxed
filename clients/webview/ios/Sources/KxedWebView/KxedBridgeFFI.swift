import Foundation

public struct KxedResolvedAsset {
    public let status: UInt16
    public let contentType: String
    public let csp: String
    public let data: Data
}

/// 绑定 `kxed-webview` Rust staticlib C-ABI（零本地 HTTP 端口，进程内直调）。
public protocol KxedRustCoreBinding: AnyObject {
    func resolveAsset(uri: String) -> KxedResolvedAsset
    func dispatchIpc(label: String, origin: String, payloadJson: String, reply: @escaping (String) -> Void)
    func dispatchSubAppIpc(appId: String, payloadJson: String, reply: @escaping (String) -> Void)
    func notifyReady() -> Bool
}

@_silgen_name("kxed_webview_ota_create")
private func c_ota_create(
    _ dataDir: UnsafePointer<CChar>,
    _ appId: UnsafePointer<CChar>,
    _ runtimeVersion: UnsafePointer<CChar>,
    _ publicKeyB64: UnsafePointer<CChar>
) -> UnsafeMutableRawPointer?

@_silgen_name("kxed_webview_ota_free")
private func c_ota_free(_ ptr: UnsafeMutableRawPointer?)

@_silgen_name("kxed_webview_ota_notify_ready")
private func c_ota_notify_ready(_ ptr: UnsafeMutableRawPointer?) -> Bool

public final class KxedOtaHandle {
    private var ptr: UnsafeMutableRawPointer?

    public init?(dataDir: URL, appId: String, runtimeVersion: String, publicKeyBase64: String) {
        self.ptr = dataDir.path.withCString { dirPtr in
            appId.withCString { idPtr in
                runtimeVersion.withCString { verPtr in
                    publicKeyBase64.withCString { pkPtr in
                        c_ota_create(dirPtr, idPtr, verPtr, pkPtr)
                    }
                }
            }
        }
        if self.ptr == nil { return nil }
    }

    deinit {
        c_ota_free(ptr)
    }

    public func notifyReady() -> Bool {
        guard let ptr else { return false }
        return c_ota_notify_ready(ptr)
    }
}
