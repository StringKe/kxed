package dev.kxed.webview

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
import android.view.ViewGroup
import android.webkit.WebMessage
import android.webkit.WebMessagePort
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import androidx.appcompat.app.AppCompatActivity
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream

/** Android 极薄原生壳：shouldInterceptRequest 直读 Rust CAS 池 + WebMessagePort / WebMessageListener 双向 IPC。 */
class KxedWebViewActivity : AppCompatActivity() {
    private lateinit var rootLayout: FrameLayout
    private lateinit var mainWebView: WebView
    private var mainPort: WebMessagePort? = null
    private val subWebViews = mutableMapOf<String, WebView>()
    lateinit var rustBridge: KxedRustBridge
    private val mainOrigin = "https://app.kxed.local"

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        rootLayout = FrameLayout(this)
        setContentView(rootLayout)

        mainWebView = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.allowFileAccess = false
        }
        setupMainTransport(mainWebView)
        rootLayout.addView(
            mainWebView,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        mainWebView.loadUrl("$mainOrigin/index.html")
    }

    private fun setupMainTransport(view: WebView) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(
                view,
                "__kxedNativePort",
                setOf(mainOrigin)
            ) { _, message, sourceOrigin, isMainFrame, replyProxy ->
                if (!isMainFrame || sourceOrigin.toString() != mainOrigin) return@addWebMessageListener
                val payload = message.data ?: return@addWebMessageListener
                rustBridge.dispatchIpc("main", mainOrigin, payload) { outbound ->
                    replyProxy.postMessage(outbound)
                }
            }
        }
        val initScript = buildMainBridgeScript()
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(view, initScript, setOf(mainOrigin))
        }
        view.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(
                v: WebView,
                request: WebResourceRequest
            ): WebResourceResponse? {
                val url = request.url
                if (url.host != "app.kxed.local") return null
                val asset = rustBridge.resolveAsset("kxed-app://localhost${url.path ?: "/"}")
                val headers = mutableMapOf(
                    "Cache-Control" to if (url.path == "/" || (url.path ?: "").endsWith(".html")) "no-store" else "public, max-age=31536000, immutable",
                    "Content-Security-Policy" to asset.csp
                )
                return WebResourceResponse(
                    asset.contentType.substringBefore(';'),
                    "utf-8",
                    asset.status,
                    if (asset.status == 200) "OK" else "Error",
                    headers,
                    ByteArrayInputStream(asset.bytes)
                )
            }

            override fun onPageStarted(v: WebView, url: String?, favicon: Bitmap?) {
                if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
                    v.evaluateJavascript(initScript, null)
                }
                setupWebMessagePorts(v)
            }
        }
    }

    private fun buildMainBridgeScript(): String = """
        (function(){
          "use strict";
          if (Object.prototype.hasOwnProperty.call(window, "__kxed_ipc__")) return;
          var listeners = new Set();
          if (window.__kxedNativePort) {
            window.__kxedNativePort.onmessage = function(ev){
              try { dispatch(JSON.parse(ev.data)); } catch(_){}
            };
          }
          function post(msg){
            var s = typeof msg === "string" ? msg : JSON.stringify(msg);
            if (window.__kxedNativePort) window.__kxedNativePort.postMessage(s);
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
        """.trimIndent()

    private fun setupWebMessagePorts(view: WebView) {
        val channel = view.createWebMessageChannel()
        mainPort = channel[0]
        mainPort?.setWebMessageCallback(object : WebMessagePort.WebMessageCallback() {
            override fun onMessage(port: WebMessagePort, message: WebMessage) {
                val data = message.data ?: return
                rustBridge.dispatchIpc("main", mainOrigin, data) { out ->
                    port.postMessage(WebMessage(out))
                }
            }
        })
        view.postWebMessage(WebMessage("__kxed_port_init", arrayOf(channel[1])), Uri.parse(mainOrigin))
    }

    @SuppressLint("SetJavaScriptEnabled")
    fun openSubApp(appId: String, entryPath: String, frozenBridgeJs: String) {
        val subHost = KxedSubAppOrigin.subHost(appId)
        val subOrigin = "https://$subHost"
        val child = WebView(this).apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.allowFileAccess = false
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(
                child,
                "__kxedSubPort",
                setOf(subOrigin)
            ) { _, message, sourceOrigin, _, replyProxy ->
                if (sourceOrigin.toString() != subOrigin) return@addWebMessageListener
                val payload = message.data ?: return@addWebMessageListener
                rustBridge.dispatchSubAppIpc(appId, payload) { out ->
                    replyProxy.postMessage(out)
                }
            }
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(child, frozenBridgeJs, setOf(subOrigin))
        }
        child.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(v: WebView, req: WebResourceRequest): WebResourceResponse? {
                val assetUri = KxedSubAppOrigin.resolveAssetUriIfAuthorized(
                    appId,
                    req.url.host,
                    req.url.path,
                ) ?: return WebResourceResponse(
                    "text/plain",
                    "utf-8",
                    403,
                    "Forbidden",
                    emptyMap(),
                    ByteArrayInputStream(ByteArray(0))
                )
                val asset = rustBridge.resolveAsset(assetUri)
                return WebResourceResponse(
                    asset.contentType.substringBefore(';'),
                    "utf-8",
                    asset.status,
                    if (asset.status == 200) "OK" else "Error",
                    mapOf("Content-Security-Policy" to asset.csp, "Cache-Control" to "no-store"),
                    ByteArrayInputStream(asset.bytes)
                )
            }

            override fun onPageStarted(v: WebView, url: String?, favicon: Bitmap?) {
                if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
                    v.evaluateJavascript(frozenBridgeJs, null)
                }
            }
        }
        subWebViews[appId] = child
        rootLayout.addView(child)
        child.loadUrl("$subOrigin/$entryPath")
    }

    fun closeSubApp(appId: String) {
        val child = subWebViews.remove(appId) ?: return
        rootLayout.removeView(child)
        child.destroy()
    }
}
