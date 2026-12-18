import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError, type Frame, type Transport } from '../src/runtime.ts'
import { autoTransport, DISPOSED, WS_FIRST_ITEM_TIMEOUT, wsTransport, type WsSubscriptionStateEvent } from '../src/ws.ts'

type Sent = Record<string, unknown>
const URL_WS = 'ws://test/_rpc/ws'
const fast = { baseMs: 1, maxMs: 2 }

class FakeSocket {
  onopen: (() => void) | null = null
  onerror: (() => void) | null = null
  onmessage: ((event: { data: unknown }) => void) | null = null
  onclose: ((event: { code: number; reason?: string; wasClean?: boolean }) => void) | null = null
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

async function tick(ms = 0) {
  await new Promise((resolve) => setTimeout(resolve, ms))
}

function httpTransport(calls: string[]): Transport {
  return {
    async call(name) {
      calls.push(name)
      return 'http'
    },
    async stream(name) {
      calls.push(name)
      const frames = (async function* (): AsyncGenerator<Frame> {
        yield { kind: 'item', payload: 'http' }
        yield { kind: 'done' }
      })()
      return { single: { value: 'http' }, frames }
    },
  }
}

/** 打开一条可靠订阅并交付 seq=1 的第一条数据。 */
async function deliveredSubscription(opened: FakeSocket[], transport: Transport) {
  const opening = transport.stream('orders.feed', {}, {})
  await tick()
  opened[0].open()
  const stream = await opening
  await tick()
  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'item', payload: 'a', seq: 1, epoch: 'e1' })
  assert.deepEqual((await stream.frames.next()).value, { kind: 'item', payload: 'a', seq: 1, epoch: 'e1' })
  return stream
}

test('autoTransport does not resend over HTTP a call whose frame the WebSocket already sent', async () => {
  const { opened, socket } = sockets()
  const httpCalls: string[] = []
  const transport = autoTransport(wsTransport(URL_WS, { socket }), httpTransport(httpCalls))
  const pending = transport.call('orders.create', { sku: 'A-1' }, {})
  await tick()
  opened[0].open()
  await tick()
  assert.equal(opened[0].sent.length, 1)
  opened[0].close(1006, 'drop')
  await assert.rejects(pending, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  assert.deepEqual(httpCalls, [], 'a sent mutation must not be replayed over HTTP')
})

test('autoTransport falls back to HTTP for a stream even when the WebSocket transport resubscribes on recoverable errors', async () => {
  const { opened, socket } = sockets()
  const httpCalls: string[] = []
  const transport = autoTransport(wsTransport(URL_WS, { socket, reconnect: fast, unsequencedStream: { onRecoverableError: 'resubscribe' } }), httpTransport(httpCalls))
  const opening = transport.stream('feed.live', {}, {})
  await tick()
  opened[0].fail()
  assert.equal((await opening).single?.value, 'http')
  assert.equal(await transport.call('orders.list', {}, {}), 'http')
  assert.deepEqual(httpCalls, ['feed.live', 'orders.list'])
  assert.equal(opened.length, 1, 'once on HTTP, the WebSocket is not tried again')
})

test('breaking out of a subscription sends a cancel frame and drops later frames', async () => {
  const { opened, socket } = sockets()
  const rpc = createRpcClient<any>({ transport: wsTransport(URL_WS, { socket }) }, { 'orders.feed': { kind: 'subscription', stream: true } })
  const seen: unknown[] = []
  const reading = (async () => {
    for await (const item of rpc.orders.feed({})) {
      seen.push(item)
      break
    }
  })()
  await tick()
  opened[0].open()
  await tick()
  const corr = opened[0].sent[0].corr
  opened[0].receive({ corr, kind: 'item', payload: 'a', seq: 1 })
  await reading
  assert.deepEqual(seen, ['a'])
  assert.deepEqual(opened[0].sent[1], { corr, kind: 'cancel' })
  opened[0].receive({ corr, kind: 'item', payload: 'late', seq: 2 })
  assert.equal(opened[0].sent.length, 2)
})

test('a reliable subscription backs off before every reconnect, including after a failed reconnect', async () => {
  const { opened, socket } = sockets()
  // 退避在 25ms 到 50ms 之间：5ms 时检查没有新连接，120ms 时检查已经重连。
  const transport = wsTransport(URL_WS, { socket, reconnect: { baseMs: 50, maxMs: 50 } })
  const stream = await deliveredSubscription(opened, transport)
  const resumed = stream.frames.next()
  opened[0].close(1006, 'drop')
  await tick(5)
  assert.equal(opened.length, 1, 'no reconnect before the backoff')
  await tick(120)
  assert.equal(opened.length, 2)
  opened[1].fail()
  await tick(5)
  assert.equal(opened.length, 2, 'a failed reconnect waits again')
  await tick(120)
  assert.equal(opened.length, 3)
  opened[2].open()
  await tick()
  assert.equal(opened[2].sent[0].resume_from, 1)
  opened[2].receive({ corr: opened[2].sent[0].corr, kind: 'item', payload: 'b', seq: 2 })
  assert.deepEqual((await resumed).value, { kind: 'item', payload: 'b', seq: 2 })
})

test('resuming a reliable subscription sends the last seq and epoch', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport(URL_WS, { socket, reconnect: fast })
  const stream = await deliveredSubscription(opened, transport)
  void stream.frames.next()
  opened[0].close(1006, 'drop')
  await tick(20)
  opened[1].open()
  await tick()
  assert.equal(opened[1].sent[0].resume_from, 1)
  assert.equal(opened[1].sent[0].resume_epoch, 'e1')
})

test('a quiet subscription that already delivered data is not timed out after it resumes', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport(URL_WS, { socket, reconnect: fast, streamFirstFrameTimeoutMs: 30, streamFirstItemBudgetMs: 30 })
  const stream = await deliveredSubscription(opened, transport)
  const resumed = stream.frames.next()
  opened[0].close(1006, 'drop')
  await tick(20)
  opened[1].open()
  await tick()
  // 5 倍于两个期限仍没有新数据，续传的订阅保持打开，不发取消帧。
  await tick(150)
  assert.equal(opened[1].sent.length, 1)
  opened[1].receive({ corr: opened[1].sent[0].corr, kind: 'item', payload: 'b', seq: 2 })
  assert.deepEqual((await resumed).value, { kind: 'item', payload: 'b', seq: 2 })
})

test('a subscription reconnects after a WebSocket handshake timeout', async () => {
  const { opened, socket } = sockets()
  const rpc = createRpcClient<any>({ transport: wsTransport(URL_WS, { socket, connectTimeoutMs: 50 }), reconnect: fast }, { 'orders.feed': { kind: 'subscription', stream: true } })
  const seen: unknown[] = []
  const reading = (async () => {
    for await (const item of rpc.orders.feed({})) seen.push(item)
  })()
  while (opened.length < 2) await tick(5)
  opened[1].open()
  await tick()
  const corr = opened[1].sent[0].corr
  opened[1].receive({ corr, kind: 'item', payload: 'a' })
  opened[1].receive({ corr, kind: 'done' })
  await reading
  assert.deepEqual(seen, ['a'])
})

test('disposing the transport while a subscription waits to reconnect rejects with the dispose error', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport(URL_WS, { socket, reconnect: { baseMs: 200, maxMs: 200 } })
  const stream = await deliveredSubscription(opened, transport)
  const resumed = stream.frames.next()
  opened[0].close(1006, 'drop')
  await tick(5)
  transport.dispose('room_left')
  await assert.rejects(resumed, (error: unknown) => isRpcError(error, DISPOSED))
  assert.equal(opened.length, 1)
})

test('an undescribed call over WebSocket resolves a value, rejects a stream and an error frame', async () => {
  const { opened, socket } = sockets()
  const rpc = createRpcClient<any>({ transport: wsTransport(URL_WS, { socket }) })
  const value = rpc.orders.get({ id: 1 })
  await tick()
  opened[0].open()
  await tick()
  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'item', payload: { id: 1 } })
  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'done' })
  assert.deepEqual(await value, { id: 1 })

  const feed = rpc.orders.feed({})
  await tick()
  const feedCorr = opened[0].sent[1].corr
  opened[0].receive({ corr: feedCorr, kind: 'item', payload: 1 })
  opened[0].receive({ corr: feedCorr, kind: 'item', payload: 2 })
  await assert.rejects(feed, (error: unknown) => isRpcError(error, 'rpc_stream_expected'))
  assert.deepEqual(opened[0].sent[2], { corr: feedCorr, kind: 'cancel' })

  const failing = rpc.orders.create({})
  await tick()
  opened[0].receive({ corr: opened[0].sent[3].corr, kind: 'error', payload: { status: 409, error: 'order_exists', message: 'exists' } })
  await assert.rejects(failing, (error: unknown) => isRpcError(error, 'order_exists') && error.status === 409)
  assert.equal(opened[0].sent.filter((frame) => frame.kind === 'call').length, 3)
})

test('an undescribed call is never resubscribed or completed on timeout even when the transport is configured to', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport(URL_WS, { socket, reconnect: fast, streamFirstItemBudgetMs: 30, unsequencedStream: { onRecoverableError: 'resubscribe', onTimeout: 'complete' } })
  const rpc = createRpcClient<any>({ transport })
  const created = rpc.orders.create({ sku: 'A-1' })
  await tick()
  opened[0].open()
  await tick()
  opened[0].close(1006, 'drop')
  await assert.rejects(created, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  await tick(20)
  assert.equal(opened.length, 1, 'the disconnected call is not sent again')

  const paid = rpc.orders.pay({})
  await tick()
  opened[1].open()
  await assert.rejects(paid, (error: unknown) => isRpcError(error, WS_FIRST_ITEM_TIMEOUT))
  assert.equal(opened[1].sent.filter((frame) => frame.kind === 'call').length, 1)
})

/** 没有过程描述的客户端经 WebSocket 读一条流：返回读到的值和读循环的结局。 */
function readUndescribed(path: 'feed' | 'import' | 'get') {
  const { opened, socket } = sockets()
  // 退避在 1ms 到 2ms 之间，断线后等 20ms 足够看到重订。
  const rpc = createRpcClient<any>({ transport: wsTransport(URL_WS, { socket }), reconnect: fast })
  const seen: unknown[] = []
  const reading = (async () => {
    for await (const item of rpc.orders[path]({})) seen.push(item)
  })()
  return { opened, seen, reading }
}

test('an undescribed subscription resubscribes over WebSocket after a drop, even before its first item', async () => {
  const { opened, seen, reading } = readUndescribed('feed')
  await tick()
  opened[0].open()
  await tick()
  const first = opened[0].sent[0]
  assert.equal(first.ack_open, true)
  opened[0].receive({ corr: first.corr, kind: 'open', procedure_kind: 'subscription' })
  opened[0].close(1006, 'drop')
  await tick(20)
  assert.equal(opened.length, 2, 'the subscription reconnects with the backoff')
  opened[1].open()
  await tick()
  const second = opened[1].sent[0]
  assert.equal(second.kind, 'call')
  assert.equal(second.name, 'orders.feed')
  opened[1].receive({ corr: second.corr, kind: 'open', procedure_kind: 'subscription' })
  opened[1].receive({ corr: second.corr, kind: 'item', payload: 'a' })
  opened[1].receive({ corr: second.corr, kind: 'done' })
  await reading
  assert.deepEqual(seen, ['a'])
})

test('an undescribed stream the server announces as a mutation is not called again after a drop', async () => {
  const { opened, seen, reading } = readUndescribed('import')
  await tick()
  opened[0].open()
  await tick()
  const corr = opened[0].sent[0].corr
  opened[0].receive({ corr, kind: 'open', procedure_kind: 'mutation' })
  opened[0].receive({ corr, kind: 'item', payload: 1 })
  opened[0].close(1006, 'drop')
  await assert.rejects(reading, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  await tick(20)
  assert.deepEqual(seen, [1])
  assert.equal(opened.length, 1, 'the mutation is not sent again')
})

test('an undescribed unary query over WebSocket is not sent again after a drop', async () => {
  const { opened, reading } = readUndescribed('get')
  await tick()
  opened[0].open()
  await tick()
  // 一元结果没有 open 帧：客户端不知道类型，断线后不重发。
  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'item', payload: { id: 1 } })
  opened[0].close(1006, 'drop')
  await assert.rejects(reading, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  await tick(20)
  assert.equal(opened.length, 1)

  const awaited = sockets()
  const rpc = createRpcClient<any>({ transport: wsTransport(URL_WS, { socket: awaited.socket }), reconnect: fast })
  const value = rpc.orders.get({ id: 1 })
  await tick()
  awaited.opened[0].open()
  await tick()
  awaited.opened[0].close(1006, 'drop')
  await assert.rejects(value, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  await tick(20)
  assert.equal(awaited.opened.length, 1, 'an awaited call is not sent again')
})

test('subscription state events tell apart two subscriptions to the same procedure', async () => {
  const { opened, socket } = sockets()
  const states: WsSubscriptionStateEvent[] = []
  const transport = wsTransport(URL_WS, { socket, onSubscriptionState: (event) => states.push(event) })
  const first = transport.stream('orders.feed', { shop: 1 }, {})
  const second = transport.stream('orders.feed', { shop: 2 }, {})
  await tick()
  opened[0].open()
  await Promise.all([first, second])
  const ids = states.filter((event) => event.state === 'subscribing').map((event) => event.id)
  assert.equal(ids.length, 2)
  assert.notEqual(ids[0], ids[1])
})
