import type {
  AssetInitOptions,
  AssetsManifest,
  ProgressCallback,
  UnresolvedAsset,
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

export interface AssetBundleScope {
  readonly id: string
  isDisposed(): boolean
  loadBundle<T = Record<string, unknown>>(bundleId: string, onProgress?: ProgressCallback): Promise<T>
  loadBundles(bundleIds: readonly string[], onProgress?: ProgressCallback): Promise<Record<string, unknown>>
  loadDeliveryPack<T = Record<string, unknown>>(
    manifest: DeliveryPackManifest,
    onProgress?: ProgressCallback,
  ): Promise<T>
  backgroundLoad(bundleIds: string | string[]): Promise<void>
  releaseBundle(bundleId: string): Promise<void>
  releaseBundles(bundleIds: readonly string[]): Promise<void>
  releaseAll(): Promise<void>
  getHeldBundles(): string[]
  dispose(): Promise<void>
}

/** 场景退出或主动卸载取消在途资源加载时抛出的结构化取消错误。 */
export class AssetBundleCancelledError extends Error {
  readonly code = 'ASSET_BUNDLE_CANCELLED'
  readonly bundleId: string
  readonly scopeId?: string

  constructor(bundleId: string, scopeId?: string) {
    super(
      scopeId
        ? `Asset bundle "${bundleId}" load cancelled by scope "${scopeId}"`
        : `Asset bundle "${bundleId}" load cancelled`,
    )
    this.name = 'AssetBundleCancelledError'
    this.bundleId = bundleId
    this.scopeId = scopeId
  }
}

export function isAssetBundleCancelledError(error: unknown): error is AssetBundleCancelledError {
  return (
    error instanceof AssetBundleCancelledError ||
    (typeof error === 'object' &&
      error !== null &&
      'code' in error &&
      (error as { code?: unknown }).code === 'ASSET_BUNDLE_CANCELLED')
  )
}

export type { AssetInitOptions, AssetsManifest, ProgressCallback, UnresolvedAsset }
