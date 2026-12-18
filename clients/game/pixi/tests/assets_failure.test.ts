import { afterEach, describe, expect, it, vi } from 'vitest'
import {
  createAssetBundleManager,
  type AssetCasPool,
  type AssetsBackendLike,
  type DeliveryPackManifest,
} from '../src/index.js'

interface Deferred {
  resolve(value?: unknown): void
  reject(reason: unknown): void
}

function createBackend(options: { failUnload?: boolean } = {}) {
  const loads = new Map<string, Deferred>()
  const unloads: string[][] = []
  const added: string[] = []
  const backend: AssetsBackendLike = {
    async init() {},
    addBundle(bundleId) {
      added.push(bundleId)
    },
    loadBundle<T>(bundleIds: string | string[]): Promise<T> {
      const id = Array.isArray(bundleIds) ? bundleIds[0]! : bundleIds
      return new Promise<T>((resolve, reject) => {
        loads.set(id, { resolve: (v) => resolve((v ?? { id }) as T), reject })
      })
    },
    async backgroundLoadBundle() {},
    async unloadBundle(bundleIds) {
      unloads.push(Array.isArray(bundleIds) ? bundleIds : [bundleIds])
      if (options.failUnload) throw new Error('unload failed')
    },
  }
  return { backend, loads, unloads, added }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

describe('AssetBundleManager 失败路径', () => {
  it('同一个地址出现在第二个资源包时注册即抛错，且不登记到后端', () => {
    const { backend, added } = createBackend()
    const manager = createAssetBundleManager({ backend })

    manager.registerBundle('a', { atlas: '/tex/shared.png' })
    expect(() => manager.registerBundle('b', { other: '/tex/shared.png' })).toThrow(/already registered/)
    expect(added).toEqual(['a'])

    // 同一个资源包重新登记自己的地址不算冲突
    expect(() => manager.registerBundle('a', { atlas: '/tex/shared.png' })).not.toThrow()
  })

  it('分包的资产地址与已登记的资源包冲突时拒绝注册', async () => {
    const { backend } = createBackend()
    const casPool: AssetCasPool = { resolveAssetUrl: (_id, entry) => `cas://${entry.sha256}` }
    const manager = createAssetBundleManager({ backend, casPool })
    const make = (id: string): DeliveryPackManifest => ({
      id,
      version: '1',
      sha256: `pack-${id}`,
      assets: [{ path: 'atlas.png', sha256: 'same-hash' }],
    })

    await manager.registerDeliveryPack(make('pack-1'))
    await expect(manager.registerDeliveryPack(make('pack-2'))).rejects.toThrow(/already registered/)
  })

  it('加载失败后没人持有时回收已进入后端缓存的部分资产', async () => {
    const { backend, loads, unloads } = createBackend()
    const manager = createAssetBundleManager({ backend })
    const scope = manager.createScope('s')

    const p = scope.loadBundle('flaky')
    loads.get('flaky')!.reject(new Error('HTTP 503'))
    await expect(p).rejects.toThrow('HTTP 503')
    await manager.whenIdle()

    expect(unloads).toEqual([['flaky']])
  })

  it('同一作用域重叠的两次 loadBundles，一次失败不取消另一次共用的包', async () => {
    const { backend, loads, unloads } = createBackend()
    const manager = createAssetBundleManager({ backend })
    const scope = manager.createScope('s')

    const first = scope.loadBundles(['X', 'Y'])
    const second = scope.loadBundles(['X', 'Z'])
    loads.get('Y')!.reject(new Error('Y broken'))
    await expect(first).rejects.toThrow('Y broken')

    loads.get('X')!.resolve({ x: 1 })
    loads.get('Z')!.resolve({ z: 1 })
    await expect(second).resolves.toEqual({ X: { x: 1 }, Z: { z: 1 } })
    await manager.whenIdle()

    expect(scope.getHeldBundles().sort()).toEqual(['X', 'Z'])
    expect(unloads.flat()).not.toContain('X')
  })

  it('后台回收时后端卸载失败通过 reportError 上报', async () => {
    const reportError = vi.fn()
    vi.stubGlobal('reportError', reportError)
    const { backend, loads } = createBackend({ failUnload: true })
    const manager = createAssetBundleManager({ backend })
    const scope = manager.createScope('s')

    const p = scope.loadBundle('late')
    await scope.dispose()
    await expect(p).rejects.toThrow()
    loads.get('late')!.resolve({ late: true })
    await manager.whenIdle()

    expect(reportError).toHaveBeenCalledTimes(1)
    expect((reportError.mock.calls[0]![0] as Error).message).toBe('unload failed')
  })

  it('同批卸载中一个包的回调抛错，其余包的 releasePack 仍执行且错误传给调用方', async () => {
    const { backend, loads } = createBackend()
    const releasePack = vi.fn((packId: string) => {
      if (packId === 'p1') throw new Error('release p1 failed')
    })
    const casPool: AssetCasPool = { resolveAssetUrl: (_id, entry) => `cas://${entry.sha256}`, releasePack }
    const manager = createAssetBundleManager({ backend, casPool })
    const make = (id: string): DeliveryPackManifest => ({
      id,
      version: '1',
      sha256: `pack-${id}`,
      assets: [{ path: 'a.png', sha256: `hash-${id}` }],
    })

    const l1 = manager.loadDeliveryPack(make('p1'))
    const l2 = manager.loadDeliveryPack(make('p2'))
    await vi.waitFor(() => expect(loads.size).toBe(2))
    loads.get('p1')!.resolve()
    loads.get('p2')!.resolve()
    await Promise.all([l1, l2])

    await expect(manager.unloadBundles(['p1', 'p2'])).rejects.toThrow('release p1 failed')
    expect(releasePack).toHaveBeenCalledWith('p2')
  })
})
