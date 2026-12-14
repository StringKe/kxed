import { createHash, generateKeyPairSync, sign, verify, createPublicKey } from 'node:crypto'
import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  OtaUpdaterStateMachine,
  type CasStoreAdapter,
  type DeliveryManifest,
  type RevocationList,
  type SlotName,
  type SlotStorageAdapter,
  type UpdaterCryptoAdapter,
  type UpdaterRemoteFetcher,
} from '../src/index.js'

function sha256(bytes: Uint8Array): string {
  return createHash('sha256').update(bytes).digest('hex')
}

function createEd25519Keypair() {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const spki = publicKey.export({ format: 'der', type: 'spki' })
  // Last 32 bytes of Ed25519 SPKI DER are the raw public key
  const rawPub = spki.subarray(spki.length - 32)
  return {
    publicKeyBase64: rawPub.toString('base64'),
    signPayload(payload: Uint8Array): string {
      return sign(null, payload, privateKey).toString('base64')
    },
  }
}

const nodeCrypto: UpdaterCryptoAdapter = {
  async sha256Hex(bytes) {
    return sha256(bytes)
  },
  async verifyEd25519(publicKeyBase64, payload, signatureBase64) {
    const raw = Buffer.from(publicKeyBase64, 'base64')
    if (raw.length !== 32) return false
    // Wrap raw 32-byte Ed25519 key in SPKI DER prefix 302a300506032b6570032100
    const spkiPrefix = Buffer.from('302a300506032b6570032100', 'hex')
    const keyObj = createPublicKey({ key: Buffer.concat([spkiPrefix, raw]), format: 'der', type: 'spki' })
    return verify(null, payload, keyObj, Buffer.from(signatureBase64, 'base64'))
  },
}

function createMemoryStorage() {
  const casMap = new Map<string, { bytes: Uint8Array; lastAccessedAtMs: number }>()
  const slots: Record<'slot-a' | 'slot-b', Map<string, string>> = {
    'slot-a': new Map(),
    'slot-b': new Map(),
  }
  const basePathHistory: Array<{ slot: SlotName; clearHttpCache: boolean }> = []

  const cas: CasStoreAdapter = {
    async has(hash) {
      return casMap.has(hash.toLowerCase())
    },
    async get(hash) {
      return casMap.get(hash.toLowerCase())?.bytes
    },
    async put(hash, bytes) {
      casMap.set(hash.toLowerCase(), { bytes, lastAccessedAtMs: Date.now() })
    },
    async delete(hash) {
      casMap.delete(hash.toLowerCase())
    },
    async listEntries() {
      return [...casMap.entries()].map(([h, v]) => ({
        sha256: h,
        size: v.bytes.byteLength,
        lastAccessedAtMs: v.lastAccessedAtMs,
      }))
    },
    async touch(hash, accessedAtMs) {
      const entry = casMap.get(hash.toLowerCase())
      if (entry) entry.lastAccessedAtMs = accessedAtMs
    },
  }

  const slotAdapter: SlotStorageAdapter = {
    async writeSlotFile(slot, relativePath, hash) {
      slots[slot].set(relativePath, hash.toLowerCase())
    },
    async clearSlot(slot) {
      slots[slot].clear()
    },
    async listSlotHashes(slot) {
      if (slot === 'builtin') return []
      return [...slots[slot].values()]
    },
    async switchBasePath(slot, clearOriginHttpCache) {
      basePathHistory.push({ slot, clearHttpCache: clearOriginHttpCache })
    },
  }

  return { cas, slotAdapter, basePathHistory }
}

describe('OtaUpdaterStateMachine (A/B slots, CAS pool, Ed25519, revocations, rollback, LRU)', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('performs A/B slot switching and incremental CAS reuse across builds', async () => {
    const kp = createEd25519Keypair()
    const { cas, slotAdapter, basePathHistory } = createMemoryStorage()

    const sharedFont = Buffer.from('font-binary-shared-across-releases-123456')
    const htmlV2 = Buffer.from('<html>v2</html>')
    const htmlV3 = Buffer.from('<html>v3</html>')

    let currentBuild = 2
    let currentHtml = htmlV2

    const fetchCasAsset = vi.fn(async (path: string) => {
      if (path === 'assets/font.woff2') return sharedFont
      return currentHtml
    })

    const remote: UpdaterRemoteFetcher = {
      async fetchLatestJson() {
        const manifest: DeliveryManifest = {
          version: `1.0.${currentBuild}`,
          build: currentBuild,
          publishedAt: 1000,
          package: {
            url: `bundle-${currentBuild}.kxpkg.zip`,
            sha256: sha256(currentHtml),
            size: currentHtml.byteLength,
            build: currentBuild,
            minRuntime: '1.0.0',
          },
        }
        return { bytes: Buffer.from(JSON.stringify(manifest)), manifest }
      },
      async fetchLatestSignature() {
        const { bytes } = await remote.fetchLatestJson()
        return kp.signPayload(bytes)
      },
      async fetchRevocations() {
        const list: RevocationList = {
          appId: 'dev.kxed.app',
          sequence: currentBuild,
          revokedKeys: [],
          revokedPackages: [],
          updatedAtMs: 1000,
        }
        return { bytes: Buffer.from(JSON.stringify(list)), list }
      },
      async fetchAssetManifest() {
        return {
          build: currentBuild,
          files: [
            { path: 'index.html', sha256: sha256(currentHtml), size: currentHtml.byteLength },
            { path: 'assets/font.woff2', sha256: sha256(sharedFont), size: sharedFont.byteLength },
          ],
        }
      },
      fetchCasAsset,
    }

    const updater = new OtaUpdaterStateMachine({
      platform: 'ios',
      runtimeVersion: '1.0.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
    })

    // Build 2 -> slot-a
    const res2 = await updater.checkForUpdate()
    expect(res2.status).toBe('staged')
    expect(res2.slot).toBe('slot-a')
    expect(res2.reusedCasFiles).toBe(0)
    expect(fetchCasAsset).toHaveBeenCalledTimes(2)

    await updater.applyStaged(true)
    await updater.notifyReady()
    expect(basePathHistory[0]).toEqual({ slot: 'slot-a', clearHttpCache: true })

    // Build 3 -> slot-b, reuses sharedFont from CAS without re-downloading!
    currentBuild = 3
    currentHtml = htmlV3
    const res3 = await updater.checkForUpdate()
    expect(res3.status).toBe('staged')
    expect(res3.slot).toBe('slot-b')
    expect(res3.reusedCasFiles).toBe(1)
    // Only index.html fetched for build 3 (total 3 calls)
    expect(fetchCasAsset).toHaveBeenCalledTimes(3)
  })

  it('enforces min_runtime gate, rejects invalid Ed25519 signature, and blocks sw.js', async () => {
    const kp = createEd25519Keypair()
    const { cas, slotAdapter } = createMemoryStorage()
    const onRuntimeUpdateRequired = vi.fn()

    let manifestObj: DeliveryManifest = {
      version: '2.0.0',
      build: 10,
      publishedAt: 1000,
      package: {
        url: 'bundle-10.zip',
        sha256: 'abc',
        size: 10,
        build: 10,
        minRuntime: '2.0.0',
      },
      platforms: {
        ios: { url: 'https://apps.apple.com/app/id123456' },
      },
    }
    let badSig = false
    let includeSw = false

    const remote: UpdaterRemoteFetcher = {
      async fetchLatestJson() {
        return { bytes: Buffer.from(JSON.stringify(manifestObj)), manifest: manifestObj }
      },
      async fetchLatestSignature() {
        const { bytes } = await remote.fetchLatestJson()
        return badSig ? Buffer.alloc(64).toString('base64') : kp.signPayload(bytes)
      },
      async fetchRevocations() {
        return {
          bytes: Buffer.from('{}'),
          list: { appId: 'app', sequence: 1, revokedKeys: [], revokedPackages: [], updatedAtMs: 1 },
        }
      },
      async fetchAssetManifest() {
        return {
          build: 10,
          files: includeSw ? [{ path: 'sw.js', sha256: 'deadbeef', size: 5 }] : [],
        }
      },
      async fetchCasAsset() {
        return Buffer.from('x')
      },
    }

    const updater = new OtaUpdaterStateMachine({
      platform: 'ios',
      runtimeVersion: '1.4.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
      onRuntimeUpdateRequired,
    })

    // 1. min_runtime gate
    const gateRes = await updater.checkForUpdate()
    expect(gateRes.status).toBe('runtime_update_required')
    expect(gateRes.runtimeUpdate?.storeUrl).toBe('https://apps.apple.com/app/id123456')
    expect(onRuntimeUpdateRequired).toHaveBeenCalledTimes(1)

    // 2. Invalid Ed25519 signature rejected
    badSig = true
    const sigRes = await updater.checkForUpdate()
    expect(sigRes).toEqual({ status: 'rejected', reason: 'invalid_manifest_signature' })

    // 3. sw.js inside native bundle rejected
    badSig = false
    includeSw = true
    manifestObj = {
      ...manifestObj,
      package: { ...manifestObj.package!, minRuntime: '1.0.0' },
    }
    const swRes = await updater.checkForUpdate()
    expect(swRes).toEqual({ status: 'rejected', reason: 'forbidden_service_worker_in_native_bundle' })
  })

  it('rejects revocation sequence replay, rolls back revoked active slot, and handles 10s notifyReady timeout', async () => {
    vi.useFakeTimers()
    const kp = createEd25519Keypair()
    const { cas, slotAdapter } = createMemoryStorage()
    const htmlV2 = Buffer.from('<html>v2</html>')
    const htmlV3 = Buffer.from('<html>v3</html>')
    const pkgShaV2 = sha256(htmlV2)
    const pkgShaV3 = sha256(htmlV3)

    let build = 2
    let html = htmlV2
    let revSeq = 5
    let revokedPackages: string[] = []

    const remote: UpdaterRemoteFetcher = {
      async fetchLatestJson() {
        const m: DeliveryManifest = {
          version: `1.0.${build}`,
          build,
          publishedAt: 1000,
          package: {
            url: `b-${build}.zip`,
            sha256: sha256(html),
            size: html.byteLength,
            build,
            minRuntime: '1.0.0',
          },
        }
        return { bytes: Buffer.from(JSON.stringify(m)), manifest: m }
      },
      async fetchLatestSignature() {
        const { bytes } = await remote.fetchLatestJson()
        return kp.signPayload(bytes)
      },
      async fetchRevocations() {
        const list: RevocationList = {
          appId: 'dev.kxed.app',
          sequence: revSeq,
          revokedKeys: [],
          revokedPackages,
          updatedAtMs: 1000,
        }
        return { bytes: Buffer.from(JSON.stringify(list)), list }
      },
      async fetchAssetManifest() {
        return {
          build,
          files: [{ path: 'index.html', sha256: sha256(html), size: html.byteLength }],
        }
      },
      async fetchCasAsset() {
        return html
      },
    }

    const updater = new OtaUpdaterStateMachine({
      platform: 'android',
      runtimeVersion: '1.0.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      readyTimeoutMs: 10_000,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
    })

    // Stage & confirm build 2 -> slot-a healthy
    await updater.checkForUpdate()
    await updater.applyStaged(true)
    await updater.notifyReady()

    // Stage build 3 -> slot-b, do NOT call notifyReady within 10s -> auto rollback & blacklist build 3!
    build = 3
    html = htmlV3
    await updater.checkForUpdate()
    await updater.applyStaged(true)
    expect((await updater.getSnapshot()).pendingConfirm).toBe(true)

    await vi.advanceTimersByTimeAsync(10_001)
    const afterTimeout = await updater.getSnapshot()
    expect(afterTimeout.activeSlot).toBe('slot-a')
    expect(afterTimeout.activeBuild).toBe(2)
    expect(afterTimeout.pendingConfirm).toBe(false)
    expect(afterTimeout.blacklistedBuilds).toContain(3)

    // Blacklisted build 3 cannot be re-staged
    expect(await updater.checkForUpdate()).toEqual({
      status: 'rejected',
      reason: 'build_blacklisted',
      build: 3,
    })

    // Replay check: lower revocation sequence (4 < 5) must be rejected
    revSeq = 4
    expect(await updater.checkForUpdate()).toEqual({
      status: 'rejected',
      reason: 'revocation_sequence_rollback',
    })

    // Active slot build 2 gets revoked -> rolls back to builtin and blacklists build 2
    revSeq = 6
    revokedPackages = [pkgShaV2, pkgShaV3]
    const revRes = await updater.checkForUpdate()
    expect(revRes.status).toBe('revoked_rollback')
    const finalSnap = await updater.getSnapshot()
    expect(finalSnap.activeSlot).toBe('builtin')
    expect(finalSnap.blacklistedBuilds).toContain(2)
  })

  it('LRU cleanup protects active and rollback slots while evicting orphan and oldest pack assets', async () => {
    const kp = createEd25519Keypair()
    const { cas, slotAdapter } = createMemoryStorage()
    const slotFile = Buffer.from('protected-slot-file-12345')
    const packOld = Buffer.from('old-pack-asset-0000000000')
    const packNew = Buffer.from('new-pack-asset-1111111111')
    const orphan = Buffer.from('orphan-unused-bytes-99999')

    let tick = 100
    const remote: UpdaterRemoteFetcher = {
      async fetchLatestJson() {
        const m: DeliveryManifest = {
          version: '1.0.2',
          build: 2,
          publishedAt: 1000,
          package: {
            url: 'b2.zip',
            sha256: sha256(slotFile),
            size: slotFile.byteLength,
            build: 2,
            minRuntime: '1.0.0',
          },
        }
        return { bytes: Buffer.from(JSON.stringify(m)), manifest: m }
      },
      async fetchLatestSignature() {
        const { bytes } = await remote.fetchLatestJson()
        return kp.signPayload(bytes)
      },
      async fetchRevocations() {
        return {
          bytes: Buffer.from('{}'),
          list: { appId: 'app', sequence: 1, revokedKeys: [], revokedPackages: [], updatedAtMs: 1 },
        }
      },
      async fetchAssetManifest() {
        return {
          build: 2,
          files: [{ path: 'index.html', sha256: sha256(slotFile), size: slotFile.byteLength }],
        }
      },
      async fetchCasAsset(path) {
        if (path === 'old.bin') return packOld
        if (path === 'new.bin') return packNew
        return slotFile
      },
    }

    const updater = new OtaUpdaterStateMachine({
      platform: 'ios',
      runtimeVersion: '1.0.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      now: () => (tick += 10),
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
    })

    await updater.checkForUpdate()
    await updater.applyStaged(true)
    await updater.notifyReady()

    await cas.put(sha256(orphan), orphan)
    await updater.installPack({
      id: 'pack-old',
      version: '1.0.0',
      minShellBuild: 2,
      sha256: sha256(packOld),
      permissions: [],
      files: [{ path: 'old.bin', sha256: sha256(packOld), size: packOld.byteLength }],
    })
    await updater.installPack({
      id: 'pack-new',
      version: '1.0.0',
      minShellBuild: 2,
      sha256: sha256(packNew),
      permissions: [],
      files: [{ path: 'new.bin', sha256: sha256(packNew), size: packNew.byteLength }],
    })

    // Total = 100 bytes; cap at 50 bytes -> orphan + pack-old evicted, slotFile + packNew preserved
    const lru = await updater.cleanupLru(50)
    expect(lru.evictedHashes).toContain(sha256(orphan))
    expect(lru.evictedHashes).toContain(sha256(packOld))
    expect(lru.evictedHashes).not.toContain(sha256(slotFile))
    expect(lru.remainingBytes).toBe(50)
  })
})
