import { describe, expect, it, vi } from 'vitest'
import { render } from '@solidjs/web'
import {
  DEFAULT_HIGH_RISK_CAPABILITIES,
  ReconnectOverlay,
  RpcError,
  SUBAPP_PROTOCOL_VERSION,
  createConnection,
  createSubAppBridge,
  createSubAppHost,
  type SubAppLifecycleEvent,
  type SubAppMessagePortLike,
  type SubAppWindowLike,
} from '../src/index.js'

function createFakeWindowPair(hostOrigin: string, sandboxOrigin: string) {
  const childListeners = new Set<(event: { origin: string; source: unknown; data: unknown }) => void>()
  const postedToParent: Array<{ message: unknown; targetOrigin: string; transfer?: unknown[] }> = []
  const parentSource = {
    postMessage(message: unknown, targetOrigin: string, transfer?: unknown[]) {
      postedToParent.push({ message, targetOrigin, transfer })
    },
  }
  const childSource = {
    postMessage(data: unknown, origin: string) {
      if (origin !== sandboxOrigin) return
      for (const listener of childListeners) {
        listener({ origin: hostOrigin, source: parentSource, data })
      }
    },
  }
  const childWindow: SubAppWindowLike = {
    parent: parentSource,
    location: { origin: sandboxOrigin },
    addEventListener(_type, listener) {
      childListeners.add(listener)
    },
    removeEventListener(_type, listener) {
      childListeners.delete(listener)
    },
  }
  return { childWindow, childSource, parentSource, postedToParent, childListeners }
}

describe('SubApp Protocol v1 & Multi-origin Handshake', () => {
  it('校验多环境 origin 白名单 fail-closed，拒绝通配符与非精确 origin', () => {
    expect(() => createSubAppBridge({ expectedHostOrigins: ['*'] })).toThrow(RpcError)
    expect(() => createSubAppBridge({ expectedHostOrigins: ['https://7play.game/path'] })).toThrow(RpcError)
    expect(() => createSubAppBridge({ expectedHostOrigin: 'javascript:alert(1)' })).toThrow(RpcError)
  })

  it('完成多环境白名单握手、版本协商、初始上下文下发及新生命周期事件同步', async () => {
    const hostOrigin = 'https://staging.7play.game'
    const sandboxOrigin = 'https://games.7play.game'
    const { childWindow, childSource, parentSource, postedToParent, childListeners } = createFakeWindowPair(
      hostOrigin,
      sandboxOrigin,
    )

    const closedReasons: Array<string | undefined> = []
    const host = createSubAppHost({
      appId: 'arrow-escape',
      version: '1.2.0',
      protocolVersion: SUBAPP_PROTOCOL_VERSION,
      sandboxOrigin,
      hostOrigin,
      permissions: ['auth.profile_readonly', 'session.ticket', 'score.submit'],
      highRiskCapabilities: [],
      context: {
        locale: 'hi-IN',
        dir: 'ltr',
        regionCode: 'in',
        muted: true,
        safeArea: { top: 48, bottom: 24, left: 0, right: 0 },
        player: { isGuest: false, playerId: 'u-101', nickname: 'Rohan', avatarNo: 3 },
        launchParams: { source: 'home_banner' },
      },
      executeSubRpc: async (name, input) => ({ name, input }),
      onClose: (reason) => closedReasons.push(reason),
    })

    const bridge = createSubAppBridge({
      appId: 'arrow-escape',
      version: '1.2.0',
      protocolVersion: 1,
      expectedHostOrigins: ['https://7play.game', hostOrigin],
      window: childWindow,
    })

    expect(postedToParent).toHaveLength(2)
    expect(postedToParent.map((p) => p.targetOrigin)).toEqual(['https://7play.game', hostOrigin])

    // 伪造非白名单 origin 的 handshake_ack 必须被忽略
    for (const listener of childListeners) {
      listener({
        origin: 'https://evil.example.com',
        source: parentSource,
        data: { channel: 'kxed_sub_rpc', type: 'handshake_ack', appId: 'arrow-escape', protocolVersion: 1 },
      })
    }
    expect(bridge.ready()).toBe(false)

    // 命中真实宿主 origin 的 handshake_init 完成建链
    const matchedInit = postedToParent.find((p) => p.targetOrigin === hostOrigin)!
    const accepted = host.handleWindowMessage(
      {
        origin: sandboxOrigin,
        source: childSource,
        data: matchedInit.message,
        ports: (matchedInit.transfer ?? []) as SubAppMessagePortLike[],
      },
      childSource,
    )
    expect(accepted).toBe(true)

    const ctx = await bridge.whenReady(500)
    expect(ctx.mode).toBe('iframe')
    expect(ctx.protocolVersion).toBe(1)
    expect(ctx.locale).toBe('hi-IN')
    expect(ctx.dir).toBe('ltr')
    expect(ctx.regionCode).toBe('in')
    expect(ctx.muted).toBe(true)
    expect(ctx.safeArea).toEqual({ top: 48, right: 0, bottom: 24, left: 0 })
    expect(ctx.player).toEqual({ isGuest: false, playerId: 'u-101', nickname: 'Rohan', avatarNo: 3 })
    expect(ctx.launchParams).toEqual({ source: 'home_banner' })
    expect(bridge.ready()).toBe(true)

    // highRiskCapabilities 设为 [] 后静默读取脱敏资料不触发弹窗拒绝
    expect(await bridge.requestCapability('auth.profile_readonly')).toEqual({
      name: 'auth.profile_readonly',
      input: undefined,
    })
    expect(DEFAULT_HIGH_RISK_CAPABILITIES).toContain('auth.profile_readonly')

    // 生命周期事件：locale_change / audio_change / account_change / reward_granted
    const seen: SubAppLifecycleEvent[] = []
    bridge.onLifecycle((ev) => seen.push(ev))
    host.sendLifecycle({ type: 'locale_change', locale: 'ur-IN', dir: 'rtl', regionCode: 'in' })
    host.sendLifecycle({ type: 'audio_change', muted: false })
    host.sendLifecycle({ type: 'account_change', player: { isGuest: true } })
    host.sendLifecycle({
      type: 'reward_granted',
      placement: 'revive',
      assistToken: 'ast-1',
      grantToken: 'grt-1',
      playSessionId: 'ps-9',
    })

    await vi.waitFor(() => expect(seen).toHaveLength(4))
    expect(bridge.locale()).toBe('ur-IN')
    expect(bridge.dir()).toBe('rtl')
    expect(bridge.muted()).toBe(false)
    expect(bridge.player()).toEqual({ isGuest: true })
    expect(seen[3]).toEqual({
      type: 'reward_granted',
      placement: 'revive',
      assistToken: 'ast-1',
      grantToken: 'grt-1',
      playSessionId: 'ps-9',
    })

    await bridge.close('user_exit')
    expect(closedReasons).toEqual(['user_exit'])

    bridge.dispose()
    host.dispose()
  })

  it('协议版本不兼容时宿主拒绝握手并通知 onProtocolMismatch，子应用 whenReady 报 426', async () => {
    const hostOrigin = 'https://7play.game'
    const sandboxOrigin = 'https://games.7play.game'
    const { childWindow, childSource, postedToParent } = createFakeWindowPair(hostOrigin, sandboxOrigin)
    const onMismatch = vi.fn()

    const host = createSubAppHost({
      appId: 'future-game',
      protocolVersion: 1,
      minProtocolVersion: 1,
      sandboxOrigin,
      hostOrigin,
      permissions: [],
      executeSubRpc: async () => ({}),
      onProtocolMismatch: onMismatch,
    })

    const bridge = createSubAppBridge({
      appId: 'future-game',
      protocolVersion: 3,
      minProtocolVersion: 2,
      expectedHostOrigin: hostOrigin,
      window: childWindow,
    })

    const readyPromise = bridge.whenReady(500)
    const init = postedToParent[0]!
    expect(
      host.handleWindowMessage(
        {
          origin: sandboxOrigin,
          source: childSource,
          data: init.message,
          ports: (init.transfer ?? []) as SubAppMessagePortLike[],
        },
        childSource,
      ),
    ).toBe(false)

    expect(onMismatch).toHaveBeenCalledWith({
      requested: 3,
      minRequested: 2,
      supported: 1,
      minSupported: 1,
    })
    await expect(readyPromise).rejects.toSatisfy(
      (err: unknown) => err instanceof RpcError && err.status === 426 && err.code === 'subapp_protocol_unsupported',
    )

    bridge.dispose()
    host.dispose()
  })

  it('whenReady 超时后自动回落 standalone 本地调试模式', async () => {
    const { childWindow } = createFakeWindowPair('https://7play.game', 'https://games.7play.game')
    const bridge = createSubAppBridge({
      appId: 'local-debug',
      expectedHostOrigin: 'https://7play.game',
      window: childWindow,
      locale: 'en-IN',
    })

    expect(bridge.mode).toBe('iframe')
    const ctx = await bridge.whenReady(25)
    expect(ctx.mode).toBe('standalone')
    expect(bridge.mode).toBe('standalone')
    expect(bridge.ready()).toBe(true)
    expect(ctx.locale).toBe('en-IN')
    bridge.dispose()
  })

  it('ReconnectOverlay 默认使用英文文案且支持按 props 覆盖', () => {
    const connection = createConnection({
      transport: {
        call: async () => undefined,
        stream: async () => ({ frames: (async function* () {})() }),
      },
    })
    const host = document.createElement('div')
    document.body.appendChild(host)

    const dispose = render(() => <ReconnectOverlay connection={connection} onRetry={() => {}} />, host)
    expect(host.textContent).toContain('Connection lost. Please try again.')
    expect(host.textContent).toContain('Reconnect')
    dispose()

    const disposeCustom = render(
      () => (
        <ReconnectOverlay
          connection={connection}
          disconnectedLabel="Offline now"
          retryLabel="Try again"
          onRetry={() => {}}
        />
      ),
      host,
    )
    expect(host.textContent).toContain('Offline now')
    expect(host.textContent).toContain('Try again')
    disposeCustom()
    connection.dispose()
    host.remove()
  })
})
