import { describe, expect, it, vi } from 'vitest'
import { render } from '@solidjs/web'
import { Connection, GameConnection, ReconnectOverlay, createConnection, type Transport } from '../src/index.js'

function createMockTransport(handler: (name: string, input: unknown) => Promise<unknown>): Transport {
  return {
    call: (name, input) => handler(name, input),
    async stream() {
      return {
        frames: {
          async next() {
            return { value: undefined, done: true }
          },
        },
      }
    },
  }
}

describe('Connection', () => {
  it('兼容 GameConnection 别名并基于 RTT 中点校准 serverNow()', async () => {
    expect(GameConnection).toBe(Connection)
    let localNow = 10000
    const connection = createConnection({
      transport: createMockTransport(async () => ({ ok: true })),
      now: () => localNow,
      syncClock: async () => {
        localNow += 40
        return 15020
      },
    })

    const sample = await connection.syncClock()
    expect(sample).toEqual({ serverTimeMs: 15020, rttMs: 40, offsetMs: 5000 })
    expect(connection.clockOffsetMs()).toBe(5000)
    expect(connection.rttMs()).toBe(40)

    localNow = 20000
    expect(connection.serverNow()).toBe(25000)
    connection.dispose()
  })

  it('追踪连接态、处理 rpc_disconnected/503 并执行退避重连与 ReconnectOverlay', async () => {
    let failCalls = false
    const transport = createMockTransport(async (name) => {
      if (failCalls) {
        throw Object.assign(new Error('socket dropped'), { code: 'rpc_disconnected' })
      }
      return { procedure: name }
    })

    const events: string[] = []
    const connection = createConnection({
      transport,
      sleep: async () => {},
      reconnect: { maxAttempts: 3, baseDelayMs: 10 },
      onDisconnect: () => events.push('disconnect'),
      onReconnect: (attempt) => {
        events.push(`reconnect:${attempt}`)
      },
      onRecover: () => {
        events.push('recover')
      },
    })

    const host = document.createElement('div')
    document.body.appendChild(host)
    const onRetry = vi.fn()
    const disposeUi = render(() => <ReconnectOverlay connection={connection} onRetry={onRetry} />, host)

    expect(connection.status()).toBe('disconnected')
    expect(host.querySelector('.kxed-reconnect-mask')).not.toBeNull()

    const res = await connection.call<{ procedure: string }>('ping')
    expect(res.procedure).toBe('ping')
    expect(connection.status()).toBe('connected')
    expect(host.querySelector('.kxed-reconnect-mask')).toBeNull()

    failCalls = true
    await expect(connection.call('ping')).rejects.toThrow(/socket dropped/)
    expect(connection.status()).toBe('disconnected')
    expect(host.querySelector('.kxed-reconnect-mask')).not.toBeNull()
    ;(host.querySelector('.kxed-button--primary') as HTMLButtonElement).click()
    expect(onRetry).toHaveBeenCalledTimes(1)

    let probeAttempts = 0
    const recovered = await connection.reconnect(async () => {
      probeAttempts += 1
      if (probeAttempts < 2) throw new Error('still offline')
    })

    expect(recovered).toBe(true)
    expect(connection.status()).toBe('connected')
    expect(host.querySelector('.kxed-reconnect-mask')).toBeNull()
    expect(events).toEqual(['disconnect', 'reconnect:1', 'reconnect:2', 'recover'])

    disposeUi()
    connection.dispose()
    host.remove()
  })

  it('重连探测挂起时按 probeTimeoutMs 超时，耗尽重试后进入 disconnected', async () => {
    const connection = createConnection({
      transport: createMockTransport(async () => ({ ok: true })),
      sleep: async () => {},
      reconnect: { maxAttempts: 2, probeTimeoutMs: 20 },
    })
    const recovered = await connection.reconnect(() => new Promise<void>(() => {}))
    expect(recovered).toBe(false)
    expect(connection.status()).toBe('disconnected')
    connection.dispose()
  })

  it('并发 reconnect() 调用合并为同一次退避探测，避免重连风暴', async () => {
    let probes = 0
    const connection = createConnection({
      transport: createMockTransport(async () => ({ ok: true })),
      sleep: async () => {},
      syncClock: async () => {
        probes += 1
        await new Promise((r) => setTimeout(r, 10))
        return 12345
      },
    })

    const [r1, r2] = await Promise.all([connection.reconnect(), connection.reconnect()])
    expect(r1).toBe(true)
    expect(r2).toBe(true)
    expect(probes).toBe(1)
    connection.dispose()
  })
})
