import CryptoKit
import Foundation
#if canImport(UIKit)
import UIKit
#endif
#if canImport(WebKit)
import WebKit
#endif

enum KxedSubWebViewHelpers {
    #if canImport(WebKit)
    static func isolatedDataStore(for appId: String) -> WKWebsiteDataStore {
        if #available(iOS 17.0, macOS 14.0, *) {
            let digest = SHA256.hash(data: Data("kxed.subapp.\(appId)".utf8))
            let bytes = Array(digest.prefix(16))
            let uuid = uuid_t(
                bytes[0], bytes[1], bytes[2], bytes[3],
                bytes[4], bytes[5], (bytes[6] & 0x0F) | 0x40, bytes[7],
                (bytes[8] & 0x3F) | 0x80, bytes[9], bytes[10], bytes[11],
                bytes[12], bytes[13], bytes[14], bytes[15]
            )
            return WKWebsiteDataStore(forIdentifier: UUID(uuid: uuid))
        }
        return WKWebsiteDataStore.nonPersistent()
    }
    #endif

    static let defaultCallTimeoutMs = 30_000.0

    /// Same script as `buildSubAppBootstrapScript` in `@kxed/capacitor`; keep the three copies in step.
    static func buildBootstrapScript(
        appId: String,
        permissions: [String],
        safeArea: [String: Any]?,
        volume: Double,
        callTimeoutMs: Double? = nil
    ) -> String {
        let top = (safeArea?["top"] as? NSNumber)?.doubleValue ?? 0
        let right = (safeArea?["right"] as? NSNumber)?.doubleValue ?? 0
        let bottom = (safeArea?["bottom"] as? NSNumber)?.doubleValue ?? 0
        let left = (safeArea?["left"] as? NSNumber)?.doubleValue ?? 0
        let clampedVol = min(1.0, max(0.0, volume))
        let timeoutMs = callTimeoutMs.flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? defaultCallTimeoutMs
        let configObj: [String: Any] = [
            "appId": appId,
            "version": "1.0.0",
            "permissions": permissions,
            "safeArea": ["top": top, "right": right, "bottom": bottom, "left": left],
            "volume": clampedVol,
            "callTimeoutMs": timeoutMs,
        ]
        let cfgJson = (try? JSONSerialization.data(withJSONObject: configObj))
            .flatMap { String(data: $0, encoding: .utf8) } ?? "{}"

        return """
        (() => {
          'use strict';
          const cfg = \(cfgJson);
          if (Object.prototype.hasOwnProperty.call(window, '$kxedSubApp')) return;
          let seq = 0;
          const pending = new Map();
          const lifecycleListeners = new Set();
          const resolveFromHost = (msg) => {
            if (!msg || typeof msg.requestId !== 'string') return;
            const entry = pending.get(msg.requestId);
            if (!entry) return;
            pending.delete(msg.requestId);
            if (msg.ok) entry.resolve(msg.result);
            else entry.reject(Object.assign(new Error(msg.error?.message || 'sub_rpc_failed'), msg.error || {}));
          };
          const dispatchNative = (req) => {
            if (window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.kxed_sub_rpc) {
              return window.webkit.messageHandlers.kxed_sub_rpc.postMessage(req);
            }
            if (window.kxedSubBridge && typeof window.kxedSubBridge.postMessage === 'function') {
              window.kxedSubBridge.postMessage(JSON.stringify(req));
              return undefined;
            }
            return Promise.reject(new Error('kxed_sub_rpc native bridge unavailable'));
          };
          const applyViewportVars = () => {
            const root = document.documentElement;
            if (!root) return;
            root.style.setProperty('--kxed-safe-area-top', cfg.safeArea.top + 'px');
            root.style.setProperty('--kxed-safe-area-right', cfg.safeArea.right + 'px');
            root.style.setProperty('--kxed-safe-area-bottom', cfg.safeArea.bottom + 'px');
            root.style.setProperty('--kxed-safe-area-left', cfg.safeArea.left + 'px');
          };
          if (document.readyState === 'loading') {
            document.addEventListener('DOMContentLoaded', applyViewportVars, { once: true });
          } else {
            applyViewportVars();
          }
          const caps = Object.freeze([...cfg.permissions]);
          const callSub = (method, params, options) => {
            if (typeof method !== 'string' || !method) {
              return Promise.reject(new Error('kxed_sub_rpc: method must be a non-empty string'));
            }
            if (!cfg.permissions.includes(method)) {
              return Promise.reject(Object.assign(new Error('capability denied: ' + method), { status: 403, code: 'sub_capability_denied' }));
            }
            const signal = options && options.signal;
            const cancelled = () => Object.assign(new Error('rpc call cancelled'), { status: 499, code: 'rpc_cancelled' });
            if (signal && signal.aborted) return Promise.reject(cancelled());
            const requestId = cfg.appId + '-' + (++seq);
            return new Promise((resolve, reject) => {
              let done = false;
              let timer;
              const onAbort = () => settle(reject, cancelled());
              // A lost host reply (e.g. the WebView was reclaimed) must not leave the caller or the pending entry forever.
              const settle = (fn, value) => {
                if (done) return;
                done = true;
                pending.delete(requestId);
                clearTimeout(timer);
                if (signal) signal.removeEventListener('abort', onAbort);
                fn(value);
              };
              timer = setTimeout(() => settle(reject, Object.assign(
                new Error('kxed_sub_rpc timed out after ' + cfg.callTimeoutMs + 'ms: ' + method),
                { status: 504, code: 'sub_rpc_timeout' },
              )), cfg.callTimeoutMs);
              if (signal) signal.addEventListener('abort', onAbort, { once: true });
              pending.set(requestId, { resolve: (v) => settle(resolve, v), reject: (e) => settle(reject, e) });
              Promise.resolve(dispatchNative({ appId: cfg.appId, requestId, method, params: params ?? null }))
                .then((direct) => {
                  if (direct !== undefined) settle(resolve, direct);
                })
                .catch((err) => settle(reject, err));
            });
          };
          const api = Object.freeze({
            appId: cfg.appId,
            version: cfg.version,
            permissions: caps,
            capabilities: caps,
            safeArea: Object.freeze({ ...cfg.safeArea }),
            volume: cfg.volume,
            call: callSub,
            requestPayment(order) {
              return callSub('payment.request', order ?? null);
            },
            onLifecycle(cb) {
              if (typeof cb !== 'function') return () => {};
              lifecycleListeners.add(cb);
              return () => lifecycleListeners.delete(cb);
            },
            __emitLifecycle(event) {
              for (const cb of lifecycleListeners) {
                try { cb(event); } catch {}
              }
            },
            __resolveHostResponse: resolveFromHost
          });
          Object.defineProperty(window, '$kxedSubApp', {
            value: api,
            writable: false,
            configurable: false,
            enumerable: true
          });
        })();
        """
    }
}

#if canImport(WebKit)
final class KxedSubMessageHandler: NSObject, WKScriptMessageHandler {
    private let onMessage: (Any) -> Void
    init(onMessage: @escaping (Any) -> Void) { self.onMessage = onMessage }
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        onMessage(message.body)
    }
}

final class KxedSubSchemeHandler: NSObject, WKURLSchemeHandler {
    private let appId: String
    private let packRoot: URL
    private let connectSrc: [String]

    init(appId: String, packRoot: URL, connectSrc: [String]) {
        self.appId = appId
        self.packRoot = packRoot
        self.connectSrc = connectSrc
    }

    func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        guard let url = urlSchemeTask.request.url else {
            urlSchemeTask.didFailWithError(NSError(domain: "KxedSubScheme", code: 400))
            return
        }
        let rel = url.path.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let targetRel = rel.isEmpty ? "index.html" : rel
        guard let safeRel = try? KxedCryptoVerifier.validateSafeRelativePath(targetRel) else {
            urlSchemeTask.didFailWithError(NSError(domain: "KxedSubScheme", code: 403))
            return
        }
        let fileUrl = packRoot.appendingPathComponent(safeRel)
        guard KxedCryptoVerifier.isFileInsideDirectory(fileUrl, directoryUrl: packRoot),
              let data = try? Data(contentsOf: fileUrl)
        else {
            urlSchemeTask.didFailWithError(NSError(domain: "KxedSubScheme", code: 404))
            return
        }
        let cspConnect = (["'self'"] + connectSrc).joined(separator: " ")
        let headers: [String: String] = [
            "Content-Type": mimeType(for: fileUrl.pathExtension),
            "Content-Length": String(data.count),
            "Cache-Control": "no-store",
            "Content-Security-Policy": "default-src 'self' kxed-sub://\(appId); script-src 'self' 'wasm-unsafe-eval' kxed-sub://\(appId); connect-src \(cspConnect); object-src 'none'",
        ]
        if let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: headers) {
            urlSchemeTask.didReceive(response)
            urlSchemeTask.didReceive(data)
            urlSchemeTask.didFinish()
        }
    }

    func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {}

    private func mimeType(for ext: String) -> String {
        switch ext.lowercased() {
        case "html": return "text/html; charset=utf-8"
        case "js", "mjs": return "application/javascript; charset=utf-8"
        case "css": return "text/css; charset=utf-8"
        case "json": return "application/json; charset=utf-8"
        case "wasm": return "application/wasm"
        case "png": return "image/png"
        case "jpg", "jpeg": return "image/jpeg"
        case "svg": return "image/svg+xml"
        default: return "application/octet-stream"
        }
    }
}
#endif
