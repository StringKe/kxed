package dev.kxed.capacitor

import android.net.Uri
import android.webkit.WebResourceResponse
import com.getcapacitor.JSObject
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.File

internal object KxedSubWebViewHelpers {
    fun resolvePermissionsFromPack(packRoot: File, requested: List<String>): List<String> {
        val packJsonFile = File(packRoot, "pack.json")
        if (!packJsonFile.exists()) return requested
        val manifest = runCatching { JSONObject(packJsonFile.readText(Charsets.UTF_8)) }.getOrNull() ?: return requested
        val permsArr = manifest.optJSONArray("permissions") ?: return requested
        val allowed = (0 until permsArr.length()).map { permsArr.getString(it) }
        if (requested.isEmpty()) return allowed
        val allowedSet = allowed.toSet()
        return requested.filter { allowedSet.contains(it) }
    }

    fun servePackAsset(
        appId: String,
        packRoot: File,
        url: Uri,
        connectSrc: List<String>
    ): WebResourceResponse {
        val rel = url.path?.trimStart('/').orEmpty().ifEmpty { "index.html" }
        val safeRel = runCatching { KxedCryptoVerifier.validateSafeRelativePath(rel) }.getOrNull()
            ?: return WebResourceResponse("text/plain", "utf-8", 403, "Forbidden", emptyMap(), ByteArrayInputStream(ByteArray(0)))

        val target = File(packRoot, safeRel).canonicalFile
        val rootCanonical = packRoot.canonicalFile
        val rootPrefix = if (rootCanonical.path.endsWith(File.separator)) rootCanonical.path else rootCanonical.path + File.separator
        if (!target.path.startsWith(rootPrefix) || !target.isFile) {
            return WebResourceResponse("text/plain", "utf-8", 404, "Not Found", emptyMap(), ByteArrayInputStream(ByteArray(0)))
        }

        val cspConnect = (listOf("'self'") + connectSrc).joinToString(" ")
        val headers = mapOf(
            "Cache-Control" to "no-store",
            "Content-Security-Policy" to "default-src 'self' https://$appId.kxed-sub.local; script-src 'self' 'wasm-unsafe-eval' https://$appId.kxed-sub.local; connect-src $cspConnect; object-src 'none'"
        )
        return WebResourceResponse(mimeTypeFor(target.extension), "utf-8", 200, "OK", headers, target.inputStream())
    }

    private fun mimeTypeFor(ext: String): String = when (ext.lowercase()) {
        "html" -> "text/html"
        "js", "mjs" -> "application/javascript"
        "css" -> "text/css"
        "json" -> "application/json"
        "wasm" -> "application/wasm"
        "png" -> "image/png"
        "jpg", "jpeg" -> "image/jpeg"
        "svg" -> "image/svg+xml"
        else -> "application/octet-stream"
    }

    fun buildBootstrapScript(
        appId: String,
        permissions: List<String>,
        safeArea: JSObject?,
        volume: Double
    ): String {
        val cfg = JSONObject()
            .put("appId", appId)
            .put("version", "1.0.0")
            .put("permissions", JSONArray(permissions))
            .put(
                "safeArea",
                JSONObject()
                    .put("top", safeArea?.optDouble("top", 0.0) ?: 0.0)
                    .put("right", safeArea?.optDouble("right", 0.0) ?: 0.0)
                    .put("bottom", safeArea?.optDouble("bottom", 0.0) ?: 0.0)
                    .put("left", safeArea?.optDouble("left", 0.0) ?: 0.0)
            )
            .put("volume", volume.coerceIn(0.0, 1.0))

        return """
        (() => {
          'use strict';
          const cfg = $cfg;
          if (Object.prototype.hasOwnProperty.call(window, '${'$'}kxedSubApp')) return;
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
          const caps = Object.freeze([...cfg.permissions]);
          const callSub = (method, params) => {
            if (typeof method !== 'string' || !method) {
              return Promise.reject(new Error('kxed_sub_rpc: invalid method'));
            }
            if (!cfg.permissions.includes(method)) {
              return Promise.reject(Object.assign(new Error('capability denied: ' + method), { status: 403, code: 'sub_capability_denied' }));
            }
            const requestId = cfg.appId + '-' + (++seq);
            return new Promise((resolve, reject) => {
              pending.set(requestId, { resolve, reject });
              window.kxedSubBridge.postMessage(JSON.stringify({ appId: cfg.appId, requestId, method, params: params ?? null }));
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
            requestPayment(order) { return callSub('payment.request', order ?? null); },
            onLifecycle(cb) {
              if (typeof cb !== 'function') return () => {};
              lifecycleListeners.add(cb);
              return () => lifecycleListeners.delete(cb);
            },
            __resolveHostResponse: resolveFromHost
          });
          Object.defineProperty(window, '${'$'}kxedSubApp', { value: api, writable: false, configurable: false, enumerable: true });
        })();
        """.trimIndent()
    }
}
