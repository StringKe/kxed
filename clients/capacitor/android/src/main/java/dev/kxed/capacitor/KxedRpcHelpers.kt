package dev.kxed.capacitor

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import com.getcapacitor.JSObject
import com.getcapacitor.PluginCall
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject

internal object KxedRpcHelpers {
    fun isNetworkOnline(context: Context): Boolean {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return true
        val network = cm.activeNetwork ?: return false
        val caps = cm.getNetworkCapabilities(network) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
    }

    fun buildHttpRequest(
        baseUrl: String?,
        defaultApiVersion: Int?,
        keystore: KxedKeystoreStore,
        name: String,
        call: PluginCall
    ): Request? {
        val base = baseUrl ?: return null
        val url = "$base/_rpc/${name.trimStart('/')}"
        val builder = Request.Builder().url(url)

        call.getObject("headers")?.let { headers ->
            val keys = headers.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                if (!key.equals("authorization", ignoreCase = true)) {
                    headers.optString(key).takeIf { it.isNotEmpty() }?.let { builder.header(key, it) }
                }
            }
        }
        (call.getInt("apiVersion") ?: defaultApiVersion)?.let { builder.header("X-Kxed-Api", it.toString()) }
        call.getString("idempotencyKey")?.takeIf { it.isNotEmpty() }?.let { builder.header("Idempotency-Key", it) }
        call.getString("confirmation")?.takeIf { it.isNotEmpty() }?.let { builder.header("X-Password-Confirmation", it) }
        call.getString("lastEventId")?.takeIf { it.isNotEmpty() }?.let { builder.header("Last-Event-ID", it) }
        runCatching { keystore.loadToken() }.getOrNull()?.takeIf { it.isNotEmpty() }?.let { token ->
            builder.header("Authorization", "Bearer $token")
        }

        val inputObj = call.data.opt("input")
        val bodyJson = if (inputObj == null || inputObj == JSONObject.NULL) "null" else inputObj.toString()
        builder.post(bodyJson.toRequestBody("application/json; charset=utf-8".toMediaType()))
        return builder.build()
    }

    fun handleCredentialLifecycle(
        procedureName: String,
        payload: Any,
        loginContracts: Set<String>,
        logoutContracts: Set<String>,
        keystore: KxedKeystoreStore
    ): Any {
        if (logoutContracts.contains(procedureName)) {
            keystore.clearToken()
            return stripTokenFields(payload)
        }
        if (loginContracts.contains(procedureName)) {
            val token = extractTokenField(payload)
            if (!token.isNullOrEmpty()) keystore.saveToken(token)
            return stripTokenFields(payload)
        }
        return payload
    }

    private fun extractTokenField(payload: Any): String? {
        val obj = payload as? JSONObject ?: return null
        for (key in listOf("token", "access_token", "accessToken", "bearer_token")) {
            val value = obj.optString(key, "")
            if (value.isNotEmpty()) return value
        }
        val session = obj.optJSONObject("session") ?: return null
        for (key in listOf("token", "access_token", "accessToken")) {
            val value = session.optString(key, "")
            if (value.isNotEmpty()) return value
        }
        return null
    }

    private fun stripTokenFields(payload: Any): Any {
        val obj = payload as? JSONObject ?: return payload
        val clone = JSONObject(obj.toString())
        for (key in listOf("token", "access_token", "accessToken", "refresh_token", "refreshToken", "bearer_token")) {
            clone.remove(key)
        }
        clone.optJSONObject("session")?.let { session ->
            for (key in listOf("token", "access_token", "accessToken", "refresh_token", "refreshToken")) {
                session.remove(key)
            }
        }
        return clone
    }

    fun rejectFromHttpError(call: PluginCall, status: Int, rawBody: String) {
        val fallbackCode = if (status == 426) "rpc_upgrade_required" else "rpc_failed"
        val parsed = runCatching { JSObject(rawBody) }.getOrNull()
        if (parsed != null) {
            val code = parsed.optString("error").ifEmpty { parsed.optString("code").ifEmpty { fallbackCode } }
            val msg = parsed.optString("message").ifEmpty { "rpc failed with $status" }
            parsed.put("status", status)
            parsed.put("error", code)
            parsed.put("code", code)
            call.reject(msg, code, null, parsed)
            return
        }
        rejectRpc(call, status, fallbackCode, "rpc failed with $status")
    }

    fun rejectRpc(
        call: PluginCall,
        status: Int,
        code: String,
        message: String,
        details: Map<String, String>? = null
    ) {
        val data = JSObject()
        data.put("status", status)
        data.put("error", code)
        data.put("code", code)
        data.put("message", message)
        if (details != null) {
            val det = JSObject()
            for ((k, v) in details) det.put(k, v)
            data.put("details", det)
        }
        call.reject(message, code, null, data)
    }
}
