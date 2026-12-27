import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError, type Transport } from '../src/runtime.ts'
import { autoTransport, wsTransport } from '../src/ws.ts'

import { sockets, tick } from './socket.ts'

test('unary ws call rejects with rpc_stream_expected on second item without waiting for done and keeps other calls intact', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const rpc = createRpcClient<any>(
    { transport },
    {
      'dx.one': { kind: 'query', stream: false },
      'dx.list': { kind: 'query', stream: false },
      'dx.many': { kind: 'query', stream: false },
      'dx.hold': { kind: 'query', stream: false },
      'dx.stream': { kind: 'query', stream: true },
    },
  )

  const one = rpc.dx.one()
  const list = rpc.dx.list()
  await tick()
  const ws = opened[0]
  ws.open()
  await tick()
  ws.receive({ corr: ws.sent[0].corr, kind: 'item', payload: 11 })
  ws.receive({ corr: ws.sent[0].corr, kind: 'done' })
  ws.receive({ corr: ws.sent[1].corr, kind: 'item', payload: [11, 22] })
  ws.receive({ corr: ws.sent[1].corr, kind: 'done' })
  assert.equal(await one, 11)
  assert.deepEqual(await list, [11, 22])

  // 有限流（item, item, done）在单值调用下报 rpc_stream_expected，不取末项
  const many = rpc.dx.many()
  await tick()
  const manyCorr = ws.sent[2].corr
  ws.receive({ corr: manyCorr, kind: 'item', payload: 11 })
  ws.receive({ corr: manyCorr, kind: 'item', payload: 22 })
  ws.receive({ corr: manyCorr, kind: 'done' })
  await assert.rejects(many, (error: unknown) => isRpcError(error, 'rpc_stream_expected') && error.status === 0)

  // 不发 done 的长流收到第二项立即拒绝并发送一次 cancel，不影响同连接其他调用
  const hold = rpc.dx.hold()
  const concurrent = rpc.dx.one()
  await tick()
  const holdCorr = ws.sent.find((frame) => frame.name === 'dx.hold')!.corr
  const concurrentCorr = ws.sent.filter((frame) => frame.name === 'dx.one').slice(-1)[0]!.corr
  ws.receive({ corr: holdCorr, kind: 'item', payload: 11 })
  ws.receive({ corr: holdCorr, kind: 'item', payload: 22 })
  await assert.rejects(hold, (error: unknown) => isRpcError(error, 'rpc_stream_expected'))
  assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel' && frame.corr === holdCorr).length, 1)
  ws.receive({ corr: holdCorr, kind: 'item', payload: 33 })
  ws.receive({ corr: concurrentCorr, kind: 'item', payload: 99 })
  ws.receive({ corr: concurrentCorr, kind: 'done' })
  assert.equal(await concurrent, 99)

  // 真正的流式调用照常按序产出全部项
  const seen: unknown[] = []
  const reading = (async () => {
    for await (const item of rpc.dx.stream()) seen.push(item)
  })()
  await tick()
  const streamCorr = ws.sent.find((frame) => frame.name === 'dx.stream')!.corr
  ws.receive({ corr: streamCorr, kind: 'open', procedure_kind: 'query' })
  ws.receive({ corr: streamCorr, kind: 'item', payload: 11 })
  ws.receive({ corr: streamCorr, kind: 'item', payload: 22 })
  ws.receive({ corr: streamCorr, kind: 'done' })
  await reading
  assert.deepEqual(seen, [11, 22])
  assert.equal(opened.length, 1)
})

test('unary ws call handles 0 items, stream error after item, and disconnect before done', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })

  const empty = transport.call('dx.empty', {}, {})
  const errored = transport.call('dx.err', {}, {})
  const dropped = transport.call('dx.drop', {}, {})
  await tick()
  const ws = opened[0]
  ws.open()
  await tick()
  const [emptyCorr, errCorr, dropCorr] = ws.sent.map((frame) => frame.corr)

  ws.receive({ corr: emptyCorr, kind: 'done' })
  assert.equal(await empty, undefined)

  ws.receive({ corr: errCorr, kind: 'item', payload: 11 })
  ws.receive({ corr: errCorr, kind: 'error', payload: { status: 409, error: 'order_shipped', message: 'shipped' } })
  await assert.rejects(errored, (error: unknown) => isRpcError(error, 'order_shipped') && error.status === 409)

  ws.receive({ corr: dropCorr, kind: 'item', payload: 11 })
  ws.close(1006, 'network_drop')
  await assert.rejects(dropped, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
})

test('aborting an in-flight ws call throws AbortError with delivery uncertainty, sends cancel once, cleans listeners, and never retries over HTTP', async () => {
  const { opened, socket } = sockets()
  const httpCalls: string[] = []
  const http: Transport = {
    async call(name) {
      httpCalls.push(name)
      return 'http'
    },
    async stream() {
      throw new Error('unused')
    },
  }
  const transport = autoTransport(wsTransport('ws://test/_rpc/ws', { socket }), http)
  const controller = new AbortController()
  let activeListeners = 0
  const origAdd = controller.signal.addEventListener.bind(controller.signal)
  const origRemove = controller.signal.removeEventListener.bind(controller.signal)
  controller.signal.addEventListener = ((...args: Parameters<typeof origAdd>) => {
    activeListeners += 1
    return origAdd(...args)
  }) as typeof origAdd
  controller.signal.removeEventListener = ((...args: Parameters<typeof origRemove>) => {
    activeListeners -= 1
    return origRemove(...args)
  }) as typeof origRemove

  const pending = transport.call('orders.create', { sku: 'A-1' }, { signal: controller.signal })
  await tick()
  const ws = opened[0]
  ws.open()
  await tick()
  const corr = ws.sent[0].corr
  controller.abort()
  controller.abort()

  const error = await pending.then(
    () => assert.fail('expected AbortError'),
    (err: unknown) => err as Error & { cause?: unknown; requestSent?: boolean; failure?: { class: string; executed: boolean } },
  )
  assert.equal(error.name, 'AbortError')
  assert.equal(isRpcError(error), false)
  assert.match(error.message, /may have been delivered/i)
  assert.equal(error.requestSent, true)
  assert.deepEqual(error.failure, { class: 'indeterminate', executed: false })
  assert.equal(error.cause, controller.signal.reason)
  assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel' && frame.corr === corr).length, 1)
  assert.equal(activeListeners, 0, 'abort listener must be removed after cancellation')
  assert.deepEqual(httpCalls, [], 'in-flight abort must not replay over HTTP')

  // 迟到的响应帧不引发错误也不再发取消帧
  ws.receive({ corr, kind: 'done' })
  assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel' && frame.corr === corr).length, 1)
})

test('ws call handles completion-vs-abort and disconnect-vs-abort races without leaking listeners or extra cancels', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })

  const trackSignal = () => {
    const controller = new AbortController()
    let listeners = 0
    const origAdd = controller.signal.addEventListener.bind(controller.signal)
    const origRemove = controller.signal.removeEventListener.bind(controller.signal)
    controller.signal.addEventListener = ((...args: Parameters<typeof origAdd>) => {
      listeners += 1
      return origAdd(...args)
    }) as typeof origAdd
    controller.signal.removeEventListener = ((...args: Parameters<typeof origRemove>) => {
      listeners -= 1
      return origRemove(...args)
    }) as typeof origRemove
    return { controller, listeners: () => listeners }
  }

  // 1) done 先到达，同一 tick 随后 abort：保留成功值，0 次 cancel，无遗留监听
  const doneFirst = trackSignal()
  const p1 = transport.call('orders.read', 1, { signal: doneFirst.controller.signal })
  await tick()
  const ws = opened[0]
  ws.open()
  await tick()
  const corr1 = ws.sent[0].corr
  ws.receive({ corr: corr1, kind: 'item', payload: 11 })
  ws.receive({ corr: corr1, kind: 'done' })
  doneFirst.controller.abort()
  assert.equal(await p1, 11)
  assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel' && frame.corr === corr1).length, 0)
  assert.equal(doneFirst.listeners(), 0)

  // 2) 收到第一项但未 done 时 abort：报 AbortError，恰好 1 次 cancel，迟到 done 被忽略
  const abortMid = trackSignal()
  const p2 = transport.call('orders.read', 2, { signal: abortMid.controller.signal })
  await tick()
  const corr2 = ws.sent[1].corr
  ws.receive({ corr: corr2, kind: 'item', payload: 22 })
  abortMid.controller.abort()
  ws.receive({ corr: corr2, kind: 'done' })
  await assert.rejects(p2, (error: unknown) => error instanceof Error && error.name === 'AbortError' && !isRpcError(error))
  assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel' && frame.corr === corr2).length, 1)
  assert.equal(abortMid.listeners(), 0)

  // 3) 真正掉线先于 abort：按 rpc_disconnected 失败，0 次 cancel，无遗留监听
  const dropFirst = trackSignal()
  const p3 = transport.call('orders.read', 3, { signal: dropFirst.controller.signal })
  await tick()
  const corr3 = ws.sent.find((frame) => frame.input === 3)!.corr
  ws.close(1006, 'network_drop')
  dropFirst.controller.abort()
  await assert.rejects(p3, (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel' && frame.corr === corr3).length, 0)
  assert.equal(dropFirst.listeners(), 0)
})

test('aborting before send, while connecting, or after send always throws AbortError with custom reason in cause', async () => {
  const reasons: Array<unknown> = [undefined, 'stop', new Error('stop')]
  for (const reason of reasons) {
    for (const stage of ['before', 'connecting', 'after'] as const) {
      const { opened, socket } = sockets()
      const transport = wsTransport('ws://test/_rpc/ws', { socket })
      const controller = new AbortController()
      if (stage === 'before') controller.abort(reason)

      const pending = transport.call('orders.get', { id: 1 }, { signal: controller.signal }).then(
        () => assert.fail(`expected AbortError for stage=${stage}`),
        (err: unknown) => err as Error & { cause?: unknown; requestSent?: boolean; failure?: { class: string; executed: boolean } },
      )
      await tick()
      if (stage === 'connecting') controller.abort(reason)
      const ws = opened[0]
      if (ws) {
        ws.open()
        await tick()
      }
      if (stage === 'after') controller.abort(reason)

      const error = await pending
      assert.equal(error.name, 'AbortError')
      assert.equal(isRpcError(error), false)
      assert.equal(error.cause, controller.signal.reason)
      if (stage === 'after') {
        assert.equal(error.requestSent, true)
        assert.deepEqual(error.failure, { class: 'indeterminate', executed: false })
        assert.equal(ws.sent.filter((frame) => frame.kind === 'cancel').length, 1)
      } else {
        assert.equal(error.requestSent, undefined)
        assert.equal(error.failure, undefined)
        assert.equal(ws?.sent.length ?? 0, 0)
      }
      transport.dispose()
    }
  }
})
