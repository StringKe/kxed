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

export interface AssetBundleManagerOptions {
  backend?: AssetsBackendLike
}

/** 分包资源管理器：封装 Pixi Assets 分包加载、进度聚合与批量 unload 显存释放，兼容 AssetPack manifest。 */
export class AssetBundleManager {
  private readonly backend: AssetsBackendLike
  private readonly loadedBundles = new Set<string>()
  private readonly pendingLoads = new Map<string, Promise<unknown>>()
  private manifestInitialized = false

  constructor(options: AssetBundleManagerOptions = {}) {
    this.backend = options.backend ?? (Assets as unknown as AssetsBackendLike)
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

  async unloadBundle(bundleId: string): Promise<void> {
    await this.backend.unloadBundle(bundleId)
    this.loadedBundles.delete(bundleId)
  }

  async unloadBundles(bundleIds: readonly string[]): Promise<void> {
    if (bundleIds.length === 0) return
    await this.backend.unloadBundle([...bundleIds])
    for (const id of bundleIds) {
      this.loadedBundles.delete(id)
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
