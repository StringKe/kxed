import { cleanupCasLru } from './updater-lru.js'
import {
  compareSemver,
  type CasStoreAdapter,
  type SlotStorageAdapter,
  type UpdaterCryptoAdapter,
  type UpdaterRemoteFetcher,
} from './updater-client.js'
import type {
  DeliveryPlatformAsset,
  LruCleanupResult,
  PackManifest,
  SlotName,
  UpdateCheckResult,
  UpdaterLifecycleState,
  UpdaterStateSnapshot,
} from './types.js'

export * from './updater-client.js'

export interface UpdaterEngineOptions {
  platform: 'ios' | 'android'
  runtimeVersion: string
  publicKeyBase64: string
  initialBuild: number
  initialSlot?: SlotName
  readyTimeoutMs?: number
  cas: CasStoreAdapter
  slots: SlotStorageAdapter
  crypto: UpdaterCryptoAdapter
  remote: UpdaterRemoteFetcher
  now?: () => number
  onRuntimeUpdateRequired?: (info: { currentRuntime: string; minRuntime: string; asset?: DeliveryPlatformAsset }) => void
}

/** Reference A/B-slot + CAS pool + Ed25519 + revocation + notifyReady watchdog state machine. */
export class OtaUpdaterStateMachine {
  private lifecycle: UpdaterLifecycleState = 'idle'
  private activeSlot: SlotName
  private activeBuild: number
  private activeSha256?: string
  private activeKeyId?: string
  private lastHealthySlot: SlotName
  private lastHealthyBuild: number
  private lastHealthySha256?: string
  private stagedSlot?: 'slot-a' | 'slot-b'
  private stagedBuild?: number
  private stagedSha256?: string
  private stagedKeyId?: string
  private pendingConfirm = false
  private revocationSequence = 0
  private readonly blacklistedBuilds = new Set<number>()
  private readonly installedPacks = new Map<string, PackManifest>()
  private readonly packHashes = new Map<string, string[]>()
  private readyTimer?: ReturnType<typeof setTimeout>
  private readonly now: () => number

  constructor(private readonly opts: UpdaterEngineOptions) {
    this.activeSlot = opts.initialSlot ?? 'builtin'
    this.activeBuild = opts.initialBuild
    this.lastHealthySlot = this.activeSlot
    this.lastHealthyBuild = opts.initialBuild
    this.now = opts.now ?? (() => Date.now())
  }

  async getSnapshot(): Promise<UpdaterStateSnapshot> {
    const entries = await this.opts.cas.listEntries()
    return {
      lifecycle: this.lifecycle,
      activeSlot: this.activeSlot,
      activeBuild: this.activeBuild,
      lastHealthySlot: this.lastHealthySlot,
      lastHealthyBuild: this.lastHealthyBuild,
      stagedSlot: this.stagedSlot,
      stagedBuild: this.stagedBuild,
      pendingConfirm: this.pendingConfirm,
      revocationSequence: this.revocationSequence,
      blacklistedBuilds: [...this.blacklistedBuilds].sort((a, b) => a - b),
      casFileCount: entries.length,
      casTotalBytes: entries.reduce((sum, item) => sum + item.size, 0),
      installedPacks: [...this.installedPacks.keys()].sort(),
    }
  }

  /** Simulates detecting an unconfirmed boot on cold launch before `notifyReady()`. */
  async recoverFromBootCrashIfPending(): Promise<boolean> {
    if (!this.pendingConfirm) return false
    await this.rollback('boot_crash_before_notify_ready')
    return true
  }

  async checkForUpdate(): Promise<UpdateCheckResult> {
    this.lifecycle = 'checking'
    const { bytes: manifestBytes, manifest } = await this.opts.remote.fetchLatestJson()
    const signature = await this.opts.remote.fetchLatestSignature()

    const manifestValid = await this.opts.crypto.verifyEd25519(
      this.opts.publicKeyBase64,
      manifestBytes,
      signature,
    )
    if (!manifestValid) {
      this.lifecycle = 'idle'
      return { status: 'rejected', reason: 'invalid_manifest_signature' }
    }

    this.lifecycle = 'revocation_check'
    const { list: revocations } = await this.opts.remote.fetchRevocations()
    if (revocations.sequence < this.revocationSequence) {
      this.lifecycle = 'idle'
      return { status: 'rejected', reason: 'revocation_sequence_rollback' }
    }
    this.revocationSequence = revocations.sequence

    const isRevokedShaOrKey = (sha?: string, keyId?: string): boolean => {
      if (sha && revocations.revokedPackages.some((x) => x.toLowerCase() === sha.toLowerCase())) return true
      if (keyId && revocations.revokedKeys.some((x) => x.toLowerCase() === keyId.toLowerCase())) return true
      return false
    }

    for (const [packId, pack] of [...this.installedPacks.entries()]) {
      if (isRevokedShaOrKey(pack.sha256)) {
        this.installedPacks.delete(packId)
        this.packHashes.delete(packId)
      }
    }

    if (isRevokedShaOrKey(this.activeSha256, this.activeKeyId)) {
      await this.rollback('active_slot_revoked')
      return { status: 'revoked_rollback', reason: 'active_slot_revoked', build: this.activeBuild }
    }

    const pkg = manifest.package
    if (!pkg) {
      this.lifecycle = 'idle'
      return { status: 'up_to_date', build: this.activeBuild, version: manifest.version }
    }

    if (compareSemver(this.opts.runtimeVersion, pkg.minRuntime) < 0) {
      this.lifecycle = 'runtime_update_required'
      const platformAsset = manifest.platforms?.[this.opts.platform]
      this.opts.onRuntimeUpdateRequired?.({
        currentRuntime: this.opts.runtimeVersion,
        minRuntime: pkg.minRuntime,
        asset: platformAsset,
      })
      this.lifecycle = 'idle'
      return {
        status: 'runtime_update_required',
        runtimeUpdate: {
          required: true,
          currentRuntime: this.opts.runtimeVersion,
          minRuntime: pkg.minRuntime,
          platform: this.opts.platform,
          storeUrl: platformAsset?.url,
          asset: platformAsset,
        },
      }
    }

    if (isRevokedShaOrKey(pkg.sha256, pkg.releaseKeyId)) {
      this.blacklistedBuilds.add(pkg.build)
      this.lifecycle = 'idle'
      return { status: 'rejected', reason: 'candidate_package_revoked', build: pkg.build }
    }

    if (this.blacklistedBuilds.has(pkg.build)) {
      this.lifecycle = 'idle'
      return { status: 'rejected', reason: 'build_blacklisted', build: pkg.build }
    }

    if (pkg.build <= this.activeBuild) {
      this.lifecycle = 'idle'
      return { status: 'up_to_date', build: this.activeBuild, version: manifest.version }
    }

    this.lifecycle = 'downloading_bundle'
    const assetManifest = await this.opts.remote.fetchAssetManifest(pkg.url)
    const targetSlot: 'slot-a' | 'slot-b' = this.activeSlot === 'slot-a' ? 'slot-b' : 'slot-a'
    await this.opts.slots.clearSlot(targetSlot)

    let downloadedBytes = 0
    let reusedCasFiles = 0

    for (const file of assetManifest.files) {
      if (file.path === 'sw.js' || file.path.endsWith('/sw.js')) {
        await this.opts.slots.clearSlot(targetSlot)
        this.lifecycle = 'idle'
        return { status: 'rejected', reason: 'forbidden_service_worker_in_native_bundle' }
      }
      if (await this.opts.cas.has(file.sha256)) {
        const cached = await this.opts.cas.get(file.sha256)
        if (cached && (await this.opts.crypto.sha256Hex(cached)) === file.sha256.toLowerCase()) {
          reusedCasFiles += 1
          await this.opts.cas.touch(file.sha256, this.now())
          await this.opts.slots.writeSlotFile(targetSlot, file.path, file.sha256)
          continue
        }
      }
      const bytes = await this.opts.remote.fetchCasAsset(file.path, file.sha256)
      if ((await this.opts.crypto.sha256Hex(bytes)) !== file.sha256.toLowerCase()) {
        await this.opts.slots.clearSlot(targetSlot)
        this.lifecycle = 'idle'
        return { status: 'rejected', reason: `sha256_mismatch:${file.path}` }
      }
      downloadedBytes += bytes.byteLength
      await this.opts.cas.put(file.sha256, bytes)
      await this.opts.cas.touch(file.sha256, this.now())
      await this.opts.slots.writeSlotFile(targetSlot, file.path, file.sha256)
    }

    this.stagedSlot = targetSlot
    this.stagedBuild = pkg.build
    this.stagedSha256 = pkg.sha256
    this.stagedKeyId = pkg.releaseKeyId
    this.lifecycle = 'staged_slot'

    return {
      status: 'staged',
      build: pkg.build,
      version: manifest.version,
      slot: targetSlot,
      downloadedBytes,
      reusedCasFiles,
    }
  }

  async applyStaged(clearHttpCache = true): Promise<{ applied: boolean; activeSlot: SlotName; build: number }> {
    if (!this.stagedSlot || this.stagedBuild === undefined) {
      return { applied: false, activeSlot: this.activeSlot, build: this.activeBuild }
    }
    const nextSlot = this.stagedSlot
    const nextBuild = this.stagedBuild
    const nextSha = this.stagedSha256
    const nextKeyId = this.stagedKeyId

    this.stagedSlot = undefined
    this.stagedBuild = undefined
    this.stagedSha256 = undefined
    this.stagedKeyId = undefined

    this.activeSlot = nextSlot
    this.activeBuild = nextBuild
    this.activeSha256 = nextSha
    this.activeKeyId = nextKeyId
    this.pendingConfirm = true
    this.lifecycle = 'pending_confirm'

    await this.opts.slots.switchBasePath(nextSlot, clearHttpCache)
    this.armReadyWatchdog()
    return { applied: true, activeSlot: this.activeSlot, build: this.activeBuild }
  }

  private armReadyWatchdog(): void {
    this.disarmReadyWatchdog()
    const timeoutMs = this.opts.readyTimeoutMs ?? 10_000
    this.readyTimer = setTimeout(() => {
      if (this.pendingConfirm) void this.rollback('notify_ready_timeout')
    }, timeoutMs)
  }

  private disarmReadyWatchdog(): void {
    if (this.readyTimer) {
      clearTimeout(this.readyTimer)
      this.readyTimer = undefined
    }
  }

  async notifyReady(): Promise<{ confirmed: boolean; activeSlot: SlotName; build: number }> {
    this.disarmReadyWatchdog()
    if (!this.pendingConfirm) {
      this.lifecycle = 'healthy'
      return { confirmed: true, activeSlot: this.activeSlot, build: this.activeBuild }
    }
    this.pendingConfirm = false
    this.lastHealthySlot = this.activeSlot
    this.lastHealthyBuild = this.activeBuild
    this.lastHealthySha256 = this.activeSha256
    this.lifecycle = 'healthy'
    return { confirmed: true, activeSlot: this.activeSlot, build: this.activeBuild }
  }

  async rollback(_reason: string): Promise<void> {
    this.disarmReadyWatchdog()
    this.lifecycle = 'rollback'
    if ((this.activeSlot !== this.lastHealthySlot && this.activeBuild > 0) || this.activeSha256) {
      this.blacklistedBuilds.add(this.activeBuild)
    }
    this.pendingConfirm = false
    const target = this.lastHealthySlot === this.activeSlot ? 'builtin' : this.lastHealthySlot
    this.activeSlot = target
    this.activeBuild = target === 'builtin' ? this.opts.initialBuild : this.lastHealthyBuild
    this.activeSha256 = target === 'builtin' ? undefined : this.lastHealthySha256
    await this.opts.slots.switchBasePath(this.activeSlot, true)
    this.lifecycle = 'idle'
  }

  async installPack(pack: PackManifest): Promise<{ installed: boolean; packId: string; reusedCasFiles: number }> {
    if (this.activeBuild < pack.minShellBuild) {
      throw new Error(`Pack "${pack.id}" requires shell build >= ${pack.minShellBuild}, current is ${this.activeBuild}`)
    }
    let reusedCasFiles = 0
    const hashes: string[] = []
    for (const file of pack.files ?? []) {
      if (await this.opts.cas.has(file.sha256)) {
        reusedCasFiles += 1
        await this.opts.cas.touch(file.sha256, this.now())
        hashes.push(file.sha256)
        continue
      }
      const bytes = await this.opts.remote.fetchCasAsset(file.path, file.sha256)
      if ((await this.opts.crypto.sha256Hex(bytes)) !== file.sha256.toLowerCase()) {
        throw new Error(`Pack asset SHA-256 mismatch for ${file.path}`)
      }
      await this.opts.cas.put(file.sha256, bytes)
      await this.opts.cas.touch(file.sha256, this.now())
      hashes.push(file.sha256)
    }
    this.installedPacks.set(pack.id, pack)
    this.packHashes.set(pack.id, hashes)
    return { installed: true, packId: pack.id, reusedCasFiles }
  }

  cleanupLru(maxBytes: number): Promise<LruCleanupResult> {
    return cleanupCasLru({
      maxBytes,
      activeSlot: this.activeSlot,
      lastHealthySlot: this.lastHealthySlot,
      cas: this.opts.cas,
      slots: this.opts.slots,
      installedPacks: this.installedPacks,
      packHashes: this.packHashes,
    })
  }
}
