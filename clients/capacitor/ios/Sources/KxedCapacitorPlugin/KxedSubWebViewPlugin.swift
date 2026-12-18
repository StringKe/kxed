import Foundation
#if canImport(UIKit)
import UIKit
#endif
#if canImport(WebKit)
import WebKit
#endif
#if canImport(Capacitor)
import Capacitor
#endif

@objc(KxedSubWebViewPlugin)
public final class KxedSubWebViewPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "KxedSubWebViewPlugin"
    public let jsName = "KxedSubWebView"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "open", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "close", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "resolveRpc", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "getState", returnType: CAPPluginReturnPromise),
    ]

    private static let forbiddenHostPrefixes = [
        "kxed_rpc", "host.", "keychain.", "keystore.", "credential.", "auth.token",
    ]
    private static let highRiskCapabilities: Set<String> = [
        "payment.request", "privacy.authorize", "auth.oauth", "iap.purchase",
    ]

    private final class SubInstance {
        let appId: String
        let permissions: Set<String>
        let packRoot: URL
        #if canImport(WebKit)
        var webView: WKWebView?
        var schemeHandler: KxedSubSchemeHandler?
        var messageHandler: KxedSubMessageHandler?
        #endif
        #if canImport(UIKit)
        weak var containerController: UIViewController?
        #endif

        init(appId: String, permissions: [String], packRoot: URL) {
            self.appId = appId
            self.permissions = Set(permissions)
            self.packRoot = packRoot
        }
    }

    private let lock = NSLock()
    private var instances: [String: SubInstance] = [:]

    private var defaultPacksDir: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
            .appendingPathComponent("kxed-updater", isDirectory: true)
            .appendingPathComponent("packs", isDirectory: true)
    }

    @objc public func open(_ call: CAPPluginCall) {
        guard let rawAppId = call.getString("appId"),
              let appId = try? KxedCryptoVerifier.validateSafeSegment(rawAppId)
        else {
            kxedRejectError(call, status: 400, code: "invalid_app_id", message: "KxedSubWebView.open requires a safe appId")
            return
        }
        let entry = call.getString("entry") ?? "index.html"
        let permissions = call.getArray("permissions", String.self) ?? []
        let connectSrc = call.getArray("connectSrc", String.self) ?? []
        let volume = call.getDouble("volume") ?? 1.0
        let insets = call.getObject("safeAreaInsets")
        let customPackDir = call.getString("packDir").map { URL(fileURLWithPath: $0, isDirectory: true) }
        let packRoot = customPackDir ?? defaultPacksDir.appendingPathComponent(appId, isDirectory: true)

        var effectivePermissions = permissions
        if let packData = try? Data(contentsOf: packRoot.appendingPathComponent("pack.json")),
           let manifest = try? JSONDecoder().decode(KxedPackManifest.self, from: packData)
        {
            // The delivery server omits an empty `permissions` array, which grants nothing.
            let granted = manifest.permissions ?? []
            let manifestSet = Set(granted)
            effectivePermissions = permissions.isEmpty ? granted : permissions.filter { manifestSet.contains($0) }
        }

        let instance = SubInstance(appId: appId, permissions: effectivePermissions, packRoot: packRoot)
        let bootstrapJs = Self.buildBootstrapScript(
            appId: appId, permissions: effectivePermissions, safeArea: insets, volume: volume,
            callTimeoutMs: call.getDouble("callTimeoutMs")
        )

        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.closeInstanceLocked(appId: appId)

            #if canImport(WebKit)
            let config = WKWebViewConfiguration()
            config.websiteDataStore = KxedSubWebViewHelpers.isolatedDataStore(for: appId)
            #if os(iOS)
            config.allowsInlineMediaPlayback = true
            #endif
            let controller = WKUserContentController()
            controller.addUserScript(WKUserScript(source: bootstrapJs, injectionTime: .atDocumentStart, forMainFrameOnly: false))
            let msgHandler = KxedSubMessageHandler { [weak self] body in self?.handleSubRpcMessage(appId: appId, body: body) }
            controller.add(msgHandler, name: "kxed_sub_rpc")
            config.userContentController = controller

            let schemeHandler = KxedSubSchemeHandler(appId: appId, packRoot: packRoot, connectSrc: connectSrc)
            config.setURLSchemeHandler(schemeHandler, forURLScheme: "kxed-sub")

            let webView = WKWebView(frame: .zero, configuration: config)
            instance.webView = webView
            instance.schemeHandler = schemeHandler
            instance.messageHandler = msgHandler

            #if canImport(UIKit)
            if let hostVc = self.bridge?.viewController {
                let container = UIViewController()
                container.modalPresentationStyle = .fullScreen
                webView.frame = container.view.bounds
                webView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
                container.view.addSubview(webView)
                hostVc.present(container, animated: true)
                instance.containerController = container
            }
            #endif

            let cleanEntry = (try? KxedCryptoVerifier.validateSafeRelativePath(entry)) ?? "index.html"
            if let url = URL(string: "kxed-sub://\(appId)/\(cleanEntry)") {
                webView.load(URLRequest(url: url))
            }
            #endif

            self.lock.lock()
            self.instances[appId] = instance
            self.lock.unlock()
            call.resolve(["opened": true, "appId": appId])
        }
    }

    @objc public func close(_ call: CAPPluginCall) {
        guard let appId = call.getString("appId"), !appId.isEmpty else {
            kxedRejectError(call, status: 400, code: "invalid_app_id", message: "KxedSubWebView.close requires appId")
            return
        }
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            let released = self.closeInstanceLocked(appId: appId)
            self.notifyListeners("subWebViewClosed", data: ["appId": appId, "memoryReleased": released])
            call.resolve(["closed": true, "memoryReleased": released])
        }
    }

    @objc public func resolveRpc(_ call: CAPPluginCall) {
        guard let appId = call.getString("appId"), let requestId = call.getString("requestId") else {
            kxedRejectError(call, status: 400, code: "invalid_request", message: "Missing appId or requestId")
            return
        }
        let ok = call.getBool("ok") ?? false
        var responseObj: [String: Any] = ["requestId": requestId, "ok": ok]
        if ok { responseObj["result"] = call.getAny("result") ?? NSNull() }
        else { responseObj["error"] = call.getObject("error") ?? ["status": 403, "code": "sub_rpc_failed", "message": "denied"] }
        guard let jsonData = try? JSONSerialization.data(withJSONObject: responseObj),
              let jsonText = String(data: jsonData, encoding: .utf8)
        else { call.resolve(); return }

        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.lock.lock()
            let instance = self.instances[appId]
            self.lock.unlock()
            #if canImport(WebKit)
            instance?.webView?.evaluateJavaScript("window.$kxedSubApp && window.$kxedSubApp.__resolveHostResponse(\(jsonText));", completionHandler: nil)
            #endif
            call.resolve()
        }
    }

    @objc public func getState(_ call: CAPPluginCall) {
        guard let appId = call.getString("appId"), !appId.isEmpty else {
            kxedRejectError(call, status: 400, code: "invalid_app_id", message: "Missing appId")
            return
        }
        lock.lock()
        let instance = instances[appId]
        lock.unlock()
        if let instance {
            call.resolve(["open": true, "appId": instance.appId, "permissions": Array(instance.permissions).sorted()])
        } else {
            call.resolve(["open": false, "permissions": []])
        }
    }

    public static func validateCapability(method: String, permissions: Set<String>) -> (allowed: Bool, code: String, message: String) {
        let normalized = method.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return (false, "sub_invalid_method", "Sub-app method must be non-empty") }
        if forbiddenHostPrefixes.contains(where: { normalized == $0 || normalized.hasPrefix($0) }) {
            return (false, "sub_host_channel_forbidden", "Sub-app cannot invoke host channel \(normalized)")
        }
        guard permissions.contains(normalized) else {
            return (false, "sub_capability_denied", "Missing capability \(normalized) in pack.json")
        }
        return (true, "ok", "allowed")
    }

    public static func buildBootstrapScript(appId: String, permissions: [String], safeArea: [String: Any]?, volume: Double, callTimeoutMs: Double? = nil) -> String {
        KxedSubWebViewHelpers.buildBootstrapScript(appId: appId, permissions: permissions, safeArea: safeArea, volume: volume, callTimeoutMs: callTimeoutMs)
    }

    private func handleSubRpcMessage(appId: String, body: Any) {
        guard let dict = body as? [String: Any],
              let requestId = dict["requestId"] as? String,
              let method = dict["method"] as? String
        else { return }
        lock.lock()
        let instance = instances[appId]
        lock.unlock()
        guard let instance else { return }
        let check = Self.validateCapability(method: method, permissions: instance.permissions)
        guard check.allowed else {
            let payload: [String: Any] = [
                "requestId": requestId, "ok": false,
                "error": ["status": 403, "error": check.code, "code": check.code, "message": check.message],
            ]
            if let data = try? JSONSerialization.data(withJSONObject: payload), let json = String(data: data, encoding: .utf8) {
                #if canImport(WebKit)
                DispatchQueue.main.async {
                    instance.webView?.evaluateJavaScript("window.$kxedSubApp && window.$kxedSubApp.__resolveHostResponse(\(json));", completionHandler: nil)
                }
                #endif
            }
            return
        }
        notifyListeners("subRpcRequest", data: [
            "appId": appId, "requestId": requestId, "method": method,
            "params": dict["params"] ?? NSNull(),
            "requiresConfirmation": Self.highRiskCapabilities.contains(method),
        ])
    }

    @discardableResult
    private func closeInstanceLocked(appId: String) -> Bool {
        lock.lock()
        let instance = instances.removeValue(forKey: appId)
        lock.unlock()
        guard let instance else { return false }
        #if canImport(WebKit)
        if let webView = instance.webView {
            webView.stopLoading()
            webView.configuration.userContentController.removeScriptMessageHandler(forName: "kxed_sub_rpc")
            webView.configuration.userContentController.removeAllUserScripts()
            webView.navigationDelegate = nil
            webView.uiDelegate = nil
            webView.removeFromSuperview()
        }
        instance.webView = nil
        instance.schemeHandler = nil
        instance.messageHandler = nil
        #endif
        #if canImport(UIKit)
        instance.containerController?.dismiss(animated: true)
        instance.containerController = nil
        #endif
        return true
    }
}
