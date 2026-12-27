import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { isRpcError } from '../src/runtime.ts'
import { wsTransport, type WsCloseEvent } from '../src/ws.ts'
import { sockets, tick } from './socket.ts'

for (const [close, expected, status] of [
  [1000, 'rpc_disconnected', 0],
  [1006, 'rpc_disconnected', 0],
  [1008, 'policy_violation', 403],
  [4001, 'unauthorized', 401],
  [4002, 'session_replaced', 409],
  ['dispose', 'rpc_disposed', 0],
] as const) {
  test(`close ${close} agrees with queued calls before, during and after open`, async () => {
    for (const phase of ['connecting', 'opening', 'sent']) {
      const { opened, socket } = sockets()
      const events: WsCloseEvent[] = []
      const transport = wsTransport('ws://test/_rpc/ws', { socket, onClose: (event) => events.push(event) })
      const pending = Promise.allSettled([transport.call('orders.read', 0, {}), transport.call('orders.read', 1, { signal: new AbortController().signal })])
      await tick()
      const ws = opened[0]
      if (phase !== 'connecting') ws.open()
      if (phase === 'sent') await tick()
      if (close === 'dispose') transport.dispose('fixture')
      else ws.close(close, 'fixture')
      if (phase === 'connecting') ws.open()
      await tick()
      assert.equal(ws.sent.length, phase === 'sent' ? 2 : 0, phase)
      assert.equal(events.length, 1)
      assert.deepEqual([events[0].error.code, events[0].error.status, events[0].disposed, events[0].reason], [expected, status, close === 'dispose', 'fixture'])
      for (const result of await pending) {
        assert.equal(result.status, 'rejected')
        assert.ok(isRpcError(result.reason))
        assert.deepEqual([result.reason.code, result.reason.status], [expected, status], phase)
        if (status > 0) assert.match(result.reason.message, /fixture/)
      }

      const retry = transport.call('orders.read', 2, {})
      if (expected === 'rpc_disconnected') {
        await tick()
        assert.equal(opened.length, 2)
        opened[1].open()
        await tick()
        const { corr } = opened[1].sent[0]
        opened[1].receive({ corr, kind: 'item', payload: 2 })
        opened[1].receive({ corr, kind: 'done' })
        assert.equal(await retry, 2)
      } else {
        await assert.rejects(retry, (error: unknown) => isRpcError(error, expected) && error.status === status)
        assert.equal(opened.length, 1)
      }
    }
  })
}

for (const state of ['fresh', 'disconnected', 'terminal', 'disposed']) {
  test(`pre-aborted calls and streams neither connect nor leak rejections when ${state}`, async () => {
    const { opened, socket } = sockets()
    const transport = wsTransport('ws://test/_rpc/ws', { socket })
    if (state === 'disposed') transport.dispose()
    if (state === 'disconnected' || state === 'terminal') {
      const first = transport.call('orders.read', 0, {})
      await tick()
      opened[0].close(state === 'disconnected' ? 1006 : 4002)
      await assert.rejects(first, (error: unknown) => isRpcError(error, state === 'disconnected' ? 'rpc_disconnected' : 'session_replaced'))
    }
    const socketsBefore = opened.length
    for (const signal of [AbortSignal.abort(), AbortSignal.abort(new Error('cancelled'))]) {
      const aborted = (error: unknown) => error instanceof Error && error.name === 'AbortError' && (error as { cause?: unknown }).cause === signal.reason
      await assert.rejects(transport.call('orders.read', 1, { signal }), aborted)
      await assert.rejects(transport.stream('orders.feed', 1, { signal }), aborted)
    }
    await tick()
    assert.equal(opened.length, socketsBefore)
    assert.ok(opened.every((ws) => ws.sent.length === 0))
  })
}

test('dispose settles outstanding work even if the socket and observers throw', async () => {
  for (const phase of ['opening', 'subscribed']) {
    const { opened, socket } = sockets()
    const events: string[] = []
    const transport = wsTransport('ws://test/_rpc/ws', {
      socket,
      onClose(event) {
        events.push(event.reason ?? '')
        throw new Error('observer')
      },
      onSubscriptionState(event) {
        events.push(event.state)
        throw new Error('subscription observer')
      },
    })
    const stream = transport.stream('orders.feed', {}, {})
    const call = transport.call('orders.read', 1, {})
    const results = Promise.allSettled([stream, call])
    await tick()
    const ws = opened[0]
    if (phase === 'subscribed') {
      ws.open()
      await stream
    }
    ws.close = () => {
      events.push('socket')
      throw new Error('already closed')
    }
    transport.dispose('fixture')
    transport.dispose('again')
    const [feed, read] = await results
    assert.equal(feed.status, phase === 'subscribed' ? 'fulfilled' : 'rejected')
    assert.equal(read.status, 'rejected')
    assert.ok(isRpcError(read.reason, 'rpc_disposed'))
    assert.ok(events.includes('subscribing'))
    assert.deepEqual(
      events.filter((value) => ['socket', 'fixture', 'again'].includes(value)),
      ['socket', 'fixture'],
    )
    assert.equal(opened.length, 1)
  }
})
