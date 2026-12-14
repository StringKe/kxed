import { resolvePlugin } from './plugins.js'
import type {
  AssetManifest,
  DeliveryManifest,
  DeliveryPlatformAsset,
  KxedUpdaterPlugin,
  LruCleanupResult,
  PackManifest,
  RevocationList,
  SlotName,
  UpdateCheckResult,
  UpdaterConfigureOptions,
  UpdaterStateSnapshot,
} from './types.js'

export interface UpdaterControllerOptions extends UpdaterConfigureOptions {
  plugin?: KxedUpdaterPlugin
}

/** High-level wrapper around the native `KxedUpdater` Capacitor plugin. */
export class KxedUpdaterClient {
  private readonly plugin: KxedUpdaterPlugin

  constructor(plugin?: KxedUpdaterPlugin) {
    this.plugin = resolvePlugin<KxedUpdaterPlugin>('KxedUpdater', plugin)
  }

  configure(options: UpdaterConfigureOptions): Promise<void> {
    return this.plugin.configure(options)
  }

  checkForUpdate(): Promise<UpdateCheckResult> {
    return this.plugin.checkForUpdate()
  }

  applyStaged(options?: { clearHttpCache?: boolean }): Promise<{ applied: boolean; activeSlot: SlotName; build: number }> {
    return this.plugin.applyStaged(options)
  }

  notifyReady(): Promise<{ confirmed: boolean; activeSlot: SlotName; build: number }> {
    return this.plugin.notifyReady()
  }

  cleanupLru(maxBytes: number): Promise<LruCleanupResult> {
    return this.plugin.cleanupLru({ maxBytes })
  }

  installPack(
    pack: PackManifest,
    bundleBytesBase64?: string,
  ): Promise<{ installed: boolean; packId: string; reusedCasFiles: number }> {
    return this.plugin.installPack({ pack, bundleBytesBase64 })
  }

  getState(): Promise<UpdaterStateSnapshot> {
    return this.plugin.getState()
  }

  openRuntimeUpdate(
    platformAsset: DeliveryPlatformAsset,
    expectedRuntimeVersion?: string,
  ): Promise<{ action: 'store_opened' | 'apk_installer_launched' }> {
    return this.plugin.openRuntimeUpdate({ platformAsset, expectedRuntimeVersion })
  }
}

export function compareSemver(a: string, b: string): number {
  const parse = (v: string) =>
    v
      .trim()
      .replace(/^v/i, '')
      .split(/[-+]/)[0]!
      .split('.')
      .map((part) => {
        const n = Number(part)
        return Number.isFinite(n) ? n : 0
      })
  const pa = parse(a)
  const pb = parse(b)
  const len = Math.max(pa.length, pb.length, 3)
  for (let i = 0; i < len; i += 1) {
    const va = pa[i] ?? 0
    const vb = pb[i] ?? 0
    if (va < vb) return -1
    if (va > vb) return 1
  }
  return 0
}

export interface CasStoreAdapter {
  has(sha256: string): Promise<boolean>
  get(sha256: string): Promise<Uint8Array | undefined>
  put(sha256: string, bytes: Uint8Array): Promise<void>
  delete(sha256: string): Promise<void>
  listEntries(): Promise<Array<{ sha256: string; size: number; lastAccessedAtMs: number }>>
  touch(sha256: string, accessedAtMs: number): Promise<void>
}

export interface SlotStorageAdapter {
  writeSlotFile(slot: 'slot-a' | 'slot-b', relativePath: string, sha256: string): Promise<void>
  clearSlot(slot: 'slot-a' | 'slot-b'): Promise<void>
  listSlotHashes(slot: SlotName): Promise<string[]>
  switchBasePath(slot: SlotName, clearOriginHttpCache: boolean): Promise<void>
}

export interface UpdaterCryptoAdapter {
  sha256Hex(bytes: Uint8Array): Promise<string>
  verifyEd25519(publicKeyBase64: string, payload: Uint8Array, signatureBase64: string): Promise<boolean>
}

export interface UpdaterRemoteFetcher {
  fetchLatestJson(): Promise<{ bytes: Uint8Array; manifest: DeliveryManifest }>
  fetchLatestSignature(): Promise<string>
  fetchRevocations(): Promise<{ bytes: Uint8Array; list: RevocationList }>
  fetchAssetManifest(packageUrl: string): Promise<AssetManifest>
  fetchCasAsset(path: string, sha256: string): Promise<Uint8Array>
}
