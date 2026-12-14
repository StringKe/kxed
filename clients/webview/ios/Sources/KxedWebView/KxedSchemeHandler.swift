#if canImport(WebKit)
import Foundation
import WebKit

/// `WKURLSchemeHandler` 拦截 `kxed-app://` 直接从 Rust CAS 共享池与 A/B 槽返回资产，零本地端口。
public final class KxedSchemeHandler: NSObject, WKURLSchemeHandler {
    private let core: KxedRustCoreBinding
    private let allowedHost: String?

    public init(core: KxedRustCoreBinding, allowedHost: String? = nil) {
        self.core = core
        self.allowedHost = allowedHost
    }

    public func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        guard let url = urlSchemeTask.request.url else {
            urlSchemeTask.didFailWithError(NSError(domain: "KxedScheme", code: 400))
            return
        }
        if let allowedHost, url.host != allowedHost {
            urlSchemeTask.didFailWithError(NSError(domain: "KxedScheme", code: 403))
            return
        }
        let asset = core.resolveAsset(uri: url.absoluteString)
        let cacheControl = url.path == "/" || url.path.hasSuffix(".html")
            ? "no-store"
            : "public, max-age=31536000, immutable"
        var headers: [String: String] = [
            "Content-Type": asset.contentType,
            "Cache-Control": cacheControl,
        ]
        if !asset.csp.isEmpty {
            headers["Content-Security-Policy"] = asset.csp
        }
        if let response = HTTPURLResponse(
            url: url,
            statusCode: Int(asset.status),
            httpVersion: "HTTP/1.1",
            headerFields: headers
        ) {
            urlSchemeTask.didReceive(response)
            urlSchemeTask.didReceive(asset.data)
            urlSchemeTask.didFinish()
        } else {
            urlSchemeTask.didFailWithError(NSError(domain: "KxedScheme", code: 500))
        }
    }

    public func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {}
}

/// 切槽时仅清理当前 Origin 的磁盘/内存缓存，绝不触碰 Cookie、LocalStorage 与 Keychain。
public func clearOriginHttpCacheOnly(dataStore: WKWebsiteDataStore, host: String, completion: @escaping () -> Void) {
    let cacheTypes: Set<String> = [WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache]
    dataStore.fetchDataRecords(ofTypes: cacheTypes) { records in
        let matched = records.filter { $0.displayName == host }
        if matched.isEmpty {
            completion()
            return
        }
        dataStore.removeData(ofTypes: cacheTypes, for: matched, completionHandler: completion)
    }
}
#endif
