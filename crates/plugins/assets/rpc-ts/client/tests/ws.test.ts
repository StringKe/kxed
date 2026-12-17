import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError, type Transport } from '../src/runtime.ts'
import { autoTransport, DISPOSED, wsTransport, type WsCloseEvent } from '../src/ws.ts'

type Sent = Record<string, unknown>

/** 只实现传输用到的成员；事件由用例手动触发，用来控制收发时序。 */
class FakeSocket {
  onopen: (() => void) | null = null
  onerror: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  onclose: ((event: { code: number; reason?: string; wasClean?: boolean }) => void) | null = null
  readonly sent: Sent[] = []
  closed: { code: number; reason?: string } | null = null

  constructor(
    readonly url: string,
    readonly protocols: string[],
  ) {}

  send(data: string) {
    this.sent.push(JSON.parse(data) as Sent)
  }

  open() {
    this.onopen?.()
  }

  receive(frame: Sent) {
    this.onmessage?.({ data: JSON.stringify(frame) })
  }

  fail() {
    this.onerror?.()
    this.onclose?.({ code: 1006 })
  }

  close(code = 1000, reason?: string) {
    this.closed = { code, reason }
    this.onclose?.({ code, reason, wasClean: code === 1000 })
  }
}

function sockets() {
  const opened: FakeSocket[] = []
  const socket = (url: string, protocols: string[]) => {
    const ws = new FakeSocket(url, protocols)
    opened.push(ws)
    return ws as unknown as WebSocket
  }
  return { opened, socket }
}

async function tick() {
  await new Promise((resolve) => setTimeout(resolve, 0))
}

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

test('autoTransport falls back to HTTP when the WebSocket cannot open', async () => {
  const { opened, socket } = sockets()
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
  const transport = autoTransport(wsTransport('ws://test/_rpc/ws', { socket }), http)
  const pending = transport.call('orders.create', {}, {})
  await tick()
  opened[0].fail()
  assert.equal(await pending, 'http')
  assert.deepEqual(calls, ['orders.create'])
})

test('wsTransport omits input field for undefined and sends explicit null for null', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const omitted = transport.call('orders.list', undefined, {})
  const explicitNull = transport.call('orders.list', null, {})
  await tick()
  opened[0].open()
  await tick()
  assert.equal('input' in opened[0].sent[0], false)
  assert.equal('input' in opened[0].sent[1], true)
  assert.equal(opened[0].sent[1].input, null)
  opened[0].receive({ corr: 1, kind: 'item', payload: 7 })
  opened[0].receive({ corr: 1, kind: 'done' })
  opened[0].receive({ corr: 2, kind: 'item', payload: null })
  opened[0].receive({ corr: 2, kind: 'done' })
  assert.equal(await omitted, 7)
  assert.equal(await explicitNull, null)
})

for (const [code, reason, expected] of [
  [4002, 'session_replaced', 'session_replaced'],
  [4001, 'unauthorized', 'unauthorized'],
  [1008, 'policy_violation', 'policy_violation'],
] as const) {
  test(`terminal close code ${code} (${expected}) stops reconnecting for subscriptions and closes the transport`, async () => {
    const { opened, socket } = sockets()
    const transport = wsTransport('ws://test/_rpc/ws', { socket })
    const rpc = createRpcClient<any>({ transport, reconnect: { baseMs: 1, maxMs: 2 } }, { 'orders.feed': { kind: 'subscription', stream: true }, 'orders.ping': { kind: 'query', stream: false } })
    const seen: unknown[] = []
    const consuming = (async () => {
      for await (const item of rpc.orders.feed({})) seen.push(item)
    })()
    await tick()
    opened[0].open()
    await tick()
    opened[0].receive({ corr: 1, kind: 'item', payload: 'a', seq: 1 })
    await tick()
    opened[0].close(code, reason)
    await assert.rejects(consuming, (error: unknown) => isRpcError(error, expected))
    await tick()
    assert.deepEqual(seen, ['a'])
    assert.equal(opened.length, 1, 'must not reconnect after terminal close')
    await assert.rejects(rpc.orders.ping({}), (error: unknown) => isRpcError(error, expected))
    assert.equal(opened.length, 1, 'subsequent calls must not open a new socket after terminal close')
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
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const cancelB = new AbortController()
  const callA = transport.call('orders.a', 1, {})
  const callB = transport.call('orders.b', 2, { signal: cancelB.signal })
  const callC = transport.call('orders.c', 3, {})
  await tick()
  assert.equal(opened.length, 1)
  cancelB.abort()
  await assert.rejects(callB, (error: unknown) => error instanceof DOMException && error.name === 'AbortError')
  opened[0].open()
  await tick()
  assert.equal(opened.length, 1, 'concurrent calls share one socket')
  assert.deepEqual(
    opened[0].sent.map((frame) => frame.name),
    ['orders.a', 'orders.c'],
  )
  const corrA = opened[0].sent[0].corr
  const corrC = opened[0].sent[1].corr
  opened[0].receive({ corr: corrC, kind: 'item', payload: 'res-c' })
  opened[0].receive({ corr: corrC, kind: 'done' })
  opened[0].receive({ corr: corrA, kind: 'item', payload: 'res-a' })
  opened[0].receive({ corr: corrA, kind: 'done' })
  assert.deepEqual(await Promise.all([callA, callC]), ['res-a', 'res-c'])
})

test('a call whose signal times out during a delayed handshake rejects immediately and sends no frame when open arrives later', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const timedOut = transport.call('orders.slow_open', { id: 1 }, { signal: AbortSignal.timeout(20) })
  const survivor = transport.call('orders.keep', { id: 2 }, {})
  await assert.rejects(timedOut, (error: unknown) => error instanceof DOMException && error.name === 'TimeoutError')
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
