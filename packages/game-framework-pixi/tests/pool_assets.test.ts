import { describe, expect, it } from 'vitest'
import {
  createAssetBundleManager,
  createObjectPool,
  createSpinePool,
  type AssetsBackendLike,
  type SpineLike,
  type SpineTrackEntryLike,
} from '../src/index.js'

interface FakeSpine extends SpineLike {
  readonly id: number
  destroyed: boolean
  clearedTracks: number
  resetPoseCount: number
  lastEntry: SpineTrackEntryLike | null
}

function createFakeSpine(id: number): FakeSpine {
  const spine: FakeSpine = {
    id,
    autoUpdate: true,
    visible: true,
    parent: null,
    destroyed: false,
    clearedTracks: 0,
    resetPoseCount: 0,
    lastEntry: null,
    update() {},
    state: {
      setAnimation(_trackIndex, _animationName, _loop) {
        const entry: SpineTrackEntryLike = {
          timeScale: 1,
          mixDuration: 0,
          listener: null,
        }
        spine.lastEntry = entry
        return entry
      },
      clearTracks() {
        spine.clearedTracks += 1
      },
      clearTrack() {
        spine.clearedTracks += 1
      },
    },
    skeleton: {
      setToSetupPose() {
        spine.resetPoseCount += 1
      },
    },
    destroy() {
      spine.destroyed = true
    },
  }
  return spine
}

describe('ObjectPool', () => {
  it('支持预热、借还、去重归还与超出容量上限自动销毁', () => {
    let created = 0
    let resetCount = 0
    const destroyedIds: number[] = []

    const pool = createObjectPool({
      create: () => ({ id: ++created }),
      reset: () => {
        resetCount += 1
      },
      destroy: (item) => {
        destroyedIds.push(item.id)
      },
      initialSize: 2,
      maxSize: 2,
    })

    expect(pool.availableCount).toBe(2)
    expect(pool.activeCount).toBe(0)

    const a = pool.acquire()
    const b = pool.acquire()
    const c = pool.acquire()
    expect(pool.availableCount).toBe(0)
    expect(pool.activeCount).toBe(3)

    expect(pool.release(a)).toBe(true)
    expect(pool.release(a)).toBe(false)
    expect(pool.release(b)).toBe(true)
    expect(pool.release(c)).toBe(true)

    expect(pool.availableCount).toBe(2)
    expect(destroyedIds).toEqual([c.id])
    expect(resetCount).toBeGreaterThanOrEqual(5)

    pool.destroyAll()
    expect(pool.availableCount).toBe(0)
    expect(destroyedIds).toHaveLength(3)
  })
})

describe('SpinePool', () => {
  it('强制关闭 autoUpdate、回调主时钟注册并支持 Promise 播放与打断', async () => {
    let seq = 0
    const activeIds = new Set<number>()
    const pool = createSpinePool({
      create: () => createFakeSpine(++seq),
      initialSize: 1,
      onActivate: (s) => activeIds.add(s.id),
      onDeactivate: (s) => activeIds.delete(s.id),
    })

    const spine = pool.acquire()
    expect(spine.autoUpdate).toBe(false)
    expect(spine.visible).toBe(true)
    expect(activeIds.has(spine.id)).toBe(true)

    const handle1 = pool.play(spine, 'idle', { timeScale: 2, mixDuration: 0.1 })
    expect(spine.lastEntry?.timeScale).toBe(2)
    expect(spine.lastEntry?.mixDuration).toBe(0.1)
    spine.lastEntry?.listener?.complete?.()
    expect(await handle1.promise).toEqual({ completed: true, interrupted: false })

    const handle2 = pool.play(spine, 'attack')
    pool.release(spine)
    expect(await handle2.promise).toEqual({ completed: false, interrupted: true })
    expect(activeIds.has(spine.id)).toBe(false)
    expect(spine.visible).toBe(false)
    expect(spine.resetPoseCount).toBeGreaterThanOrEqual(1)

    pool.destroyAll()
    expect(spine.destroyed).toBe(true)
  })
})

describe('AssetBundleManager', () => {
  it('支持 manifest 初始化、分包加载去重、聚合进度与批量 unload', async () => {
    let initCount = 0
    let loadCalls = 0
    const unloaded: Array<string | string[]> = []

    const backend: AssetsBackendLike = {
      async init() {
        initCount += 1
      },
      addBundle() {},
      async loadBundle<T>(bundleIds: string | string[], onProgress?: (p: number) => void): Promise<T> {
        loadCalls += 1
        onProgress?.(0.5)
        onProgress?.(1)
        return { id: bundleIds } as T
      },
      async backgroundLoadBundle() {},
      async unloadBundle(bundleIds) {
        unloaded.push(bundleIds)
      },
    }

    const manager = createAssetBundleManager({ backend })
    await manager.initManifest({ bundles: [] })
    await manager.initManifest({ bundles: [] })
    expect(initCount).toBe(1)

    const progressEvents: number[] = []
    const [r1, r2] = await Promise.all([
      manager.loadBundle('common'),
      manager.loadBundle('common'),
    ])
    expect(loadCalls).toBe(1)
    expect(r1).toEqual(r2)
    expect(manager.isLoaded('common')).toBe(true)

    await manager.loadBundles(['ui', 'fx'], (p) => progressEvents.push(p))
    expect(progressEvents.at(-1)).toBe(1)
    expect(manager.getLoadedBundles().sort()).toEqual(['common', 'fx', 'ui'])

    await manager.unloadAll()
    expect(manager.getLoadedBundles()).toEqual([])
    expect(unloaded).toHaveLength(1)
  })
})
