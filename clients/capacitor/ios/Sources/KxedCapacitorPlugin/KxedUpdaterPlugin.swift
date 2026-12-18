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
                rollbackLoggingFailure(reason: "boot_crash_before_notify_ready")
            } else if state.activeSlot == "slot-a" || state.activeSlot == "slot-b" {
                let targetPath = storage.slotDir(state.activeSlot).path
                DispatchQueue.main.async { [weak self] in self?.applyBridgeBasePath(targetPath, clearHttpCache: false) }
            }
        }
    }

    @objc public func configure(_ call: CAPPluginCall) {
        guard let rawBase = call.getString("baseUrl"), let baseUrl = URL(string: rawBase),
              KxedUpdaterTrust.isAllowedBaseUrl(baseUrl),
              let appId = call.getString("appId").flatMap({ try? KxedCryptoVerifier.validateSafeSegment($0) }),
              let channel = call.getString("channel").flatMap({ try? KxedCryptoVerifier.validateSafeSegment($0) }),
              let publicKey = call.getString("publicKeyBase64"), !publicKey.isEmpty,
              let runtimeVersion = call.getString("runtimeVersion"), !runtimeVersion.isEmpty
        else {
            kxedRejectError(call, status: 400, code: "invalid_config", message: "KxedUpdater.configure missing or unsafe fields (baseUrl must be https)")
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
        guard let cfg = configuredOrReject(call) else { return }
        runIo(call, code: "updater_check_failed") {
            self.state.lifecycle = "checking"
            let result = try self.runCheckForUpdateLocked(cfg: cfg)
            call.resolve(result)
        }
    }

    @objc public func applyStaged(_ call: CAPPluginCall) {
        let clearHttpCache = call.getBool("clearHttpCache") ?? true
        runIo(call, code: "updater_apply_failed") {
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
            // The pending-confirm marker must be on disk before the switch, or a crash would skip the boot rollback.
            try self.storage.persistState(self.state)

            let slotPath = self.storage.slotDir(nextSlot).path
            // The plugin lives as long as the bridge; the IO closure already holds it strongly.
            DispatchQueue.main.async { self.applyBridgeBasePath(slotPath, clearHttpCache: clearHttpCache) }
            self.armWatchdogLocked()
            call.resolve(["applied": true, "activeSlot": nextSlot, "build": Int(nextBuild)])
        }
    }

    @objc public func notifyReady(_ call: CAPPluginCall) {
        runIo(call, code: "updater_state_write_failed") {
            self.watchdogWorkItem?.cancel()
            self.watchdogWorkItem = nil
            if self.state.pendingConfirm {
                self.state.pendingConfirm = false
                self.state.lastHealthySlot = self.state.activeSlot
                self.state.lastHealthyBuild = self.state.activeBuild
                self.state.lastHealthySha256 = self.state.activeSha256
            }
            self.state.lifecycle = "healthy"
            try self.storage.persistState(self.state)
            call.resolve(["confirmed": true, "activeSlot": self.state.activeSlot, "build": Int(self.state.activeBuild)])
        }
    }

    @objc public func cleanupLru(_ call: CAPPluginCall) {
        let maxBytes = max(0, call.getInt("maxBytes") ?? 64 * 1024 * 1024)
        runIo(call, code: "updater_state_write_failed") {
            let res = self.storage.cleanupCasLru(state: &self.state, maxBytes: maxBytes)
            try self.storage.persistState(self.state)
            call.resolve(["evictedHashes": res.evicted, "freedBytes": res.freedBytes, "remainingBytes": res.remainingBytes])
        }
    }

    /// Fetches `packs/<packId>/pack.json` and its signature itself; JS only names the pack.
    @objc public func installPack(_ call: CAPPluginCall) {
        guard let cfg = configuredOrReject(call) else { return }
        guard let packId = call.getString("packId").flatMap({ try? KxedCryptoVerifier.validateSafeSegment($0) }) else {
            kxedRejectError(call, status: 400, code: "invalid_pack", message: "Missing or unsafe packId")
            return
        }
        runIo(call, code: "pack_install_failed") {
            let packBase = cfg.updatesBase.appendingPathComponent("packs").appendingPathComponent(packId)
            let packJson = try self.storage.fetchSync(url: packBase.appendingPathComponent("pack.json"), maxBytes: KxedUpdaterTrust.maxDocumentBytes)
            let sigData = try self.storage.fetchSync(url: packBase.appendingPathComponent("pack.json.sig"), maxBytes: KxedUpdaterTrust.maxSignatureBytes)
            try KxedCryptoVerifier.verifyEd25519(publicKeyBase64: cfg.publicKeyBase64, payload: packJson, signatureBase64: String(decoding: sigData, as: UTF8.self))
            let pack = try JSONDecoder().decode(KxedPackManifest.self, from: packJson)
            guard pack.id == packId else {
                kxedRejectError(call, status: 400, code: "invalid_pack", message: "pack.json describes another pack")
                return
            }
            let revocations: KxedRevocationList?
            switch try self.loadRevocationsLocked(cfg: cfg) {
            case .rejected(let reason):
                kxedRejectError(call, status: 409, code: reason, message: reason)
                return
            case .accepted(let list):
                revocations = list
            }
            if let revocations { self.state.verifiedRevocationSequence = revocations.sequence }
            if KxedUpdaterTrust.isPackRevoked(packId: packId, sha256: pack.sha256, keyId: pack.releaseKeyId, list: revocations) {
                kxedRejectError(call, status: 403, code: "pack_revoked", message: "Pack \(packId) is revoked")
                return
            }
            guard self.state.activeBuild >= pack.minShellBuild else {
                kxedRejectError(call, status: 409, code: "pack_min_shell_mismatch", message: "Pack \(packId) requires shell build >= \(pack.minShellBuild)")
                return
            }
            let reused = try self.storage.installVerifiedPack(state: &self.state, packBase: packBase, packJson: packJson, pack: pack)
            try self.storage.persistState(self.state)
            call.resolve(["installed": true, "packId": packId, "reusedCasFiles": reused])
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
                "revocationSequence": Int(self.state.verifiedRevocationSequence ?? 0),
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

    private func configuredOrReject(_ call: CAPPluginCall) -> KxedUpdaterConfig? {
        if let cfg = ioQueue.sync(execute: { self.config }) { return cfg }
        kxedRejectError(call, status: 500, code: "updater_unconfigured", message: "KxedUpdater is not configured")
        return nil
    }

    /// Runs on the IO queue; on any failure the in-memory state is reloaded so it never drifts from disk.
    private func runIo(_ call: CAPPluginCall, code: String, _ body: @escaping () throws -> Void) {
        ioQueue.async {
            do {
                try body()
            } catch {
                self.state = self.storage.loadState()
                kxedRejectError(call, status: 500, code: code, message: error.localizedDescription)
            }
        }
    }

    private func loadRevocationsLocked(cfg: KxedUpdaterConfig) throws -> KxedRevocationCheck {
        let bytes = try storage.fetchOptional(url: cfg.revocationsUrl, maxBytes: KxedUpdaterTrust.maxDocumentBytes)
        let sig = try bytes.flatMap { _ in
            try storage.fetchOptional(url: cfg.revocationsUrl.appendingPathExtension("sig"), maxBytes: KxedUpdaterTrust.maxSignatureBytes)
        }
        return KxedUpdaterTrust.verifyRevocations(
            publicKeyBase64: cfg.publicKeyBase64, appId: cfg.appId, bytes: bytes,
            signatureBase64: sig.map { String(decoding: $0, as: UTF8.self) }, lastSequence: state.verifiedRevocationSequence
        )
    }

    private func idleLocked(_ result: [String: Any]) throws -> [String: Any] {
        state.lifecycle = "idle"
        try storage.persistState(state)
        return result
    }

    private func runCheckForUpdateLocked(cfg: KxedUpdaterConfig) throws -> [String: Any] {
        let updatesBase = cfg.updatesBase
        let manifestData = try storage.fetchSync(url: updatesBase.appendingPathComponent("latest.json"), maxBytes: KxedUpdaterTrust.maxDocumentBytes)
        let sigData = try storage.fetchSync(url: updatesBase.appendingPathComponent("latest.json.sig"), maxBytes: KxedUpdaterTrust.maxSignatureBytes)
        try KxedCryptoVerifier.verifyEd25519(publicKeyBase64: cfg.publicKeyBase64, payload: manifestData, signatureBase64: String(decoding: sigData, as: UTF8.self))
        let manifest = try JSONDecoder().decode(KxedDeliveryManifest.self, from: manifestData)

        state.lifecycle = "revocation_check"
        let revocations: KxedRevocationList?
        switch try loadRevocationsLocked(cfg: cfg) {
        case .rejected(let reason): return try idleLocked(["status": "rejected", "reason": reason])
        case .accepted(let list): revocations = list
        }
        if let revocations { state.verifiedRevocationSequence = revocations.sequence }

        if KxedUpdaterTrust.isRevoked(sha256: state.activeSha256, keyId: state.activeKeyId, list: revocations) {
            try performRollbackLocked(reason: "active_slot_revoked")
            return ["status": "revoked_rollback", "reason": "active_slot_revoked", "build": Int(state.activeBuild)]
        }
        for (packId, pack) in state.installedPacks
        where KxedUpdaterTrust.isPackRevoked(packId: packId, sha256: pack.sha256, keyId: pack.releaseKeyId, list: revocations) {
            state.installedPacks.removeValue(forKey: packId)
            if let safePackId = try? KxedCryptoVerifier.validateSafeSegment(packId) {
                try? storage.fm.removeItem(at: storage.packsDir.appendingPathComponent(safePackId, isDirectory: true))
            }
        }
        guard let pkg = manifest.package else {
            return try idleLocked(["status": "up_to_date", "build": Int(state.activeBuild), "version": manifest.version])
        }
        if KxedUpdaterStorage.compareSemver(cfg.runtimeVersion, pkg.minRuntime) < 0 {
            var info: [String: Any] = ["required": true, "currentRuntime": cfg.runtimeVersion, "minRuntime": pkg.minRuntime, "platform": "ios"]
            if let url = manifest.platforms?["ios"]?.url { info["storeUrl"] = url }
            let result = try idleLocked(["status": "runtime_update_required", "runtimeUpdate": info])
            notifyListeners("runtimeUpdateRequired", data: info)
            return result
        }
        if KxedUpdaterTrust.isRevoked(sha256: pkg.sha256, keyId: pkg.releaseKeyId, list: revocations) {
            if !state.blacklistedBuilds.contains(pkg.build) { state.blacklistedBuilds.append(pkg.build) }
            return try idleLocked(["status": "rejected", "reason": "candidate_package_revoked", "build": Int(pkg.build)])
        }
        if state.blacklistedBuilds.contains(pkg.build) {
            return try idleLocked(["status": "rejected", "reason": "build_blacklisted", "build": Int(pkg.build)])
        }
        if pkg.build <= state.activeBuild {
            return try idleLocked(["status": "up_to_date", "build": Int(state.activeBuild), "version": manifest.version])
        }
        return try storage.stageVerifiedBundle(state: &state, updatesBase: updatesBase, manifest: manifest, pkg: pkg)
    }

    private func armWatchdogLocked() {
        watchdogWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.ioQueue.async {
                guard let self, self.state.pendingConfirm else { return }
                self.rollbackLoggingFailure(reason: "notify_ready_timeout")
            }
        }
        watchdogWorkItem = item
        DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + .milliseconds(config?.readyTimeoutMs ?? 10_000), execute: item)
    }

    /// Rollbacks without a pending call (boot, watchdog) can only log; the disk keeps `pendingConfirm`, so the next boot retries.
    private func rollbackLoggingFailure(reason: String) {
        do {
            try performRollbackLocked(reason: reason)
        } catch {
            state = storage.loadState()
            NSLog("KxedUpdater: rollback (%@) could not be persisted: %@", reason, error.localizedDescription)
        }
    }

    private func performRollbackLocked(reason: String) throws {
        watchdogWorkItem?.cancel(); watchdogWorkItem = nil; state.lifecycle = "rollback"
        if state.activeBuild > 0 && !state.blacklistedBuilds.contains(state.activeBuild) { state.blacklistedBuilds.append(state.activeBuild) }
        state.pendingConfirm = false
        let targetSlot = (state.lastHealthySlot == state.activeSlot) ? "builtin" : state.lastHealthySlot
        state.activeSlot = targetSlot
        state.activeBuild = (targetSlot == "builtin") ? 0 : state.lastHealthyBuild
        state.activeSha256 = (targetSlot == "builtin") ? nil : state.lastHealthySha256
        state.lifecycle = "idle"
        try storage.persistState(state)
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
