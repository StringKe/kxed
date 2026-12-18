import { Assets } from 'pixi.js'
import { BundleLifecycleStore } from './assets_lifecycle.js'
import {
  AssetBundleCancelledError,
  isAssetBundleCancelledError,
  type AssetBundleManagerOptions,
  type AssetBundleScope,
  type AssetCasPool,
  type AssetInitOptions,
  type AssetsBackendLike,
  type AssetsManifest,
  type DeliveryPackAssetEntry,
  type DeliveryPackManifest,
  type ProgressCallback,
  type UnresolvedAsset,
} from './assets_types.js'

export {
  AssetBundleCancelledError,
  isAssetBundleCancelledError,
  type AssetBundleManagerOptions,
  type AssetBundleScope,
  type AssetCasPool,
  type AssetsBackendLike,
  type DeliveryPackAssetEntry,
  type DeliveryPackManifest,
}

const DIRECT_OWNER = '__direct__'

/** 分包资源管理器：支持按场景引用计数、在途加载取消回收、DeliveryPlugin 分包与 CAS 共享池治理。 */
export class AssetBundleManager {
  private readonly backend: AssetsBackendLike
  private readonly casPool?: AssetCasPool
  private readonly deliveryBaseUrl: string
  private readonly shellBuild?: number
  private readonly registeredPacks = new Map<string, DeliveryPackManifest>()
  private readonly lifecycle: BundleLifecycleStore
  private readonly addressOwners = new Map<string, string>()
  private readonly activeLoads = new Map<string, number>()
  private manifestInitialized = false
  private scopeSeq = 0
  private unloadAllEpoch = 0

  constructor(options: AssetBundleManagerOptions = {}) {
    this.backend = options.backend ?? (Assets as unknown as AssetsBackendLike)
    this.casPool = options.casPool
    this.deliveryBaseUrl = (options.deliveryBaseUrl ?? '/_delivery').replace(/\/$/, '')
    this.shellBuild = options.shellBuild
    this.lifecycle = new BundleLifecycleStore(this.backend, async (bundleId) => {
      if (this.registeredPacks.has(bundleId)) {
        await this.casPool?.releasePack?.(bundleId)
      }
    })
  }

  async initManifest(manifest: string | AssetsManifest, options?: Omit<AssetInitOptions, 'manifest'>): Promise<void> {
    if (this.manifestInitialized) return
    await this.backend.init({ ...options, manifest })
    this.manifestInitialized = true
  }

  registerBundle(bundleId: string, assets: Record<string, string | UnresolvedAsset> | UnresolvedAsset[]): void {
    const list: Array<string | UnresolvedAsset> = Array.isArray(assets) ? assets : Object.values(assets)
    const addresses = list.flatMap((asset): string[] => {
      const src: unknown = typeof asset === 'string' ? asset : asset.src
      return (Array.isArray(src) ? src : [src]).filter((s): s is string => typeof s === 'string')
    })
    this.claimAddresses(bundleId, addresses)
    this.backend.addBundle(bundleId, assets)
  }

  /** 注册来自 DeliveryPlugin `packs/<pack-id>` 的按需分包清单，并从 CAS 共享池或增量地址映射资产路径。 */
  async registerDeliveryPack(manifest: DeliveryPackManifest): Promise<void> {
    if (
      manifest.min_shell_build !== undefined &&
      this.shellBuild !== undefined &&
      this.shellBuild < manifest.min_shell_build
    ) {
      throw new Error(
        `pack ${manifest.id} requires shell build >= ${manifest.min_shell_build}, current is ${this.shellBuild}`,
      )
    }

    const mappedAssets: Record<string, string> = {}
    for (const entry of manifest.assets) {
      const alias = entry.alias ?? entry.path
      const url = this.casPool
        ? await this.casPool.resolveAssetUrl(manifest.id, entry)
        : `${this.deliveryBaseUrl}/packs/${encodeURIComponent(manifest.id)}/assets/${entry.path.replace(/^\/+/, '')}`
      mappedAssets[alias] = url
    }

    this.claimAddresses(manifest.id, Object.values(mappedAssets))
    this.backend.addBundle(manifest.id, mappedAssets)
    this.registeredPacks.set(manifest.id, manifest)
  }

  /** 创建绑定场景生命周期的资源作用域：退出时自动取消在途加载并按引用计数释放独占资源。 */
  createScope(label?: string): AssetBundleScope {
    const seq = ++this.scopeSeq
    const id = label?.trim() || `scope-${seq}`
    const ownerKey = `${id}#${seq}`
    let disposed = false
    const isDisposed = () => disposed

    return {
      id,
      isDisposed,
      loadBundle: <T = Record<string, unknown>>(bundleId: string, onProgress?: ProgressCallback) =>
        this.lifecycle.acquire<T>(ownerKey, id, bundleId, onProgress, isDisposed),
      loadBundles: (bundleIds: readonly string[], onProgress?: ProgressCallback) =>
        this.loadBundlesForOwner(ownerKey, id, bundleIds, onProgress, isDisposed),
      loadDeliveryPack: <T = Record<string, unknown>>(manifest: DeliveryPackManifest, onProgress?: ProgressCallback) =>
        this.loadDeliveryPackForOwner<T>(ownerKey, id, manifest, onProgress, isDisposed),
      backgroundLoad: (bundleIds: string | string[]) => this.lifecycle.backgroundLoad(ownerKey, bundleIds, isDisposed),
      releaseBundle: (bundleId: string) => this.lifecycle.releaseOwnerBundles(ownerKey, [bundleId], id, false),
      releaseBundles: (bundleIds: readonly string[]) =>
        this.lifecycle.releaseOwnerBundles(ownerKey, bundleIds, id, false),
      releaseAll: () => this.releaseOwnerAll(ownerKey, id),
      getHeldBundles: () => this.lifecycle.getOwnerBundles(ownerKey),
      dispose: async () => {
        if (disposed) return
        disposed = true
        await this.releaseOwnerAll(ownerKey, id)
      },
    }
  }

  loadDeliveryPack<T = Record<string, unknown>>(
    manifest: DeliveryPackManifest,
    onProgress?: ProgressCallback,
  ): Promise<T> {
    return this.loadDeliveryPackForOwner<T>(DIRECT_OWNER, undefined, manifest, onProgress, () => false)
  }

  loadBundle<T = Record<string, unknown>>(bundleId: string, onProgress?: ProgressCallback): Promise<T> {
    return this.lifecycle.acquire<T>(DIRECT_OWNER, undefined, bundleId, onProgress, () => false)
  }

  loadBundles(bundleIds: readonly string[], onProgress?: ProgressCallback): Promise<Record<string, unknown>> {
    return this.loadBundlesForOwner(DIRECT_OWNER, undefined, bundleIds, onProgress, () => false)
  }

  backgroundLoad(bundleIds: string | string[]): Promise<void> {
    return this.lifecycle.backgroundLoad(DIRECT_OWNER, bundleIds, () => false)
  }

  /** 卸载分包以释放 GPU 纹理；若仍有其他场景持有引用则保留，在途加载在完成后确定性回收。 */
  async unloadBundle(bundleId: string): Promise<void> {
    await this.lifecycle.releaseOwnerBundles(DIRECT_OWNER, [bundleId], undefined, true)
  }

  async unloadPack(packId: string): Promise<void> {
    await this.unloadBundle(packId)
  }

  async unloadBundles(bundleIds: readonly string[]): Promise<void> {
    if (bundleIds.length === 0) return
    await this.lifecycle.releaseOwnerBundles(DIRECT_OWNER, bundleIds, undefined, true)
  }

  /** 取消全部在途加载并卸载全部已加载资源包，未完成的在途加载落盘后自动回收。 */
  unloadAll(): Promise<void> {
    this.unloadAllEpoch += 1
    return this.lifecycle.unloadAll()
  }

  whenIdle(): Promise<void> {
    return this.lifecycle.whenIdle()
  }

  isLoaded(bundleId: string): boolean {
    return this.lifecycle.isLoaded(bundleId)
  }

  isLoading(bundleId: string): boolean {
    return this.lifecycle.isLoading(bundleId)
  }

  getRefCount(bundleId: string): number {
    return this.lifecycle.getRefCount(bundleId)
  }

  getLoadedBundles(): string[] {
    return this.lifecycle.getLoadedBundles()
  }

  getPendingBundles(): string[] {
    return this.lifecycle.getPendingBundles()
  }

  private async loadDeliveryPackForOwner<T>(
    ownerKey: string,
    scopeLabel: string | undefined,
    manifest: DeliveryPackManifest,
    onProgress: ProgressCallback | undefined,
    isOwnerDisposed: () => boolean,
  ): Promise<T> {
    if (isOwnerDisposed()) {
      throw new AssetBundleCancelledError(manifest.id, scopeLabel)
    }
    const startEpoch = this.unloadAllEpoch
    const existing = this.registeredPacks.get(manifest.id)
    if (!existing || existing.sha256 !== manifest.sha256) {
      await this.registerDeliveryPack(manifest)
    }
    if (isOwnerDisposed() || this.unloadAllEpoch !== startEpoch) {
      throw new AssetBundleCancelledError(manifest.id, scopeLabel)
    }
    const result = await this.lifecycle.acquire<T>(ownerKey, scopeLabel, manifest.id, onProgress, isOwnerDisposed)
    if (isOwnerDisposed() || this.unloadAllEpoch !== startEpoch) {
      throw new AssetBundleCancelledError(manifest.id, scopeLabel)
    }
    await this.casPool?.touchPack?.(manifest.id, manifest)
    return result
  }

  private async loadBundlesForOwner(
    ownerKey: string,
    scopeLabel: string | undefined,
    bundleIds: readonly string[],
    onProgress: ProgressCallback | undefined,
    isOwnerDisposed: () => boolean,
  ): Promise<Record<string, unknown>> {
    if (isOwnerDisposed()) {
      throw new AssetBundleCancelledError(bundleIds[0] ?? '', scopeLabel)
    }
    if (bundleIds.length === 0) {
      onProgress?.(1)
      return {}
    }

    const uniqueIds = Array.from(new Set(bundleIds))
    const preHeld = new Set(uniqueIds.filter((id) => this.lifecycle.isHeldByOwner(ownerKey, id)))
    const perBundleProgress = new Map<string, number>()
    for (const id of uniqueIds) perBundleProgress.set(id, 0)

    // 同一所有者并发的重叠批次共享同一份持有记录：回滚时跳过仍被其他批次使用的包，避免取消对方的等待者。
    for (const id of uniqueIds) this.bumpActiveLoads(ownerKey, id, 1)

    let failed = false
    const reportTotal = () => {
      if (!onProgress || failed || isOwnerDisposed()) return
      let sum = 0
      for (const value of perBundleProgress.values()) sum += value
      onProgress(Math.min(1, sum / uniqueIds.length))
    }

    try {
      const pairs = await Promise.all(
        uniqueIds.map(async (id) => {
          const result = await this.lifecycle.acquire(
            ownerKey,
            scopeLabel,
            id,
            (p) => {
              if (failed || isOwnerDisposed()) return
              perBundleProgress.set(id, Math.max(0, Math.min(1, p)))
              reportTotal()
            },
            isOwnerDisposed,
          )
          perBundleProgress.set(id, 1)
          reportTotal()
          return [id, result] as const
        }),
      )
      return Object.fromEntries(pairs)
    } catch (error) {
      failed = true
      const toRollback = uniqueIds.filter(
        (id) => !preHeld.has(id) && (this.activeLoads.get(`${ownerKey}\0${id}`) ?? 0) <= 1,
      )
      if (toRollback.length > 0) {
        await this.lifecycle.releaseOwnerBundles(ownerKey, toRollback, scopeLabel, false)
      }
      throw error
    } finally {
      for (const id of uniqueIds) this.bumpActiveLoads(ownerKey, id, -1)
    }
  }

  private bumpActiveLoads(ownerKey: string, bundleId: string, delta: number): void {
    const key = `${ownerKey}\0${bundleId}`
    const next = (this.activeLoads.get(key) ?? 0) + delta
    if (next <= 0) this.activeLoads.delete(key)
    else this.activeLoads.set(key, next)
  }

  /** 同一个地址只能属于一个资源包：后端按地址缓存且卸载不计数，共享地址会让一个包的卸载毁掉另一个包的资源。 */
  private claimAddresses(bundleId: string, addresses: readonly string[]): void {
    for (const address of addresses) {
      const owner = this.addressOwners.get(address)
      if (owner !== undefined && owner !== bundleId) {
        throw new Error(`asset address "${address}" in bundle "${bundleId}" is already registered by bundle "${owner}"`)
      }
    }
    for (const address of addresses) this.addressOwners.set(address, bundleId)
  }

  private async releaseOwnerAll(ownerKey: string, scopeLabel?: string): Promise<void> {
    const owned = this.lifecycle.getOwnerBundles(ownerKey)
    if (owned.length === 0) return
    await this.lifecycle.releaseOwnerBundles(ownerKey, owned, scopeLabel, false)
  }
}

export function createAssetBundleManager(options?: AssetBundleManagerOptions): AssetBundleManager {
  return new AssetBundleManager(options)
}
