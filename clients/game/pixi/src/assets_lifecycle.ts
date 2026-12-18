import {
  attachWaiterToInFlight,
  cancelWaitersForOwner,
  createBundleState,
  isBundleStateIdle,
  waitForEntryUnload,
  type BundleState,
  type InFlightLoad,
} from './assets_state.js'
import {
  AssetBundleCancelledError,
  type AssetsBackendLike,
  type ProgressCallback,
} from './assets_types.js'

/** 回收等后台卸载没有调用方可抛，错误交给全局 `reportError`；缺少该函数的宿主改为异步抛出，保证不被吞掉。 */
function reportUnloadError(error: unknown): void {
  if (typeof globalThis.reportError === 'function') {
    globalThis.reportError(error)
    return
  }
  queueMicrotask(() => {
    throw error
  })
}

/** 资源包生命周期状态机：维护引用计数、在途加载复用与取消回收、以及加载/卸载串行化。 */
export class BundleLifecycleStore {
  private readonly loadedBundles = new Set<string>()
  private readonly entries = new Map<string, BundleState>()
  private readonly pendingReclaims = new Set<Promise<void>>()

  constructor(
    private readonly backend: AssetsBackendLike,
    private readonly onAfterUnload: (bundleId: string) => Promise<void>,
  ) {}

  isLoaded(bundleId: string): boolean {
    return this.loadedBundles.has(bundleId)
  }

  isLoading(bundleId: string): boolean {
    return Boolean(this.entries.get(bundleId)?.inFlight)
  }

  getRefCount(bundleId: string): number {
    return this.entries.get(bundleId)?.holders.size ?? 0
  }

  getLoadedBundles(): string[] {
    return Array.from(this.loadedBundles)
  }

  getPendingBundles(): string[] {
    const result: string[] = []
    for (const [id, entry] of this.entries) {
      if (entry.inFlight) result.push(id)
    }
    return result
  }

  getOwnerBundles(ownerKey: string): string[] {
    const result: string[] = []
    for (const [bundleId, entry] of this.entries) {
      const owns =
        entry.holders.has(ownerKey) ||
        entry.backgroundHolders.has(ownerKey) ||
        Array.from(entry.unloadWaiters).some((w) => w.ownerKey === ownerKey)
      if (owns) result.push(bundleId)
    }
    return result
  }

  isHeldByOwner(ownerKey: string, bundleId: string): boolean {
    return Boolean(this.entries.get(bundleId)?.holders.has(ownerKey))
  }

  async acquire<T>(
    ownerKey: string,
    scopeLabel: string | undefined,
    bundleId: string,
    onProgress: ProgressCallback | undefined,
    isOwnerDisposed: () => boolean,
  ): Promise<T> {
    while (true) {
      if (isOwnerDisposed()) {
        throw new AssetBundleCancelledError(bundleId, scopeLabel)
      }
      const entry = this.getOrCreateEntry(bundleId)
      if (entry.unloading) {
        await waitForEntryUnload(entry, ownerKey, scopeLabel, bundleId, isOwnerDisposed)
        continue
      }
      if (entry.loaded) {
        entry.holders.add(ownerKey)
        onProgress?.(1)
        return entry.value as T
      }
      entry.holders.add(ownerKey)
      if (entry.inFlight) {
        return await attachWaiterToInFlight<T>(entry.inFlight, ownerKey, scopeLabel, onProgress)
      }
      return await this.startInFlight<T>(bundleId, entry, ownerKey, scopeLabel, onProgress)
    }
  }

  backgroundLoad(
    ownerKey: string,
    bundleIds: string | string[],
    isOwnerDisposed: () => boolean,
  ): Promise<void> {
    if (isOwnerDisposed()) return Promise.resolve()
    const ids = Array.isArray(bundleIds) ? bundleIds : [bundleIds]
    if (ids.length === 0) return Promise.resolve()

    const trackedEntries: Array<[string, BundleState]> = []
    for (const id of ids) {
      const entry = this.getOrCreateEntry(id)
      entry.backgroundHolders.add(ownerKey)
      trackedEntries.push([id, entry])
    }

    const bgPromise = this.backend.backgroundLoadBundle(bundleIds)
    const tracked = bgPromise.then(
      () => {
        for (const [id, entry] of trackedEntries) {
          if (entry.backgroundInFlight === tracked) entry.backgroundInFlight = null
          if (entry.loaded || entry.inFlight) continue
          if (entry.holders.size === 0 && entry.backgroundHolders.size === 0) {
            this.scheduleReclaim(id, entry)
          } else {
            entry.backgroundLoaded = true
          }
        }
      },
      () => {
        for (const [id, entry] of trackedEntries) {
          if (entry.backgroundInFlight === tracked) entry.backgroundInFlight = null
          entry.backgroundHolders.delete(ownerKey)
          this.pruneEntryIfIdle(id, entry)
        }
      },
    )

    for (const [, entry] of trackedEntries) {
      entry.backgroundInFlight = tracked
    }
    return bgPromise
  }

  async releaseOwnerBundles(
    ownerKey: string,
    bundleIds: readonly string[],
    scopeLabel: string | undefined,
    unloadUnownedIfIdle: boolean,
  ): Promise<void> {
    const toUnload: string[] = []
    for (const bundleId of new Set(bundleIds)) {
      const entry = this.entries.get(bundleId)
      if (!entry) {
        if (unloadUnownedIfIdle) toUnload.push(bundleId)
        continue
      }

      cancelWaitersForOwner(bundleId, entry, ownerKey, scopeLabel)
      entry.holders.delete(ownerKey)
      entry.backgroundHolders.delete(ownerKey)

      const hasHolders = entry.holders.size > 0 || entry.backgroundHolders.size > 0
      if (!hasHolders && !entry.unloading && !entry.inFlight && !entry.backgroundInFlight) {
        if (entry.loaded || entry.backgroundLoaded || unloadUnownedIfIdle) {
          toUnload.push(bundleId)
        } else {
          this.pruneEntryIfIdle(bundleId, entry)
        }
      }
    }

    if (toUnload.length > 0) {
      await this.unloadFromBackend(toUnload)
    }
  }

  async unloadAll(): Promise<void> {
    const toUnload: string[] = []
    for (const [bundleId, entry] of this.entries) {
      cancelWaitersForOwner(bundleId, entry)
      entry.holders.clear()
      entry.backgroundHolders.clear()
      if ((entry.loaded || entry.backgroundLoaded) && !entry.unloading) {
        toUnload.push(bundleId)
      }
    }
    if (toUnload.length > 0) {
      await this.unloadFromBackend(toUnload)
    }
    for (const [bundleId, entry] of Array.from(this.entries)) {
      this.pruneEntryIfIdle(bundleId, entry)
    }
  }

  async whenIdle(): Promise<void> {
    while (true) {
      const pending: Promise<unknown>[] = []
      for (const entry of this.entries.values()) {
        if (entry.inFlight) pending.push(entry.inFlight.promise)
        if (entry.backgroundInFlight) pending.push(entry.backgroundInFlight)
        if (entry.unloading) pending.push(entry.unloading)
      }
      for (const reclaim of this.pendingReclaims) pending.push(reclaim)
      if (pending.length === 0) return
      await Promise.allSettled(pending)
    }
  }

  private getOrCreateEntry(bundleId: string): BundleState {
    let entry = this.entries.get(bundleId)
    if (!entry) {
      entry = createBundleState()
      this.entries.set(bundleId, entry)
    }
    return entry
  }

  private startInFlight<T>(
    bundleId: string,
    entry: BundleState,
    ownerKey: string,
    scopeLabel: string | undefined,
    onProgress: ProgressCallback | undefined,
  ): Promise<T> {
    const inFlight: InFlightLoad = {
      promise: Promise.resolve(),
      waiters: new Set(),
      lastProgress: 0,
    }
    const callerPromise = attachWaiterToInFlight<T>(inFlight, ownerKey, scopeLabel, onProgress)
    entry.inFlight = inFlight

    inFlight.promise = this.backend
      .loadBundle<T>(bundleId, (progress) => {
        const clamped = Math.max(0, Math.min(1, progress))
        inFlight.lastProgress = clamped
        for (const waiter of Array.from(inFlight.waiters)) waiter.onProgress?.(clamped)
      })
      .then((result) => {
        if (entry.inFlight === inFlight) entry.inFlight = null
        const waiters = Array.from(inFlight.waiters)
        inFlight.waiters.clear()

        if (entry.holders.size === 0) {
          for (const waiter of waiters) {
            waiter.reject(new AssetBundleCancelledError(bundleId, waiter.scopeLabel))
          }
          this.scheduleReclaim(bundleId, entry)
          return
        }

        entry.loaded = true
        entry.value = result
        entry.backgroundLoaded = false
        this.loadedBundles.add(bundleId)
        for (const waiter of waiters) waiter.resolve(result)
      })
      .catch((error) => {
        if (entry.inFlight === inFlight) entry.inFlight = null
        const waiters = Array.from(inFlight.waiters)
        inFlight.waiters.clear()
        for (const waiter of waiters) {
          entry.holders.delete(waiter.ownerKey)
          waiter.reject(error)
        }
        // 失败前可能已有部分资产进入后端缓存，没人持有时要安排回收，否则再无记录指向它们。
        this.scheduleReclaim(bundleId, entry)
        this.pruneEntryIfIdle(bundleId, entry)
      })

    return callerPromise
  }

  private scheduleReclaim(bundleId: string, entry: BundleState): void {
    if (entry.holders.size > 0 || entry.backgroundHolders.size > 0 || entry.unloading) return
    const reclaim = this.unloadFromBackend([bundleId])
      .catch(reportUnloadError)
      .finally(() => {
        this.pendingReclaims.delete(reclaim)
      })
    this.pendingReclaims.add(reclaim)
  }

  private async unloadFromBackend(bundleIds: readonly string[]): Promise<void> {
    if (bundleIds.length === 0) return
    const batch = Array.from(new Set(bundleIds))

    let releaseUnloading!: () => void
    const unloadingPromise = new Promise<void>((resolve) => {
      releaseUnloading = resolve
    })

    for (const id of batch) {
      const entry = this.getOrCreateEntry(id)
      entry.loaded = false
      entry.value = undefined
      entry.backgroundLoaded = false
      entry.unloading = unloadingPromise
      this.loadedBundles.delete(id)
    }

    try {
      await this.backend.unloadBundle(batch)
      // 单个包的回调失败不能让同批其余包跳过 releasePack。
      const results = await Promise.allSettled(batch.map((id) => this.onAfterUnload(id)))
      const errors = results.flatMap((r) => (r.status === 'rejected' ? [r.reason as unknown] : []))
      if (errors.length === 1) throw errors[0]
      if (errors.length > 1) throw new AggregateError(errors, 'afterUnload callbacks failed')
    } finally {
      for (const id of batch) {
        const entry = this.entries.get(id)
        if (entry && entry.unloading === unloadingPromise) {
          entry.unloading = null
          this.pruneEntryIfIdle(id, entry)
        }
      }
      releaseUnloading()
    }
  }

  private pruneEntryIfIdle(bundleId: string, entry: BundleState): void {
    if (isBundleStateIdle(entry)) {
      this.entries.delete(bundleId)
    }
  }
}
