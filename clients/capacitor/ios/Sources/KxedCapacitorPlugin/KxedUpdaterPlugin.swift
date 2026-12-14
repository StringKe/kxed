import Foundation
#if canImport(UIKit)
import UIKit
#endif
#if canImport(WebKit)
import WebKit
#endif
#if canImport(Capacitor)
import Capacitor
#endif

@objc(KxedUpdaterPlugin)
public final class KxedUpdaterPlugin: CAPPlugin, CAPBridgedPlugin {
    public let identifier = "KxedUpdaterPlugin"
    public let jsName = "KxedUpdater"
    public let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "configure", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "checkForUpdate", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "applyStaged", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "notifyReady", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "cleanupLru", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "installPack", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "getState", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "openRuntimeUpdate", returnType: CAPPluginReturnPromise),
    ]

    private let ioQueue = DispatchQueue(label: "dev.kxed.capacitor.updater.io")
    private let storage = KxedUpdaterStorage()
    private var config: KxedUpdaterConfig?
    private var state = KxedUpdaterPersistedState()
    private var watchdogWorkItem: DispatchWorkItem?

    override public func load() {
        super.load()
        ioQueue.sync {
            storage.ensureDirectories()
            state = storage.loadState()
            if state.pendingConfirm {
                performRollbackLocked(reason: "boot_crash_before_notify_ready")
            } else if state.activeSlot == "slot-a" || state.activeSlot == "slot-b" {
                let targetPath = storage.slotDir(state.activeSlot).path
                DispatchQueue.main.async { [weak self] in self?.applyBridgeBasePath(targetPath, clearHttpCache: false) }
            }
        }
    }

    @objc public func configure(_ call: CAPPluginCall) {
        guard let rawBase = call.getString("baseUrl"), let baseUrl = URL(string: rawBase),
              let appId = call.getString("appId").flatMap({ try? KxedCryptoVerifier.validateSafeSegment($0) }),
              let channel = call.getString("channel").flatMap({ try? KxedCryptoVerifier.validateSafeSegment($0) }),
              let publicKey = call.getString("publicKeyBase64"), !publicKey.isEmpty,
              let runtimeVersion = call.getString("runtimeVersion"), !runtimeVersion.isEmpty
        else {
            kxedRejectError(call, status: 400, code: "invalid_config", message: "KxedUpdater.configure missing or unsafe fields")
            return
        }
        let timeoutMs = call.getInt("readyTimeoutMs") ?? 10_000
        let prefix = (call.getString("deliveryPrefix") ?? "/_delivery").trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        ioQueue.sync {
            storage.ensureDirectories()
            self.config = KxedUpdaterConfig(
                baseUrl: baseUrl, appId: appId, channel: channel,
                publicKeyBase64: publicKey, runtimeVersion: runtimeVersion,
                readyTimeoutMs: max(1_000, timeoutMs), deliveryPrefix: prefix
            )
        }
        call.resolve()
    }

    @objc public func checkForUpdate(_ call: CAPPluginCall) {
        let cfg = ioQueue.sync { self.config }
        guard let cfg else {
            kxedRejectError(call, status: 500, code: "updater_unconfigured", message: "KxedUpdater is not configured")
            return
        }
        ioQueue.async { [weak self] in
            guard let self else { return }
            self.state.lifecycle = "checking"
            self.storage.persistState(self.state)
            do {
                let result = try self.runCheckForUpdateLocked(cfg: cfg)
                call.resolve(result)
            } catch {
                self.state.lifecycle = "idle"
                self.storage.persistState(self.state)
                kxedRejectError(call, status: 500, code: "updater_check_failed", message: error.localizedDescription)
            }
        }
    }

    @objc public func applyStaged(_ call: CAPPluginCall) {
        let clearHttpCache = call.getBool("clearHttpCache") ?? true
        ioQueue.async { [weak self] in
            guard let self else { return }
            guard let nextSlot = self.state.stagedSlot, let nextBuild = self.state.stagedBuild else {
                call.resolve(["applied": false, "activeSlot": self.state.activeSlot, "build": Int(self.state.activeBuild)])
                return
            }
            self.state.activeSlot = nextSlot
            self.state.activeBuild = nextBuild
            self.state.activeSha256 = self.state.stagedSha256
            self.state.activeKeyId = self.state.stagedKeyId
            self.state.stagedSlot = nil
            self.state.stagedBuild = nil
            self.state.stagedSha256 = nil
            self.state.stagedKeyId = nil
            self.state.pendingConfirm = true
            self.state.lifecycle = "pending_confirm"
            self.storage.persistState(self.state)

            let slotPath = self.storage.slotDir(nextSlot).path
            DispatchQueue.main.async { [weak self] in self?.applyBridgeBasePath(slotPath, clearHttpCache: clearHttpCache) }
            self.armWatchdogLocked()
            call.resolve(["applied": true, "activeSlot": nextSlot, "build": Int(nextBuild)])
        }
    }

    @objc public func notifyReady(_ call: CAPPluginCall) {
        ioQueue.async { [weak self] in
            guard let self else { return }
            self.watchdogWorkItem?.cancel()
            self.watchdogWorkItem = nil
            if self.state.pendingConfirm {
                self.state.pendingConfirm = false
                self.state.lastHealthySlot = self.state.activeSlot
                self.state.lastHealthyBuild = self.state.activeBuild
                self.state.lastHealthySha256 = self.state.activeSha256
            }
            self.state.lifecycle = "healthy"
            self.storage.persistState(self.state)
            call.resolve(["confirmed": true, "activeSlot": self.state.activeSlot, "build": Int(self.state.activeBuild)])
        }
    }

    @objc public func cleanupLru(_ call: CAPPluginCall) {
        let maxBytes = max(0, call.getInt("maxBytes") ?? 64 * 1024 * 1024)
        ioQueue.async { [weak self] in
            guard let self else { return }
            let res = self.storage.cleanupCasLru(state: &self.state, maxBytes: maxBytes)
            self.storage.persistState(self.state)
            call.resolve(["evictedHashes": res.evicted, "freedBytes": res.freedBytes, "remainingBytes": res.remainingBytes])
        }
    }

    @objc public func installPack(_ call: CAPPluginCall) {
        guard let packObj = call.getObject("pack"),
              let jsonData = try? JSONSerialization.data(withJSONObject: packObj),
              let pack = try? JSONDecoder().decode(KxedPackManifest.self, from: jsonData)
        else {
            kxedRejectError(call, status: 400, code: "invalid_pack", message: "Missing or invalid PackManifest")
            return
        }
        let bundleBase64 = call.getString("bundleBytesBase64")
        ioQueue.async { [weak self] in
            guard let self else { return }
            guard self.state.activeBuild >= pack.minShellBuild else {
                kxedRejectError(call, status: 409, code: "pack_min_shell_mismatch", message: "Pack \(pack.id) requires shell build >= \(pack.minShellBuild)")
                return
            }
            do {
                let safePackId = try KxedCryptoVerifier.validateSafeSegment(pack.id)
                let packDir = self.storage.packsDir.appendingPathComponent(safePackId, isDirectory: true)
                try? self.storage.fm.removeItem(at: packDir)
                try self.storage.fm.createDirectory(at: packDir, withIntermediateDirectories: true)
                var reused = 0
                let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
                if let bundleBase64, let zipData = Data(base64Encoded: bundleBase64) {
                    try KxedCryptoVerifier.verifySha256(zipData, expectedHex: pack.sha256)
                    for (rawPath, fileData) in try KxedCryptoVerifier.extractZipEntries(from: zipData) {
                        let safePath = try KxedCryptoVerifier.validateSafeRelativePath(rawPath)
                        let hash = KxedCryptoVerifier.sha256Hex(fileData)
                        let casPath = self.storage.casDir.appendingPathComponent(hash)
                        if self.storage.fm.fileExists(atPath: casPath.path) { reused += 1 }
                        else { try fileData.write(to: casPath, options: .atomic) }
                        self.state.casLastAccessMs[hash] = nowMs
                        try self.storage.linkOrCopyFromCas(casFile: casPath, destination: packDir.appendingPathComponent(safePath))
                    }
                }
                try JSONEncoder().encode(pack).write(to: packDir.appendingPathComponent("pack.json"), options: .atomic)
                self.state.installedPacks[pack.id] = pack
                self.storage.persistState(self.state)
                call.resolve(["installed": true, "packId": pack.id, "reusedCasFiles": reused])
            } catch {
                kxedRejectError(call, status: 500, code: "pack_install_failed", message: error.localizedDescription)
            }
        }
    }

    @objc public func getState(_ call: CAPPluginCall) {
        ioQueue.async { [weak self] in
            guard let self else { return }
            let files = (try? self.storage.fm.contentsOfDirectory(at: self.storage.casDir, includingPropertiesForKeys: [.fileSizeKey])) ?? []
            let totalBytes = files.reduce(0) { $0 + ((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0) }
            var payload: [String: Any] = [
                "lifecycle": self.state.lifecycle,
                "activeSlot": self.state.activeSlot,
                "activeBuild": Int(self.state.activeBuild),
                "lastHealthySlot": self.state.lastHealthySlot,
                "lastHealthyBuild": Int(self.state.lastHealthyBuild),
                "pendingConfirm": self.state.pendingConfirm,
                "revocationSequence": Int(self.state.revocationSequence),
                "blacklistedBuilds": self.state.blacklistedBuilds.map { Int($0) },
                "casFileCount": files.count,
                "casTotalBytes": totalBytes,
                "installedPacks": Array(self.state.installedPacks.keys).sorted(),
            ]
            if let stagedSlot = self.state.stagedSlot { payload["stagedSlot"] = stagedSlot }
            if let stagedBuild = self.state.stagedBuild { payload["stagedBuild"] = Int(stagedBuild) }
            call.resolve(payload)
        }
    }

    @objc public func openRuntimeUpdate(_ call: CAPPluginCall) {
        guard let assetObj = call.getObject("platformAsset"),
              let rawUrl = assetObj["url"] as? String,
              let url = URL(string: rawUrl),
              let scheme = url.scheme?.lowercased(),
              scheme == "https" || scheme == "itms-apps"
        else {
            kxedRejectError(call, status: 400, code: "invalid_store_url", message: "iOS runtime updates must use an https:// or itms-apps:// App Store URL (App Store 2.5.2)")
            return
        }
        #if canImport(UIKit)
        DispatchQueue.main.async {
            UIApplication.shared.open(url, options: [:]) { opened in
                if opened { call.resolve(["action": "store_opened"]) }
                else { kxedRejectError(call, status: 500, code: "store_open_failed", message: "Failed to open App Store URL") }
            }
        }
        #else
        call.resolve(["action": "store_opened"])
        #endif
    }

    private func runCheckForUpdateLocked(cfg: KxedUpdaterConfig) throws -> [String: Any] {
        let updatesBase = cfg.baseUrl.appendingPathComponent(cfg.deliveryPrefix)
            .appendingPathComponent("updates").appendingPathComponent(cfg.appId).appendingPathComponent(cfg.channel)
        let manifestData = try storage.fetchSync(url: updatesBase.appendingPathComponent("latest.json"))
        let sigData = try storage.fetchSync(url: updatesBase.appendingPathComponent("latest.json.sig"))
        guard let sigString = String(data: sigData, encoding: .utf8) else {
            state.lifecycle = "idle"; storage.persistState(state)
            return ["status": "rejected", "reason": "invalid_signature_encoding"]
        }
        try KxedCryptoVerifier.verifyEd25519(publicKeyBase64: cfg.publicKeyBase64, payload: manifestData, signatureBase64: sigString)
        let manifest = try JSONDecoder().decode(KxedDeliveryManifest.self, from: manifestData)

        state.lifecycle = "revocation_check"
        let revUrl = cfg.baseUrl.appendingPathComponent(cfg.deliveryPrefix).appendingPathComponent("revocations").appendingPathComponent(cfg.appId).appendingPathComponent("revocations.json")
        let revocations = try JSONDecoder().decode(KxedRevocationList.self, from: try storage.fetchSync(url: revUrl))
        if revocations.sequence < state.revocationSequence {
            state.lifecycle = "idle"; storage.persistState(state)
            return ["status": "rejected", "reason": "revocation_sequence_rollback"]
        }
        state.revocationSequence = revocations.sequence

        if storage.isRevoked(sha256: state.activeSha256, keyId: state.activeKeyId, list: revocations) {
            performRollbackLocked(reason: "active_slot_revoked")
            return ["status": "revoked_rollback", "reason": "active_slot_revoked", "build": Int(state.activeBuild)]
        }
        for (packId, pack) in state.installedPacks where storage.isRevoked(sha256: pack.sha256, keyId: nil, list: revocations) {
            state.installedPacks.removeValue(forKey: packId)
            if let safePackId = try? KxedCryptoVerifier.validateSafeSegment(packId) {
                try? storage.fm.removeItem(at: storage.packsDir.appendingPathComponent(safePackId, isDirectory: true))
            }
        }
        guard let pkg = manifest.package else {
            state.lifecycle = "idle"; storage.persistState(state)
            return ["status": "up_to_date", "build": Int(state.activeBuild), "version": manifest.version]
        }
        if KxedUpdaterStorage.compareSemver(cfg.runtimeVersion, pkg.minRuntime) < 0 {
            state.lifecycle = "idle"; storage.persistState(state)
            var info: [String: Any] = ["required": true, "currentRuntime": cfg.runtimeVersion, "minRuntime": pkg.minRuntime, "platform": "ios"]
            if let url = manifest.platforms?["ios"]?.url { info["storeUrl"] = url }
            notifyListeners("runtimeUpdateRequired", data: info)
            return ["status": "runtime_update_required", "runtimeUpdate": info]
        }
        if storage.isRevoked(sha256: pkg.sha256, keyId: pkg.releaseKeyId, list: revocations) {
            if !state.blacklistedBuilds.contains(pkg.build) { state.blacklistedBuilds.append(pkg.build) }
            state.lifecycle = "idle"; storage.persistState(state)
            return ["status": "rejected", "reason": "candidate_package_revoked", "build": Int(pkg.build)]
        }
        if state.blacklistedBuilds.contains(pkg.build) {
            state.lifecycle = "idle"; storage.persistState(state)
            return ["status": "rejected", "reason": "build_blacklisted", "build": Int(pkg.build)]
        }
        if pkg.build <= state.activeBuild {
            state.lifecycle = "idle"; storage.persistState(state)
            return ["status": "up_to_date", "build": Int(state.activeBuild), "version": manifest.version]
        }
        return try storage.stageVerifiedBundle(state: &state, updatesBase: updatesBase, manifest: manifest, pkg: pkg)
    }

    private func armWatchdogLocked() {
        watchdogWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.ioQueue.async {
                if self?.state.pendingConfirm == true { self?.performRollbackLocked(reason: "notify_ready_timeout") }
            }
        }
        watchdogWorkItem = item
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + .milliseconds(config?.readyTimeoutMs ?? 10_000), execute: item)
    }

    private func performRollbackLocked(reason: String) {
        watchdogWorkItem?.cancel(); watchdogWorkItem = nil; state.lifecycle = "rollback"
        if state.activeBuild > 0 && !state.blacklistedBuilds.contains(state.activeBuild) { state.blacklistedBuilds.append(state.activeBuild) }
        state.pendingConfirm = false
        let targetSlot = (state.lastHealthySlot == state.activeSlot) ? "builtin" : state.lastHealthySlot
        state.activeSlot = targetSlot
        state.activeBuild = (targetSlot == "builtin") ? 0 : state.lastHealthyBuild
        state.activeSha256 = (targetSlot == "builtin") ? nil : state.lastHealthySha256
        state.lifecycle = "idle"; storage.persistState(state)
        let basePath = (targetSlot == "slot-a" || targetSlot == "slot-b") ? storage.slotDir(targetSlot).path : Bundle.main.resourceURL?.appendingPathComponent("public").path
        if let basePath { DispatchQueue.main.async { [weak self] in self?.applyBridgeBasePath(basePath, clearHttpCache: true) } }
        notifyListeners("updaterStateChanged", data: ["lifecycle": "rollback", "reason": reason, "activeSlot": state.activeSlot, "activeBuild": Int(state.activeBuild)])
    }

    private func applyBridgeBasePath(_ path: String, clearHttpCache: Bool) {
        #if canImport(WebKit)
        if clearHttpCache, let webView = bridge?.webView {
            webView.configuration.websiteDataStore.removeData(ofTypes: [WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache], modifiedSince: .distantPast) {}
        }
        #endif
        #if canImport(UIKit)
        if let capVc = bridge?.viewController as? CAPBridgeViewController { capVc.setServerBasePath(path: path) }
        #endif
    }
}
