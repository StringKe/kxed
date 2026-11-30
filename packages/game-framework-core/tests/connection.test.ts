import { describe, expect, it } from 'vitest'
import { createGameConnection, type RpcTransport } from '../src/index.js'

function createMockTransport(handler: (name: string, input: unknown) => Promise<unknown>): RpcTransport {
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

describe('GameConnection', () => {
  it('calibrates server clock offset using midpoint RTT and exposes serverNow()', async () => {
    let localNow = 10000
    const connection = createGameConnection({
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

  it('tracks connection state, handles rpc_disconnected, and runs reconnect recovery hooks', async () => {
    let failCalls = false
    const transport = createMockTransport(async (name) => {
      if (failCalls) {
        const err = Object.assign(new Error('socket dropped'), { code: 'rpc_disconnected' })
        throw err
      }
      return { procedure: name }
    })

    const events: string[] = []
    const connection = createGameConnection({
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

    expect(connection.status()).toBe('disconnected')
    const res = await connection.call<{ procedure: string }>('ping')
    expect(res.procedure).toBe('ping')
    expect(connection.status()).toBe('connected')

    failCalls = true
    await expect(connection.call('ping')).rejects.toThrow(/socket dropped/)
    expect(connection.status()).toBe('disconnected')
    expect(events).toContain('disconnect')

    let probeAttempts = 0
    const recovered = await connection.reconnect(async () => {
      probeAttempts += 1
      if (probeAttempts < 2) throw new Error('still offline')
    })

    expect(recovered).toBe(true)
    expect(connection.status()).toBe('connected')
    expect(connection.reconnectAttempt()).toBe(0)
    expect(events).toEqual(['disconnect', 'reconnect:1', 'reconnect:2', 'recover'])
    connection.dispose()
  })
})
