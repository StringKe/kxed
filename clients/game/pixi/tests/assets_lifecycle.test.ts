import { describe, expect, it, vi } from 'vitest'
import { createGameI18n } from '@kxed/game-core'
import {
  AssetBundleCancelledError,
  createAssetBundleManager,
  isAssetBundleCancelledError,
  type AssetCasPool,
  type AssetsBackendLike,
  type DeliveryPackManifest,
} from '../src/index.js'

interface PendingBackendLoad {
  readonly bundleId: string
  readonly onProgress?: (p: number) => void
  resolve(value?: Record<string, unknown>): void
  reject(reason: unknown): void
}

function createControlledBackend() {
  const pendingLoads = new Map<string, PendingBackendLoad[]>()
  const pendingBg = new Map<string, Array<{ resolve(): void; reject(err: unknown): void }>>()
  const pendingUnloads: Array<{ payload: string | string[]; resolve(): void }> = []
  const unloadedHistory: Array<string | string[]> = []
  const loadCallOrder: string[] = []
  const bgCallOrder: Array<string | string[]> = []
  let deferUnloads = false

  const backend: AssetsBackendLike = {
    async init() {},
    addBundle() {},
    loadBundle<T>(bundleIds: string | string[], onProgress?: (p: number) => void): Promise<T> {
      const id = Array.isArray(bundleIds) ? bundleIds.join(',') : bundleIds
      loadCallOrder.push(id)
      return new Promise<T>((resolve, reject) => {
        const list = pendingLoads.get(id) ?? []
        list.push({
          bundleId: id,
          onProgress,
          resolve: (val = { id }) => resolve(val as T),
          reject,
        })
        pendingLoads.set(id, list)
      })
    },
    backgroundLoadBundle(bundleIds: string | string[]): Promise<void> {
      bgCallOrder.push(bundleIds)
      const key = Array.isArray(bundleIds) ? bundleIds.join(',') : bundleIds
      return new Promise<void>((resolve, reject) => {
        const list = pendingBg.get(key) ?? []
        list.push({ resolve, reject })
        pendingBg.set(key, list)
      })
    },
    unloadBundle(bundleIds: string | string[]): Promise<void> {
      unloadedHistory.push(bundleIds)
      if (!deferUnloads) return Promise.resolve()
      return new Promise<void>((resolve) => {
        pendingUnloads.push({ payload: bundleIds, resolve })
      })
    },
  }

  const takeLoad = (bundleId: string): PendingBackendLoad => {
    const list = pendingLoads.get(bundleId)
    const item = list?.shift()
    if (!item) throw new Error(`No pending load for ${bundleId}`)
    return item
  }

  const takeBg = (key: string) => {
    const item = pendingBg.get(key)?.shift()
    if (!item) throw new Error(`No pending background load for ${key}`)
    return item
  }

  return {
    backend,
    takeLoad,
    takeBg,
    pendingUnloads,
    unloadedHistory,
    loadCallOrder,
    bgCallOrder,
    setDeferUnloads(value: boolean) {
      deferUnloads = value
    },
  }
}

describe('AssetBundleManager 生命周期安全与场景引用计数', () => {
  it('场景 A 退出时取消 A 的在途加载、卸载独占已加载包，并保留 A/B 共用资源', async () => {
    const ctrl = createControlledBackend()
    const manager = createAssetBundleManager({ backend: ctrl.backend })
    const sceneA = manager.createScope('scene-a')
    const sceneB = manager.createScope('scene-b')

    // 1. A 与 B 共用 shared-loaded（已加载），A 独占 a-loaded（已加载）
    const pSharedA = sceneA.loadBundle('shared-loaded')
    const pALoaded = sceneA.loadBundle('a-loaded')
    ctrl.takeLoad('shared-loaded').resolve({ atlas: 'shared' })
    ctrl.takeLoad('a-loaded').resolve({ atlas: 'a-only' })
    await Promise.all([pSharedA, pALoaded])

    const sharedFromB = await sceneB.loadBundle('shared-loaded')
    expect(sharedFromB).toEqual({ atlas: 'shared' })
    expect(manager.getRefCount('shared-loaded')).toBe(2)
    expect(manager.getRefCount('a-loaded')).toBe(1)

    // 2. A 发起在途独占加载 a-inflight，同时 A/B 并发在途加载 shared-inflight
    const progressA: number[] = []
    const progressB: number[] = []
    const pAInFlight = sceneA.loadBundle('a-inflight')
    const pSharedInFlightA = sceneA.loadBundle('shared-inflight', (p) => progressA.push(p))
    const pSharedInFlightB = sceneB.loadBundle('shared-inflight', (p) => progressB.push(p))

    const aInFlightHandle = ctrl.takeLoad('a-inflight')
    const sharedInFlightHandle = ctrl.takeLoad('shared-inflight')

    sharedInFlightHandle.onProgress?.(0.4)
    expect(progressA).toEqual([0.4])
    expect(progressB).toEqual([0.4])
    expect(manager.getRefCount('shared-inflight')).toBe(2)

    // 3. 场景 A 退出：a-loaded 立即卸载；a-inflight 与 shared-inflight 的 A 请求立即取消
    await sceneA.dispose()
    await expect(pAInFlight).rejects.toSatisfy((err) => isAssetBundleCancelledError(err))
    await expect(pSharedInFlightA).rejects.toBeInstanceOf(AssetBundleCancelledError)

    expect(manager.isLoaded('a-loaded')).toBe(false)
    expect(manager.isLoaded('shared-loaded')).toBe(true)
    expect(manager.getRefCount('shared-loaded')).toBe(1)
    expect(manager.getRefCount('shared-inflight')).toBe(1)
    expect(ctrl.unloadedHistory).toContainEqual(['a-loaded'])

    // A 已退出，后续进度只回报给 B
    sharedInFlightHandle.onProgress?.(0.85)
    expect(progressA).toEqual([0.4])
    expect(progressB).toEqual([0.4, 0.85])

    // a-inflight 底层完成后无人持有 -> 自动确定性卸载回收，不进入 loadedBundles
    aInFlightHandle.resolve({ atlas: 'late-a' })
    sharedInFlightHandle.resolve({ atlas: 'shared-inflight-ok' })
    await expect(pSharedInFlightB).resolves.toEqual({ atlas: 'shared-inflight-ok' })
    await manager.whenIdle()

    expect(manager.isLoaded('a-inflight')).toBe(false)
    expect(manager.isLoaded('shared-inflight')).toBe(true)
    expect(ctrl.unloadedHistory).toContainEqual(['a-inflight'])

    // 4. 场景 B 退出后，共用资源引用归零并全部卸载
    await sceneB.dispose()
    expect(manager.getLoadedBundles()).toEqual([])
    expect(manager.getRefCount('shared-loaded')).toBe(0)
    expect(manager.getRefCount('shared-inflight')).toBe(0)
  })

  it('加载失败与 loadBundles 部分失败后重试不泄漏引用计数或显存，且不误卸其他场景资源', async () => {
    const ctrl = createControlledBackend()
    const manager = createAssetBundleManager({ backend: ctrl.backend })
    const sceneA = manager.createScope('scene-a')
    const sceneB = manager.createScope('scene-b')

    // 场景 B 先持有 common
    const pCommonB = sceneB.loadBundle('common')
    ctrl.takeLoad('common').resolve({ id: 'common' })
    await pCommonB

    // 1. 单包加载失败后重试
    const failedOnce = sceneA.loadBundle('flaky')
    ctrl.takeLoad('flaky').reject(new Error('HTTP 503'))
    await expect(failedOnce).rejects.toThrow('HTTP 503')
    expect(manager.getRefCount('flaky')).toBe(0)
    expect(manager.isLoading('flaky')).toBe(false)
    expect(manager.isLoaded('flaky')).toBe(false)

    // 2. loadBundles 部分成功（common + a-extra）部分失败（broken）：仅回滚 A 新获得的，不卸 B 的 common
    const batchFail = sceneA.loadBundles(['common', 'a-extra', 'broken'])
    ctrl.takeLoad('a-extra').resolve({ id: 'a-extra' })
    ctrl.takeLoad('broken').reject(new Error('corrupt pack'))
    await expect(batchFail).rejects.toThrow('corrupt pack')
    await manager.whenIdle()

    expect(manager.isLoaded('common')).toBe(true)
    expect(manager.getRefCount('common')).toBe(1)
    expect(manager.isLoaded('a-extra')).toBe(false)
    expect(manager.getRefCount('a-extra')).toBe(0)
    expect(sceneA.getHeldBundles()).toEqual([])

    // 3. 重试成功并正常退出释放
    const retryProgress: number[] = []
    const retry = sceneA.loadBundles(['common', 'a-extra', 'broken'], (p) => retryProgress.push(p))
    const hExtra = ctrl.takeLoad('a-extra')
    const hBroken = ctrl.takeLoad('broken')
    hExtra.onProgress?.(0.5)
    hBroken.onProgress?.(0.5)
    hExtra.resolve({ id: 'a-extra-ok' })
    hBroken.resolve({ id: 'broken-ok' })

    const loaded = await retry
    expect(loaded).toEqual({
      common: { id: 'common' },
      'a-extra': { id: 'a-extra-ok' },
      broken: { id: 'broken-ok' },
    })
    expect(retryProgress.at(-1)).toBe(1)

    await sceneA.dispose()
    expect(manager.getLoadedBundles()).toEqual(['common'])
    await sceneB.dispose()
    expect(manager.getLoadedBundles()).toEqual([])
  })

  it('unloadAll 取消并确定性回收在途加载；卸载中重入加载严格串行化', async () => {
    const ctrl = createControlledBackend()
    const releasePack = vi.fn()
    const casPool: AssetCasPool = {
      resolveAssetUrl: (_id, entry) => `cas://${entry.sha256}`,
      releasePack,
    }
    const manager = createAssetBundleManager({ backend: ctrl.backend, casPool })
    const pack: DeliveryPackManifest = {
      id: 'pack-inflight',
      version: '1.0.0',
      sha256: 'sha-1',
      assets: [{ path: 'bg.webp', sha256: 'abc' }],
    }

    const pPack = manager.loadDeliveryPack(pack)
    await Promise.resolve()
    await Promise.resolve()
    const packLoad = ctrl.takeLoad('pack-inflight')

    // unloadAll 触发时 pack-inflight 仍在途
    await manager.unloadAll()
    await expect(pPack).rejects.toBeInstanceOf(AssetBundleCancelledError)

    packLoad.resolve({ bg: 'tex' })
    await manager.whenIdle()
    expect(manager.isLoaded('pack-inflight')).toBe(false)
    expect(ctrl.unloadedHistory).toContainEqual(['pack-inflight'])
    expect(releasePack).toHaveBeenCalledTimes(1)
    expect(releasePack).toHaveBeenCalledWith('pack-inflight')

    // 卸载进行中遇到新场景重新加载同一包：必须等卸载完成再发起新 loadBundle
    const scope1 = manager.createScope('s1')
    const scope2 = manager.createScope('s2')
    const load1 = scope1.loadBundle('reusable')
    ctrl.takeLoad('reusable').resolve({ v: 1 })
    await load1

    ctrl.setDeferUnloads(true)
    const dispose1 = scope1.dispose()
    expect(ctrl.pendingUnloads).toHaveLength(1)

    const loadsBefore = ctrl.loadCallOrder.filter((id) => id === 'reusable').length
    const load2 = scope2.loadBundle('reusable')
    await Promise.resolve()
    expect(ctrl.loadCallOrder.filter((id) => id === 'reusable').length).toBe(loadsBefore)

    // 放行旧卸载，此时才触发新的 backend.loadBundle
    ctrl.pendingUnloads.shift()!.resolve()
    await dispose1
    await Promise.resolve()
    expect(ctrl.loadCallOrder.filter((id) => id === 'reusable').length).toBe(loadsBefore + 1)

    ctrl.takeLoad('reusable').resolve({ v: 2 })
    await expect(load2).resolves.toEqual({ v: 2 })
    expect(manager.isLoaded('reusable')).toBe(true)

    ctrl.setDeferUnloads(false)
    await scope2.dispose()
    expect(manager.isLoaded('reusable')).toBe(false)
  })

  it('保留后台预加载与前台优先语义，且后台在途遇到场景退出可自动回收', async () => {
    const ctrl = createControlledBackend()
    const manager = createAssetBundleManager({ backend: ctrl.backend })
    const sceneA = manager.createScope('scene-a')
    const sceneB = manager.createScope('scene-b')

    // A 发起后台预加载 bg-next 与 bg-promote
    const bgNext = sceneA.backgroundLoad('bg-next')
    const bgPromote = sceneA.backgroundLoad('bg-promote')
    expect(ctrl.bgCallOrder).toEqual(['bg-next', 'bg-promote'])

    // B 前台请求 bg-promote：立即走前台 loadBundle 并正常汇报进度（不被后台阻塞）
    const fgProgress: number[] = []
    const fgPromote = sceneB.loadBundle('bg-promote', (p) => fgProgress.push(p))
    const fgHandle = ctrl.takeLoad('bg-promote')
    fgHandle.onProgress?.(0.6)
    fgHandle.resolve({ promoted: true })
    await expect(fgPromote).resolves.toEqual({ promoted: true })
    expect(fgProgress).toEqual([0.6])

    // A 退出后，bg-next 后台加载落盘自动回收；bg-promote 因 B 持有不被卸载
    await sceneA.dispose()
    ctrl.takeBg('bg-next').resolve()
    ctrl.takeBg('bg-promote').resolve()
    await Promise.all([bgNext, bgPromote])
    await manager.whenIdle()

    expect(ctrl.unloadedHistory).toContainEqual(['bg-next'])
    expect(ctrl.unloadedHistory).not.toContainEqual(['bg-promote'])
    expect(manager.isLoaded('bg-promote')).toBe(true)

    await sceneB.dispose()
    expect(manager.isLoaded('bg-promote')).toBe(false)
  })

  it('最小用例：createGameI18n 分段预加载与 AssetBundleManager 场景作用域联合切语言并卸载旧图集', async () => {
    const ctrl = createControlledBackend()
    const assets = createAssetBundleManager({ backend: ctrl.backend })
    const i18n = createGameI18n({
      initialLocale: 'en',
      applyDocumentAttributes: false,
      autoLoadInitial: false,
      messages: { en: { loading: 'Loading...' } },
      loader: async (tag) => {
        if (tag === 'en') return { loading: 'Loading...', start: 'Start' }
        if (tag === 'hi') return { loading: 'लोड हो रहा है...', start: 'शुरू करें' }
        return null
      },
    })

    let currentLangScope = assets.createScope('lang-en')
    const initAtlas = currentLangScope.loadBundle('art-en')
    ctrl.takeLoad('art-en').resolve({ sprite: 'start-en' })
    const initLocale = await i18n.prepare('en')
    await initAtlas
    expect(initLocale.commit()).toBe(true)
    expect(assets.isLoaded('art-en')).toBe(true)

    // 切到 hi：新建 hi 作用域并行拉取词典和图集，提交成功后再释放旧作用域
    const nextScope = assets.createScope('lang-hi')
    const hiAtlasPromise = nextScope.loadBundle('art-hi')
    ctrl.takeLoad('art-hi').resolve({ sprite: 'start-hi' })
    const [preparedHi] = await Promise.all([i18n.prepare('hi'), hiAtlasPromise])

    if (preparedHi.commit()) {
      const prevScope = currentLangScope
      currentLangScope = nextScope
      await prevScope.dispose()
    }

    expect(i18n.locale()).toBe('hi')
    expect(i18n.t('start')).toBe('शुरू करें')
    expect(assets.isLoaded('art-hi')).toBe(true)
    expect(assets.isLoaded('art-en')).toBe(false)

    await currentLangScope.dispose()
    i18n.dispose()
  })
})
