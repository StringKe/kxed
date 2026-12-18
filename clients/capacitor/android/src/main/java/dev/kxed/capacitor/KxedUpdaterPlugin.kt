package dev.kxed.capacitor

import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.util.Log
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
    ) {
        val updatesBase get() = "$baseUrl/$deliveryPrefix/updates/$appId/$channel"
        val revocationsUrl get() = "$baseUrl/$deliveryPrefix/revocations/$appId/revocations.json"
    }

    private var config: Config? = null
    private var watchdogRunnable: Runnable? = null
    private var stateJson = JSONObject()

    override fun load() {
        super.load()
        storage.ensureDirs()
        stateJson = storage.loadState()
        if (stateJson.optBoolean("pendingConfirm", false)) {
            runCatching { performRollback("boot_crash_before_notify_ready") }
                .onFailure { Log.e(TAG, "Boot rollback could not be persisted; it is retried on the next launch", it) }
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
        val baseUrl = call.getString("baseUrl")?.trimEnd('/')?.takeIf { KxedUpdaterTrust.isAllowedBaseUrl(it) }
        val appId = call.getString("appId")?.let { runCatching { KxedCryptoVerifier.validateSafeSegment(it) }.getOrNull() }
        val channel = call.getString("channel")?.let { runCatching { KxedCryptoVerifier.validateSafeSegment(it) }.getOrNull() }
        val publicKey = call.getString("publicKeyBase64")
        val runtimeVersion = call.getString("runtimeVersion")
        if (baseUrl.isNullOrEmpty() || appId.isNullOrEmpty() || channel.isNullOrEmpty() ||
            publicKey.isNullOrEmpty() || runtimeVersion.isNullOrEmpty()
        ) {
            call.reject("KxedUpdater.configure missing or unsafe fields (baseUrl must be https)", "invalid_config")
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
        runIo(call, "updater_check_failed") {
            stateJson.put("lifecycle", "checking")
            call.resolve(runCheckForUpdate(cfg))
        }
    }

    @PluginMethod
    fun applyStaged(call: PluginCall) {
        val clearHttpCache = call.getBoolean("clearHttpCache") ?: true
        runIo(call, "updater_apply_failed") {
            val nextSlot = stateJson.optString("stagedSlot", "")
            val nextBuild = stateJson.optLong("stagedBuild", -1)
            if (nextSlot.isEmpty() || nextBuild < 0) {
                call.resolve(JSObject().put("applied", false).put("activeSlot", stateJson.optString("activeSlot", "builtin")).put("build", stateJson.optLong("activeBuild", 0)))
                return@runIo
            }
            stateJson.put("activeSlot", nextSlot).put("activeBuild", nextBuild)
                .put("activeSha256", stateJson.optString("stagedSha256", ""))
                .put("activeKeyId", stateJson.optString("stagedKeyId", ""))
                .put("pendingConfirm", true).put("lifecycle", "pending_confirm")
            stateJson.remove("stagedSlot"); stateJson.remove("stagedBuild"); stateJson.remove("stagedSha256"); stateJson.remove("stagedKeyId")
            // The pending-confirm marker must be on disk before the switch, or a crash would skip the boot rollback.
            storage.saveState(stateJson)

            val path = storage.slotDir(nextSlot).absolutePath
            mainHandler.post { applyBridgeBasePath(path, clearHttpCache) }
            armWatchdog()
            call.resolve(JSObject().put("applied", true).put("activeSlot", nextSlot).put("build", nextBuild))
        }
    }

    @PluginMethod
    fun notifyReady(call: PluginCall) {
        runIo(call, "updater_state_write_failed") {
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
        runIo(call, "updater_state_write_failed") {
            val (evicted, freedBytes, remainingBytes) = storage.cleanupCasLru(stateJson, maxBytes)
            storage.saveState(stateJson)
            call.resolve(JSObject().put("evictedHashes", evicted).put("freedBytes", freedBytes).put("remainingBytes", remainingBytes))
        }
    }

    /** Fetches `packs/<packId>/pack.json` and its signature itself; JS only names the pack. */
    @PluginMethod
    fun installPack(call: PluginCall) {
        val cfg = config ?: run { call.reject("KxedUpdater is not configured", "updater_unconfigured"); return }
        val packId = call.getString("packId")?.let { runCatching { KxedCryptoVerifier.validateSafeSegment(it) }.getOrNull() }
            ?: run { call.reject("Missing or unsafe packId", "invalid_pack"); return }
        runIo(call, "pack_install_failed") {
            val packBase = "${cfg.updatesBase}/packs/$packId"
            val packBytes = storage.fetchBytes("$packBase/pack.json", KxedUpdaterTrust.MAX_DOCUMENT_BYTES)
            val packSig = storage.fetchBytes("$packBase/pack.json.sig", KxedUpdaterTrust.MAX_SIGNATURE_BYTES).toString(Charsets.UTF_8)
            KxedCryptoVerifier.verifyEd25519(cfg.publicKeyBase64, packBytes, packSig)
            val pack = JSONObject(packBytes.toString(Charsets.UTF_8))
            if (pack.optString("id") != packId) { call.reject("pack.json describes another pack", "invalid_pack"); return@runIo }
            val revocations = when (val check = loadRevocations(cfg)) {
                is KxedUpdaterTrust.RevocationCheck.Rejected -> { call.reject(check.reason, check.reason); return@runIo }
                is KxedUpdaterTrust.RevocationCheck.Accepted -> check.list
            }
            KxedUpdaterTrust.recordVerifiedRevocations(stateJson, revocations)
            if (KxedUpdaterTrust.isPackRevoked(packId, pack.optString("sha256"), pack.optString("releaseKeyId"), revocations)) {
                call.reject("Pack $packId is revoked", "pack_revoked"); return@runIo
            }
            val minShellBuild = pack.optLong("minShellBuild", 0)
            if (stateJson.optLong("activeBuild", 0) < minShellBuild) {
                call.reject("Pack $packId requires shell build >= $minShellBuild", "pack_min_shell_mismatch"); return@runIo
            }
            val reused = storage.installVerifiedPack(stateJson, packBase, packBytes, pack)
            storage.saveState(stateJson)
            call.resolve(JSObject().put("installed", true).put("packId", packId).put("reusedCasFiles", reused))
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
                .put("revocationSequence", KxedUpdaterTrust.verifiedRevocationSequence(stateJson) ?: 0L)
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
        val maxBytes = asset.optLong("size_bytes", 0).takeIf { it > 0 } ?: KxedUpdaterTrust.MAX_APK_BYTES
        ioExecutor.execute {
            try {
                storage.apkDir.mkdirs()
                val apkBytes = storage.fetchBytes(url, maxBytes)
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

    /** Runs on the IO thread; on any failure the in-memory state is reloaded so it never drifts from disk. */
    private fun runIo(call: PluginCall, code: String, block: () -> Unit) {
        ioExecutor.execute {
            try {
                block()
            } catch (t: Throwable) {
                stateJson = storage.loadState()
                call.reject(t.message ?: code, code)
            }
        }
    }

    private fun loadRevocations(cfg: Config): KxedUpdaterTrust.RevocationCheck {
        val bytes = storage.fetchOptional(cfg.revocationsUrl, KxedUpdaterTrust.MAX_DOCUMENT_BYTES)
        val sig = bytes?.let { storage.fetchOptional("${cfg.revocationsUrl}.sig", KxedUpdaterTrust.MAX_SIGNATURE_BYTES) }
        val last = KxedUpdaterTrust.verifiedRevocationSequence(stateJson)
        return KxedUpdaterTrust.verifyRevocations(cfg.publicKeyBase64, cfg.appId, bytes, sig?.toString(Charsets.UTF_8), last)
    }

    private fun idleResult(result: JSObject): JSObject {
        stateJson.put("lifecycle", "idle"); storage.saveState(stateJson)
        return result
    }

    private fun runCheckForUpdate(cfg: Config): JSObject {
        val updatesBase = cfg.updatesBase
        val manifestBytes = storage.fetchBytes("$updatesBase/latest.json", KxedUpdaterTrust.MAX_DOCUMENT_BYTES)
        val manifestSig = storage.fetchBytes("$updatesBase/latest.json.sig", KxedUpdaterTrust.MAX_SIGNATURE_BYTES)
        KxedCryptoVerifier.verifyEd25519(cfg.publicKeyBase64, manifestBytes, manifestSig.toString(Charsets.UTF_8))
        val manifest = JSONObject(manifestBytes.toString(Charsets.UTF_8))
        stateJson.put("lifecycle", "revocation_check")

        val revocations = when (val check = loadRevocations(cfg)) {
            is KxedUpdaterTrust.RevocationCheck.Rejected -> return idleResult(JSObject().put("status", "rejected").put("reason", check.reason))
            is KxedUpdaterTrust.RevocationCheck.Accepted -> check.list
        }
        KxedUpdaterTrust.recordVerifiedRevocations(stateJson, revocations)

        if (KxedUpdaterTrust.isRevoked(stateJson.optString("activeSha256", ""), stateJson.optString("activeKeyId", ""), revocations)) {
            performRollback("active_slot_revoked")
            return JSObject().put("status", "revoked_rollback").put("reason", "active_slot_revoked").put("build", stateJson.optInt("activeBuild", 0))
        }
        val installedPacks = stateJson.optJSONObject("installedPacks") ?: JSONObject()
        for (packId in installedPacks.keys().asSequence().toList()) {
            val pack = installedPacks.optJSONObject(packId) ?: continue
            if (KxedUpdaterTrust.isPackRevoked(packId, pack.optString("sha256", ""), pack.optString("releaseKeyId", ""), revocations)) {
                installedPacks.remove(packId)
                runCatching { KxedCryptoVerifier.validateSafeSegment(packId) }.getOrNull()?.let { File(storage.packsDir, it).deleteRecursively() }
            }
        }
        stateJson.put("installedPacks", installedPacks)

        val pkg = manifest.optJSONObject("package")
            ?: return idleResult(JSObject().put("status", "up_to_date").put("build", stateJson.optInt("activeBuild", 0)).put("version", manifest.optString("version")))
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
        if (KxedUpdaterTrust.isRevoked(pkgSha, pkgKeyId, revocations)) {
            KxedUpdaterStorage.addBlacklistedBuild(stateJson, pkgBuild)
            return idleResult(JSObject().put("status", "rejected").put("reason", "candidate_package_revoked").put("build", pkgBuild))
        }
        if (KxedUpdaterStorage.isBlacklisted(stateJson, pkgBuild)) {
            return idleResult(JSObject().put("status", "rejected").put("reason", "build_blacklisted").put("build", pkgBuild))
        }
        val activeBuild = stateJson.optLong("activeBuild", 0)
        if (pkgBuild <= activeBuild) {
            return idleResult(JSObject().put("status", "up_to_date").put("build", activeBuild).put("version", manifest.optString("version")))
        }
        return storage.stageVerifiedBundle(stateJson, updatesBase, manifest, pkg, pkgSha, pkgBuild, pkgKeyId)
    }

    private fun armWatchdog() {
        disarmWatchdog()
        val runnable = Runnable {
            ioExecutor.execute {
                if (!stateJson.optBoolean("pendingConfirm", false)) return@execute
                runCatching { performRollback("notify_ready_timeout") }
                    .onFailure { Log.e(TAG, "Watchdog rollback could not be persisted; the boot check retries it", it) }
            }
        }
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

    private companion object {
        const val TAG = "KxedUpdater"
    }
}
