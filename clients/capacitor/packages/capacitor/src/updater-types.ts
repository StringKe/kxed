export interface DeliveryManifestPackage {
  url: string
  sha256: string
  size: number
  build: number
  minRuntime: string
  releaseKeyId?: string
}

/** The delivery server serializes runtime platform assets and patches with snake_case fields. */
export interface DeliveryPatchAsset {
  url: string
  sha256: string
  size_bytes: number
}

export interface DeliveryPlatformAsset {
  url: string
  sha256?: string
  size_bytes?: number
  patches?: Record<string, DeliveryPatchAsset>
}

export interface DeliveryManifestNotesEntry {
  url: string
  sha256: string
}

export interface DeliveryManifest {
  version: string
  build: number
  notes?: string
  localizedNotes?: Record<string, DeliveryManifestNotesEntry>
  package?: DeliveryManifestPackage
  platforms?: Record<string, DeliveryPlatformAsset>
  publishedAt: number
}

/** Wire shape of the delivery server's `revocations.json`, which serializes snake_case fields. */
export interface RevocationList {
  app_id: string
  sequence: number
  revoked_keys: string[]
  revoked_packages: string[]
  revoked_packs?: string[]
  updated_at_ms: number
}

export interface AssetManifestEntry {
  path: string
  sha256: string
  size: number
}

export interface PackManifest {
  id: string
  version: string
  build?: number
  minShellBuild: number
  sha256: string
  url?: string
  entry?: string
  permissions: string[]
  connectSrc?: string[]
  files?: AssetManifestEntry[]
}

export type UpdaterLifecycleState =
  | 'idle'
  | 'checking'
  | 'revocation_check'
  | 'runtime_update_required'
  | 'downloading_bundle'
  | 'staged_slot'
  | 'pending_confirm'
  | 'healthy'
  | 'rollback'

export type SlotName = 'slot-a' | 'slot-b' | 'builtin'

export interface UpdaterConfigureOptions {
  baseUrl: string
  appId: string
  channel: string
  publicKeyBase64: string
  runtimeVersion: string
  readyTimeoutMs?: number
  deliveryPrefix?: string
}

export interface RuntimeUpdateInfo {
  required: true
  currentRuntime: string
  minRuntime: string
  platform: 'ios' | 'android' | string
  storeUrl?: string
  asset?: DeliveryPlatformAsset
}

export interface UpdateCheckResult {
  status: 'up_to_date' | 'staged' | 'runtime_update_required' | 'revoked_rollback' | 'rejected'
  build?: number
  version?: string
  slot?: SlotName
  downloadedBytes?: number
  reusedCasFiles?: number
  runtimeUpdate?: RuntimeUpdateInfo
  reason?: string
}

export interface UpdaterStateSnapshot {
  lifecycle: UpdaterLifecycleState
  activeSlot: SlotName
  activeBuild: number
  lastHealthySlot: SlotName
  lastHealthyBuild: number
  stagedSlot?: SlotName
  stagedBuild?: number
  pendingConfirm: boolean
  revocationSequence: number
  blacklistedBuilds: number[]
  casFileCount: number
  casTotalBytes: number
  installedPacks: string[]
}

export interface LruCleanupResult {
  evictedHashes: string[]
  freedBytes: number
  remainingBytes: number
}

export interface KxedUpdaterPlugin {
  configure(options: UpdaterConfigureOptions): Promise<void>
  checkForUpdate(): Promise<UpdateCheckResult>
  applyStaged(options?: { clearHttpCache?: boolean }): Promise<{ applied: boolean; activeSlot: SlotName; build: number }>
  notifyReady(): Promise<{ confirmed: boolean; activeSlot: SlotName; build: number }>
  cleanupLru(options: { maxBytes: number }): Promise<LruCleanupResult>
  /** The native side fetches `pack.json` and `pack.json.sig` itself, so the manifest it trusts never comes from JS. */
  installPack(options: { packId: string }): Promise<{ installed: boolean; packId: string; reusedCasFiles: number }>
  getState(): Promise<UpdaterStateSnapshot>
  openRuntimeUpdate(options: { platformAsset: DeliveryPlatformAsset; expectedRuntimeVersion?: string }): Promise<{ action: 'store_opened' | 'apk_installer_launched' }>
  addListener(
    eventName: 'updaterStateChanged' | 'runtimeUpdateRequired',
    listenerFunc: (event: Record<string, unknown>) => void,
  ): Promise<{ remove(): Promise<void> }>
}
