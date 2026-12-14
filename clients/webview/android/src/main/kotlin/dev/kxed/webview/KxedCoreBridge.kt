package dev.kxed.webview

import android.content.Context
import android.content.SharedPreferences
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey

data class KxedResolvedAsset(
    val status: Int,
    val contentType: String,
    val csp: String,
    val bytes: ByteArray,
)

/** Android Keystore + EncryptedSharedPreferences 凭据存储 SPI，不可用时直接抛异常绝不回退明文。 */
class AndroidKeystoreCredentialStore(context: Context) {
    private val prefs: SharedPreferences

    init {
        val masterKey = MasterKey.Builder(context)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()
        prefs = EncryptedSharedPreferences.create(
            context,
            "kxed_secure_credentials",
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM
        )
    }

    fun load(service: String, account: String): String? = prefs.getString("$service:$account", null)

    fun save(service: String, account: String, token: String) {
        if (!prefs.edit().putString("$service:$account", token).commit()) {
            throw IllegalStateException("authentication_unavailable: failed to persist token to Android Keystore")
        }
    }

    fun delete(service: String, account: String) {
        prefs.edit().remove("$service:$account").commit()
    }
}

/** 对接 `kxed-webview` Rust JNI / UniFFI 核心（零本地 HTTP 端口）。 */
interface KxedRustBridge {
    fun resolveAsset(uri: String): KxedResolvedAsset
    fun dispatchIpc(label: String, origin: String, payloadJson: String, onOutbound: (String) -> Unit)
    fun dispatchSubAppIpc(appId: String, payloadJson: String, onOutbound: (String) -> Unit)
    fun notifyReady(): Boolean
}

/** 子应用 Origin 与资产 URI 隔离校验器，阻止子 WebView 跨 Origin 读取主壳或其它子应用资产。 */
object KxedSubAppOrigin {
    private val appIdRegex = Regex("^[a-zA-Z0-9._-]{1,128}$")

    fun isValidAppId(appId: String): Boolean = appIdRegex.matches(appId)

    fun subHost(appId: String): String {
        require(isValidAppId(appId)) { "invalid subapp id" }
        return "subapp-$appId.kxed.local"
    }

    fun resolveAssetUriIfAuthorized(appId: String, requestHost: String?, path: String?): String? {
        if (requestHost != subHost(appId)) return null
        return "kxed-app://subapp-$appId${path ?: "/"}"
    }
}
