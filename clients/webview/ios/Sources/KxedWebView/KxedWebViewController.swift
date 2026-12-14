#if canImport(UIKit) && canImport(WebKit)
import Foundation
import UIKit
import WebKit

/// iOS 极薄原生壳：`WKWebView` + `WKURLSchemeHandler` + `WKScriptMessageHandlerWithReply` + `.atDocumentStart` 注入。
public final class KxedWebViewController: UIViewController, WKScriptMessageHandlerWithReply {
    private let core: KxedRustCoreBinding
    private let mainOrigin = "kxed-app://localhost"
    private var mainWebView: WKWebView!
    private var subWebViews: [String: WKWebView] = [:]

    public init(core: KxedRustCoreBinding) {
        self.core = core
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    public override func viewDidLoad() {
        super.viewDidLoad()
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(KxedSchemeHandler(core: core, allowedHost: "localhost"), forURLScheme: "kxed-app")
        config.userContentController.addScriptMessageHandler(self, contentWorld: .page, name: "kxedIpc")

        let initJs = """
        (function(){
          "use strict";
          if (Object.prototype.hasOwnProperty.call(window, "__kxed_ipc__")) return;
          var listeners = new Set();
          function post(msg){
            var p = typeof msg === "string" ? msg : JSON.stringify(msg);
            window.webkit.messageHandlers.kxedIpc.postMessage(p).then(function(reply){
              if (reply) dispatch(typeof reply === "string" ? JSON.parse(reply) : reply);
            });
          }
          function subscribe(fn){
            if (typeof fn !== "function") return function(){};
            listeners.add(fn);
            return function(){ listeners.delete(fn); };
          }
          function dispatch(msg){
            listeners.forEach(function(fn){ try{ fn(msg); }catch(_){} });
          }
          Object.defineProperty(window, "__kxed_ipc__", {
            value: Object.freeze({ postMessage: post, send: post, subscribe: subscribe, onMessage: subscribe, __dispatch: dispatch }),
            writable: false, configurable: false, enumerable: true
          });
        })();
        """
        let script = WKUserScript(source: initJs, injectionTime: .atDocumentStart, forMainFrameOnly: false)
        config.userContentController.addUserScript(script)

        mainWebView = WKWebView(frame: view.bounds, configuration: config)
        mainWebView.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(mainWebView)
        if let entry = URL(string: "\(mainOrigin)/index.html") {
            mainWebView.load(URLRequest(url: entry))
        }
    }

    public func userContentController(
        _ userContentController: WKUserContentController,
        didReceive message: WKScriptMessage,
        replyHandler: @escaping (Any?, String?) -> Void
    ) {
        let payload = (message.body as? String) ?? ""
        if message.name == "kxedIpc" {
            core.dispatchIpc(label: "main", origin: mainOrigin, payloadJson: payload) { out in
                replyHandler(out, nil)
            }
        } else if let appId = message.name.stripPrefixIfPresent("kxedSub_") {
            core.dispatchSubAppIpc(appId: appId, payloadJson: payload) { out in
                replyHandler(out, nil)
            }
        } else {
            replyHandler(nil, "forbidden channel")
        }
    }

    /// 打开独立隔离的子应用 `WKWebView`（独立 `WKWebsiteDataStore` + `.atDocumentStart` 冻结 `window.$kxedSubApp`）。
    public func openSubApp(appId: String, entryUrl: URL, frozenBridgeJs: String, storeUuid: UUID) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = WKWebsiteDataStore(forIdentifier: storeUuid)
        config.setURLSchemeHandler(KxedSchemeHandler(core: core, allowedHost: "subapp-\(appId)"), forURLScheme: "kxed-app")
        config.userContentController.addScriptMessageHandler(self, contentWorld: .page, name: "kxedSub_\(appId)")
        let userScript = WKUserScript(source: frozenBridgeJs, injectionTime: .atDocumentStart, forMainFrameOnly: false)
        config.userContentController.addUserScript(userScript)

        let child = WKWebView(frame: view.bounds, configuration: config)
        child.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(child)
        subWebViews[appId] = child
        child.load(URLRequest(url: entryUrl))
    }

    public func closeSubApp(appId: String) {
        guard let child = subWebViews.removeValue(forKey: appId) else { return }
        child.stopLoading()
        child.removeFromSuperview()
    }
}

private extension String {
    func stripPrefixIfPresent(_ prefix: String) -> String? {
        hasPrefix(prefix) ? String(dropFirst(prefix.count)) : nil
    }
}
#endif
