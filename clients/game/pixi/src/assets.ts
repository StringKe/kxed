import {
  Assets,
  type AssetInitOptions,
  type AssetsManifest,
  type ProgressCallback,
  type UnresolvedAsset,
} from 'pixi.js'

export interface AssetsBackendLike {
  init(options?: AssetInitOptions): Promise<void>
  addBundle(bundleId: string, assets: Record<string, string | UnresolvedAsset> | UnresolvedAsset[]): void
  loadBundle<T = Record<string, unknown>>(bundleIds: string | string[], onProgress?: ProgressCallback): Promise<T>
  backgroundLoadBundle(bundleIds: string | string[]): Promise<void>
  unloadBundle(bundleIds: string | string[]): Promise<void>
}

export interface DeliveryPackAssetEntry {
  path: string
  sha256: string
  alias?: string
  size?: number
}

/** 对应服务端 DeliveryPlugin `packs/<pack-id>/pack.json` 的按需分包清单。 */
export interface DeliveryPackManifest {
  id: string
  version: string
  min_shell_build?: number
  sha256: string
  assets: readonly DeliveryPackAssetEntry[]
}

/** 对接客户端公共 CAS 共享池（`assets-cas/<sha256>`）与 LRU 配额清理。 */
export interface AssetCasPool {
  resolveAssetUrl(packId: string, entry: DeliveryPackAssetEntry): string | Promise<string>
  touchPack?(packId: string, manifest: DeliveryPackManifest): void | Promise<void>
  releasePack?(packId: string): void | Promise<void>
}

export interface AssetBundleManagerOptions {
  backend?: AssetsBackendLike
  casPool?: AssetCasPool
  deliveryBaseUrl?: string
  shellBuild?: number
}

/** 分包资源管理器：对接 DeliveryPlugin packs/<pack-id> 与 CAS 共享池，支持分包加载与 unload 释放 GPU 纹理。 */
export class AssetBundleManager {
  private readonly backend: AssetsBackendLike
  private readonly casPool?: AssetCasPool
  private readonly deliveryBaseUrl: string
  private readonly shellBuild?: number
  private readonly loadedBundles = new Set<string>()
  private readonly registeredPacks = new Map<string, DeliveryPackManifest>()
  private readonly pendingLoads = new Map<string, Promise<unknown>>()
  private manifestInitialized = false

  constructor(options: AssetBundleManagerOptions = {}) {
    this.backend = options.backend ?? (Assets as unknown as AssetsBackendLike)
    this.casPool = options.casPool
    this.deliveryBaseUrl = (options.deliveryBaseUrl ?? '/_delivery').replace(/\/$/, '')
    this.shellBuild = options.shellBuild
  }

  async initManifest(manifest: string | AssetsManifest, options?: Omit<AssetInitOptions, 'manifest'>): Promise<void> {
    if (this.manifestInitialized) return
    await this.backend.init({
      ...options,
      manifest,
    })
    this.manifestInitialized = true
  }

  registerBundle(bundleId: string, assets: Record<string, string | UnresolvedAsset> | UnresolvedAsset[]): void {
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

    this.backend.addBundle(manifest.id, mappedAssets)
    this.registeredPacks.set(manifest.id, manifest)
  }

  /** 加载已签名分包并在 CAS 池记录最近使用时间（配合 LRU 配额治理）。 */
  async loadDeliveryPack<T = Record<string, unknown>>(
    manifest: DeliveryPackManifest,
    onProgress?: ProgressCallback,
  ): Promise<T> {
    const existing = this.registeredPacks.get(manifest.id)
    if (!existing || existing.sha256 !== manifest.sha256) {
      await this.registerDeliveryPack(manifest)
    }
    const result = await this.loadBundle<T>(manifest.id, onProgress)
    await this.casPool?.touchPack?.(manifest.id, manifest)
    return result
  }

  async loadBundle<T = Record<string, unknown>>(bundleId: string, onProgress?: ProgressCallback): Promise<T> {
    const existing = this.pendingLoads.get(bundleId)
    if (existing) {
      return (await existing) as T
    }

    const promise = this.backend
      .loadBundle<T>(bundleId, onProgress)
      .then((result) => {
        this.loadedBundles.add(bundleId)
        return result
      })
      .finally(() => {
        this.pendingLoads.delete(bundleId)
      })

    this.pendingLoads.set(bundleId, promise)
    return promise
  }

  async loadBundles(bundleIds: readonly string[], onProgress?: ProgressCallback): Promise<Record<string, unknown>> {
    if (bundleIds.length === 0) {
      onProgress?.(1)
      return {}
    }

    const perBundleProgress = new Map<string, number>()
    for (const id of bundleIds) {
      perBundleProgress.set(id, 0)
    }

    const reportTotal = () => {
      if (!onProgress) return
      let sum = 0
      for (const value of perBundleProgress.values()) {
        sum += value
      }
      onProgress(Math.min(1, sum / bundleIds.length))
    }

    const entries = await Promise.all(
      bundleIds.map(async (id) => {
        const result = await this.loadBundle(id, (p) => {
          perBundleProgress.set(id, Math.max(0, Math.min(1, p)))
          reportTotal()
        })
        perBundleProgress.set(id, 1)
        reportTotal()
        return [id, result] as const
      }),
    )

    return Object.fromEntries(entries)
  }

  backgroundLoad(bundleIds: string | string[]): Promise<void> {
    return this.backend.backgroundLoadBundle(bundleIds)
  }

  /** 卸载分包以释放 GPU 纹理，并通知公共 CAS 池减少引用或按 LRU 清理。 */
  async unloadBundle(bundleId: string): Promise<void> {
    await this.backend.unloadBundle(bundleId)
    this.loadedBundles.delete(bundleId)
    if (this.registeredPacks.has(bundleId)) {
      await this.casPool?.releasePack?.(bundleId)
    }
  }

  async unloadPack(packId: string): Promise<void> {
    await this.unloadBundle(packId)
  }

  async unloadBundles(bundleIds: readonly string[]): Promise<void> {
    if (bundleIds.length === 0) return
    await this.backend.unloadBundle([...bundleIds])
    for (const id of bundleIds) {
      this.loadedBundles.delete(id)
      if (this.registeredPacks.has(id)) {
        await this.casPool?.releasePack?.(id)
      }
    }
  }

  async unloadAll(): Promise<void> {
    const all = Array.from(this.loadedBundles)
    await this.unloadBundles(all)
  }

  isLoaded(bundleId: string): boolean {
    return this.loadedBundles.has(bundleId)
  }

  getLoadedBundles(): string[] {
    return Array.from(this.loadedBundles)
  }
}

export function createAssetBundleManager(options?: AssetBundleManagerOptions): AssetBundleManager {
  return new AssetBundleManager(options)
}
