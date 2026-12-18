package dev.kxed.capacitor

import android.annotation.SuppressLint
import android.app.Dialog
import android.graphics.Bitmap
import android.os.Handler
import android.os.Looper
import android.view.ViewGroup
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap

@CapacitorPlugin(name = "KxedSubWebView")
class KxedSubWebViewPlugin : Plugin() {
    companion object {
        private val FORBIDDEN_HOST_PREFIXES = listOf("kxed_rpc", "host.", "keychain.", "keystore.", "credential.", "auth.token")
        private val HIGH_RISK_CAPABILITIES = setOf("payment.request", "privacy.authorize", "auth.oauth", "iap.purchase")

        fun validateCapability(method: String, permissions: Set<String>): Pair<Boolean, String> {
            val normalized = method.trim()
            if (normalized.isEmpty()) return false to "sub_invalid_method"
            if (FORBIDDEN_HOST_PREFIXES.any { normalized == it || normalized.startsWith(it) }) return false to "sub_host_channel_forbidden"
            if (!permissions.contains(normalized)) return false to "sub_capability_denied"
            return true to "ok"
        }
    }

    private data class SubInstance(
        val appId: String,
        val permissions: Set<String>,
        val packRoot: File,
        var dialog: Dialog? = null,
        var webView: WebView? = null
    )

    private val mainHandler = Handler(Looper.getMainLooper())
    private val instances = ConcurrentHashMap<String, SubInstance>()
    private val defaultPacksDir: File by lazy { File(File(context.filesDir, "kxed-updater"), "packs") }

    @SuppressLint("SetJavaScriptEnabled")
    @PluginMethod
    fun open(call: PluginCall) {
        val appId = call.getString("appId")
        if (appId.isNullOrEmpty()) { call.reject("KxedSubWebView.open requires appId", "invalid_app_id"); return }
        val safeAppId = runCatching { KxedCryptoVerifier.validateSafeSegment(appId) }.getOrElse {
            call.reject("Unsafe appId: $appId", "invalid_app_id"); return
        }
        val entry = call.getString("entry") ?: "index.html"
        val requestedPerms = call.getArray("permissions")?.let { arr ->
            (0 until arr.length()).mapNotNull { arr.optString(it).takeIf { s -> s.isNotEmpty() } }
        } ?: emptyList()
        val connectSrc = call.getArray("connectSrc")?.let { arr ->
            (0 until arr.length()).mapNotNull { arr.optString(it).takeIf { s -> s.isNotEmpty() } }
        } ?: emptyList()
        val volume = call.getDouble("volume") ?: 1.0
        val safeArea = call.getObject("safeAreaInsets")
        val packRoot = call.getString("packDir")?.let { File(it) } ?: File(defaultPacksDir, safeAppId)
        val effectivePermissions = KxedSubWebViewHelpers.resolvePermissionsFromPack(packRoot, requestedPerms)
        val bootstrapJs = KxedSubWebViewHelpers.buildBootstrapScript(
            safeAppId, effectivePermissions, safeArea, volume, call.getDouble("callTimeoutMs")
        )
        val origin = "https://$safeAppId.kxed-sub.local"
        val safeEntry = runCatching { KxedCryptoVerifier.validateSafeRelativePath(entry) }.getOrDefault("index.html")

        mainHandler.post {
            closeInstance(safeAppId)
            val activity = bridge?.activity ?: run { call.reject("Host activity unavailable", "activity_unavailable"); return@post }
            val webView = WebView(activity)
            webView.settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                allowFileAccess = false
                allowContentAccess = false
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            }
            if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
                WebViewCompat.addWebMessageListener(webView, "kxedSubBridge", setOf(origin)) { _, message, sourceOrigin, isMainFrame, _ ->
                    if (!isMainFrame || sourceOrigin.toString() != origin) return@addWebMessageListener
                    message.data?.let { handleSubRpcMessage(safeAppId, it) }
                }
            }
            webView.webViewClient = object : WebViewClient() {
                override fun onPageStarted(view: WebView?, url: String?, favicon: Bitmap?) {
                    super.onPageStarted(view, url, favicon)
                    view?.evaluateJavascript(bootstrapJs, null)
                }
                override fun shouldInterceptRequest(view: WebView?, request: WebResourceRequest?): WebResourceResponse? {
                    val reqUrl = request?.url ?: return null
                    if (reqUrl.host != "$safeAppId.kxed-sub.local") return null
                    return KxedSubWebViewHelpers.servePackAsset(safeAppId, packRoot, reqUrl, connectSrc)
                }
            }
            val dialog = Dialog(activity, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
            dialog.setContentView(webView, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
            dialog.setOnDismissListener { closeInstance(safeAppId) }
            instances[safeAppId] = SubInstance(safeAppId, effectivePermissions.toSet(), packRoot, dialog, webView)
            dialog.show()
            webView.loadUrl("$origin/$safeEntry")
            call.resolve(JSObject().put("opened", true).put("appId", safeAppId))
        }
    }

    @PluginMethod
    fun close(call: PluginCall) {
        val appId = call.getString("appId")
        if (appId.isNullOrEmpty()) { call.reject("KxedSubWebView.close requires appId", "invalid_app_id"); return }
        mainHandler.post {
            val released = closeInstance(appId)
            notifyListeners("subWebViewClosed", JSObject().put("appId", appId).put("memoryReleased", released))
            call.resolve(JSObject().put("closed", true).put("memoryReleased", released))
        }
    }

    @PluginMethod
    fun resolveRpc(call: PluginCall) {
        val appId = call.getString("appId"); val requestId = call.getString("requestId")
        if (appId.isNullOrEmpty() || requestId.isNullOrEmpty()) { call.reject("Missing appId or requestId", "invalid_request"); return }
        val ok = call.getBoolean("ok") ?: false
        val payload = JSONObject().put("requestId", requestId).put("ok", ok)
        if (ok) payload.put("result", call.data.opt("result") ?: JSONObject.NULL)
        else payload.put("error", call.getObject("error") ?: JSONObject().put("status", 403).put("code", "sub_rpc_failed"))
        mainHandler.post {
            instances[appId]?.webView?.evaluateJavascript("window.\$kxedSubApp && window.\$kxedSubApp.__resolveHostResponse($payload);", null)
            call.resolve()
        }
    }

    @PluginMethod
    fun getState(call: PluginCall) {
        val appId = call.getString("appId")
        if (appId.isNullOrEmpty()) { call.reject("Missing appId", "invalid_app_id"); return }
        val instance = instances[appId]
        if (instance != null) {
            call.resolve(JSObject().put("open", true).put("appId", instance.appId).put("permissions", JSArray(instance.permissions.sorted())))
        } else {
            call.resolve(JSObject().put("open", false).put("permissions", JSArray()))
        }
    }

    private fun handleSubRpcMessage(appId: String, rawJson: String) {
        val instance = instances[appId] ?: return
        val obj = runCatching { JSONObject(rawJson) }.getOrNull() ?: return
        val requestId = obj.optString("requestId"); val method = obj.optString("method")
        if (requestId.isEmpty() || method.isEmpty()) return
        val (allowed, code) = validateCapability(method, instance.permissions)
        if (!allowed) {
            val errPayload = JSONObject().put("requestId", requestId).put("ok", false).put("error", JSONObject().put("status", 403).put("error", code).put("code", code))
            mainHandler.post { instance.webView?.evaluateJavascript("window.\$kxedSubApp && window.\$kxedSubApp.__resolveHostResponse($errPayload);", null) }
            return
        }
        notifyListeners("subRpcRequest", JSObject().put("appId", appId).put("requestId", requestId).put("method", method).put("params", obj.opt("params") ?: JSONObject.NULL).put("requiresConfirmation", HIGH_RISK_CAPABILITIES.contains(method)))
    }

    private fun closeInstance(appId: String): Boolean {
        val instance = instances.remove(appId) ?: return false
        instance.webView?.let { wv -> wv.stopLoading(); wv.clearHistory(); wv.removeAllViews(); wv.destroy() }
        instance.webView = null
        instance.dialog?.dismiss(); instance.dialog = null
        return true
    }
}
