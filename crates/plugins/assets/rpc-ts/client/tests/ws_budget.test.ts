import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError } from '../src/runtime.ts'
import { WS_FIRST_ITEM_TIMEOUT, WS_STREAM_CLOSED, wsTransport, type WsCloseEvent, type WsSubscriptionStateEvent } from '../src/ws.ts'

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

test('slow handshake plus slow first item exceeds total budget while peer subscription and mutation stay intact', async () => {
  const { opened, socket } = sockets()
  const closedEvents: WsCloseEvent[] = []
  const states: WsSubscriptionStateEvent[] = []
  // 握手 50ms 离总预算 250ms 有 5 倍余量，预算离其余期限 2000ms 有 8 倍余量，CI 负载抖动不会改变先后顺序。
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    connectTimeoutMs: 2000,
    streamFirstFrameTimeoutMs: 2000,
    streamFirstItemBudgetMs: 250,
    onClose: (event) => closedEvents.push(event),
    onSubscriptionState: (event) => states.push(event),
  })
  const rpc = createRpcClient<any>(
    { transport },
    {
      'table.slow': { kind: 'subscription', stream: true },
      'table.fast': { kind: 'subscription', stream: true },
      'wallet.debit': { kind: 'mutation', stream: false },
    },
  )

  const slowItems: unknown[] = []
  const slowDone = (async () => {
    for await (const item of rpc.table.slow({ id: 'A' })) slowItems.push(item)
  })()
  const fastItems: unknown[] = []
  const fastDone = (async () => {
    for await (const item of rpc.table.fast({ id: 'B' }, { firstItemBudgetMs: 2000 })) fastItems.push(item)
  })()
  const debitPromise = rpc.wallet.debit({ amount: 50 })

  // 慢握手 50ms（未超 connectTimeoutMs，也未超总预算）
  await tick(50)
  assert.equal(opened.length, 1)
  opened[0].open()
  await tick(5)

  const slowFrame = opened[0].sent.find((f) => f.kind === 'call' && f.name === 'table.slow')!
  const fastFrame = opened[0].sent.find((f) => f.kind === 'call' && f.name === 'table.fast')!
  const debitFrame = opened[0].sent.find((f) => f.kind === 'call' && f.name === 'wallet.debit')!
  assert.ok(slowFrame && fastFrame && debitFrame)

  // 订阅 B 先收到首条数据
  opened[0].receive({ corr: fastFrame.corr, kind: 'item', payload: 'b1' })

  // 握手之后一直没有首条数据，从开始连接起算 250ms 时总预算到期（远小于 streamFirstFrameTimeoutMs）
  await assert.rejects(slowDone, (error: unknown) => isRpcError(error, WS_FIRST_ITEM_TIMEOUT))
  assert.deepEqual(slowItems, [])

  // 共享连接未被关闭，只针对 slow 发送了 cancel，mutation 绝不重发
  assert.equal(opened[0].closed, null, 'budget timeout must not close shared connection')
  assert.equal(closedEvents.length, 0)
  assert.ok(opened[0].sent.some((f) => f.kind === 'cancel' && f.corr === slowFrame.corr))
  assert.equal(opened[0].sent.filter((f) => f.kind === 'call' && f.name === 'wallet.debit').length, 1, 'mutation send count must remain 1 after peer subscription timeout')

  // 共享连接上的另一订阅 B 与 mutation 照常完成
  opened[0].receive({ corr: fastFrame.corr, kind: 'item', payload: 'b2' })
  opened[0].receive({ corr: fastFrame.corr, kind: 'done' })
  opened[0].receive({ corr: debitFrame.corr, kind: 'item', payload: { ok: true } })
  opened[0].receive({ corr: debitFrame.corr, kind: 'done' })
  await fastDone
  assert.deepEqual(fastItems, ['b1', 'b2'])
  assert.deepEqual(await debitPromise, { ok: true })
  assert.equal(opened[0].sent.filter((f) => f.kind === 'call' && f.name === 'wallet.debit').length, 1)

  const slowStates = states.filter((e) => e.name === 'table.slow')
  assert.deepEqual(
    slowStates.map((e) => e.state),
    ['subscribing', 'closed'],
  )
  assert.ok(isRpcError(slowStates[1].error, WS_FIRST_ITEM_TIMEOUT))
})

test('first-item budget expiring during slow handshake leaves shared handshake alive and sends no ghost frame', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    connectTimeoutMs: 200,
  })

  const timedOutSub = transport.stream('table.short_budget', {}, { firstItemBudgetMs: 25 })
  const completeSub = transport.stream('table.complete_on_timeout', {}, { firstItemBudgetMs: 25, unsequenced: { onTimeout: 'complete' } })
  const survivorCall = transport.call('wallet.debit', { id: 1 }, {})

  await assert.rejects(timedOutSub, (error: unknown) => isRpcError(error, WS_FIRST_ITEM_TIMEOUT))
  const completedStream = await completeSub
  assert.deepEqual((await completedStream.frames.next()).value, { kind: 'done' })
  assert.equal((await completedStream.frames.next()).done, true)

  // 共享连接未因单条订阅预算超时而关闭；稍后握手成功只发出 survivorCall
  assert.equal(opened.length, 1)
  assert.equal(opened[0].closed, null)
  opened[0].open()
  await tick()
  assert.deepEqual(
    opened[0].sent.map((f) => f.name),
    ['wallet.debit'],
  )
  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'item', payload: 'ok' })
  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'done' })
  assert.equal(await survivorCall, 'ok')
})

test('unsequenced stream explicit onDone modes: complete, error, and resubscribe with cap', async () => {
  const { opened, socket } = sockets()
  const states: WsSubscriptionStateEvent[] = []
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    reconnect: { baseMs: 1, maxMs: 2 },
    onSubscriptionState: (event) => states.push(event),
  })

  // 1. onDone = error：无 seq 流收到 done 时以 WS_STREAM_CLOSED 失败
  const errOpen = transport.stream('feed.err_on_done', {}, { unsequenced: { onDone: 'error' } })
  await tick()
  opened[0].open()
  const errStream = await errOpen
  await tick()
  const errCorr = opened[0].sent[0].corr
  opened[0].receive({ corr: errCorr, kind: 'item', payload: 'x1' })
  assert.deepEqual((await errStream.frames.next()).value, { kind: 'item', payload: 'x1', seq: undefined })
  opened[0].receive({ corr: errCorr, kind: 'done' })
  await assert.rejects(errStream.frames.next(), (error: unknown) => isRpcError(error, WS_STREAM_CLOSED))

  // 2. onDone = resubscribe：收到 done 后在共享连接上重订，不带 resume_from，超过上限后抛 WS_STREAM_CLOSED
  const resubStream = await transport.stream('feed.resub_on_done', {}, { unsequenced: { onDone: 'resubscribe', maxResubscribeAttempts: 1 } })
  await tick()
  const firstCall = opened[0].sent.find((f) => f.name === 'feed.resub_on_done')!
  assert.equal('resume_from' in firstCall, false)
  opened[0].receive({ corr: firstCall.corr, kind: 'item', payload: 'r1' })
  assert.deepEqual((await resubStream.frames.next()).value, { kind: 'item', payload: 'r1', seq: undefined })

  const secondNext = resubStream.frames.next()
  opened[0].receive({ corr: firstCall.corr, kind: 'done' })
  await tick(20)
  const resubCalls = opened[0].sent.filter((f) => f.name === 'feed.resub_on_done')
  assert.equal(resubCalls.length, 2, 'must resubscribe once on done')
  assert.equal('resume_from' in resubCalls[1], false)
  assert.equal(opened.length, 1, 'must reuse shared connection without closing it')

  opened[0].receive({ corr: resubCalls[1].corr, kind: 'item', payload: 'r2' })
  assert.deepEqual((await secondNext).value, { kind: 'item', payload: 'r2', seq: undefined })

  // 第二次 done 触发上限，抛 WS_STREAM_CLOSED
  opened[0].receive({ corr: resubCalls[1].corr, kind: 'done' })
  await assert.rejects(resubStream.frames.next(), (error: unknown) => isRpcError(error, WS_STREAM_CLOSED))

  assert.deepEqual(
    states.filter((e) => e.name === 'feed.resub_on_done').map((e) => ({ state: e.state, attempt: e.attempt })),
    [
      { state: 'subscribing', attempt: 0 },
      { state: 'active', attempt: 0 },
      { state: 'reconnecting', attempt: 1 },
      { state: 'active', attempt: 1 },
      { state: 'closed', attempt: 1 },
    ],
  )
})

test('unsequenced stream explicit onRecoverableError: error blocks auto-reconnect, resubscribe retries transient errors only and never resends mutations', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    reconnect: { baseMs: 1, maxMs: 2 },
    unsequencedStream: { onDone: 'resubscribe', onRecoverableError: 'resubscribe', maxResubscribeAttempts: 2 },
  })
  const rpc = createRpcClient<any>(
    { transport, reconnect: { baseMs: 1, maxMs: 2 } },
    {
      'feed.no_retry': { kind: 'subscription', stream: true },
      'feed.retryable': { kind: 'subscription', stream: true },
      'orders.stream_debit': { kind: 'mutation', stream: true },
    },
  )

  // 1. 显式指定 onRecoverableError='error' 时，经 createRpcClient 也不会偷偷重订
  const noRetryDone = (async () => {
    for await (const _ of rpc.feed.noRetry({}, { unsequenced: { onRecoverableError: 'error' } })) {
      // ignore
    }
  })()
  await tick()
  opened[0].open()
  await tick()
  opened[0].close(1006, 'drop')
  await assert.rejects(noRetryDone, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  assert.equal(opened.length, 1, 'explicit onRecoverableError=error must prevent outer iterate reconnect')

  // 2. 无 seq 流开启 onRecoverableError='resubscribe'：503 可恢复错误重订，403 不可恢复错误立即停止
  const seen: unknown[] = []
  const retryableDone = (async () => {
    for await (const item of rpc.feed.retryable({})) seen.push(item)
  })()
  await tick()
  opened[1].open()
  await tick()
  const sub1 = opened[1].sent[0]
  opened[1].receive({ corr: sub1.corr, kind: 'item', payload: 'm1' })
  await tick()
  opened[1].receive({ corr: sub1.corr, kind: 'error', payload: { status: 503, error: 'unavailable', message: 'busy' } })
  await tick(20)
  const subCalls = opened[1].sent.filter((f) => f.name === 'feed.retryable')
  assert.equal(subCalls.length, 2, 'recoverable 503 error frame must trigger resubscribe')
  opened[1].receive({ corr: subCalls[1].corr, kind: 'item', payload: 'm2' })
  await tick()
  opened[1].receive({ corr: subCalls[1].corr, kind: 'error', payload: { status: 403, error: 'forbidden', message: 'denied' } })
  await assert.rejects(retryableDone, (error: unknown) => isRpcError(error, 'forbidden'))
  assert.deepEqual(seen, ['m1', 'm2'])
  assert.equal(opened[1].sent.filter((f) => f.name === 'feed.retryable').length, 2, 'non-recoverable 403 must not resubscribe')

  // 3. 流式 mutation 即使传输层全局开启 unsequenced resubscribe 也绝不重发
  const mutSeen: unknown[] = []
  const mutDone = (async () => {
    for await (const item of rpc.orders.streamDebit({ id: 7 })) mutSeen.push(item)
  })()
  await tick()
  const mutFrame = opened[1].sent.find((f) => f.name === 'orders.stream_debit')!
  assert.ok(mutFrame)
  opened[1].receive({ corr: mutFrame.corr, kind: 'error', payload: { status: 503, error: 'unavailable', message: 'busy' } })
  await assert.rejects(mutDone, (error: unknown) => isRpcError(error, 'unavailable'))
  assert.equal(opened[1].sent.filter((f) => f.name === 'orders.stream_debit').length, 1, 'streaming mutation must never be resubscribed even when transport enables unsequenced resubscribe')
})

test('unsequenced stream resubscribes on disconnect 1006 but stops immediately on terminal close 4002', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', {
    socket,
    reconnect: { baseMs: 1, maxMs: 2 },
    unsequencedStream: { onRecoverableError: 'resubscribe' },
  })
  const open = transport.stream('table.live', {}, {})
  await tick()
  opened[0].open()
  const stream = await open
  await tick()

  opened[0].receive({ corr: opened[0].sent[0].corr, kind: 'item', payload: 'v1' })
  assert.deepEqual((await stream.frames.next()).value, { kind: 'item', payload: 'v1', seq: undefined })

  const nextP = stream.frames.next()
  opened[0].close(1006, 'net_drop')
  await tick(20)
  assert.equal(opened.length, 2)
  opened[1].open()
  await tick()
  assert.equal('resume_from' in opened[1].sent[0], false)
  opened[1].receive({ corr: opened[1].sent[0].corr, kind: 'item', payload: 'v2' })
  assert.deepEqual((await nextP).value, { kind: 'item', payload: 'v2', seq: undefined })

  const finalP = stream.frames.next()
  opened[1].close(4002, 'kicked')
  await assert.rejects(finalP, (error: unknown) => isRpcError(error, 'session_replaced'))
  await tick()
  assert.equal(opened.length, 2, 'terminal close must stop unsequenced resubscribe')
})
