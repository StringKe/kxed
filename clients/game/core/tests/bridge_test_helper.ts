import { MessageChannel as NodeMessageChannel } from 'node:worker_threads'
import {
  createSubAppBridge,
  createSubAppHost,
  type SubAppMessagePortLike,
} from '@kxed/solid'
import { type FrameCallback } from '../src/index.js'

export function createFakeScheduler() {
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

export function createConnectedPair(options?: {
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
