package dev.kxed.capacitor

import android.content.Context
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.util.concurrent.TimeUnit

internal class KxedUpdaterStorage(context: Context) {
    val httpClient: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(60, TimeUnit.SECONDS)
            .build()
    }

    val rootDir: File = File(context.filesDir, "kxed-updater")
    val casDir: File = File(rootDir, "assets-cas")
    val packsDir: File = File(rootDir, "packs")
    val apkDir: File = File(rootDir, "apk")
    val stateFile: File = File(rootDir, "state.json")
    fun slotDir(slot: String): File = File(rootDir, slot)

    fun ensureDirs() {
        rootDir.mkdirs()
        casDir.mkdirs()
        packsDir.mkdirs()
        apkDir.mkdirs()
        slotDir("slot-a").mkdirs()
        slotDir("slot-b").mkdirs()
    }

    fun loadState(): JSONObject {
        if (!stateFile.exists()) return JSONObject()
        return runCatching { JSONObject(stateFile.readText(Charsets.UTF_8)) }.getOrElse { JSONObject() }
    }

    /** Throws on failure: callers must not act (switch slots, resolve calls) on state that never reached disk. */
    fun saveState(stateJson: JSONObject) {
        // Write-then-rename so a crash mid-write cannot leave a truncated file that loads as an empty state.
        val tmp = File(rootDir, "state.json.tmp")
        tmp.writeText(stateJson.toString(), Charsets.UTF_8)
        if (!tmp.renameTo(stateFile)) throw IOException("Failed to persist updater state to $stateFile")
    }

    fun fetchBytes(url: String, maxBytes: Long): ByteArray =
        fetchOptional(url, maxBytes) ?: throw IllegalStateException("HTTP 404 fetching $url")

    /** Returns null on HTTP 404 and refuses bodies above `maxBytes` before buffering them. */
    fun fetchOptional(url: String, maxBytes: Long): ByteArray? {
        val req = Request.Builder().url(url).get().build()
        httpClient.newCall(req).execute().use { resp ->
            if (resp.code == 404) return null
            if (!resp.isSuccessful) throw IllegalStateException("HTTP ${resp.code} fetching $url")
            val source = resp.body?.source() ?: return ByteArray(0)
            if (source.request(maxBytes + 1)) throw SecurityException("Response from $url exceeds $maxBytes bytes")
            return source.readByteArray()
        }
    }

    fun collectProtectedHashes(stateJson: JSONObject): Set<String> {
        val hashes = mutableSetOf<String>()
        for (slot in listOf(stateJson.optString("activeSlot"), stateJson.optString("lastHealthySlot"))) {
            if (slot != "slot-a" && slot != "slot-b") continue
            val manifestFile = File(slotDir(slot), "asset-manifest.json")
            if (!manifestFile.exists()) continue
            val manifest = runCatching { JSONObject(manifestFile.readText(Charsets.UTF_8)) }.getOrNull() ?: continue
            val files = manifest.optJSONArray("files") ?: continue
            for (i in 0 until files.length()) {
                hashes.add(files.getJSONObject(i).getString("sha256").lowercase())
            }
        }
        return hashes
    }

    fun cleanupCasLru(stateJson: JSONObject, maxBytes: Long): Triple<JSArray, Long, Long> {
        val protected = collectProtectedHashes(stateJson)
        val packProtected = mutableSetOf<String>()
        val installedPacks = stateJson.optJSONObject("installedPacks") ?: JSONObject()
        for (packId in installedPacks.keys()) {
            val files = installedPacks.optJSONObject(packId)?.optJSONArray("files") ?: continue
            for (i in 0 until files.length()) {
                packProtected.add(files.getJSONObject(i).getString("sha256").lowercase())
            }
        }
        val casAccess = stateJson.optJSONObject("casLastAccessMs") ?: JSONObject()
        data class CasItem(val hash: String, val file: File, val size: Long, val accessMs: Long)
        val items = (casDir.listFiles()?.toList() ?: emptyList()).map { file ->
            val hash = file.name.lowercase()
            CasItem(hash, file, file.length(), casAccess.optLong(hash, 0L))
        }
        var totalBytes = items.sumOf { it.size }
        val evicted = JSArray()
        var freedBytes = 0L
        val evictedSet = mutableSetOf<String>()

        for (item in items) {
            if (!protected.contains(item.hash) && !packProtected.contains(item.hash) && item.file.delete()) {
                casAccess.remove(item.hash); evicted.put(item.hash); evictedSet.add(item.hash)
                freedBytes += item.size; totalBytes -= item.size
            }
        }
        if (totalBytes > maxBytes) {
            for (item in items.filter { !evictedSet.contains(it.hash) && !protected.contains(it.hash) }.sortedBy { it.accessMs }) {
                if (totalBytes <= maxBytes) break
                if (item.file.delete()) {
                    casAccess.remove(item.hash); evicted.put(item.hash)
                    freedBytes += item.size; totalBytes -= item.size
                }
            }
        }
        stateJson.put("casLastAccessMs", casAccess)
        return Triple(evicted, freedBytes, totalBytes.coerceAtLeast(0L))
    }

    fun stageVerifiedBundle(
        stateJson: JSONObject,
        updatesBase: String,
        manifest: JSONObject,
        pkg: JSONObject,
        pkgSha: String,
        pkgBuild: Long,
        pkgKeyId: String
    ): JSObject {
        stateJson.put("lifecycle", "downloading_bundle"); saveState(stateJson)
        // The signed `size` is the exact bundle length, so nothing larger is worth reading.
        val pkgSize = pkg.optLong("size", 0)
        val bundleBytes = fetchBytes(resolveUrl(updatesBase, pkg.optString("url")), pkgSize)
        KxedCryptoVerifier.verifySha256(bundleBytes, pkgSha)
        val entries = KxedCryptoVerifier.extractZipEntries(bundleBytes)
        if (entries.keys.any { it == "sw.js" || it.endsWith("/sw.js") }) {
            stateJson.put("lifecycle", "idle"); saveState(stateJson)
            return JSObject().put("status", "rejected").put("reason", "forbidden_service_worker_in_native_bundle")
        }
        val targetSlot = if (stateJson.optString("activeSlot", "builtin") == "slot-a") "slot-b" else "slot-a"
        val targetDir = slotDir(targetSlot).apply { deleteRecursively(); mkdirs() }
        var downloadedBytes = 0L; var reusedCasFiles = 0
        val nowMs = System.currentTimeMillis()
        val casAccess = stateJson.optJSONObject("casLastAccessMs") ?: JSONObject()

        entries["asset-manifest.json"]?.let { manifestBytes ->
            val files = JSONObject(manifestBytes.toString(Charsets.UTF_8)).optJSONArray("files") ?: JSONArray()
            for (i in 0 until files.length()) {
                val entry = files.getJSONObject(i)
                val safePath = KxedCryptoVerifier.validateSafeRelativePath(entry.getString("path"))
                val hash = entry.getString("sha256").lowercase()
                val casFile = File(casDir, hash)
                if (casFile.exists() && KxedCryptoVerifier.sha256Hex(casFile.readBytes()) == hash) reusedCasFiles += 1
                else {
                    // `package.sha256` covers the whole zip and the publisher packs every listed file into it;
                    // the delivery server has no per-digest asset route, so a missing entry is a broken bundle.
                    val bytes = entries[safePath] ?: throw IOException("Bundle is missing $safePath listed in asset-manifest.json")
                    KxedCryptoVerifier.verifySha256(bytes, hash); casFile.writeBytes(bytes); downloadedBytes += bytes.size
                }
                casAccess.put(hash, nowMs)
                File(targetDir, safePath).apply { parentFile?.mkdirs(); casFile.copyTo(this, overwrite = true) }
            }
        }
        for ((path, bytes) in entries) {
            val dest = File(targetDir, path)
            if (dest.exists()) continue
            val hash = KxedCryptoVerifier.sha256Hex(bytes)
            val casFile = File(casDir, hash)
            if (casFile.exists()) reusedCasFiles += 1 else { casFile.writeBytes(bytes); downloadedBytes += bytes.size }
            casAccess.put(hash, nowMs)
            dest.parentFile?.mkdirs(); casFile.copyTo(dest, overwrite = true)
        }
        stateJson.put("casLastAccessMs", casAccess).put("stagedSlot", targetSlot).put("stagedBuild", pkgBuild)
            .put("stagedSha256", pkgSha).put("stagedKeyId", pkgKeyId).put("lifecycle", "staged_slot")
        saveState(stateJson)
        return JSObject().put("status", "staged").put("build", pkgBuild).put("version", manifest.optString("version"))
            .put("slot", targetSlot).put("downloadedBytes", downloadedBytes).put("reusedCasFiles", reusedCasFiles)
    }

    // Installs a pack from its verified `pack.json`: the zip comes from the signed `url`, must match the signed
    // `sha256` and `size`, and the verified bytes are what the sub WebView later reads permissions from.
    fun installVerifiedPack(stateJson: JSONObject, packBase: String, packJsonBytes: ByteArray, pack: JSONObject): Int {
        val packId = KxedCryptoVerifier.validateSafeSegment(pack.getString("id"))
        val zipBytes = fetchBytes(resolveUrl(packBase, pack.getString("url")), pack.optLong("size", 0))
        KxedCryptoVerifier.verifySha256(zipBytes, pack.getString("sha256"))
        val entries = KxedCryptoVerifier.extractZipEntries(zipBytes)
        val packDir = File(packsDir, packId).apply { deleteRecursively(); mkdirs() }
        val nowMs = System.currentTimeMillis()
        val casAccess = stateJson.optJSONObject("casLastAccessMs") ?: JSONObject()
        val files = JSONArray()
        var reused = 0
        for ((path, bytes) in entries) {
            val hash = KxedCryptoVerifier.sha256Hex(bytes)
            val casFile = File(casDir, hash)
            if (casFile.exists()) reused += 1 else casFile.writeBytes(bytes)
            casAccess.put(hash, nowMs)
            File(packDir, path).apply { parentFile?.mkdirs(); casFile.copyTo(this, overwrite = true) }
            files.put(JSONObject().put("path", path).put("sha256", hash))
        }
        File(packDir, "pack.json").writeBytes(packJsonBytes)
        val installedPacks = stateJson.optJSONObject("installedPacks") ?: JSONObject()
        // `files` keeps the pack's CAS entries out of `cleanupCasLru` while the pack stays installed.
        installedPacks.put(packId, JSONObject(pack.toString()).put("files", files))
        stateJson.put("installedPacks", installedPacks).put("casLastAccessMs", casAccess)
        return reused
    }

    companion object {
        /** Delivery URLs in manifests are relative to the document that names them. */
        fun resolveUrl(base: String, raw: String): String =
            if (raw.startsWith("https://") || raw.startsWith("http://")) raw else "$base/${raw.trimStart('/')}"

        fun addBlacklistedBuild(stateJson: JSONObject, build: Long) {
            val arr = stateJson.optJSONArray("blacklistedBuilds") ?: JSONArray()
            for (i in 0 until arr.length()) {
                if (arr.optLong(i) == build) return
            }
            arr.put(build)
            stateJson.put("blacklistedBuilds", arr)
        }

        fun isBlacklisted(stateJson: JSONObject, build: Long): Boolean {
            val arr = stateJson.optJSONArray("blacklistedBuilds") ?: return false
            for (i in 0 until arr.length()) {
                if (arr.optLong(i) == build) return true
            }
            return false
        }

        fun compareSemver(a: String, b: String): Int {
            fun parse(v: String): List<Int> =
                v.trim().removePrefix("v").substringBefore("-").split(".").map { it.toIntOrNull() ?: 0 }
            val pa = parse(a)
            val pb = parse(b)
            for (i in 0 until maxOf(pa.size, pb.size, 3)) {
                val va = pa.getOrElse(i) { 0 }
                val vb = pb.getOrElse(i) { 0 }
                if (va < vb) return -1
                if (va > vb) return 1
            }
            return 0
        }
    }
}
