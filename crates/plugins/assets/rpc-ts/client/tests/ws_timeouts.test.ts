import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { isRpcError, type Transport } from '../src/runtime.ts'
import { autoTransport, DISPOSED, WS_CONNECT_TIMEOUT, WS_FIRST_FRAME_TIMEOUT, wsTransport, type WsCloseEvent, type WsSubscriptionStateEvent } from '../src/ws.ts'

type Sent = Record<string, unknown>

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

async function tick(ms = 0) {
  await new Promise((resolve) => setTimeout(resolve, ms))
}

test('two subscriptions share one connection: first-frame timeout cancels only the stalled stream while the other keeps receiving', async () => {
  const { opened, socket } = sockets()
  const closedEvents: WsCloseEvent[] = []
  const subStates: WsSubscriptionStateEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    streamFirstFrameTimeoutMs: 30,
    onClose: (event) => closedEvents.push(event),
    onSubscriptionState: (event) => subStates.push(event),
  })

  const subAOpen = transport.stream('table.stalled', { table: 'A' }, {})
  const subBOpen = transport.stream('table.live', { table: 'B' }, {})
  await tick()
  assert.equal(opened.length, 1)
  opened[0].open()
  await tick()

  const [subA, subB] = await Promise.all([subAOpen, subBOpen])
  assert.equal(opened[0].sent.length, 2)
  const corrA = opened[0].sent[0].corr as number
  const corrB = opened[0].sent[1].corr as number

  // 订阅 B 先收到首帧，解除自身首帧超时
  opened[0].receive({ corr: corrB, kind: 'item', payload: { seq: 1 }, seq: 1 })
  const firstB = await subB.frames.next()
  assert.equal(firstB.done, false)
  assert.deepEqual(firstB.value, { kind: 'item', payload: { seq: 1 }, seq: 1 })

  // 等待订阅 A 触发首帧超时
  await assert.rejects(subA.frames.next(), (error: unknown) => isRpcError(error, WS_FIRST_FRAME_TIMEOUT))

  // 共享底层连接未被关闭，仅针对 corrA 发出了单流 cancel 帧
  assert.equal(opened[0].closed, null, 'single stream timeout must not close shared socket')
  assert.equal(closedEvents.length, 0, 'shared socket must not emit onClose on single stream timeout')
  assert.deepEqual(opened[0].sent[2], { corr: corrA, kind: 'cancel' })

  // 订阅 B 继续正常接收后续消息直至 done
  opened[0].receive({ corr: corrB, kind: 'item', payload: { seq: 2 }, seq: 2 })
  opened[0].receive({ corr: corrB, kind: 'done' })
  const secondB = await subB.frames.next()
  assert.equal(secondB.done, false)
  assert.deepEqual(secondB.value, { kind: 'item', payload: { seq: 2 }, seq: 2 })
  const doneB = await subB.frames.next()
  assert.equal(doneB.done, false)
  assert.deepEqual(doneB.value, { kind: 'done' })
  const endB = await subB.frames.next()
  assert.equal(endB.done, true)

  const statesA = subStates.filter((e) => e.name === 'table.stalled')
  assert.deepEqual(
    statesA.map((e) => e.state),
    ['subscribing', 'closed'],
  )
  assert.ok(isRpcError(statesA[1].error, WS_FIRST_FRAME_TIMEOUT))
})

test('connectTimeoutMs rejects hung handshake with WS_CONNECT_TIMEOUT, notifies onClose once, and lets autoTransport fall back to HTTP', async () => {
  const { opened, socket } = sockets()
  const closedEvents: WsCloseEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    connectTimeoutMs: 25,
    onClose: (event) => closedEvents.push(event),
  })
  const pending = transport.call('table.join', { id: 1 }, {})
  await assert.rejects(pending, (error: unknown) => isRpcError(error, WS_CONNECT_TIMEOUT))
  assert.equal(opened.length, 1)
  assert.deepEqual(opened[0].closed, { code: 1000, reason: 'connect_timeout' })
  assert.equal(closedEvents.length, 1)
  assert.equal(closedEvents[0].reason, 'connect_timeout')
  assert.equal(closedEvents[0].disposed, false)
  assert.ok(isRpcError(closedEvents[0].error, WS_CONNECT_TIMEOUT))

  // autoTransport 在握手超时后自动回落 HTTP
  const httpCalls: string[] = []
  const http: Transport = {
    async call(name) {
      httpCalls.push(name)
      return 'http-fallback'
    },
    async stream() {
      throw new Error('unused')
    },
  }
  const auto = autoTransport(wsTransport('ws://test/_rpc/ws', { socket: sockets().socket, connectTimeoutMs: 20 }), http)
  assert.equal(await auto.call('table.snapshot', {}, {}), 'http-fallback')
  assert.deepEqual(httpCalls, ['table.snapshot'])
})

test('onSubscriptionState tracks subscribing -> active -> reconnecting -> active -> closed across reconnects', async () => {
  const { opened, socket } = sockets()
  const states: WsSubscriptionStateEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    reconnect: { baseMs: 1, maxMs: 2 },
    onSubscriptionState: (event) => states.push(event),
  })

  const streamPromise = transport.stream('table.events', { id: 9 }, {})
  await tick()
  opened[0].open()
  const stream = await streamPromise
  await tick()

  opened[0].receive({ corr: 1, kind: 'item', payload: 'p1', seq: 1 })
  const first = await stream.frames.next()
  assert.equal(first.done, false)
  assert.deepEqual(first.value, { kind: 'item', payload: 'p1', seq: 1 })

  // 触发非终局断线，可靠订阅退避后带 resume_from=1 重订
  const nextPromise = stream.frames.next()
  opened[0].close(1006, 'drop')
  await tick(20)
  assert.equal(opened.length, 2)
  opened[1].open()
  await tick()
  const resumeFrame = opened[1].sent[0]
  assert.equal(resumeFrame.resume_from, 1)

  opened[1].receive({ corr: resumeFrame.corr, kind: 'item', payload: 'p2', seq: 2 })
  const second = await nextPromise
  assert.equal(second.done, false)
  assert.deepEqual(second.value, { kind: 'item', payload: 'p2', seq: 2 })

  opened[1].receive({ corr: resumeFrame.corr, kind: 'done' })
  assert.deepEqual((await stream.frames.next()).value, { kind: 'done' })
  assert.equal((await stream.frames.next()).done, true)

  assert.deepEqual(
    states.map((e) => ({ state: e.state, attempt: e.attempt, lastSeq: e.lastSeq })),
    [
      { state: 'subscribing', attempt: 0, lastSeq: undefined },
      { state: 'active', attempt: 0, lastSeq: 1 },
      { state: 'reconnecting', attempt: 1, lastSeq: 1 },
      { state: 'active', attempt: 1, lastSeq: 2 },
      { state: 'closed', attempt: 1, lastSeq: 2 },
    ],
  )
})

test('after dispose there are zero ghost sends from abort, first-frame timeout, a late open event, or new calls', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    streamFirstFrameTimeoutMs: 20,
  })

  const abortCtrl = new AbortController()
  const streamPromise = transport.stream('table.ghost', {}, { signal: abortCtrl.signal })
  await tick()
  opened[0].open()
  const stream = await streamPromise
  await tick()
  const sentBeforeDispose = opened[0].sent.length
  assert.equal(sentBeforeDispose, 1)

  transport.dispose('leave_table')
  // dispose 之后无论底层连接再报一次 open、触发取消、等待首帧超时、还是继续发起调用，发送计数增量必须为 0
  opened[0].open()
  abortCtrl.abort()
  await assert.rejects(stream.frames.next(), (error: unknown) => isRpcError(error, DISPOSED))
  await assert.rejects(transport.call('table.after', {}, {}), (error: unknown) => isRpcError(error, DISPOSED))
  await assert.rejects(transport.stream('table.after_stream', {}, {}), (error: unknown) => isRpcError(error, DISPOSED))
  await tick(40)

  assert.equal(opened[0].sent.length - sentBeforeDispose, 0, 'zero frames may be sent after dispose')
  assert.equal(opened.length, 1, 'must not open any new socket after dispose')
})
