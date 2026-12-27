import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError, type Transport } from '../src/runtime.ts'
import { autoTransport, DISPOSED, wsTransport, type WsCloseEvent } from '../src/ws.ts'

import { jsonInputs } from './http.ts'
import { sockets, tick } from './socket.ts'

test('a call sends one frame with the header meta and resolves the item', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const pending = transport.call('orders.create', { sku: 'A-1' }, { headers: { 'Idempotency-Key': 'k-1', 'x-kxed-api': '4', 'x-password-confirmation': 'c' } })
  await tick()
  opened[0].open()
  await tick()
  assert.equal(opened[0].url, 'ws://test/_rpc/ws')
  assert.deepEqual(opened[0].protocols, ['kxed-rpc'])
  assert.deepEqual(opened[0].sent[0], { corr: 1, kind: 'call', name: 'orders.create', input: { sku: 'A-1' }, idempotency_key: 'k-1', api_version: 4, confirmation: 'c' })
  opened[0].receive({ corr: 1, kind: 'item', payload: { id: 7 } })
  opened[0].receive({ corr: 1, kind: 'done' })
  assert.deepEqual(await pending, { id: 7 })
})

test('concurrent calls share one connection and are matched by corr', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const first = transport.call('a', 1, {})
  const second = transport.call('b', 2, {})
  await tick()
  opened[0].open()
  await tick()
  assert.equal(opened.length, 1)
  assert.deepEqual(
    opened[0].sent.map((frame) => frame.corr),
    [1, 2],
  )
  opened[0].receive({ corr: 2, kind: 'item', payload: 'second' })
  opened[0].receive({ corr: 2, kind: 'done' })
  opened[0].receive({ corr: 1, kind: 'item', payload: 'first' })
  opened[0].receive({ corr: 1, kind: 'done' })
  assert.deepEqual(await Promise.all([first, second]), ['first', 'second'])
})

test('an error frame rejects the call with the same body as HTTP', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const pending = transport.call('notes.rename', {}, {})
  await tick()
  opened[0].open()
  await tick()
  opened[0].receive({ corr: 1, kind: 'error', payload: { status: 422, error: 'validation_failed', message: 'invalid', fields: { title: ['too long'] } } })
  const error = await pending.then(
    () => assert.fail('expected a rejection'),
    (error: unknown) => error as { status: number; code: string; fields: Record<string, string[]> },
  )
  assert.equal(error.status, 422)
  assert.equal(error.code, 'validation_failed')
  assert.deepEqual(error.fields, { title: ['too long'] })
})

test('a stream yields items until done and cancelling sends a cancel frame', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const controller = new AbortController()
  const opening = transport.stream('orders.feed', { shop: 1 }, { signal: controller.signal })
  await tick()
  opened[0].open()
  await tick()
  const stream = await opening
  opened[0].receive({ corr: 1, kind: 'item', payload: 1 })
  opened[0].receive({ corr: 1, kind: 'item', payload: 2 })
  opened[0].receive({ corr: 1, kind: 'done' })
  const seen: unknown[] = []
  const frames = stream.frames
  for (;;) {
    const next = await frames.next()
    if (next.done) break
    if (next.value.kind === 'item') seen.push(next.value.payload)
  }
  assert.deepEqual(seen, [1, 2])
  controller.abort()
  assert.equal(opened[0].sent.length, 1)
})

test('closing the socket fails in-flight calls and the next call reconnects', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const pending = transport.call('slow', {}, {})
  await tick()
  opened[0].open()
  await tick()
  opened[0].close(1006)
  const outcome = await Promise.race([
    pending.then(
      () => 'resolved',
      (error: { code?: string }) => `rejected:${error.code}`,
    ),
    tick().then(() => 'still-pending'),
  ])
  assert.equal(outcome, 'rejected:rpc_disconnected')
  const next = transport.call('fast', {}, {})
  await tick()
  assert.equal(opened.length, 2)
  opened[1].open()
  await tick()
  const corr = opened[1].sent[0].corr
  opened[1].receive({ corr, kind: 'item', payload: 'ok' })
  opened[1].receive({ corr, kind: 'done' })
  assert.equal(await next, 'ok')
})

test('a bearer token travels as a subprotocol', async () => {
  const { opened, socket } = sockets()
  const rpc = wsTransport('ws://test/_rpc/ws', { socket, token: () => 't0' })
  void rpc.call('a', {}, {})
  await tick()
  assert.deepEqual(opened[0].protocols, ['kxed-rpc', 'bearer.t0'])
})

test('autoTransport falls back only when the first handshake fails', async () => {
  for (const phase of ['constructor', 'handshake', 'terminal', 'sent']) {
    const { opened, socket } = sockets()
    const ws = wsTransport('ws://test/_rpc/ws', {
      socket: (url, protocols) => {
        if (phase === 'constructor') throw new TypeError('WebSocket unavailable')
        return socket(url, protocols)
      },
    })
    const calls: string[] = []
    const http: Transport = {
      async call(name) {
        calls.push(name)
        return 'http'
      },
      async stream() {
        throw new Error('unused')
      },
    }
    const pending = autoTransport(ws, http).call('orders.create', {}, {})
    if (phase === 'constructor' || phase === 'handshake') {
      if (phase === 'handshake') opened[0].fail()
      assert.equal(await pending, 'http')
      assert.deepEqual(calls, ['orders.create'])
    } else {
      if (phase === 'sent') {
        opened[0].open()
        await tick()
        assert.equal(opened[0].sent.length, 1)
      }
      opened[0].close(phase === 'sent' ? 1006 : 4002)
      await assert.rejects(pending, (error: unknown) => isRpcError(error, phase === 'sent' ? 'rpc_disconnected' : 'session_replaced'))
      assert.deepEqual(calls, [])
    }
  }
})

test('wsTransport omits input field for undefined and sends explicit null for null', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const pending = jsonInputs.map(([input]) => transport.call('orders.list', input, {}))
  await tick()
  opened[0].open()
  await tick()
  assert.equal(opened[0].sent.length, jsonInputs.length)
  for (const [index, [, expected]] of jsonInputs.entries()) {
    const frame = opened[0].sent[index]
    assert.equal('input' in frame, expected !== undefined)
    assert.deepEqual(frame.input, expected)
    opened[0].receive({ corr: frame.corr, kind: 'item', payload: expected === undefined ? 7 : expected })
    opened[0].receive({ corr: frame.corr, kind: 'done' })
  }
  assert.deepEqual(
    await Promise.all(pending),
    jsonInputs.map(([, expected]) => (expected === undefined ? 7 : expected)),
  )
})

for (const [code, expected, status] of [
  [4002, 'session_replaced', 409],
  [4001, 'unauthorized', 401],
  [1008, 'policy_violation', 403],
] as const) {
  test(`terminal close ${code} preserves completed calls and fails only outstanding ones`, async () => {
    for (let completed = 0; completed < 8; completed++) {
      const { opened, socket } = sockets()
      const transport = wsTransport('ws://test/_rpc/ws', { socket })
      const requests = [0, 1, 2]
      const failure = (error: unknown) => (isRpcError(error) ? [error.code, error.status] : error)
      const pending = Promise.all(requests.map((index) => transport.call('orders.read', index, {}).catch(failure)))
      await tick()
      const ws = opened[0]
      ws.open()
      await tick()
      assert.equal(ws.sent.length, requests.length)
      for (const index of requests) {
        if (!(completed & (1 << index))) continue
        const corr = ws.sent[index].corr
        ws.receive({ corr, kind: 'item', payload: index })
        ws.receive({ corr, kind: 'done' })
      }
      await tick()
      ws.close(code)
      assert.deepEqual(
        await pending,
        requests.map((index) => (completed & (1 << index) ? index : [expected, status])),
        `completed=${completed}`,
      )
      const next = transport.call('orders.read', 3, {}).catch(failure)
      assert.equal(opened.length, 1)
      assert.deepEqual(await next, [expected, status])
    }
  })

  test(`terminal close ${code} rejects every call and never reconnects`, async () => {
    for (const count of [-1, 0, 1, 5]) {
      const { opened, socket } = sockets()
      const transport = wsTransport('ws://test/_rpc/ws', { socket })
      const rpc = createRpcClient<any>({ transport, reconnect: { baseMs: 1, maxMs: 2 } }, { 'orders.feed': { kind: 'subscription', stream: true }, 'orders.ping': { kind: 'query', stream: false } })
      const seen: unknown[] = []
      const consuming = (async () => {
        for await (const item of rpc.orders.feed({})) seen.push(item)
      })()
      const fatal = (error: unknown) => isRpcError(error, expected) && error.status === status
      const pending = Promise.all([assert.rejects(consuming, fatal), assert.rejects(rpc.orders.ping({}), fatal)])
      await tick()
      const items = Array.from({ length: count }, (_, i) => String.fromCharCode(97 + i))
      if (count >= 0) {
        opened[0].open()
        await tick()
        const corr = opened[0].sent.find((f) => f.name === 'orders.feed')!.corr
        items.forEach((payload, i) => opened[0].receive({ corr, kind: 'item', payload, seq: i + 1 }))
      }
      opened[0].close(code, count === 1 ? expected : undefined)
      await pending
      assert.deepEqual(seen, items)
      await assert.rejects(rpc.orders.ping({}), fatal)
      assert.equal(opened.length, 1)
    }
  })
}

test('aborting a call while the WebSocket handshake is pending rejects with AbortError and sends no frame after open', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const controller = new AbortController()
  const pending = transport.call('orders.create', { sku: 'A-1' }, { signal: controller.signal })
  await tick()
  assert.equal(opened.length, 1)
  controller.abort()
  opened[0].open()
  await assert.rejects(pending, (error: unknown) => error instanceof DOMException && error.name === 'AbortError')
  await tick()
  assert.equal(opened[0].sent.length, 0, 'cancelled call must not emit a frame after handshake opens')
})

test('concurrent calls sharing a handshaking socket drop only aborted calls and send the rest', async () => {
  for (const openFirst of [false, true]) {
    for (let mask = 0; mask < 16; mask++) {
      const { opened, socket } = sockets()
      const transport = wsTransport('ws://test/_rpc/ws', { socket })
      const callers = Array.from({ length: 4 }, (_, i) => ({ i, controller: new AbortController(), cancelled: Boolean(mask & (1 << i)) }))
      const rejected = new Set<number>()
      const pending = Promise.all(
        callers.map(({ i, controller, cancelled }) =>
          transport.call('orders.read', i, cancelled || openFirst ? { signal: controller.signal } : {}).catch((error: unknown) => {
            rejected.add(i)
            return error instanceof DOMException ? error.name : error
          }),
        ),
      )
      await tick()
      assert.equal(opened.length, 1)
      const ws = opened[0]
      if (openFirst) ws.open()
      for (const caller of callers) if (caller.cancelled) caller.controller.abort()
      if (!openFirst) await tick()
      const beforeOpen = new Set(rejected)
      if (!openFirst) ws.open()
      const label = `openFirst=${openFirst}, mask=${mask}`
      await tick()
      assert.deepEqual(
        ws.sent.map((frame) => frame.input),
        callers.filter((c) => !c.cancelled).map((c) => c.i),
        label,
      )
      if (!openFirst) {
        const cancelled = callers.filter((c) => c.cancelled).map((c) => c.i)
        assert.deepEqual(beforeOpen, new Set(cancelled), label)
      }
      for (const { corr, input } of [...ws.sent].reverse()) {
        ws.receive({ corr, kind: 'item', payload: input })
        ws.receive({ corr, kind: 'done' })
      }
      assert.deepEqual(
        await pending,
        callers.map((c) => (c.cancelled ? 'AbortError' : c.i)),
        label,
      )
      assert.equal(opened.length, 1)
    }
  }
})

test('a call whose signal times out during a delayed handshake rejects immediately and sends no frame when open arrives later', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const timedOut = transport.call('orders.slow_open', { id: 1 }, { signal: AbortSignal.timeout(20) })
  const survivor = transport.call('orders.keep', { id: 2 }, {})
  await assert.rejects(timedOut, (error: unknown) => {
    const cause = (error as { cause?: unknown }).cause
    return error instanceof DOMException && error.name === 'AbortError' && cause instanceof DOMException && cause.name === 'TimeoutError'
  })
  assert.equal(opened.length, 1)
  assert.equal(opened[0].sent.length, 0)
  opened[0].open()
  await tick()
  assert.deepEqual(
    opened[0].sent.map((frame) => frame.name),
    ['orders.keep'],
  )
  const corr = opened[0].sent[0].corr
  opened[0].receive({ corr, kind: 'item', payload: 'kept' })
  opened[0].receive({ corr, kind: 'done' })
  assert.equal(await survivor, 'kept')
})

test('dispose closes the socket, fails in-flight and subsequent calls with rpc_disposed, and notifies onClose once', async () => {
  const { opened, socket } = sockets()
  const closedEvents: WsCloseEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', { socket, onClose: (event) => closedEvents.push(event) })
  const pending = transport.call('orders.pending', {}, {})
  await tick()
  opened[0].open()
  await tick()
  assert.equal(opened[0].sent.length, 1)
  transport.dispose('room_left')
  transport.dispose('second_call_ignored')
  await assert.rejects(pending, (error: unknown) => isRpcError(error, DISPOSED) && error.message.includes('room_left'))
  assert.deepEqual(opened[0].closed, { code: 1000, reason: 'room_left' })
  assert.equal(closedEvents.length, 1)
  assert.equal(closedEvents[0].code, 1000)
  assert.equal(closedEvents[0].reason, 'room_left')
  assert.equal(closedEvents[0].disposed, true)
  assert.ok(isRpcError(closedEvents[0].error, DISPOSED))
  await assert.rejects(transport.call('orders.after', {}, {}), (error: unknown) => isRpcError(error, DISPOSED))
  assert.equal(opened.length, 1, 'disposed transport must not open a new socket')
})

test('dispose during a pending handshake rejects waiting calls with rpc_disposed and prevents sending after late open', async () => {
  const { opened, socket } = sockets()
  const closedEvents: WsCloseEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', { socket, onClose: (event) => closedEvents.push(event) })
  const pending = transport.call('orders.opening', {}, {})
  await tick()
  transport.dispose('shutdown')
  await assert.rejects(pending, (error: unknown) => isRpcError(error, DISPOSED))
  opened[0].open()
  await tick()
  assert.equal(opened[0].sent.length, 0)
  assert.deepEqual(opened[0].closed, { code: 1000, reason: 'shutdown' })
  assert.equal(closedEvents.length, 1)
  assert.equal(closedEvents[0].disposed, true)
})

test('onClose reports disconnect and terminal close reasons from the underlying socket', async () => {
  const { opened, socket } = sockets()
  const closedEvents: WsCloseEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', { socket, onClose: (event) => closedEvents.push(event) })
  const first = transport.call('orders.first', {}, {})
  await tick()
  opened[0].open()
  await tick()
  opened[0].close(1006, 'network_drop')
  await assert.rejects(first, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  assert.equal(closedEvents.length, 1)
  assert.equal(closedEvents[0].code, 1006)
  assert.equal(closedEvents[0].reason, 'network_drop')
  assert.equal(closedEvents[0].disposed, false)
  assert.ok(isRpcError(closedEvents[0].error, 'rpc_disconnected'))

  const second = transport.call('orders.second', {}, {})
  await tick()
  opened[1].open()
  await tick()
  opened[1].close(4002, 'kicked')
  await assert.rejects(second, (error: unknown) => isRpcError(error, 'session_replaced'))
  assert.equal(closedEvents.length, 2)
  assert.equal(closedEvents[1].code, 4002)
  assert.equal(closedEvents[1].reason, 'kicked')
  assert.equal(closedEvents[1].disposed, false)
  assert.ok(isRpcError(closedEvents[1].error, 'session_replaced'))
})
