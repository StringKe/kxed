import { describe, expect, it } from 'vitest'
import { MessageChannel as NodeMessageChannel } from 'node:worker_threads'
import { createSubAppBridge, createSubAppHost, type SubAppMessagePortLike } from '@kxed/solid'
import { createGameBridge, type GameWindowErrorHost } from '../src/index.js'

function createSharePair(executeSubRpc: (name: string, input: unknown) => Promise<unknown>) {
  const channel = new NodeMessageChannel()
  const host = createSubAppHost({
    appId: 'jump-dash',
    sandboxOrigin: 'https://games.7play.game',
    hostOrigin: 'https://7play.game',
    permissions: ['share.invoke'],
    highRiskCapabilities: [],
    executeSubRpc,
  })
  host.attachPort(channel.port1 as unknown as SubAppMessagePortLike)
  const subApp = createSubAppBridge({
    appId: 'jump-dash',
    port: channel.port2 as unknown as SubAppMessagePortLike,
  })
  const bridge = createGameBridge({ slug: 'jump-dash', bridge: subApp })
  return {
    bridge,
    dispose() {
      bridge.dispose()
      subApp.dispose()
      host.dispose()
    },
  }
}

describe('invokeGameShare', () => {
  it('宿主返回取消或失败时绝不当作分享成功', async () => {
    const cancelled = createSharePair(async () => ({ ok: false, method: 'cancelled' }))
    expect(await cancelled.bridge.share({ title: 'Jump' })).toEqual({
      shared: false,
      method: 'cancelled',
    })
    cancelled.dispose()

    const contradictory = createSharePair(async () => ({ ok: true, method: 'cancelled' }))
    expect(await contradictory.bridge.share({ title: 'Jump' })).toEqual({
      shared: false,
      method: 'cancelled',
    })
    contradictory.dispose()

    const failed = createSharePair(async () => ({ ok: false, method: 'failed' }))
    expect(await failed.bridge.share({ title: 'Jump' })).toEqual({
      shared: false,
      method: 'none',
    })
    failed.dispose()
  })

  it('旧版宿主无返回值或缺少显式成功标记时按未分享处理，避免误发放', async () => {
    for (const raw of [undefined, null, {}, 'ok', true]) {
      const pair = createSharePair(async () => raw)
      expect(await pair.bridge.share({ title: 'Jump' })).toEqual({
        shared: false,
        method: 'none',
      })
      pair.dispose()
    }
  })

  it('规范化宿主分享成功方式且不透传发放凭证', async () => {
    const webShare = createSharePair(async () => ({
      ok: true,
      method: 'shared',
      grantToken: 'should-not-leak',
      assistToken: 'should-not-leak',
    }))
    expect(await webShare.bridge.share({ title: 'Jump' })).toEqual({
      shared: true,
      method: 'web_share',
    })
    webShare.dispose()

    const copied = createSharePair(async () => ({ ok: true, method: 'copied' }))
    expect(await copied.bridge.share({ title: 'Jump' })).toEqual({
      shared: true,
      method: 'clipboard',
    })
    copied.dispose()

    const genericHost = createSharePair(async () => ({ ok: true }))
    expect(await genericHost.bridge.share({ title: 'Jump' })).toEqual({
      shared: true,
      method: 'host',
    })
    genericHost.dispose()
  })

  it('独立运行模式下取消 Web Share 返回 cancelled', async () => {
    const abortErr = Object.assign(new Error('Share canceled'), { name: 'AbortError' })
    const errorHost: GameWindowErrorHost = {
      location: { href: 'https://games.7play.game/jump' },
      navigator: {
        async share() {
          throw abortErr
        },
      },
    }
    const bridge = createGameBridge({ slug: 'jump-dash', errorHost })
    expect(await bridge.share({ title: 'Jump' })).toEqual({
      shared: false,
      method: 'cancelled',
    })
    bridge.dispose()
  })
})
