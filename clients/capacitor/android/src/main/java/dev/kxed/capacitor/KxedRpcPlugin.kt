package dev.kxed.capacitor

import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import okhttp3.Call
import okhttp3.Callback
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import org.json.JSONTokener
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

@CapacitorPlugin(name = "KxedRpc")
class KxedRpcPlugin : Plugin() {
    private val httpClient: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .build()
    }

    private lateinit var keystore: KxedKeystoreStore
    private var baseUrl: String? = null
    private var wsUrl: String? = null
    private var defaultApiVersion: Int? = null
    private var loginContracts: Set<String> = setOf("auth.login", "login")
    private var logoutContracts: Set<String> = setOf("auth.logout", "logout")

    private class ActiveStream(
        val callId: String,
        val procedureName: String,
        var httpCall: Call? = null,
        var webSocket: WebSocket? = null,
        val unackedCount: AtomicInteger = AtomicInteger(0),
        @Volatile var cancelled: Boolean = false
    )

    private val activeCalls = ConcurrentHashMap<String, Call>()
    private val activeStreams = ConcurrentHashMap<String, ActiveStream>()

    override fun load() {
        super.load()
        keystore = KxedKeystoreStore(context)
    }

    @PluginMethod
    fun configure(call: PluginCall) {
        val rawBase = call.getString("baseUrl")?.trimEnd('/')
        if (rawBase.isNullOrEmpty()) {
            KxedRpcHelpers.rejectRpc(call, 400, "invalid_config", "KxedRpc.configure requires baseUrl")
            return
        }
        baseUrl = rawBase
        wsUrl = call.getString("wsUrl")
        defaultApiVersion = call.getInt("apiVersion")
        call.getArray("loginContracts")?.let { arr ->
            loginContracts = (0 until arr.length()).mapNotNull { arr.optString(it).takeIf { s -> s.isNotEmpty() } }.toSet()
        }
        call.getArray("logoutContracts")?.let { arr ->
            logoutContracts = (0 until arr.length()).mapNotNull { arr.optString(it).takeIf { s -> s.isNotEmpty() } }.toSet()
        }
        call.getString("keychainService")?.takeIf { it.isNotEmpty() }?.let { service ->
            keystore = KxedKeystoreStore(context, service)
        }
        call.resolve()
    }

    @PluginMethod
    fun getStatus(call: PluginCall) {
        val hasToken = runCatching { !keystore.loadToken().isNullOrEmpty() }.getOrDefault(false)
        call.resolve(
            JSObject()
                .put("online", KxedRpcHelpers.isNetworkOnline(context))
                .put("hasToken", hasToken)
                .put("keychainAvailable", keystore.isAvailable())
        )
    }

    @PluginMethod
    fun clearCredentials(call: PluginCall) {
        try {
            keystore.clearToken()
            call.resolve()
        } catch (t: Throwable) {
            KxedRpcHelpers.rejectRpc(call, 500, "keystore_unavailable", t.message ?: "Android Keystore unavailable")
        }
    }

    @PluginMethod
    fun call(pluginCall: PluginCall) {
        val name = pluginCall.getString("name")
        val callId = pluginCall.getString("callId")
        if (name.isNullOrEmpty() || callId.isNullOrEmpty()) {
            KxedRpcHelpers.rejectRpc(pluginCall, 400, "invalid_request", "Missing RPC name or callId")
            return
        }
        if (!KxedRpcHelpers.isNetworkOnline(context)) {
            KxedRpcHelpers.rejectRpc(pluginCall, 503, "unavailable", "network is offline", mapOf("reason" to "offline"))
            return
        }
        val request = KxedRpcHelpers.buildHttpRequest(baseUrl, defaultApiVersion, keystore, name, pluginCall)
            ?: run {
                KxedRpcHelpers.rejectRpc(pluginCall, 500, "rpc_unconfigured", "KxedRpc baseUrl is not configured")
                return
            }

        val okCall = httpClient.newCall(request)
        activeCalls[callId] = okCall
        okCall.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                activeCalls.remove(callId)
                if (call.isCanceled()) KxedRpcHelpers.rejectRpc(pluginCall, 499, "rpc_cancelled", "rpc call cancelled")
                else if (!KxedRpcHelpers.isNetworkOnline(context)) KxedRpcHelpers.rejectRpc(pluginCall, 503, "unavailable", "network is offline", mapOf("reason" to "offline"))
                else KxedRpcHelpers.rejectRpc(pluginCall, 0, "rpc_disconnected", e.message ?: "network error")
            }

            override fun onResponse(call: Call, response: Response) {
                activeCalls.remove(callId)
                response.use { resp ->
                    val status = resp.code
                    val rawBody = resp.body?.string().orEmpty()
                    if (status == 401) runCatching { keystore.clearToken() }
                    if (status !in 200..299) {
                        KxedRpcHelpers.rejectFromHttpError(pluginCall, status, rawBody)
                        return
                    }
                    val parsed: Any = if (rawBody.isBlank()) JSONObject.NULL else try {
                        JSONTokener(rawBody).nextValue()
                    } catch (t: Throwable) {
                        KxedRpcHelpers.rejectRpc(pluginCall, 502, "invalid_json", "Malformed JSON response: ${t.message}")
                        return
                    }
                    try {
                        val sanitized = handleCredentialLifecycle(name, parsed)
                        pluginCall.resolve(JSObject().put("result", sanitized).put("status", status))
                    } catch (t: Throwable) {
                        KxedRpcHelpers.rejectRpc(pluginCall, 500, "keystore_unavailable", t.message ?: "Android Keystore unavailable")
                    }
                }
            }
        })
    }

    @PluginMethod
    fun startStream(pluginCall: PluginCall) {
        val name = pluginCall.getString("name")
        val callId = pluginCall.getString("callId")
        if (name.isNullOrEmpty() || callId.isNullOrEmpty()) {
            KxedRpcHelpers.rejectRpc(pluginCall, 400, "invalid_request", "Missing stream name or callId")
            return
        }
        if (!KxedRpcHelpers.isNetworkOnline(context)) {
            KxedRpcHelpers.rejectRpc(pluginCall, 503, "unavailable", "network is offline", mapOf("reason" to "offline"))
            return
        }
        val resolvedWs = wsUrl
        if ((pluginCall.getString("transportMode") ?: "auto") == "ws" && !resolvedWs.isNullOrEmpty()) {
            startWebSocketStream(name, callId, resolvedWs, pluginCall)
            return
        }
        val request = KxedRpcHelpers.buildHttpRequest(baseUrl, defaultApiVersion, keystore, name, pluginCall)
            ?: run {
                KxedRpcHelpers.rejectRpc(pluginCall, 500, "rpc_unconfigured", "KxedRpc baseUrl is not configured")
                return
            }

        val stream = ActiveStream(callId = callId, procedureName = name)
        val okCall = httpClient.newCall(request)
        stream.httpCall = okCall
        activeStreams[callId] = stream
        okCall.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                activeStreams.remove(callId)
                if (!stream.cancelled && !call.isCanceled()) KxedRpcHelpers.rejectRpc(pluginCall, 0, "rpc_disconnected", e.message ?: "stream failed")
            }

            override fun onResponse(call: Call, response: Response) {
                response.use { resp ->
                    val status = resp.code
                    if (status == 401) runCatching { keystore.clearToken() }
                    val contentType = resp.header("Content-Type").orEmpty()
                    val expectedKind = resp.header("X-Kxed-Kind")
                    if (status !in 200..299) {
                        activeStreams.remove(callId)
                        KxedRpcHelpers.rejectFromHttpError(pluginCall, status, resp.body?.string().orEmpty())
                        return
                    }
                    if (!contentType.startsWith("text/event-stream")) {
                        activeStreams.remove(callId)
                        val raw = resp.body?.string().orEmpty()
                        val parsed = if (raw.isBlank()) JSONObject.NULL else JSONTokener(raw).nextValue()
                        val sanitized = try {
                            handleCredentialLifecycle(name, parsed)
                        } catch (t: Throwable) {
                            KxedRpcHelpers.rejectRpc(pluginCall, 500, "keystore_unavailable", t.message ?: "Keystore unavailable")
                            return
                        }
                        val ret = JSObject().put("callId", callId).put("single", JSObject().put("value", sanitized))
                        if (expectedKind != null) ret.put("kind", expectedKind)
                        pluginCall.resolve(ret)
                        return
                    }
                    val startRet = JSObject().put("callId", callId)
                    if (expectedKind != null) startRet.put("kind", expectedKind)
                    pluginCall.resolve(startRet)
                    pumpSseStream(stream, resp)
                }
            }
        })
    }

    @PluginMethod
    fun cancelStream(call: PluginCall) {
        val callId = call.getString("callId")
        if (!callId.isNullOrEmpty()) {
            activeCalls.remove(callId)?.cancel()
            activeStreams.remove(callId)?.let { stream ->
                stream.cancelled = true
                stream.httpCall?.cancel()
                stream.webSocket?.let { ws ->
                    ws.send("""{"corr":1,"kind":"cancel"}""")
                    ws.close(1000, "cancelled")
                }
                emitStreamFrame(
                    callId,
                    JSObject().put("kind", "error").put(
                        "payload",
                        JSObject().put("status", 499).put("error", "rpc_cancelled").put("code", "rpc_cancelled").put("message", "rpc stream cancelled")
                    )
                )
            }
        }
        call.resolve()
    }

    @PluginMethod
    fun ackStream(call: PluginCall) {
        val callId = call.getString("callId")
        val n = (call.getInt("n") ?: 32).coerceAtLeast(1)
        if (!callId.isNullOrEmpty()) {
            activeStreams[callId]?.unackedCount?.updateAndGet { cur -> (cur - n).coerceAtLeast(0) }
        }
        call.resolve()
    }

    fun handleCredentialLifecycle(procedureName: String, payload: Any): Any =
        KxedRpcHelpers.handleCredentialLifecycle(procedureName, payload, loginContracts, logoutContracts, keystore)

    private fun pumpSseStream(stream: ActiveStream, resp: Response) {
        val source = resp.body?.source() ?: run {
            activeStreams.remove(stream.callId)
            emitStreamFrame(stream.callId, JSObject().put("kind", "done"))
            return
        }
        try {
            val eventData = mutableListOf<String>()
            var eventId: Int? = null
            while (!stream.cancelled && !source.exhausted()) {
                while (stream.unackedCount.get() >= 256 && !stream.cancelled) Thread.sleep(10)
                if (stream.cancelled) break
                val line = source.readUtf8Line() ?: break
                if (line.isEmpty()) {
                    if (eventData.isNotEmpty()) {
                        val frame = JSObject(eventData.joinToString("\n"))
                        eventData.clear()
                        if (frame.optString("kind") == "item" && !frame.has("seq") && eventId != null) frame.put("seq", eventId)
                        eventId = null
                        if (frame.optString("kind") == "item") stream.unackedCount.incrementAndGet()
                        emitStreamFrame(stream.callId, frame)
                    }
                } else if (line.startsWith("data:")) {
                    eventData.add(line.substring(5).trimStart())
                } else if (line.startsWith("id:")) {
                    eventId = line.substring(3).trim().toIntOrNull()
                }
            }
            if (!stream.cancelled) emitStreamFrame(stream.callId, JSObject().put("kind", "done"))
        } catch (t: Throwable) {
            if (!stream.cancelled) {
                emitStreamFrame(stream.callId, JSObject().put("kind", "error").put("payload", JSObject().put("status", 0).put("error", "rpc_disconnected").put("message", t.message ?: "stream closed")))
            }
        } finally {
            activeStreams.remove(stream.callId)
        }
    }

    private fun startWebSocketStream(name: String, callId: String, wsEndpoint: String, call: PluginCall) {
        val token = runCatching { keystore.loadToken() }.getOrNull()
        val protocols = if (!token.isNullOrEmpty()) "kxed-rpc, bearer.$token" else "kxed-rpc"
        val req = Request.Builder().url(wsEndpoint).header("Sec-WebSocket-Protocol", protocols).build()
        val stream = ActiveStream(callId = callId, procedureName = name)
        activeStreams[callId] = stream

        val payload = JSONObject().put("corr", 1).put("kind", "call").put("name", name)
        call.data.opt("input")?.let { if (it != JSONObject.NULL) payload.put("input", it) }
        call.getString("idempotencyKey")?.takeIf { it.isNotEmpty() }?.let { payload.put("idempotency_key", it) }
        call.getString("confirmation")?.takeIf { it.isNotEmpty() }?.let { payload.put("confirmation", it) }
        (call.getInt("apiVersion") ?: defaultApiVersion)?.let { payload.put("api_version", it) }

        val ws = httpClient.newWebSocket(req, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                stream.webSocket = webSocket
                webSocket.send(payload.toString())
                call.resolve(JSObject().put("callId", callId))
            }
            override fun onMessage(webSocket: WebSocket, text: String) {
                val obj = runCatching { JSObject(text) }.getOrNull() ?: return
                val kind = obj.optString("kind")
                if (kind == "item") stream.unackedCount.incrementAndGet()
                emitStreamFrame(callId, obj)
                if (kind == "done" || kind == "error") {
                    activeStreams.remove(callId)
                    webSocket.close(1000, "done")
                }
            }
            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                activeStreams.remove(callId)
                if (!stream.cancelled) {
                    emitStreamFrame(callId, JSObject().put("kind", "error").put("payload", JSObject().put("status", 0).put("error", "rpc_disconnected").put("message", t.message ?: "ws failed")))
                }
            }
        })
        stream.webSocket = ws
    }

    private fun emitStreamFrame(callId: String, frame: JSObject) {
        notifyListeners("kxedRpcFrame", JSObject().put("callId", callId).put("frame", frame))
    }
}
