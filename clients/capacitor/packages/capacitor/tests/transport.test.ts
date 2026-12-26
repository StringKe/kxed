import { describe, expect, it, vi } from 'vitest'
import {
  capacitorTransport,
  isRpcError,
  type KxedRpcPlugin,
  type KxedRpcStreamFrameEvent,
  type PluginListenerHandle,
} from '../src/index.js'

function createMockRpcPlugin() {
  const listeners = new Set<(event: KxedRpcStreamFrameEvent) => void>()

  const plugin: KxedRpcPlugin = {
    configure: vi.fn(async () => undefined),
    call: vi.fn(async (req) => ({ result: { echo: req.input }, status: 200 })),
    startStream: vi.fn(async (req) => ({ callId: req.callId, kind: 'subscription' as const })),
    cancelStream: vi.fn(async () => undefined),
    ackStream: vi.fn(async () => undefined),
    getStatus: vi.fn(async () => ({ online: true, hasToken: true, keychainAvailable: true })),
    clearCredentials: vi.fn(async () => undefined),
    addListener: vi.fn(async (_eventName, cb): Promise<PluginListenerHandle> => {
      listeners.add(cb)
      return {
        remove: async () => {
          listeners.delete(cb)
        },
      }
    }),
  }

  const emitFrame = (event: KxedRpcStreamFrameEvent) => {
    for (const cb of listeners) cb(event)
  }

  return { plugin, emitFrame }
}

describe('capacitorTransport', () => {
  it('forwards Idempotency-Key, X-Password-Confirmation, and X-Kxed-Api on call', async () => {
    const { plugin } = createMockRpcPlugin()
    const transport = capacitorTransport({
      plugin,
      apiVersion: 7,
      headers: { 'x-tenant': 'acme' },
    })

    const result = await transport.call(
      'orders.create',
      { sku: 'A1' },
      {
        headers: {
          'Idempotency-Key': 'idem-123',
          'X-Password-Confirmation': 'pw-ok',
        },
      },
    )

    expect(result).toEqual({ echo: { sku: 'A1' } })
    expect(plugin.call).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'orders.create',
        input: { sku: 'A1' },
        idempotencyKey: 'idem-123',
        confirmation: 'pw-ok',
        apiVersion: 7,
        headers: expect.objectContaining({
          'x-tenant': 'acme',
          'x-kxed-api': '7',
          'Idempotency-Key': 'idem-123',
        }),
      }),
    )
  })

  it('immediately throws 503 unavailable reason="offline" without queuing mutations', async () => {
    const { plugin } = createMockRpcPlugin()
    const transport = capacitorTransport({
      plugin,
      isOnline: () => false,
    })

    let caught: unknown
    try {
      await transport.call('orders.create', { amount: 100 }, {})
    } catch (err) {
      caught = err
    }

    expect(isRpcError(caught, 'unavailable')).toBe(true)
    if (isRpcError(caught)) {
      expect(caught.status).toBe(503)
      expect(caught.details.reason).toBe('offline')
      expect(caught.failure).toEqual({ class: 'not_executed', executed: false })
    }
    expect(plugin.call).not.toHaveBeenCalled()
  })

  it('triggers onUpgradeRequired when native call returns 426 rpc_upgrade_required', async () => {
    const { plugin } = createMockRpcPlugin()
    vi.mocked(plugin.call).mockRejectedValueOnce({
      status: 426,
      error: 'rpc_upgrade_required',
      message: 'min api version is 9',
    })

    const onUpgradeRequired = vi.fn()
    const transport = capacitorTransport({
      plugin,
      apiVersion: 5,
      onUpgradeRequired,
    })

    await expect(transport.call('session.current', null, {})).rejects.toMatchObject({
      status: 426,
      code: 'rpc_upgrade_required',
    })
    expect(onUpgradeRequired).toHaveBeenCalledTimes(1)
  })

  it('parses a JSON error message from the native plugin', async () => {
    const { plugin } = createMockRpcPlugin()
    vi.mocked(plugin.call).mockRejectedValueOnce(
      new Error(JSON.stringify({ status: 403, error: 'forbidden', message: 'no access' })),
    )
    const transport = capacitorTransport({ plugin })
    await expect(transport.call('session.current', null, {})).rejects.toMatchObject({
      status: 403,
      code: 'forbidden',
      message: 'no access',
    })
  })

  it('maps an unrecognized native error to status 0 rpc_failed, not rpc_disconnected', async () => {
    const { plugin } = createMockRpcPlugin()
    vi.mocked(plugin.call).mockRejectedValueOnce(new Error('boom'))
    const transport = capacitorTransport({ plugin })
    await expect(transport.call('session.current', null, {})).rejects.toMatchObject({
      status: 0,
      code: 'rpc_failed',
      message: 'boom',
    })
  })

  it('supports SSE/WS streaming, sends 32-frame backpressure acks, and cancels on AbortSignal', async () => {
    const { plugin, emitFrame } = createMockRpcPlugin()
    const transport = capacitorTransport({ plugin, transportMode: 'ws' })
    const ac = new AbortController()

    const stream = await transport.stream('feed.ticks', { room: 'main' }, { signal: ac.signal })
    const startReq = vi.mocked(plugin.startStream).mock.calls[0]![0]
    expect(startReq.transportMode).toBe('ws')

    for (let i = 1; i <= 33; i += 1) {
      emitFrame({
        callId: startReq.callId,
        frame: { kind: 'item', payload: i, seq: i },
      })
    }

    const items: number[] = []
    for (let i = 0; i < 33; i += 1) {
      const next = await stream.frames.next()
      expect(next.done).toBe(false)
      if (next.value.kind === 'item') {
        items.push(next.value.payload as number)
      }
    }
    expect(items).toHaveLength(33)
    expect(plugin.ackStream).toHaveBeenCalledWith({ callId: startReq.callId, n: 32 })

    ac.abort()
    expect(plugin.cancelStream).toHaveBeenCalledWith({ callId: startReq.callId })
    await expect(stream.frames.next()).rejects.toMatchObject({
      status: 499,
      code: 'rpc_cancelled',
    })
  })

  it('rechecks AbortSignal after async online check and listener registration without invoking native bridge', async () => {
    // 1. call 在等待 isOnline 期间取消，不调用 plugin.call
    {
      const { plugin } = createMockRpcPlugin()
      let resolveOnline!: (online: boolean) => void
      const ac = new AbortController()
      const transport = capacitorTransport({
        plugin,
        isOnline: () => new Promise<boolean>((resolve) => { resolveOnline = resolve }),
      })
      const pending = transport.call('orders.save', { id: 1 }, { signal: ac.signal })
      ac.abort()
      resolveOnline(true)
      await expect(pending).rejects.toMatchObject({ status: 499, code: 'rpc_cancelled' })
      expect(plugin.call).not.toHaveBeenCalled()
    }

    // 2. stream 在等待 isOnline 期间取消，不注册监听器也不调用 startStream
    {
      const { plugin } = createMockRpcPlugin()
      let resolveOnline!: (online: boolean) => void
      const ac = new AbortController()
      const transport = capacitorTransport({
        plugin,
        isOnline: () => new Promise<boolean>((resolve) => { resolveOnline = resolve }),
      })
      const pending = transport.stream('feed.events', {}, { signal: ac.signal })
      ac.abort()
      resolveOnline(true)
      await expect(pending).rejects.toMatchObject({ status: 499, code: 'rpc_cancelled' })
      expect(plugin.addListener).not.toHaveBeenCalled()
      expect(plugin.startStream).not.toHaveBeenCalled()
    }

    // 3. stream 在等待 addListener 期间取消，清理已装监听器且不调用 startStream
    {
      const { plugin } = createMockRpcPlugin()
      const removeSpy = vi.fn(async () => undefined)
      let markEntered!: () => void
      const entered = new Promise<void>((resolve) => { markEntered = resolve })
      let resolveListener!: (handle: PluginListenerHandle) => void
      vi.mocked(plugin.addListener).mockImplementationOnce(
        () => {
          markEntered()
          return new Promise<PluginListenerHandle>((resolve) => { resolveListener = resolve })
        },
      )
      const ac = new AbortController()
      const transport = capacitorTransport({ plugin, isOnline: () => true })
      const pending = transport.stream('feed.events', {}, { signal: ac.signal })
      await entered
      ac.abort()
      resolveListener({ remove: removeSpy })
      await expect(pending).rejects.toMatchObject({ status: 499, code: 'rpc_cancelled' })
      expect(removeSpy).toHaveBeenCalledTimes(1)
      expect(plugin.startStream).not.toHaveBeenCalled()
    }
  })
})
