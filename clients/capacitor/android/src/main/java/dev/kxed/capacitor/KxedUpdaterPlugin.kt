package dev.kxed.capacitor

import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.core.content.FileProvider
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

@CapacitorPlugin(name = "KxedUpdater")
class KxedUpdaterPlugin : Plugin() {
    private val ioExecutor = Executors.newSingleThreadExecutor()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val storage: KxedUpdaterStorage by lazy { KxedUpdaterStorage(context) }

    private data class Config(
        val baseUrl: String,
        val appId: String,
        val channel: String,
        val publicKeyBase64: String,
        val runtimeVersion: String,
        val readyTimeoutMs: Long,
        val deliveryPrefix: String
    )

    private var config: Config? = null
    private var watchdogRunnable: Runnable? = null
    private var stateJson = JSONObject()

    override fun load() {
        super.load()
        storage.ensureDirs()
        stateJson = storage.loadState()
        if (stateJson.optBoolean("pendingConfirm", false)) {
            performRollback("boot_crash_before_notify_ready")
        } else {
            val activeSlot = stateJson.optString("activeSlot", "builtin")
            if (activeSlot == "slot-a" || activeSlot == "slot-b") {
                val path = storage.slotDir(activeSlot).absolutePath
                mainHandler.post { applyBridgeBasePath(path, clearHttpCache = false) }
            }
        }
    }

    @PluginMethod
    fun configure(call: PluginCall) {
        val baseUrl = call.getString("baseUrl")?.trimEnd('/')
        val appId = call.getString("appId")?.let { runCatching { KxedCryptoVerifier.validateSafeSegment(it) }.getOrNull() }
        val channel = call.getString("channel")?.let { runCatching { KxedCryptoVerifier.validateSafeSegment(it) }.getOrNull() }
        val publicKey = call.getString("publicKeyBase64")
        val runtimeVersion = call.getString("runtimeVersion")
        if (baseUrl.isNullOrEmpty() || appId.isNullOrEmpty() || channel.isNullOrEmpty() ||
            publicKey.isNullOrEmpty() || runtimeVersion.isNullOrEmpty()
        ) {
            call.reject("KxedUpdater.configure missing or unsafe fields", "invalid_config")
            return
        }
        val timeoutMs = (call.getInt("readyTimeoutMs") ?: 10_000).toLong().coerceAtLeast(1_000L)
        val prefix = (call.getString("deliveryPrefix") ?: "/_delivery").trim('/')
        config = Config(baseUrl, appId, channel, publicKey, runtimeVersion, timeoutMs, prefix)
        call.resolve()
    }

    @PluginMethod
    fun checkForUpdate(call: PluginCall) {
        val cfg = config ?: run { call.reject("KxedUpdater is not configured", "updater_unconfigured"); return }
        ioExecutor.execute {
            try {
                stateJson.put("lifecycle", "checking"); storage.saveState(stateJson)
                call.resolve(runCheckForUpdate(cfg))
            } catch (t: Throwable) {
                stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
                call.reject(t.message ?: "checkForUpdate failed", "updater_check_failed")
            }
        }
    }

    @PluginMethod
    fun applyStaged(call: PluginCall) {
        val clearHttpCache = call.getBoolean("clearHttpCache") ?: true
        ioExecutor.execute {
            val nextSlot = stateJson.optString("stagedSlot", "")
            val nextBuild = stateJson.optLong("stagedBuild", -1)
            if (nextSlot.isEmpty() || nextBuild < 0) {
                call.resolve(JSObject().put("applied", false).put("activeSlot", stateJson.optString("activeSlot", "builtin")).put("build", stateJson.optLong("activeBuild", 0)))
                return@execute
            }
            stateJson.put("activeSlot", nextSlot).put("activeBuild", nextBuild)
                .put("activeSha256", stateJson.optString("stagedSha256", ""))
                .put("activeKeyId", stateJson.optString("stagedKeyId", ""))
                .put("pendingConfirm", true).put("lifecycle", "pending_confirm")
            stateJson.remove("stagedSlot"); stateJson.remove("stagedBuild"); stateJson.remove("stagedSha256"); stateJson.remove("stagedKeyId")
            storage.saveState(stateJson)

            val path = storage.slotDir(nextSlot).absolutePath
            mainHandler.post { applyBridgeBasePath(path, clearHttpCache) }
            armWatchdog()
            call.resolve(JSObject().put("applied", true).put("activeSlot", nextSlot).put("build", nextBuild))
        }
    }

    @PluginMethod
    fun notifyReady(call: PluginCall) {
        ioExecutor.execute {
            disarmWatchdog()
            if (stateJson.optBoolean("pendingConfirm", false)) {
                stateJson.put("pendingConfirm", false)
                    .put("lastHealthySlot", stateJson.optString("activeSlot", "builtin"))
                    .put("lastHealthyBuild", stateJson.optLong("activeBuild", 0))
                    .put("lastHealthySha256", stateJson.optString("activeSha256", ""))
            }
            stateJson.put("lifecycle", "healthy"); storage.saveState(stateJson)
            call.resolve(JSObject().put("confirmed", true).put("activeSlot", stateJson.optString("activeSlot", "builtin")).put("build", stateJson.optLong("activeBuild", 0)))
        }
    }

    @PluginMethod
    fun cleanupLru(call: PluginCall) {
        val maxBytes = (call.getInt("maxBytes") ?: (64 * 1024 * 1024)).toLong().coerceAtLeast(0L)
        ioExecutor.execute {
            val (evicted, freedBytes, remainingBytes) = storage.cleanupCasLru(stateJson, maxBytes)
            storage.saveState(stateJson)
            call.resolve(JSObject().put("evictedHashes", evicted).put("freedBytes", freedBytes).put("remainingBytes", remainingBytes))
        }
    }

    @PluginMethod
    fun installPack(call: PluginCall) {
        val packObj = call.getObject("pack") ?: run { call.reject("Missing pack manifest", "invalid_pack"); return }
        val packId = packObj.optString("id")
        val minShellBuild = packObj.optLong("minShellBuild", 0)
        val packSha = packObj.optString("sha256")
        val bundleBase64 = call.getString("bundleBytesBase64")
        ioExecutor.execute {
            if (stateJson.optLong("activeBuild", 0) < minShellBuild) {
                call.reject("Pack $packId requires shell build >= $minShellBuild", "pack_min_shell_mismatch")
                return@execute
            }
            try {
                val packDir = File(storage.packsDir, KxedCryptoVerifier.validateSafeSegment(packId))
                packDir.deleteRecursively(); packDir.mkdirs()
                var reused = 0
                val nowMs = System.currentTimeMillis()
                val casAccess = stateJson.optJSONObject("casLastAccessMs") ?: JSONObject()
                if (!bundleBase64.isNullOrEmpty()) {
                    val zipBytes = android.util.Base64.decode(bundleBase64, android.util.Base64.DEFAULT)
                    KxedCryptoVerifier.verifySha256(zipBytes, packSha)
                    for ((path, bytes) in KxedCryptoVerifier.extractZipEntries(zipBytes)) {
                        val hash = KxedCryptoVerifier.sha256Hex(bytes)
                        val casFile = File(storage.casDir, hash)
                        if (casFile.exists()) reused += 1 else casFile.writeBytes(bytes)
                        casAccess.put(hash, nowMs)
                        File(packDir, path).apply { parentFile?.mkdirs(); casFile.copyTo(this, overwrite = true) }
                    }
                }
                File(packDir, "pack.json").writeText(packObj.toString(), Charsets.UTF_8)
                val installedPacks = stateJson.optJSONObject("installedPacks") ?: JSONObject()
                installedPacks.put(packId, JSONObject(packObj.toString()))
                stateJson.put("installedPacks", installedPacks).put("casLastAccessMs", casAccess)
                storage.saveState(stateJson)
                call.resolve(JSObject().put("installed", true).put("packId", packId).put("reusedCasFiles", reused))
            } catch (t: Throwable) {
                call.reject(t.message ?: "Pack installation failed", "pack_install_failed")
            }
        }
    }

    @PluginMethod
    fun getState(call: PluginCall) {
        ioExecutor.execute {
            val files = storage.casDir.listFiles()?.toList() ?: emptyList()
            val packs = stateJson.optJSONObject("installedPacks")?.keys()?.asSequence()?.toList()?.sorted() ?: emptyList()
            val ret = JSObject()
                .put("lifecycle", stateJson.optString("lifecycle", "idle"))
                .put("activeSlot", stateJson.optString("activeSlot", "builtin"))
                .put("activeBuild", stateJson.optLong("activeBuild", 0))
                .put("lastHealthySlot", stateJson.optString("lastHealthySlot", "builtin"))
                .put("lastHealthyBuild", stateJson.optLong("lastHealthyBuild", 0))
                .put("pendingConfirm", stateJson.optBoolean("pendingConfirm", false))
                .put("revocationSequence", stateJson.optLong("revocationSequence", 0))
                .put("blacklistedBuilds", stateJson.optJSONArray("blacklistedBuilds") ?: JSONArray())
                .put("casFileCount", files.size)
                .put("casTotalBytes", files.sumOf { it.length() })
                .put("installedPacks", JSONArray(packs))
            if (stateJson.has("stagedSlot")) ret.put("stagedSlot", stateJson.optString("stagedSlot"))
            if (stateJson.has("stagedBuild")) ret.put("stagedBuild", stateJson.optLong("stagedBuild"))
            call.resolve(ret)
        }
    }

    @PluginMethod
    fun openRuntimeUpdate(call: PluginCall) {
        val asset = call.getObject("platformAsset") ?: run { call.reject("Missing platformAsset", "invalid_runtime_asset"); return }
        val url = asset.optString("url")
        val expectedSha256 = asset.optString("sha256", "")
        if (url.isEmpty()) { call.reject("Missing runtime update URL", "invalid_runtime_asset"); return }
        if (!url.lowercase().endsWith(".apk") || expectedSha256.isEmpty()) {
            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            call.resolve(JSObject().put("action", "store_opened"))
            return
        }
        ioExecutor.execute {
            try {
                storage.apkDir.mkdirs()
                val apkBytes = storage.fetchBytes(url)
                KxedCryptoVerifier.verifySha256(apkBytes, expectedSha256)
                val apkFile = File(storage.apkDir, "kxed-runtime-update.apk").apply { writeBytes(apkBytes) }
                val apkUri = FileProvider.getUriForFile(context, "${context.packageName}.kxed.fileprovider", apkFile)
                val intent = Intent(Intent.ACTION_VIEW).setDataAndType(apkUri, "application/vnd.android.package-archive")
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
                context.startActivity(intent)
                call.resolve(JSObject().put("action", "apk_installer_launched"))
            } catch (t: Throwable) {
                call.reject(t.message ?: "APK update failed", "apk_update_failed")
            }
        }
    }

    private fun runCheckForUpdate(cfg: Config): JSObject {
        val updatesBase = "${cfg.baseUrl}/${cfg.deliveryPrefix}/updates/${cfg.appId}/${cfg.channel}"
        val manifestBytes = storage.fetchBytes("$updatesBase/latest.json")
        KxedCryptoVerifier.verifyEd25519(cfg.publicKeyBase64, manifestBytes, storage.fetchBytes("$updatesBase/latest.json.sig").toString(Charsets.UTF_8))
        val manifest = JSONObject(manifestBytes.toString(Charsets.UTF_8))
        stateJson.put("lifecycle", "revocation_check")

        val revocations = JSONObject(storage.fetchBytes("${cfg.baseUrl}/${cfg.deliveryPrefix}/revocations/${cfg.appId}/revocations.json").toString(Charsets.UTF_8))
        val revSeq = revocations.optLong("sequence", 0)
        if (revSeq < stateJson.optLong("revocationSequence", 0)) {
            stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
            return JSObject().put("status", "rejected").put("reason", "revocation_sequence_rollback")
        }
        stateJson.put("revocationSequence", revSeq)

        if (KxedUpdaterStorage.isRevoked(stateJson.optString("activeSha256", ""), stateJson.optString("activeKeyId", ""), revocations)) {
            performRollback("active_slot_revoked")
            return JSObject().put("status", "revoked_rollback").put("reason", "active_slot_revoked").put("build", stateJson.optInt("activeBuild", 0))
        }
        val installedPacks = stateJson.optJSONObject("installedPacks") ?: JSONObject()
        for (packId in installedPacks.keys().asSequence().toList()) {
            val pack = installedPacks.optJSONObject(packId) ?: continue
            if (KxedUpdaterStorage.isRevoked(pack.optString("sha256", ""), "", revocations)) {
                installedPacks.remove(packId)
                runCatching { KxedCryptoVerifier.validateSafeSegment(packId) }.getOrNull()?.let { File(storage.packsDir, it).deleteRecursively() }
            }
        }
        stateJson.put("installedPacks", installedPacks)

        val pkg = manifest.optJSONObject("package") ?: run {
            stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
            return JSObject().put("status", "up_to_date").put("build", stateJson.optInt("activeBuild", 0)).put("version", manifest.optString("version"))
        }
        val minRuntime = pkg.optString("minRuntime", "0.0.0")
        if (KxedUpdaterStorage.compareSemver(cfg.runtimeVersion, minRuntime) < 0) {
            stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
            val androidAsset = manifest.optJSONObject("platforms")?.optJSONObject("android")
            val info = JSObject().put("required", true).put("currentRuntime", cfg.runtimeVersion).put("minRuntime", minRuntime).put("platform", "android")
            if (androidAsset != null) info.put("storeUrl", androidAsset.optString("url")).put("asset", JSObject(androidAsset.toString()))
            notifyListeners("runtimeUpdateRequired", info)
            return JSObject().put("status", "runtime_update_required").put("runtimeUpdate", info)
        }
        val pkgSha = pkg.optString("sha256"); val pkgBuild = pkg.optLong("build", 0); val pkgKeyId = pkg.optString("releaseKeyId", "")
        if (KxedUpdaterStorage.isRevoked(pkgSha, pkgKeyId, revocations)) {
            KxedUpdaterStorage.addBlacklistedBuild(stateJson, pkgBuild); stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
            return JSObject().put("status", "rejected").put("reason", "candidate_package_revoked").put("build", pkgBuild)
        }
        if (KxedUpdaterStorage.isBlacklisted(stateJson, pkgBuild)) {
            stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
            return JSObject().put("status", "rejected").put("reason", "build_blacklisted").put("build", pkgBuild)
        }
        val activeBuild = stateJson.optLong("activeBuild", 0)
        if (pkgBuild <= activeBuild) {
            stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
            return JSObject().put("status", "up_to_date").put("build", activeBuild).put("version", manifest.optString("version"))
        }
        return storage.stageVerifiedBundle(stateJson, updatesBase, manifest, pkg, pkgSha, pkgBuild, pkgKeyId)
    }

    private fun armWatchdog() {
        disarmWatchdog()
        val runnable = Runnable { ioExecutor.execute { if (stateJson.optBoolean("pendingConfirm", false)) performRollback("notify_ready_timeout") } }
        watchdogRunnable = runnable
        mainHandler.postDelayed(runnable, config?.readyTimeoutMs ?: 10_000L)
    }

    private fun disarmWatchdog() {
        watchdogRunnable?.let { mainHandler.removeCallbacks(it) }; watchdogRunnable = null
    }

    private fun performRollback(reason: String) {
        disarmWatchdog(); stateJson.put("lifecycle", "rollback")
        val activeBuild = stateJson.optLong("activeBuild", 0)
        if (activeBuild > 0) KxedUpdaterStorage.addBlacklistedBuild(stateJson, activeBuild)
        stateJson.put("pendingConfirm", false)
        val lastHealthySlot = stateJson.optString("lastHealthySlot", "builtin")
        val targetSlot = if (lastHealthySlot == stateJson.optString("activeSlot", "builtin")) "builtin" else lastHealthySlot
        stateJson.put("activeSlot", targetSlot)
            .put("activeBuild", if (targetSlot == "builtin") 0L else stateJson.optLong("lastHealthyBuild", 0))
            .put("activeSha256", if (targetSlot == "builtin") "" else stateJson.optString("lastHealthySha256", ""))
            .put("lifecycle", "idle")
        storage.saveState(stateJson)
        val targetPath = if (targetSlot == "slot-a" || targetSlot == "slot-b") storage.slotDir(targetSlot).absolutePath else "public"
        mainHandler.post { applyBridgeBasePath(targetPath, clearHttpCache = true) }
        notifyListeners("updaterStateChanged", JSObject().put("lifecycle", "rollback").put("reason", reason).put("activeSlot", targetSlot).put("activeBuild", stateJson.optLong("activeBuild", 0)))
    }

    private fun applyBridgeBasePath(path: String, clearHttpCache: Boolean) {
        if (clearHttpCache) bridge?.webView?.clearCache(true)
        if (path == "public") bridge?.setServerAssetPath("public") else bridge?.setServerBasePath(path)
    }
}
