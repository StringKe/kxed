import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError, type Transport } from '../src/runtime.ts'
import { autoTransport, wsTransport } from '../src/ws.ts'

type Sent = Record<string, unknown>

/** 只实现传输用到的成员；事件由用例手动触发，用来控制收发时序。 */
class FakeSocket {
  onopen: (() => void) | null = null
  onerror: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  onclose: ((event: { code: number; reason?: string }) => void) | null = null
  readonly sent: Sent[] = []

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
    this.onclose?.({ code, reason })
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
