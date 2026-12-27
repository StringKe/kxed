import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, fetchTransport, isRpcError, procedureName, RpcError, tauriTransport, type Frame, type ProcedureInfo, type TauriCore } from '../src/runtime.ts'

import { collect, fast, json, jsonInputs, server, sse } from './http.ts'

test('camelCase paths map to snake_case procedure names', () => {
  assert.equal(procedureName(['orders', 'create']), 'orders.create')
  assert.equal(procedureName(['createOrder']), 'create_order')
})

test('a value call posts JSON with the api version and token and resolves the body', async () => {
  const { sent, fetch } = server([() => json({ id: 7 })])
  const rpc = createRpcClient<any>({ apiVersion: 3, transport: fetchTransport('https://api.example.com', { fetch, token: () => 't0' }) })
  assert.deepEqual(await rpc.orders.create({ sku: 'A-1' }), { id: 7 })
  assert.equal(sent[0].url, 'https://api.example.com/_rpc/orders.create')
  const headers = sent[0].init.headers as Record<string, string>
  assert.equal(headers['x-kxed-api'], '3')
  assert.equal(headers.authorization, 'Bearer t0')
  assert.equal(sent[0].init.body, '{"sku":"A-1"}')
})

test('an error response becomes an RpcError with code, fields and violations', async () => {
  for (const status of [400, 409, 422, 503]) {
    const code = status === 422 ? 'validation_failed' : `request_${status}`
    for (const keys of [{ error: code }, { code }, { error: code, code: 'other' }]) {
      const body = { ...keys, message: 'invalid', fields: { title: ['too long'] }, violations: [{ field: 'title' }] }
      const { fetch } = server([() => json(body, status)])
      const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) })
      const error = await rpc.notes.rename({}).then(
        () => assert.fail('expected a rejection'),
        (error: unknown) => error,
      )
      assert.ok(isRpcError(error))
      assert.equal(error.code, code)
      assert.ok(isRpcError(error, code))
      assert.equal(error.status, status)
      assert.deepEqual(error.fields, body.fields)
      assert.deepEqual(error.violations, body.violations)
      assert.equal(isRpcError(error, 'other'), false)
    }
  }
})

test('a stream yields items until done and ignores the SSE event names', async () => {
  const { fetch } = server([() => sse([{ kind: 'item', payload: 1 }, { kind: 'item', payload: 2 }, { kind: 'done' }])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) })
  assert.deepEqual(await collect(rpc.orders.watch({ id: 1 })), [1, 2])
})

test('an error frame ends the stream with an RpcError', async () => {
  const { fetch } = server([
    () =>
      sse([
        { kind: 'item', payload: 1 },
        { kind: 'error', payload: { error: 'order_gone', message: 'gone' } },
      ]),
  ])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) })
  const seen: unknown[] = []
  await assert.rejects(
    (async () => {
      for await (const item of rpc.orders.watch({})) seen.push(item)
    })(),
    (error: unknown) => isRpcError(error, 'order_gone'),
  )
  assert.deepEqual(seen, [1])
})

test('a subscription calls again after topic_lagged and after a dropped connection', async () => {
  const { sent, fetch } = server([
    () =>
      sse(
        [
          { kind: 'item', payload: 'a' },
          { kind: 'error', payload: { error: 'topic_lagged' } },
        ],
        { kind: 'subscription' },
      ),
    () => sse([{ kind: 'item', payload: 'b' }], { kind: 'subscription', cut: true }),
    () => sse([{ kind: 'item', payload: 'c' }, { kind: 'done' }], { kind: 'subscription' }),
  ])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({})), ['a', 'b', 'c'])
  assert.equal(sent.length, 3)
})

test('fetchTransport sends empty body for undefined input and JSON null for explicit null', async () => {
  const { sent, fetch } = server(
    jsonInputs.map(
      ([, expected]) =>
        () =>
          json(expected === undefined ? 7 : expected),
    ),
  )
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) }, { 'orders.list': { kind: 'query', stream: false } })
  for (const [index, [input, expected]] of jsonInputs.entries()) {
    const value = input === undefined ? await rpc.orders.list() : await rpc.orders.list(input)
    assert.deepEqual(value, expected === undefined ? 7 : expected)
    assert.equal(sent[index].init.body, JSON.stringify(expected))
    assert.equal((sent[index].init.headers as Record<string, string>)['content-type'], 'application/json')
  }
})

test('a query stream calls again after a dropped connection, a mutation stream reports it', async () => {
  const procedures: Record<string, ProcedureInfo> = { 'orders.export': { kind: 'query', stream: true }, 'orders.import': { kind: 'mutation', stream: true } }
  const query = server([() => sse([{ kind: 'item', payload: 1 }], { cut: true }), () => sse([{ kind: 'item', payload: 2 }, { kind: 'done' }])])
  const reading = createRpcClient<any>({ transport: fetchTransport('', { fetch: query.fetch }), reconnect: fast }, procedures)
  assert.deepEqual(await collect(reading.orders.export({})), [1, 2])

  for (const seq of [undefined, 42]) {
    const mutation = server([() => sse([{ kind: 'item', payload: 1, seq }], { cut: true }), () => sse([{ kind: 'done' }])])
    const writing = createRpcClient<any>({ transport: fetchTransport('', { fetch: mutation.fetch }), reconnect: fast }, procedures)
    await assert.rejects(collect(writing.orders.import({})), (error: unknown) => isRpcError(error, seq === undefined ? 'rpc_disconnected' : 'rpc_invalid_frame'))
    assert.equal(mutation.sent.length, 1, 'a mutation stream is never called twice')
  }
})

test('a stream without done is a disconnect, and an unknown kind is not retried', async () => {
  const { sent, fetch } = server([() => sse([{ kind: 'item', payload: 1 }]), () => sse([{ kind: 'done' }])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
  await assert.rejects(collect(rpc.orders.watch({})), (error: unknown) => isRpcError(error, 'rpc_disconnected'))
  assert.equal(sent.length, 1)
})

test('an undescribed call sends one request and tells await from for await by the response', async () => {
  const { sent, fetch } = server([() => sse([{ kind: 'item', payload: 1 }, { kind: 'done' }]), () => json(5)])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) })
  await assert.rejects(rpc.orders.watch({}), (error: unknown) => isRpcError(error, 'rpc_stream_expected'))
  assert.deepEqual(await collect(rpc.orders.count({})), [5], 'a value response iterates as one item')
  assert.equal(sent.length, 2)
})

test('aborting ends iteration without an error and passes the signal to fetch', async () => {
  const abort = new AbortController()
  const { sent, fetch } = server([() => sse([{ kind: 'item', payload: 1 }, { kind: 'item', payload: 2 }, { kind: 'done' }], { kind: 'subscription' })])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) })
  const seen: unknown[] = []
  for await (const item of rpc.orders.feed({}, { signal: abort.signal })) {
    seen.push(item)
    abort.abort()
  }
  assert.deepEqual(seen, [1])
  assert.equal(sent[0].init.signal, abort.signal)
})

test('a described value procedure is a plain promise and a described stream is only iterable', async () => {
  const { fetch } = server([() => json('pong')])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) }, { ping: { kind: 'query', stream: false }, 'orders.feed': { kind: 'subscription', stream: true } })
  const pending = rpc.ping()
  assert.ok(pending instanceof Promise)
  assert.equal(await pending, 'pong')
  const feed = rpc.orders.feed({})
  assert.equal(typeof feed.then, 'undefined')
  assert.equal(typeof feed[Symbol.asyncIterator], 'function')
})

function fakeTauri(script: (args: Record<string, any>, channel?: { onmessage: (frame: Frame) => void }) => unknown) {
  const calls: { command: string; args: Record<string, any> }[] = []
  class Channel {
    onmessage: (frame: Frame) => void = () => {}
  }
  const core: TauriCore = {
    Channel,
    async invoke(command, args = {}) {
      calls.push({ command, args })
      if (command !== 'kxed_rpc') return null
      return script(args, (args.onFrame ?? undefined) as { onmessage: (frame: Frame) => void } | undefined)
    },
  }
  return { calls, core }
}

test('the tauri transport resolves values through invoke and maps rejections to RpcError', async () => {
  const { calls, core } = fakeTauri((args) => {
    if (args.name === 'orders.fail') throw { status: 409, error: 'order_shipped', message: 'shipped' }
    return { echoed: args.input }
  })
  const described: Record<string, ProcedureInfo> = { 'orders.echo': { kind: 'query', stream: false }, 'orders.fail': { kind: 'mutation', stream: false } }
  const rpc = createRpcClient<any>({ transport: tauriTransport(core) }, described)
  assert.deepEqual(await rpc.orders.echo({ a: 1 }), { echoed: { a: 1 } })
  assert.equal(calls[0].args.onFrame, null)
  assert.equal(calls[0].args.idempotencyKey, null)
  await rpc.orders.echo({}, { headers: { 'Idempotency-Key': 'import-7' } })
  assert.equal(calls[1].args.idempotencyKey, 'import-7', 'the header becomes the IPC argument')
  await assert.rejects(rpc.orders.fail({}), (error: unknown) => isRpcError(error, 'order_shipped') && error.status === 409)
})

test('the tauri transport keeps the status of the rejection body, for values and for streams', async () => {
  const body = { status: 422, error: 'validation_failed', message: 'invalid', fields: { title: ['too long'] } }
  const { core } = fakeTauri((args, channel) => {
    if (args.name === 'orders.rename') throw body
    if (args.name === 'orders.denied') throw { status: 403, error: 'forbidden' }
    if (args.name === 'orders.feed') setTimeout(() => channel?.onmessage({ kind: 'error', payload: { status: 404, error: 'order_gone' } }))
    return null
  })
  const described: Record<string, ProcedureInfo> = { 'orders.rename': { kind: 'mutation', stream: false }, 'orders.denied': { kind: 'query', stream: true }, 'orders.feed': { kind: 'query', stream: true } }
  const rpc = createRpcClient<any>({ transport: tauriTransport(core) }, described)
  const rename = await rpc.orders.rename({}).then(
    () => assert.fail('expected a rejection'),
    (error: unknown) => error as RpcError,
  )
  assert.equal(rename.status, 422)
  assert.deepEqual(rename.fields, { title: ['too long'] })
  await assert.rejects(collect(rpc.orders.denied({})), (error: unknown) => isRpcError(error, 'forbidden') && error.status === 403)
  await assert.rejects(collect(rpc.orders.feed({})), (error: unknown) => isRpcError(error, 'order_gone') && error.status === 404)
  const bare = createRpcClient<any>({ transport: tauriTransport(fakeTauri(() => Promise.reject(new Error('ipc down'))).core) }, { ping: { kind: 'query', stream: false } })
  await assert.rejects(bare.ping(), (error: unknown) => isRpcError(error, 'rpc_failed') && error.status === 0)
})

test('the tauri transport throws AbortError when a value call is aborted and sends kxed_rpc_cancel', async () => {
  const abort = new AbortController()
  const slow = fakeTauri(
    () =>
      new Promise((resolve) => {
        abort.abort()
        setTimeout(() => resolve({ late: true }))
      }),
  )
  const rpc = createRpcClient<any>({ transport: tauriTransport(slow.core) }, { 'orders.echo': { kind: 'query', stream: false } })
  await assert.rejects(rpc.orders.echo({}, { signal: abort.signal }), (error: unknown) => error instanceof DOMException && error.name === 'AbortError')
  const cancels = slow.calls.filter((call) => call.command === 'kxed_rpc_cancel')
  assert.equal(cancels.length, 1)
  assert.equal(cancels[0].args.callId, slow.calls[0].args.callId)

  const before = new AbortController()
  before.abort()
  const idle = fakeTauri(() => ({ never: true }))
  const again = createRpcClient<any>({ transport: tauriTransport(idle.core) }, { 'orders.echo': { kind: 'query', stream: false } })
  await assert.rejects(again.orders.echo({}, { signal: before.signal }), (error: unknown) => error instanceof DOMException && error.name === 'AbortError')
  assert.equal(idle.calls.length, 0, 'an already aborted signal never reaches invoke')
})

test('the tauri transport reports the abort, not the cancellation error the Rust side rejects with', async () => {
  const abort = new AbortController()
  const cancelled = fakeTauri(
    () =>
      new Promise((_, reject) => {
        abort.signal.addEventListener('abort', () => setTimeout(() => reject({ status: 499, error: 'rpc_cancelled' })), { once: true })
      }),
  )
  const rpc = createRpcClient<any>({ transport: tauriTransport(cancelled.core) }, { 'orders.echo': { kind: 'query', stream: false } })
  const pending = rpc.orders.echo({}, { signal: abort.signal })
  abort.abort()
  await assert.rejects(pending, (error: unknown) => error instanceof DOMException && error.name === 'AbortError')
})

test('the tauri transport streams Channel frames, acks every 32 and cancels on abort', async () => {
  const { calls, core } = fakeTauri((_args, channel) => {
    setTimeout(() => {
      for (let index = 0; index < 40; index++) channel?.onmessage({ kind: 'item', payload: index })
      channel?.onmessage({ kind: 'done' })
    })
    return null
  })
  const rpc = createRpcClient<any>({ transport: tauriTransport(core) }, { 'orders.feed': { kind: 'subscription', stream: true } })
  const items = await collect(rpc.orders.feed({}))
  assert.equal(items.length, 40)
  const acks = calls.filter((call) => call.command === 'kxed_rpc_ack')
  assert.deepEqual(
    acks.map((call) => call.args.n),
    [32],
  )
  assert.equal(acks[0].args.callId, calls[0].args.callId)

  const abort = new AbortController()
  const endless = fakeTauri((_args, channel) => {
    setTimeout(() => channel?.onmessage({ kind: 'item', payload: 'x' }))
    return null
  })
  const live = createRpcClient<any>({ transport: tauriTransport(endless.core) }, { 'orders.feed': { kind: 'subscription', stream: true } })
  for await (const item of live.orders.feed({}, { signal: abort.signal })) {
    assert.equal(item, 'x')
    abort.abort()
  }
  assert.ok(endless.calls.some((call) => call.command === 'kxed_rpc_cancel'))
})

test('fetchTransport normalizes body read failures and malformed JSON into RpcError with cause while preserving AbortError, domain errors, and valid empty responses', async () => {
  const readCause = new TypeError('body interrupted')
  const { sent: readSent, fetch: readFetch } = server([
    () =>
      new Response(
        new ReadableStream({
          start(controller) {
            controller.error(readCause)
          },
        }),
      ),
  ])
  const readRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: readFetch }) }, { 'orders.create': { kind: 'mutation', stream: false } })
  const readErr = await readRpc.orders.create({ sku: 'A-1' }).then(
    () => assert.fail('expected RpcError on body read failure'),
    (error: unknown) => error,
  )
  assert.ok(isRpcError(readErr, 'rpc_disconnected'))
  assert.equal(readErr.status, 0)
  assert.equal(readErr.cause, readCause)
  assert.equal(readSent.length, 1, 'a sent write must not be replayed on body read failure')

  const { sent: badJsonSent, fetch: badJsonFetch } = server([() => new Response('{"x"'), () => new Response('')])
  const badJsonRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: badJsonFetch }) }, { 'orders.create': { kind: 'mutation', stream: false } })
  for (let i = 0; i < 2; i++) {
    const err = await badJsonRpc.orders.create({ sku: 'A-1' }).then(
      () => assert.fail('expected RpcError on bad JSON'),
      (error: unknown) => error,
    )
    assert.ok(isRpcError(err, 'rpc_invalid_response'))
    assert.equal(err.status, 0)
    assert.ok(err.cause instanceof SyntaxError)
  }
  assert.equal(badJsonSent.length, 2)

  // 未描述调用走 stream() 非 SSE 分支同样统一包装
  const { fetch: undescribedFetch } = server([() => new Response('{"broken"')])
  const undescribedRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: undescribedFetch }) })
  await assert.rejects(undescribedRpc.orders.get({ id: 1 }), (error: unknown) => isRpcError(error, 'rpc_invalid_response') && error.cause instanceof SyntaxError)

  // 合法空响应（204 No Content 与 200 null）和业务错误（409）照常工作
  const { fetch: okFetch } = server([() => new Response(null, { status: 204 }), () => new Response('null', { status: 200, headers: { 'content-type': 'application/json' } }), () => new Response(JSON.stringify({ error: 'order_shipped', message: 'shipped' }), { status: 409 })])
  const okRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: okFetch }) }, { 'orders.delete': { kind: 'mutation', stream: false } })
  assert.equal(await okRpc.orders.delete({ id: 1 }), null)
  assert.equal(await okRpc.orders.delete({ id: 2 }), null)
  await assert.rejects(okRpc.orders.delete({ id: 3 }), (error: unknown) => isRpcError(error, 'order_shipped') && error.status === 409)

  // 读体期间主动取消仍是 AbortError，不包装成 RpcError（含自定义取消原因）
  for (const customReason of [undefined, 'stop', new Error('stop')]) {
    const controller = new AbortController()
    const { fetch: abortBodyFetch } = server([
      () =>
        new Response(
          new ReadableStream({
            pull() {
              controller.abort(customReason)
              return Promise.reject(controller.signal.reason)
            },
          }),
        ),
    ])
    const abortRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: abortBodyFetch }) }, { 'orders.get': { kind: 'query', stream: false } })
    const abortErr = await abortRpc.orders.get({ id: 1 }, { signal: controller.signal }).then(
      () => assert.fail('expected AbortError on body abort'),
      (error: unknown) => error as Error & { cause?: unknown },
    )
    assert.equal(abortErr.name, 'AbortError')
    assert.equal(isRpcError(abortErr), false)
    assert.equal(abortErr.cause, controller.signal.reason)
  }
})

test('fetchTransport distinguishes abort, disconnect, and malformed JSON when reading non-ok responses while preserving HTTP status and cause', async () => {
  // 1) 非成功响应读体断流：保留 HTTP status 与 cause，码为 rpc_disconnected
  const dropCause = new TypeError('409 body dropped')
  const { sent: dropSent, fetch: dropFetch } = server([
    () =>
      new Response(
        new ReadableStream({
          start(controller) {
            controller.error(dropCause)
          },
        }),
        { status: 409, headers: { 'content-type': 'application/json' } },
      ),
  ])
  const dropRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: dropFetch }) }, { 'orders.create': { kind: 'mutation', stream: false } })
  const dropErr = await dropRpc.orders.create({ sku: 'A-1' }).then(
    () => assert.fail('expected RpcError on 409 body disconnect'),
    (error: unknown) => error,
  )
  assert.ok(isRpcError(dropErr, 'rpc_disconnected'))
  assert.equal(dropErr.status, 409)
  assert.equal(dropErr.cause, dropCause)
  assert.equal(dropSent.length, 1)

  // 2) 非成功响应返回坏 JSON：保留 HTTP status 与 SyntaxError cause，码为 rpc_invalid_response
  const { sent: badSent, fetch: badFetch } = server([() => new Response('{', { status: 409, headers: { 'content-type': 'application/json' } })])
  const badRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: badFetch }) }, { 'orders.create': { kind: 'mutation', stream: false } })
  const badErr = await badRpc.orders.create({ sku: 'A-1' }).then(
    () => assert.fail('expected RpcError on 409 bad JSON'),
    (error: unknown) => error,
  )
  assert.ok(isRpcError(badErr, 'rpc_invalid_response'))
  assert.equal(badErr.status, 409)
  assert.ok(badErr.cause instanceof SyntaxError)
  assert.equal(badSent.length, 1)

  // 3) 非成功响应读体期间主动取消（含默认与自定义原因）：抛 AbortError 并保留 cause
  for (const reason of [undefined, 'cancel-409', new Error('cancel-409')]) {
    const controller = new AbortController()
    const { sent: abortSent, fetch: abortFetch } = server([
      () =>
        new Response(
          new ReadableStream({
            pull() {
              controller.abort(reason)
              return Promise.reject(controller.signal.reason)
            },
          }),
          { status: 409, headers: { 'content-type': 'application/json' } },
        ),
    ])
    const abortRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: abortFetch }) }, { 'orders.create': { kind: 'mutation', stream: false } })
    const abortErr = await abortRpc.orders.create({ sku: 'A-1' }, { signal: controller.signal }).then(
      () => assert.fail('expected AbortError on 409 body abort'),
      (error: unknown) => error as Error & { cause?: unknown },
    )
    assert.equal(abortErr.name, 'AbortError')
    assert.equal(isRpcError(abortErr), false)
    assert.equal(abortErr.cause, controller.signal.reason)
    assert.equal(abortSent.length, 1)
  }

  // 4) 完整的 409 错误响应照旧保留业务错误码与状态
  const { fetch: fullFetch } = server([() => new Response(JSON.stringify({ error: 'conflict', message: 'x' }), { status: 409, headers: { 'content-type': 'application/json' } })])
  const fullRpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: fullFetch }) }, { 'orders.create': { kind: 'mutation', stream: false } })
  await assert.rejects(fullRpc.orders.create({ sku: 'A-1' }), (error: unknown) => isRpcError(error, 'conflict') && error.status === 409)
})
