import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  compareSemver,
  OtaUpdaterStateMachine,
  type DeliveryManifest,
  type UpdaterRemoteFetcher,
} from '../src/index.js'
import {
  createEd25519Keypair,
  createMemoryStorage,
  fakeUnpackBundle,
  jsonBytes,
  nodeCrypto,
  packBundle,
  sha256,
  signedRelease,
  signedRevocations,
  type BundleEntry,
} from './updater-fixtures.js'

describe('OtaUpdaterStateMachine (A/B slots, CAS pool, Ed25519, revocations, rollback, LRU)', () => {
  afterEach(() => {
    vi.useRealTimers()
  })

  it('performs A/B slot switching and CAS reuse across builds', async () => {
    const kp = createEd25519Keypair()
    const { cas, slotAdapter, slots, basePathHistory } = createMemoryStorage()

    const sharedFont = Buffer.from('font-binary-shared-across-releases-123456')
    const htmlV2 = Buffer.from('<html>v2</html>')
    const htmlV3 = Buffer.from('<html>v3</html>')

    let currentBuild = 2
    let currentHtml = htmlV2
    const release = () =>
      signedRelease(kp, currentBuild, [
        { path: 'index.html', bytes: currentHtml },
        { path: 'assets/font.woff2', bytes: sharedFont },
      ])

    const remote: UpdaterRemoteFetcher = {
      fetchLatestJson: async () => release().latestBytes,
      fetchLatestSignature: async () => release().latestSignature,
      fetchRevocations: async () => signedRevocations(kp, { sequence: currentBuild }),
      fetchBundle: async () => release().bundleBytes,
      fetchCasAsset: async () => Buffer.from(''),
    }

    const updater = new OtaUpdaterStateMachine({
      appId: 'dev.kxed.app',
      platform: 'ios',
      runtimeVersion: '1.0.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
      unpackBundle: fakeUnpackBundle,
    })

    // Build 2 -> slot-a
    const res2 = await updater.checkForUpdate()
    expect(res2.status).toBe('staged')
    expect(res2.slot).toBe('slot-a')
    expect(res2.reusedCasFiles).toBe(0)
    expect(res2.downloadedBytes).toBe(release().bundleBytes.byteLength)
    expect(slots['slot-a'].get('index.html')).toBe(sha256(htmlV2))

    await updater.applyStaged(true)
    await updater.notifyReady()
    expect(basePathHistory[0]).toEqual({ slot: 'slot-a', clearHttpCache: true })

    // Build 3 -> slot-b; the unchanged font is reused from CAS instead of stored again
    currentBuild = 3
    currentHtml = htmlV3
    const res3 = await updater.checkForUpdate()
    expect(res3.status).toBe('staged')
    expect(res3.slot).toBe('slot-b')
    expect(res3.reusedCasFiles).toBe(1)
    expect(slots['slot-b'].get('assets/font.woff2')).toBe(sha256(sharedFont))
    expect((await updater.getSnapshot()).casFileCount).toBe(3)
  })

  it('enforces min_runtime gate, rejects invalid Ed25519 signature, and blocks sw.js', async () => {
    const kp = createEd25519Keypair()
    const { cas, slotAdapter, writtenPaths } = createMemoryStorage()
    const onRuntimeUpdateRequired = vi.fn()

    let entries: BundleEntry[] = [{ path: 'index.html', bytes: Buffer.from('ok') }]
    let minRuntime = '2.0.0'
    const latestBytes = () => {
      const manifest: DeliveryManifest = {
        version: '2.0.0',
        build: 10,
        publishedAt: 1000,
        package: {
          url: 'assets/bundle-10.zip',
          sha256: sha256(packBundle(entries)),
          size: 10,
          build: 10,
          minRuntime,
        },
        platforms: {
          ios: { url: 'https://apps.apple.com/app/id123456' },
        },
      }
      return jsonBytes(manifest)
    }
    let badSig = false

    const remote: UpdaterRemoteFetcher = {
      fetchLatestJson: async () => latestBytes(),
      fetchLatestSignature: async () => (badSig ? Buffer.alloc(64).toString('base64') : kp.signPayload(latestBytes())),
      fetchRevocations: async () => signedRevocations(kp, { sequence: 1 }),
      fetchBundle: async () => packBundle(entries),
      fetchCasAsset: async () => Buffer.from('x'),
    }

    const updater = new OtaUpdaterStateMachine({
      appId: 'dev.kxed.app',
      platform: 'ios',
      runtimeVersion: '1.4.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
      unpackBundle: fakeUnpackBundle,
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

    // 3. sw.js inside native bundle rejected before anything reaches the slot
    badSig = false
    entries = [...entries, { path: 'sw.js', bytes: Buffer.from('self.addEventListener') }]
    minRuntime = '1.0.0'
    const swRes = await updater.checkForUpdate()
    expect(swRes).toEqual({ status: 'rejected', reason: 'forbidden_service_worker_in_native_bundle' })
    expect(writtenPaths).toEqual([])
  })

  it('rejects revocation sequence replay, rolls back revoked active slot, and handles 10s notifyReady timeout', async () => {
    vi.useFakeTimers()
    const kp = createEd25519Keypair()
    const { cas, slotAdapter } = createMemoryStorage()
    const htmlV2 = Buffer.from('<html>v2</html>')
    const htmlV3 = Buffer.from('<html>v3</html>')

    let build = 2
    let html = htmlV2
    let revSeq = 5
    let revokedPackages: string[] = []
    const release = (b = build, h = html) => signedRelease(kp, b, [{ path: 'index.html', bytes: h }])
    const pkgShaV2 = release(2, htmlV2).manifest.package!.sha256
    const pkgShaV3 = release(3, htmlV3).manifest.package!.sha256

    const remote: UpdaterRemoteFetcher = {
      fetchLatestJson: async () => release().latestBytes,
      fetchLatestSignature: async () => release().latestSignature,
      fetchRevocations: async () =>
        signedRevocations(kp, { sequence: revSeq, revoked_packages: revokedPackages }),
      fetchBundle: async () => release().bundleBytes,
      fetchCasAsset: async () => html,
    }

    const updater = new OtaUpdaterStateMachine({
      appId: 'dev.kxed.app',
      platform: 'android',
      runtimeVersion: '1.0.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      readyTimeoutMs: 10_000,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
      unpackBundle: fakeUnpackBundle,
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

    // Replay check: an older, validly signed list (4 < 5) must be rejected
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
    const release = signedRelease(kp, 2, [{ path: 'index.html', bytes: slotFile }])

    let tick = 100
    const remote: UpdaterRemoteFetcher = {
      fetchLatestJson: async () => release.latestBytes,
      fetchLatestSignature: async () => release.latestSignature,
      fetchRevocations: async () => signedRevocations(kp, { sequence: 1 }),
      fetchBundle: async () => release.bundleBytes,
      async fetchCasAsset(path) {
        if (path === 'old.bin') return packOld
        return packNew
      },
    }

    const updater = new OtaUpdaterStateMachine({
      appId: 'dev.kxed.app',
      platform: 'ios',
      runtimeVersion: '1.0.0',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      now: () => (tick += 10),
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      remote,
      unpackBundle: fakeUnpackBundle,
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

describe('compareSemver', () => {
  it('orders pre-releases below their release and compares identifiers per SemVer 2.0', () => {
    expect(compareSemver('0.0.19-alpha.1', '0.0.19')).toBe(-1)
    expect(compareSemver('0.0.19', '0.0.19-alpha.1')).toBe(1)
    expect(compareSemver('0.0.19-alpha.1', '0.0.19-alpha.2')).toBe(-1)
    expect(compareSemver('0.0.19-alpha.10', '0.0.19-alpha.2')).toBe(1)
    expect(compareSemver('1.0.0-alpha', '1.0.0-alpha.1')).toBe(-1)
    expect(compareSemver('1.0.0-1', '1.0.0-alpha')).toBe(-1)
    expect(compareSemver('1.0.0-beta', '1.0.0-alpha')).toBe(1)
    expect(compareSemver('v1.2.3+build.5', '1.2.3')).toBe(0)
    expect(compareSemver('1.2.3-rc.1+a', '1.2.3-rc.1+b')).toBe(0)
    expect(compareSemver('1.10.0', '1.9.0')).toBe(1)
  })

  it('gates a runtime on a pre-release minimum', async () => {
    const kp = createEd25519Keypair()
    const { cas, slotAdapter } = createMemoryStorage()
    const release = signedRelease(kp, 2, [], '0.0.19')
    const updater = new OtaUpdaterStateMachine({
      appId: 'dev.kxed.app',
      platform: 'android',
      runtimeVersion: '0.0.19-alpha.1',
      publicKeyBase64: kp.publicKeyBase64,
      initialBuild: 1,
      cas,
      slots: slotAdapter,
      crypto: nodeCrypto,
      unpackBundle: fakeUnpackBundle,
      remote: {
        fetchLatestJson: async () => release.latestBytes,
        fetchLatestSignature: async () => release.latestSignature,
        fetchRevocations: async () => null,
        fetchBundle: async () => release.bundleBytes,
        fetchCasAsset: async () => Buffer.from(''),
      },
    })
    expect((await updater.checkForUpdate()).status).toBe('runtime_update_required')
  })
})
