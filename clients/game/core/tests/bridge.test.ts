import { describe, expect, it, vi } from 'vitest'
import { MessageChannel as NodeMessageChannel } from 'node:worker_threads'
import {
  createSubAppBridge,
  createSubAppHost,
  type SubAppMessagePortLike,
} from '@kxed/solid'
import {
  createAudioController,
  createGameBridge,
  createMasterClock,
  type AudioBackendAdapter,
  type FrameCallback,
  type GameDocumentLike,
  type GameStorageLike,
  type GameWindowErrorHost,
} from '../src/index.js'

function createFakeScheduler() {
  let seq = 0
  const pending = new Map<number, FrameCallback>()
  return {
    scheduler: {
      requestFrame(cb: FrameCallback) {
        const id = ++seq
        pending.set(id, cb)
        return id
      },
      cancelFrame(id: number) {
        pending.delete(id)
      },
      now: () => 0,
    },
    pending,
  }
}

function createConnectedPair(options?: {
  muted?: boolean
  player?: { isGuest: boolean; playerId?: string; nickname?: string }
  executeSubRpc?: (name: string, input: unknown) => Promise<unknown>
}) {
  const channel = new NodeMessageChannel()
  const calls: Array<{ name: string; input: unknown }> = []
  let readyCount = 0
  const closeReasons: Array<string | undefined> = []

  const host = createSubAppHost({
    appId: 'arrow-escape',
    sandboxOrigin: 'https://games.7play.game',
    hostOrigin: 'https://7play.game',
    permissions: [
      'lifecycle.*',
      'storage.*',
      'score.submit',
      'milestone.report',
      'session.ticket',
      'analytics.track',
      'error.report',
      'share.invoke',
      'host.open_locale_picker',
    ],
    highRiskCapabilities: [],
    executeSubRpc: async (name, input) => {
      calls.push({ name, input })
      if (options?.executeSubRpc) return options.executeSubRpc(name, input)
      return { ok: true }
    },
    onReady: () => {
      readyCount += 1
    },
    onClose: (reason) => closeReasons.push(reason),
  })

  host.attachPort(channel.port1 as unknown as SubAppMessagePortLike)
  const subApp = createSubAppBridge({
    appId: 'arrow-escape',
    port: channel.port2 as unknown as SubAppMessagePortLike,
    muted: options?.muted ?? false,
  })
  if (options?.player) {
    host.sendLifecycle({ type: 'account_change', player: options.player })
  }

  return {
    host,
    subApp,
    calls,
    getReadyCount: () => readyCount,
    closeReasons,
  }
}

describe('createGameBridge', () => {
  it('联动 MasterClock 暂停恢复、AudioController 宿主静音优先与 Safe Area CSS/Viewport', async () => {
    const { host, subApp } = createConnectedPair({ muted: true })
    const cssVars = new Map<string, string>()
    const doc: GameDocumentLike = {
      documentElement: {
        style: {
          setProperty(k, v) {
            cssVars.set(k, v)
          },
        },
      },
    }

    const { scheduler } = createFakeScheduler()
    const clock = createMasterClock({ scheduler, autoPauseOnHidden: false })
    clock.start()

    const masterGains: number[] = []
    let suspended = 0
    let resumed = 0
    const backend: AudioBackendAdapter = {
      play: () => undefined,
      setMasterGain: (g) => masterGains.push(g),
      setTrackGain: () => undefined,
      suspend: () => {
        suspended += 1
      },
      resume: () => {
        resumed += 1
      },
    }
    const audio = createAudioController({ backend, autoSuspendOnHidden: false })

    const resized: Array<{ w: number; h: number; safeArea: unknown }> = []
    const viewport = {
      layout: () => ({ screenWidth: 390, screenHeight: 844 }),
      resize(w: number, h: number, safeArea?: unknown) {
        resized.push({ w, h, safeArea })
      },
    }

    const bridge = createGameBridge({ slug: 'arrow-escape', bridge: subApp, document: doc })
    const unbind = bridge.bindRuntime({ clock, audio, viewport })

    // 宿主静音优先：即使游戏内取消静音，增益仍为 0
    expect(audio.state.hostMuted).toBe(true)
    audio.setMasterMuted(false)
    audio.setTrackMuted('sfx', false)
    expect(audio.getEffectiveGain('sfx')).toBe(0)

    // 宿主解除静音后恢复增益
    host.sendLifecycle({ type: 'audio_change', muted: false })
    await vi.waitFor(() => expect(audio.state.hostMuted).toBe(false))
    expect(audio.getEffectiveGain('sfx')).toBe(1)

    // 宿主 pause / resume 联动时钟与音频
    host.sendLifecycle({ type: 'pause' })
    await vi.waitFor(() => expect(clock.paused()).toBe(true))
    expect(suspended).toBe(1)

    host.sendLifecycle({ type: 'resume' })
    await vi.waitFor(() => expect(clock.paused()).toBe(false))
    expect(resumed).toBe(1)

    // 游戏主动暂停后，宿主 resume 不应误恢复
    clock.pause()
    host.sendLifecycle({ type: 'pause' })
    host.sendLifecycle({ type: 'resume' })
    await new Promise((r) => setTimeout(r, 15))
    expect(clock.paused()).toBe(true)

    // Safe Area 下发自动写入 CSS 变量并驱动 ViewportAdapter
    host.sendLifecycle({ type: 'safe_area', safeArea: { top: 44, bottom: 34, left: 0, right: 0 } })
    await vi.waitFor(() => expect(cssVars.get('--kxed-safe-area-top')).toBe('44px'))
    expect(cssVars.get('--kxed-safe-area-bottom')).toBe('34px')
    expect(resized.at(-1)?.safeArea).toEqual({ top: 44, right: 0, bottom: 34, left: 0 })

    // 低内存信号触发画质降级
    host.sendLifecycle({ type: 'low_memory' })
    await vi.waitFor(() => expect(clock.qualityTier()).toBe('low'))

    unbind()
    bridge.dispose()
    clock.dispose()
    audio.dispose()
    subApp.dispose()
    host.dispose()
  })

  it('严格执行加载进度与游玩生命周期防重复状态机', async () => {
    const { host, subApp, calls, getReadyCount, closeReasons } = createConnectedPair()
    const bridge = createGameBridge({ slug: 'arrow-escape', bridge: subApp })

    expect(await bridge.reportLoadingProgress(0.3)).toBe(true)
    expect(await bridge.reportLoadingProgress(0.2)).toBe(false)
    expect(await bridge.reportLoadingProgress(0.8)).toBe(true)
    expect(bridge.phase()).toBe('loading')

    expect(await bridge.loadingFinished()).toBe(true)
    expect(await bridge.loadingFinished()).toBe(false)
    expect(await bridge.reportLoadingProgress(0.9)).toBe(false)
    expect(getReadyCount()).toBe(1)
    expect(bridge.phase()).toBe('ready')

    expect(await bridge.gameplayStop()).toBe(false)
    expect(await bridge.gameplayStart({ level: 1 })).toBe(true)
    expect(await bridge.gameplayStart({ level: 1 })).toBe(false)
    expect(bridge.phase()).toBe('playing')

    expect(await bridge.quit('user_exit')).toBe(true)
    expect(await bridge.quit('user_exit')).toBe(false)
    expect(bridge.phase()).toBe('quit')
    expect(closeReasons).toEqual(['user_exit'])

    const lifecycleCaps = calls.map((c) => c.name)
    expect(lifecycleCaps).toEqual([
      'lifecycle.loading_progress',
      'lifecycle.loading_progress',
      'lifecycle.loading_progress',
      'lifecycle.gameplay_start',
      'lifecycle.gameplay_stop',
    ])

    bridge.dispose()
    subApp.dispose()
    host.dispose()
  })

  it('支持 scoped storage 账号隔离与无痕兜底、内存票据不落盘、不可信成绩/里程碑、埋点白名单与错误捕获', async () => {
    const cloudKv = new Map<string, unknown>()
    let ticketSeq = 0
    let fakeNow = 100_000

    const { host, subApp, calls } = createConnectedPair({
      executeSubRpc: async (name, input) => {
        const rec = (input ?? {}) as Record<string, unknown>
        if (name === 'storage.set') {
          cloudKv.set(String(rec.key), rec.value)
          return { ok: true }
        }
        if (name === 'storage.get') {
          return { value: cloudKv.get(String(rec.key)) ?? null }
        }
        if (name === 'session.ticket') {
          ticketSeq += 1
          return {
            playSessionId: `ps-${ticketSeq}`,
            seed: 9876,
            ticket: `tok-${ticketSeq}`,
            expiresAt: fakeNow + 60_000,
          }
        }
        return { ok: true }
      },
    })

    // 模拟隐身模式 localStorage 抛 SecurityError，验证不崩溃
    const brokenStorage: GameStorageLike = {
      getItem() {
        throw new Error('SecurityError')
      },
      setItem() {
        throw new Error('SecurityError')
      },
      removeItem() {
        throw new Error('SecurityError')
      },
    }

    const hostListeners = new Map<string, Set<(ev: unknown) => void>>()
    const errorHost: GameWindowErrorHost = {
      addEventListener(type, fn) {
        let s = hostListeners.get(type)
        if (!s) {
          s = new Set()
          hostListeners.set(type, s)
        }
        s.add(fn)
      },
      removeEventListener(type, fn) {
        hostListeners.get(type)?.delete(fn)
      },
    }

    const bridge = createGameBridge({
      slug: 'arrow-escape',
      bridge: subApp,
      localStorage: brokenStorage,
      errorHost,
      now: () => fakeNow,
      ticketRefreshSkewMs: 10_000,
      errorThrottleMs: 5_000,
    })

    // 游客态读写走内存兜底，不串入登录态
    await bridge.storage.set('level', { current: 2 })
    expect(await bridge.storage.get('level')).toEqual({ current: 2 })

    // 切换登录账号后作用域隔离并同步云端
    host.sendLifecycle({ type: 'account_change', player: { isGuest: false, playerId: 'p-42' } })
    await vi.waitFor(() => expect(bridge.player().playerId).toBe('p-42'))
    expect(await bridge.storage.get('level')).toBeNull()
    await bridge.storage.set('level', { current: 9 })
    expect(cloudKv.get('level')).toEqual({ current: 9 })

    // 短时会话票据内存缓存 + 并发合并 + 到期前自动续期 + 账号切换自动清空（绝不落本地存储）
    const [t1, t2] = await Promise.all([bridge.getSessionTicket(), bridge.getSessionTicket()])
    expect(t1?.ticket).toBe('tok-1')
    expect(t2?.ticket).toBe('tok-1')
    expect(ticketSeq).toBe(1)

    fakeNow += 55_000
    const t3 = await bridge.getSessionTicket()
    expect(t3?.ticket).toBe('tok-2')
    expect(ticketSeq).toBe(2)

    // 成绩与里程碑校验 + 不可信标记
    await expect(bridge.submitScore({ score: -1 })).rejects.toThrow(RangeError)
    const scoreRes = await bridge.submitScore({ score: 1200, mode: 'classic', durationMs: 42_000 })
    expect(scoreRes.accepted).toBe(true)
    const scoreCall = calls.find((c) => c.name === 'score.submit')
    expect((scoreCall?.input as Record<string, unknown>).trustLevel).toBe('untrusted_client')

    const milestoneRes = await bridge.reportMilestone({ milestone: 'level_10_clear', value: 10 })
    expect(milestoneRes.accepted).toBe(true)
    const milestoneCall = calls.find((c) => c.name === 'milestone.report')
    expect((milestoneCall?.input as Record<string, unknown>).trustLevel).toBe('untrusted_client')

    // 埋点白名单过滤
    expect(await bridge.analytics.track('game_start', { level: 1 })).toBe(true)
    expect(await bridge.trackEvent('unlisted_custom_event', { x: 1 })).toBe(false)

    // 全局错误捕获与节流
    const unbind = bridge.bindRuntime({ captureGlobalErrors: true })
    for (const fn of hostListeners.get('error') ?? []) {
      fn({ error: new Error('boom'), filename: 'main.js', lineno: 12 })
    }
    for (const fn of hostListeners.get('error') ?? []) {
      fn({ error: new Error('boom'), filename: 'main.js', lineno: 12 })
    }
    await vi.waitFor(() => expect(calls.filter((c) => c.name === 'error.report')).toHaveLength(1))

    // 分享走宿主 share.invoke
    const shareRes = await bridge.share({ title: 'Arrow Escape', path: '/in/games/1' })
    expect(shareRes).toEqual({ shared: true, method: 'host' })

    unbind()
    bridge.dispose()
    subApp.dispose()
    host.dispose()
  })

  it('加载进度上报不返回时，loadingFinished 仍发出加载完成通知', async () => {
    const { host, subApp, getReadyCount } = createConnectedPair({
      executeSubRpc: (name) => (name === 'lifecycle.loading_progress' ? new Promise(() => {}) : Promise.resolve({ ok: true })),
    })
    const bridge = createGameBridge({ slug: 'arrow-escape', bridge: subApp })

    await expect(bridge.loadingFinished()).resolves.toBe(true)
    await vi.waitFor(() => expect(getReadyCount()).toBe(1))
    expect(bridge.phase()).toBe('ready')

    bridge.dispose()
    subApp.dispose()
    host.dispose()
  })

  it('离线写入、删除、清空在恢复联网后不被云端旧值覆盖，并补推到云端', async () => {
    const cloud = new Map<string, unknown>([
      ['level', 1],
      ['coins', 5],
      ['gems', 7],
    ])
    let offline = false
    const { host, subApp } = createConnectedPair({
      player: { isGuest: false, playerId: 'p-1' },
      executeSubRpc: async (name, input) => {
        if (!name.startsWith('storage.')) return { ok: true }
        if (offline) throw new Error('offline')
        const rec = (input ?? {}) as Record<string, unknown>
        if (name === 'storage.set') cloud.set(String(rec.key), rec.value)
        if (name === 'storage.remove') cloud.delete(String(rec.key))
        if (name === 'storage.clear') cloud.clear()
        return { value: cloud.get(String(rec.key)) ?? null }
      },
    })
    const bridge = createGameBridge({ slug: 'arrow-escape', bridge: subApp, localStorage: undefined })
    await vi.waitFor(() => expect(bridge.player().playerId).toBe('p-1'))

    offline = true
    await bridge.storage.set('level', 9)
    await bridge.storage.remove('coins')
    offline = false

    expect(await bridge.storage.get('level')).toBe(9)
    expect(cloud.get('level')).toBe(9)
    expect(await bridge.storage.get('coins')).toBeNull()
    expect(cloud.has('coins')).toBe(false)

    offline = true
    await bridge.storage.clear()
    offline = false
    expect(await bridge.storage.get('gems')).toBeNull()
    expect(cloud.size).toBe(0)

    bridge.dispose()
    subApp.dispose()
    host.dispose()
  })

  describe('云端存档', () => {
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

  it('取票请求在途时切换账号，旧账号的票据不进缓存，新账号重新取票', async () => {
    let ticketSeq = 0
    let releaseFirst: () => void = () => {}
    const { host, subApp } = createConnectedPair({
      executeSubRpc: async (name) => {
        if (name !== 'session.ticket') return { ok: true }
        ticketSeq += 1
        const n = ticketSeq
        if (n === 1) await new Promise<void>((r) => (releaseFirst = r))
        return { playSessionId: `ps-${n}`, seed: 1, ticket: `tok-${n}`, expiresAt: Date.now() + 600_000 }
      },
    })
    const bridge = createGameBridge({ slug: 'arrow-escape', bridge: subApp })

    const stale = bridge.getSessionTicket()
    await vi.waitFor(() => expect(ticketSeq).toBe(1))
    host.sendLifecycle({ type: 'account_change', player: { isGuest: false, playerId: 'p-b' } })
    await vi.waitFor(() => expect(bridge.player().playerId).toBe('p-b'))

    releaseFirst()
    await stale
    const fresh = await bridge.getSessionTicket()
    expect(fresh?.ticket).toBe('tok-2')

    bridge.dispose()
    subApp.dispose()
    host.dispose()
  })
})
