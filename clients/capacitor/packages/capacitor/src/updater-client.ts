import { resolvePlugin } from './plugins.js'
import type {
  DeliveryPlatformAsset,
  KxedUpdaterPlugin,
  LruCleanupResult,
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

  /** Installs `packs/<packId>` from the configured delivery channel after verifying `pack.json.sig` natively. */
  installPack(packId: string): Promise<{ installed: boolean; packId: string; reusedCasFiles: number }> {
    return this.plugin.installPack({ packId })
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

/** SemVer 2.0 precedence: build metadata is ignored, a pre-release sorts below its release. */
export function compareSemver(a: string, b: string): number {
  const parse = (v: string) => {
    const noBuild = v.trim().replace(/^v/i, '').split('+')[0]!
    const dash = noBuild.indexOf('-')
    const core = dash < 0 ? noBuild : noBuild.slice(0, dash)
    const nums = core.split('.').map((part) => {
      const n = Number(part)
      return Number.isFinite(n) ? n : 0
    })
    return { nums, pre: dash < 0 ? [] : noBuild.slice(dash + 1).split('.') }
  }
  const pa = parse(a)
  const pb = parse(b)
  const len = Math.max(pa.nums.length, pb.nums.length, 3)
  for (let i = 0; i < len; i += 1) {
    const va = pa.nums[i] ?? 0
    const vb = pb.nums[i] ?? 0
    if (va < vb) return -1
    if (va > vb) return 1
  }
  if (pa.pre.length === 0 && pb.pre.length === 0) return 0
  if (pa.pre.length === 0) return 1
  if (pb.pre.length === 0) return -1
  for (let i = 0; i < Math.max(pa.pre.length, pb.pre.length); i += 1) {
    const ia = pa.pre[i]
    const ib = pb.pre[i]
    if (ia === undefined) return -1
    if (ib === undefined) return 1
    const na = /^\d+$/.test(ia)
    const nb = /^\d+$/.test(ib)
    if (na && nb) {
      if (Number(ia) !== Number(ib)) return Number(ia) < Number(ib) ? -1 : 1
    } else if (na !== nb) {
      return na ? -1 : 1
    } else if (ia !== ib) {
      return ia < ib ? -1 : 1
    }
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
  /** Raw `latest.json` bytes; the state machine parses exactly the bytes it verified. */
  fetchLatestJson(): Promise<Uint8Array>
  /** Base64 Ed25519 signature from `latest.json.sig`. */
  fetchLatestSignature(): Promise<string>
  /** Raw `revocations.json` bytes and the base64 body of `revocations.json.sig`; `null` when the server answers 404. */
  fetchRevocations(): Promise<{ bytes: Uint8Array; signature: string } | null>
  /** Whole bundle bytes at `package.url`; their SHA-256 must equal the signed `package.sha256`. */
  fetchBundle(packageUrl: string): Promise<Uint8Array>
  /** Pack asset bytes for `installPack`. */
  fetchCasAsset(path: string, sha256: string): Promise<Uint8Array>
}
