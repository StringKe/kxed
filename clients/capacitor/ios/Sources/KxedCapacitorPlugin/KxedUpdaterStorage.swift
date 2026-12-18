import Foundation

struct KxedUpdaterPersistedState: Codable {
    var lifecycle: String = "idle"
    var activeSlot: String = "builtin"
    var activeBuild: UInt64 = 0
    var activeSha256: String?
    var activeKeyId: String?
    var lastHealthySlot: String = "builtin"
    var lastHealthyBuild: UInt64 = 0
    var lastHealthySha256: String?
    var stagedSlot: String?
    var stagedBuild: UInt64?
    var stagedSha256: String?
    var stagedKeyId: String?
    var pendingConfirm: Bool = false
    /// Sequence of the last revocation list whose signature verified; `nil` (also when the key is absent) means none
    /// was ever seen, and only then may the list be missing. Older builds wrote an unverified `revocationSequence`
    /// (default 0); a new key keeps that from blocking every update while the server publishes no list.
    var verifiedRevocationSequence: UInt64?
    var blacklistedBuilds: [UInt64] = []
    var casLastAccessMs: [String: Int64] = [:]
    var installedPacks: [String: KxedPackManifest] = [:]
}

struct KxedUpdaterConfig {
    let baseUrl: URL
    let appId: String
    let channel: String
    let publicKeyBase64: String
    let runtimeVersion: String
    let readyTimeoutMs: Int
    let deliveryPrefix: String

    var updatesBase: URL {
        baseUrl.appendingPathComponent(deliveryPrefix).appendingPathComponent("updates")
            .appendingPathComponent(appId).appendingPathComponent(channel)
    }

    var revocationsUrl: URL {
        baseUrl.appendingPathComponent(deliveryPrefix).appendingPathComponent("revocations")
            .appendingPathComponent(appId).appendingPathComponent("revocations.json")
    }
}

final class KxedUpdaterStorage {
    let fm = FileManager.default
    private let session: URLSession = {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.urlCache = nil
        return URLSession(configuration: cfg)
    }()

    var rootDir: URL {
        let appSupport = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
        return appSupport.appendingPathComponent("kxed-updater", isDirectory: true)
    }

    var casDir: URL { rootDir.appendingPathComponent("assets-cas", isDirectory: true) }
    var packsDir: URL { rootDir.appendingPathComponent("packs", isDirectory: true) }
    var stateFileUrl: URL { rootDir.appendingPathComponent("state.json") }
    func slotDir(_ slot: String) -> URL { rootDir.appendingPathComponent(slot, isDirectory: true) }

    func ensureDirectories() {
        for dir in [rootDir, casDir, packsDir, slotDir("slot-a"), slotDir("slot-b")] {
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
        }
    }

    func loadState() -> KxedUpdaterPersistedState {
        guard let data = try? Data(contentsOf: stateFileUrl),
              let decoded = try? JSONDecoder().decode(KxedUpdaterPersistedState.self, from: data)
        else { return KxedUpdaterPersistedState() }
        return decoded
    }

    /// Throws on failure: callers must not act (switch slots, resolve calls) on state that never reached disk.
    func persistState(_ state: KxedUpdaterPersistedState) throws {
        try JSONEncoder().encode(state).write(to: stateFileUrl, options: .atomic)
    }

    func linkOrCopyFromCas(casFile: URL, destination: URL) throws {
        try fm.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
        if fm.fileExists(atPath: destination.path) { try fm.removeItem(at: destination) }
        do {
            try fm.linkItem(at: casFile, to: destination)
        } catch {
            try fm.copyItem(at: casFile, to: destination)
        }
    }

    func collectProtectedHashes(state: KxedUpdaterPersistedState) -> Set<String> {
        var hashes = Set<String>()
        for slot in [state.activeSlot, state.lastHealthySlot] where slot == "slot-a" || slot == "slot-b" {
            let manifestUrl = slotDir(slot).appendingPathComponent("asset-manifest.json")
            if let data = try? Data(contentsOf: manifestUrl),
               let manifest = try? JSONDecoder().decode(KxedAssetManifest.self, from: data)
            {
                for entry in manifest.files { hashes.insert(entry.sha256.lowercased()) }
            }
        }
        return hashes
    }

    func cleanupCasLru(state: inout KxedUpdaterPersistedState, maxBytes: Int) -> (evicted: [String], freedBytes: Int, remainingBytes: Int) {
        let protected = collectProtectedHashes(state: state)
        var packProtected = Set<String>()
        for pack in state.installedPacks.values {
            for entry in pack.files ?? [] { packProtected.insert(entry.sha256.lowercased()) }
        }
        let allFiles = (try? fm.contentsOfDirectory(at: casDir, includingPropertiesForKeys: [.fileSizeKey])) ?? []
        var entries: [(hash: String, url: URL, size: Int, accessMs: Int64)] = []
        var totalBytes = 0
        for fileUrl in allFiles {
            let hash = fileUrl.lastPathComponent.lowercased()
            let size = (try? fileUrl.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
            entries.append((hash, fileUrl, size, state.casLastAccessMs[hash] ?? 0))
            totalBytes += size
        }

        var evicted: [String] = []
        var freedBytes = 0
        for item in entries where !protected.contains(item.hash) && !packProtected.contains(item.hash) {
            try? fm.removeItem(at: item.url)
            state.casLastAccessMs.removeValue(forKey: item.hash)
            evicted.append(item.hash)
            freedBytes += item.size
            totalBytes -= item.size
        }
        if totalBytes > maxBytes {
            for item in entries.filter({ !evicted.contains($0.hash) && !protected.contains($0.hash) }).sorted(by: { $0.accessMs < $1.accessMs }) {
                if totalBytes <= maxBytes { break }
                try? fm.removeItem(at: item.url)
                state.casLastAccessMs.removeValue(forKey: item.hash)
                evicted.append(item.hash)
                freedBytes += item.size
                totalBytes -= item.size
            }
        }
        return (evicted, freedBytes, max(0, totalBytes))
    }

    func stageVerifiedBundle(
        state: inout KxedUpdaterPersistedState,
        updatesBase: URL,
        manifest: KxedDeliveryManifest,
        pkg: KxedManifestPackage
    ) throws -> [String: Any] {
        state.lifecycle = "downloading_bundle"; try persistState(state)
        guard let bundleUrl = KxedUpdaterTrust.resolve(pkg.url, under: updatesBase) else {
            throw NSError(domain: "KxedUpdater", code: 400, userInfo: [NSLocalizedDescriptionKey: "Invalid package url \(pkg.url)"])
        }
        // The signed `size` is the exact bundle length, so nothing larger is worth reading.
        let bundleData = try fetchSync(url: bundleUrl, maxBytes: Int64(pkg.size))
        try KxedCryptoVerifier.verifySha256(bundleData, expectedHex: pkg.sha256)
        let entries = try KxedCryptoVerifier.extractZipEntries(from: bundleData)
        if entries.keys.contains(where: { $0 == "sw.js" || $0.hasSuffix("/sw.js") }) {
            state.lifecycle = "idle"; try persistState(state)
            return ["status": "rejected", "reason": "forbidden_service_worker_in_native_bundle"]
        }
        let targetSlot = (state.activeSlot == "slot-a") ? "slot-b" : "slot-a"
        let targetDir = slotDir(targetSlot)
        try? fm.removeItem(at: targetDir)
        try fm.createDirectory(at: targetDir, withIntermediateDirectories: true)

        var downloadedBytes = 0
        var reusedCasFiles = 0
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        if let manifestEntryData = entries["asset-manifest.json"], let assetManifest = try? JSONDecoder().decode(KxedAssetManifest.self, from: manifestEntryData) {
            for entry in assetManifest.files {
                let safePath = try KxedCryptoVerifier.validateSafeRelativePath(entry.path)
                let hash = entry.sha256.lowercased()
                let casPath = casDir.appendingPathComponent(hash)
                if fm.fileExists(atPath: casPath.path), let existing = try? Data(contentsOf: casPath), KxedCryptoVerifier.sha256Hex(existing) == hash {
                    reusedCasFiles += 1
                } else {
                    // `package.sha256` covers the whole zip and the publisher packs every listed file into it;
                    // the delivery server has no per-digest asset route, so a missing entry is a broken bundle.
                    guard let bytes = entries[safePath] else {
                        throw NSError(domain: "KxedUpdater", code: 422, userInfo: [NSLocalizedDescriptionKey: "Bundle is missing \(safePath) listed in asset-manifest.json"])
                    }
                    try KxedCryptoVerifier.verifySha256(bytes, expectedHex: hash)
                    try bytes.write(to: casPath, options: .atomic)
                    downloadedBytes += bytes.count
                }
                state.casLastAccessMs[hash] = nowMs
                try linkOrCopyFromCas(casFile: casPath, destination: targetDir.appendingPathComponent(safePath))
            }
        }
        for (rawPath, fileData) in entries {
            let safePath = try KxedCryptoVerifier.validateSafeRelativePath(rawPath)
            let dest = targetDir.appendingPathComponent(safePath)
            if fm.fileExists(atPath: dest.path) { continue }
            let hash = KxedCryptoVerifier.sha256Hex(fileData)
            let casPath = casDir.appendingPathComponent(hash)
            if !fm.fileExists(atPath: casPath.path) { try fileData.write(to: casPath, options: .atomic); downloadedBytes += fileData.count }
            else { reusedCasFiles += 1 }
            state.casLastAccessMs[hash] = nowMs
            try linkOrCopyFromCas(casFile: casPath, destination: dest)
        }
        state.stagedSlot = targetSlot; state.stagedBuild = pkg.build; state.stagedSha256 = pkg.sha256; state.stagedKeyId = pkg.releaseKeyId
        state.lifecycle = "staged_slot"; try persistState(state)
        return ["status": "staged", "build": Int(pkg.build), "version": manifest.version, "slot": targetSlot, "downloadedBytes": downloadedBytes, "reusedCasFiles": reusedCasFiles]
    }

    /// Installs a pack from its verified `pack.json`: the zip comes from the signed `url`, must match the signed
    /// `sha256` and `size`, and the verified bytes are what the sub WebView later reads permissions from.
    func installVerifiedPack(state: inout KxedUpdaterPersistedState, packBase: URL, packJson: Data, pack: KxedPackManifest) throws -> Int {
        let safePackId = try KxedCryptoVerifier.validateSafeSegment(pack.id)
        guard let rawUrl = pack.url, let zipUrl = KxedUpdaterTrust.resolve(rawUrl, under: packBase) else {
            throw NSError(domain: "KxedUpdater", code: 400, userInfo: [NSLocalizedDescriptionKey: "pack.json has no valid url"])
        }
        let zipData = try fetchSync(url: zipUrl, maxBytes: Int64(pack.size ?? 0))
        try KxedCryptoVerifier.verifySha256(zipData, expectedHex: pack.sha256)
        let entries = try KxedCryptoVerifier.extractZipEntries(from: zipData)
        let packDir = packsDir.appendingPathComponent(safePackId, isDirectory: true)
        if fm.fileExists(atPath: packDir.path) { try fm.removeItem(at: packDir) }
        try fm.createDirectory(at: packDir, withIntermediateDirectories: true)
        var reused = 0
        var files: [KxedAssetManifestEntry] = []
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        for (rawPath, fileData) in entries {
            let safePath = try KxedCryptoVerifier.validateSafeRelativePath(rawPath)
            let hash = KxedCryptoVerifier.sha256Hex(fileData)
            let casPath = casDir.appendingPathComponent(hash)
            if fm.fileExists(atPath: casPath.path) { reused += 1 } else { try fileData.write(to: casPath, options: .atomic) }
            state.casLastAccessMs[hash] = nowMs
            try linkOrCopyFromCas(casFile: casPath, destination: packDir.appendingPathComponent(safePath))
            files.append(KxedAssetManifestEntry(path: safePath, sha256: hash, size: UInt64(fileData.count)))
        }
        try packJson.write(to: packDir.appendingPathComponent("pack.json"), options: .atomic)
        var record = pack
        // `files` keeps the pack's CAS entries out of `cleanupCasLru` while the pack stays installed.
        record.files = files
        state.installedPacks[pack.id] = record
        return reused
    }

    func fetchSync(url: URL, maxBytes: Int64) throws -> Data {
        guard let data = try fetchOptional(url: url, maxBytes: maxBytes) else {
            throw NSError(domain: "KxedUpdater", code: 404, userInfo: [NSLocalizedDescriptionKey: "HTTP 404 fetching \(url.absoluteString)"])
        }
        return data
    }

    /// Returns nil on HTTP 404 and cancels bodies above `maxBytes` instead of buffering them whole.
    func fetchOptional(url: URL, maxBytes: Int64) throws -> Data? {
        let fetch = KxedBoundedFetch(maxBytes: maxBytes)
        let task = session.dataTask(with: url)
        task.delegate = fetch
        task.resume()
        fetch.done.wait()
        if fetch.tooLarge {
            throw NSError(domain: "KxedUpdater", code: 413, userInfo: [NSLocalizedDescriptionKey: "Response from \(url.absoluteString) exceeds \(maxBytes) bytes"])
        }
        if let error = fetch.error { throw error }
        if fetch.statusCode == 404 { return nil }
        guard (200..<300).contains(fetch.statusCode) else {
            throw NSError(domain: "KxedUpdater", code: fetch.statusCode, userInfo: [NSLocalizedDescriptionKey: "HTTP \(fetch.statusCode) fetching \(url.absoluteString)"])
        }
        return fetch.data
    }

    static func compareSemver(_ a: String, _ b: String) -> Int {
        func parse(_ raw: String) -> [Int] {
            let core = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                .replacingOccurrences(of: "^v", with: "", options: .regularExpression)
                .split(separator: "-")[0]
            return core.split(separator: ".").map { Int($0) ?? 0 }
        }
        let pa = parse(a)
        let pb = parse(b)
        for i in 0..<max(pa.count, pb.count, 3) {
            let va = i < pa.count ? pa[i] : 0
            let vb = i < pb.count ? pb[i] : 0
            if va < vb { return -1 }
            if va > vb { return 1 }
        }
        return 0
    }
}

/// Per-task data delegate that stops reading once a response passes its byte budget.
private final class KxedBoundedFetch: NSObject, URLSessionDataDelegate {
    private let maxBytes: Int64
    let done = DispatchSemaphore(value: 0)
    private(set) var data = Data()
    private(set) var statusCode = 0
    private(set) var error: Error?
    private(set) var tooLarge = false

    init(maxBytes: Int64) { self.maxBytes = maxBytes }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse, completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        statusCode = (response as? HTTPURLResponse)?.statusCode ?? 0
        if response.expectedContentLength > maxBytes {
            tooLarge = true
            completionHandler(.cancel)
            return
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive chunk: Data) {
        if Int64(data.count + chunk.count) > maxBytes {
            tooLarge = true
            dataTask.cancel()
            return
        }
        data.append(chunk)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        self.error = error
        done.signal()
    }
}
