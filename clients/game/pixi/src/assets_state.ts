import {
  AssetBundleCancelledError,
  type ProgressCallback,
} from './assets_types.js'

export interface LoadWaiter {
  readonly ownerKey: string
  readonly scopeLabel?: string
  readonly resolve: (value: unknown) => void
  readonly reject: (reason: unknown) => void
  readonly onProgress?: ProgressCallback
}

export interface UnloadWaiter {
  readonly ownerKey: string
  readonly cancel: () => void
}

export interface InFlightLoad {
  promise: Promise<void>
  readonly waiters: Set<LoadWaiter>
  lastProgress: number
}

export interface BundleState {
  loaded: boolean
  value: unknown
  trackedResources: ReadonlySet<object> | null
  readonly holders: Set<string>
  readonly backgroundHolders: Set<string>
  inFlight: InFlightLoad | null
  unloading: Promise<void> | null
  readonly unloadWaiters: Set<UnloadWaiter>
  backgroundInFlight: Promise<void> | null
  backgroundLoaded: boolean
}

export function createBundleState(): BundleState {
  return {
    loaded: false,
    value: undefined,
    trackedResources: null,
    holders: new Set(),
    backgroundHolders: new Set(),
    inFlight: null,
    unloading: null,
    unloadWaiters: new Set(),
    backgroundInFlight: null,
    backgroundLoaded: false,
  }
}

export function isBundleStateIdle(entry: BundleState): boolean {
  return (
    !entry.loaded &&
    !entry.backgroundLoaded &&
    entry.holders.size === 0 &&
    entry.backgroundHolders.size === 0 &&
    !entry.inFlight &&
    !entry.unloading &&
    !entry.backgroundInFlight &&
    entry.unloadWaiters.size === 0
  )
}

export function cancelWaitersForOwner(
  bundleId: string,
  entry: BundleState,
  ownerKey?: string,
  scopeLabel?: string,
): void {
  if (entry.inFlight) {
    for (const waiter of Array.from(entry.inFlight.waiters)) {
      if (ownerKey !== undefined && waiter.ownerKey !== ownerKey) continue
      entry.inFlight.waiters.delete(waiter)
      waiter.reject(new AssetBundleCancelledError(bundleId, scopeLabel ?? waiter.scopeLabel))
    }
  }
  for (const waiter of Array.from(entry.unloadWaiters)) {
    if (ownerKey !== undefined && waiter.ownerKey !== ownerKey) continue
    waiter.cancel()
  }
}

export function attachWaiterToInFlight<T>(
  inFlight: InFlightLoad,
  ownerKey: string,
  scopeLabel: string | undefined,
  onProgress: ProgressCallback | undefined,
): Promise<T> {
  if (inFlight.lastProgress > 0) onProgress?.(inFlight.lastProgress)
  return new Promise<T>((resolve, reject) => {
    inFlight.waiters.add({
      ownerKey,
      scopeLabel,
      resolve: resolve as (value: unknown) => void,
      reject,
      onProgress,
    })
  })
}

export function waitForEntryUnload(
  entry: BundleState,
  ownerKey: string,
  scopeLabel: string | undefined,
  bundleId: string,
  isOwnerDisposed: () => boolean,
): Promise<void> {
  const unloading = entry.unloading
  if (!unloading) return Promise.resolve()

  return new Promise<void>((resolve, reject) => {
    let settled = false
    const waiter: UnloadWaiter = {
      ownerKey,
      cancel: () => {
        if (settled) return
        settled = true
        entry.unloadWaiters.delete(waiter)
        reject(new AssetBundleCancelledError(bundleId, scopeLabel))
      },
    }
    entry.unloadWaiters.add(waiter)
    void unloading.finally(() => {
      if (settled) return
      settled = true
      entry.unloadWaiters.delete(waiter)
      if (isOwnerDisposed()) {
        reject(new AssetBundleCancelledError(bundleId, scopeLabel))
        return
      }
      resolve()
    })
  })
}
