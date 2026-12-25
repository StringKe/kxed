import { describe, expect, it, vi } from 'vitest'
import { createGameBridge, type GameStorageLike } from '../src/index.js'
import { createConnectedPair } from './bridge_test_helper.js'

describe('createGameBridge 云端存档', () => {
  async function connectCloud(entries: Array<[string, unknown]>, local = new Map<string, string>()) {
    const cloud = new Map<string, unknown>(entries)
    const state: { fail: 'none' | 'throw' | 'refuse' | 'forbid' } = { fail: 'none' }
    const { host, subApp } = createConnectedPair({
      player: { isGuest: false, playerId: 'p-1' },
      executeSubRpc: async (name, input) => {
        if (!name.startsWith('storage.')) return { ok: true }
        if (state.fail === 'throw') throw new Error('offline')
        if (state.fail === 'refuse') return { ok: false }
        if (state.fail === 'forbid') throw { status: 403, code: 'subapp_permission_denied', message: 'denied' }
        const rec = (input ?? {}) as Record<string, unknown>
        if (name === 'storage.set') cloud.set(String(rec.key), rec.value)
        if (name === 'storage.remove') cloud.delete(String(rec.key))
        if (name === 'storage.clear') cloud.clear()
        return { value: cloud.get(String(rec.key)) ?? null }
      },
    })
    const localStorage: GameStorageLike = {
      getItem: (k) => local.get(k) ?? null,
      setItem: (k, v) => void local.set(k, v),
      removeItem: (k) => void local.delete(k),
      key: (i) => Array.from(local.keys())[i] ?? null,
      get length() {
        return local.size
      },
    }
    const bridge = createGameBridge({ slug: 'arrow-escape', bridge: subApp, localStorage })
    await vi.waitFor(() => expect(bridge.player().playerId).toBe('p-1'))
    return {
      cloud,
      state,
      storage: bridge.storage,
      close: () => {
        bridge.dispose()
        subApp.dispose()
        host.dispose()
      },
    }
  }

  it.each(['throw', 'refuse'] as const)('读取失败（%s）可识别，之后的写入不盖掉云端进度', async (fail) => {
    const { cloud, state, storage, close } = await connectCloud([['level', 40]])
    state.fail = fail
    expect(await storage.load('level')).toEqual({ status: 'unavailable', local: null })
    expect(await storage.get('level')).toBeNull()

    state.fail = 'none'
    expect(await storage.set('level', 1)).toBe(false)
    expect(await storage.flush()).toBe(false)
    expect(cloud.get('level')).toBe(40)

    expect(await storage.load('level')).toEqual({ status: 'found', value: 40 })
    expect(await storage.set('level', 41)).toBe(true)
    expect(cloud.get('level')).toBe(41)
    close()
  })

  it('读取失败期间写入的新存档，在确认云端没有后补推', async () => {
    const { cloud, state, storage, close } = await connectCloud([])
    state.fail = 'throw'
    await storage.load('level')
    state.fail = 'none'
    expect(await storage.set('level', 3)).toBe(false)
    expect(await storage.load('level')).toEqual({ status: 'found', value: 3 })
    expect(cloud.get('level')).toBe(3)
    close()
  })

  it('写入失败如实返回，flush 补推全部待同步内容', async () => {
    const { cloud, state, storage, close } = await connectCloud([['coins', 5]])
    state.fail = 'refuse'
    expect(await storage.set('level', 9)).toBe(false)
    expect(await storage.remove('coins')).toBe(false)
    expect(await storage.flush()).toBe(false)
    state.fail = 'none'
    expect(await storage.flush()).toBe(true)
    expect(Array.from(cloud)).toEqual([['level', 9]])
    state.fail = 'throw'
    expect(await storage.clear()).toBe(false)
    state.fail = 'none'
    expect(await storage.flush()).toBe(true)
    expect(cloud.size).toBe(0)
    close()
  })

  it('重新打开后，别处删除的存档不复活，没传上去的进度补推到云端', async () => {
    const local = new Map<string, string>()
    const first = await connectCloud([['level', 40]], local)
    expect(await first.storage.get('level')).toBe(40)
    first.state.fail = 'throw'
    expect(await first.storage.set('coins', 7)).toBe(false)
    first.close()

    const second = await connectCloud([], local)
    expect(await second.storage.load('level')).toEqual({ status: 'missing' })
    expect(await second.storage.load('coins')).toEqual({ status: 'found', value: 7 })
    expect(second.cloud.get('coins')).toBe(7)
    second.close()
  })

  it('宿主没有开放存储能力时只用本地存储', async () => {
    const { state, storage, close } = await connectCloud([])
    state.fail = 'forbid'
    expect(await storage.load('level')).toEqual({ status: 'missing' })
    expect(await storage.set('level', 2)).toBe(true)
    expect(await storage.load('level')).toEqual({ status: 'found', value: 2 })
    close()
  })
})
