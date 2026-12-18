import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { capacitorTransport, createRpcClient, fetchTransport, hybridTransport, isRpcError, nshTransport, RpcError, ssrCacheKey, ssrTransport, subAppTransport, tauriTransport, webviewTransport, type CapacitorRpcPlugin, type Frame, type TauriCore, type WebviewIpcBridge, type WebviewIpcMessage } from '../src/runtime.ts'

type Sent = { url: string; init: RequestInit }

function json(value: unknown, status = 200): Response {
  return new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } })
}

function server(replies: (() => Response)[]) {
  const sent: Sent[] = []
  const fetch = (async (url: string, init: RequestInit) => {
    sent.push({ url, init })
    const reply = replies.shift()
    if (!reply) throw new TypeError('no more replies')
    return reply()
  }) as unknown as typeof globalThis.fetch
  return { sent, fetch }
}

async function collect(iterable: AsyncIterable<unknown>): Promise<unknown[]> {
  const items: unknown[] = []
  for await (const item of iterable) items.push(item)
  return items
}

test('ssrTransport invokes __kxed_ssr_call with canonical key dehydration and hydrates on client', async () => {
  const calls: { name: string; inputJson: string; metaJson: string }[] = []
  const dehydrated: Record<string, unknown> = {}
  const serverTransport = ssrTransport({
    dehydrated,
    call: async (name, inputJson, metaJson) => {
      calls.push({ name, inputJson, metaJson })
      if (name === 'orders.fail') throw new Error(JSON.stringify({ status: 403, error: 'forbidden', message: 'denied' }))
      return JSON.stringify({ ok: true, id: 9 })
    },
  })
  const rpcServer = createRpcClient<any>({ apiVersion: 4, transport: serverTransport }, { 'orders.get': { kind: 'query', stream: false }, 'orders.fail': { kind: 'query', stream: false } })
  assert.deepEqual(await rpcServer.orders.get({ b: 2, a: 1 }), { ok: true, id: 9 })
  assert.equal(calls[0].inputJson, '{"a":1,"b":2}')
  assert.deepEqual(dehydrated[ssrCacheKey('orders.get', { a: 1, b: 2 })], { ok: true, id: 9 })
  await assert.rejects(rpcServer.orders.fail({}), (err: unknown) => isRpcError(err, 'forbidden') && err.status === 403)

  const { sent, fetch } = server([() => json({ ok: true, id: 10 })])
  const clientTransport = ssrTransport({ dehydrated, fallback: fetchTransport('', { fetch }) })
  const rpcClient = createRpcClient<any>({ transport: clientTransport }, { 'orders.get': { kind: 'query', stream: false } })
  assert.deepEqual(await rpcClient.orders.get({ b: 2, a: 1 }), { ok: true, id: 9 })
  assert.equal(sent.length, 0, 'hydration hit must not trigger network fetch')
  assert.deepEqual(await rpcClient.orders.get({ a: 1, b: 2 }), { ok: true, id: 10 })
  assert.equal(sent.length, 1, 'by default the dehydrated value is used once, then the same call fetches fresh data')
})

test('ssrTransport keeps serving the dehydrated value when consumeOnce is false', async () => {
  const dehydrated: Record<string, unknown> = { [ssrCacheKey('orders.get', { id: 1 })]: { id: 1 } }
  const { sent, fetch } = server([])
  const rpc = createRpcClient<any>({ transport: ssrTransport({ dehydrated, consumeOnce: false, fallback: fetchTransport('', { fetch }) }) }, { 'orders.get': { kind: 'query', stream: false } })
  assert.deepEqual(await rpc.orders.get({ id: 1 }), { id: 1 })
  assert.deepEqual(await rpc.orders.get({ id: 1 }), { id: 1 })
  assert.equal(sent.length, 0)
})

test('capacitorTransport calls KxedRpc, handles 503 offline, 426 upgrade, and 32-frame stream acks', async () => {
  const events: { callId: string; frame: Frame }[] = []
  let frameHandler: ((ev: { callId: string; frame: Frame }) => void) | undefined
  const acks: { callId: string; n: number }[] = []
  const cancelled: string[] = []
  const plugin: CapacitorRpcPlugin = {
    async call(args) {
      if (args.name === 'orders.upgrade') throw { status: 426, error: 'rpc_upgrade_required', message: 'upgrade' }
      return { result: { name: args.name, input: args.input, key: args.idempotencyKey }, status: 200 }
    },
    async startStream(args) {
      const callId = String(args.callId)
      setTimeout(() => {
        for (let i = 0; i < 40; i++) frameHandler?.({ callId, frame: { kind: 'item', payload: i } })
        frameHandler?.({ callId, frame: { kind: 'done' } })
      })
      return { callId, kind: 'subscription' }
    },
    async cancelStream({ callId }) {
      cancelled.push(callId)
    },
    async ackStream(arg) {
      acks.push(arg)
    },
    async addListener(_name, listener) {
      frameHandler = (ev) => {
        events.push(ev)
        listener(ev)
      }
      return { remove: async () => undefined }
    },
  }

  let online = true
  let upgrades = 0
  const cap = capacitorTransport({
    plugin,
    isOnline: () => online,
    onUpgradeRequired: () => {
      upgrades += 1
    },
  })
  const rpc = createRpcClient<any>({ transport: cap }, { 'orders.echo': { kind: 'query', stream: false }, 'orders.upgrade': { kind: 'query', stream: false }, 'orders.feed': { kind: 'subscription', stream: true } })

  assert.deepEqual(await rpc.orders.echo({ x: 1 }, { headers: { 'Idempotency-Key': 'k-1' } }), { name: 'orders.echo', input: { x: 1 }, key: 'k-1' })
  await assert.rejects(rpc.orders.upgrade({}), (err: unknown) => isRpcError(err, 'rpc_upgrade_required') && err.status === 426)
  assert.equal(upgrades, 1)

  const items = await collect(rpc.orders.feed({}))
  assert.equal(items.length, 40)
  assert.deepEqual(
    acks.map((a) => a.n),
    [32],
  )

  online = false
  await assert.rejects(rpc.orders.echo({}), (err: unknown) => isRpcError(err, 'unavailable') && err.status === 503 && err.details.reason === 'offline')
  assert.equal(cancelled.length, 0)
  assert.ok(events.length > 0)
})

test('webviewTransport uses bidirectional __kxed_ipc__ channel with 32-frame ack and cancel', async () => {
  const sent: WebviewIpcMessage[] = []
  const bridge: WebviewIpcBridge = {
    postMessage(msg) {
      sent.push(msg)
      if (msg.type === 'call' && !msg.stream) {
        setTimeout(() => {
          if (msg.name === 'orders.fail') {
            bridge.__dispatch?.({ type: 'reject', callId: msg.callId, error: { status: 404, error: 'not_found', message: 'missing' } })
          } else {
            bridge.__dispatch?.({ type: 'resolve', callId: msg.callId, result: { echoed: msg.input } })
          }
        })
      } else if (msg.type === 'call' && msg.stream) {
        setTimeout(() => {
          for (let i = 0; i < 66; i++) bridge.__dispatch?.({ type: 'frame', callId: msg.callId, frame: { kind: 'item', payload: i } })
          bridge.__dispatch?.({ type: 'frame', callId: msg.callId, frame: { kind: 'done' } })
        })
      }
    },
  }
  const rpc = createRpcClient<any>({ transport: webviewTransport(bridge) }, { 'orders.echo': { kind: 'query', stream: false }, 'orders.fail': { kind: 'query', stream: false }, 'orders.feed': { kind: 'subscription', stream: true } })
  assert.deepEqual(await rpc.orders.echo({ ok: true }), { echoed: { ok: true } })
  await assert.rejects(rpc.orders.fail({}), (err: unknown) => isRpcError(err, 'not_found') && err.status === 404)
  const items = await collect(rpc.orders.feed({}))
  assert.equal(items.length, 66)
  assert.deepEqual(
    sent.filter((m) => m.type === 'ack').map((m) => m.n),
    [32, 32],
  )

  const abort = new AbortController()
  const frozenSubscribers: ((msg: WebviewIpcMessage) => void)[] = []
  const frozenSent: WebviewIpcMessage[] = []
  const frozenBridge: WebviewIpcBridge = Object.freeze({
    postMessage(msg: WebviewIpcMessage) {
      frozenSent.push(msg)
      if (msg.type === 'call') abort.abort()
    },
    subscribe(fn: (msg: WebviewIpcMessage) => void) {
      frozenSubscribers.push(fn)
    },
  })
  const frozenRpc = createRpcClient<any>({ transport: webviewTransport({ bridge: frozenBridge }) }, { 'orders.echo': { kind: 'query', stream: false } })
  await assert.rejects(frozenRpc.orders.echo({}, { signal: abort.signal }), (err: unknown) => err instanceof DOMException && err.name === 'AbortError')
  assert.ok(frozenSent.some((m) => m.type === 'cancel'))
})

test('nshTransport works with QuickJS-style text() fetch and triggers 426 upgrade callback', async () => {
  const calls: Sent[] = []
  let upgrades = 0
  const quickJsFetch = (async (url: string, init: RequestInit) => {
    calls.push({ url, init })
    if (url.endsWith('/orders.upgrade')) {
      return {
        ok: false,
        status: 426,
        headers: new Headers({ 'content-type': 'application/json' }),
        text: async () => JSON.stringify({ status: 426, error: 'rpc_upgrade_required', message: 'upgrade' }),
      } as unknown as Response
    }
    return {
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      text: async () => JSON.stringify({ id: '9007199254740993' }),
    } as unknown as Response
  }) as unknown as typeof globalThis.fetch

  const rpc = createRpcClient<any>(
    {
      transport: nshTransport('https://api.example.com/', {
        fetch: quickJsFetch,
        token: () => 'nsh-tok',
        onUpgradeRequired: () => {
          upgrades += 1
        },
      }),
    },
    { 'orders.get': { kind: 'query', stream: false }, 'orders.upgrade': { kind: 'query', stream: false } },
  )
  assert.deepEqual(await rpc.orders.get({ id: '1' }), { id: '9007199254740993' })
  assert.equal(calls[0].url, 'https://api.example.com/_rpc/orders.get')
  assert.equal((calls[0].init.headers as Record<string, string>).authorization, 'Bearer nsh-tok')
  assert.equal(calls[0].init.credentials, undefined)
  await assert.rejects(rpc.orders.upgrade({}), (err: unknown) => isRpcError(err, 'rpc_upgrade_required') && err.status === 426)
  assert.equal(upgrades, 1)
})

test('subAppTransport routes only through kxed_sub_rpc and validates iframe origins', async () => {
  const invoked: { cmd: string; args?: Record<string, unknown> }[] = []
  const sub = subAppTransport({
    bridge: {
      async invoke(cmd, args) {
        invoked.push({ cmd, args })
        if (args?.name === 'wallet.pay') throw { status: 403, error: 'sub_app_capability_denied', message: 'ACL denied' }
        return { profile: 'ok' }
      },
    },
  })
  const rpc = createRpcClient<any>({ transport: sub }, { 'auth.profile': { kind: 'query', stream: false }, 'wallet.pay': { kind: 'mutation', stream: false } })
  assert.deepEqual(await rpc.auth.profile(), { profile: 'ok' })
  assert.equal(invoked[0].cmd, 'kxed_sub_rpc')
  await assert.rejects(rpc.wallet.pay({}), (err: unknown) => isRpcError(err, 'sub_app_capability_denied') && err.status === 403)

  const channel = new MessageChannel()
  channel.port1.onmessage = (ev) => {
    const msg = ev.data as { channel: string; type: string; callId: string; name: string }
    if (msg.channel === 'kxed_sub_rpc' && msg.type === 'call') {
      channel.port1.postMessage({ channel: 'kxed_sub_rpc', type: 'resolve', callId: msg.callId, result: { pong: msg.name } })
    }
  }
  const iframeSub = subAppTransport({ bridge: { port: channel.port2 }, hostOrigin: 'https://host.example.com' })
  const iframeRpc = createRpcClient<any>({ transport: iframeSub }, { ping: { kind: 'query', stream: false } })
  assert.deepEqual(await iframeRpc.ping(), { pong: 'ping' })
  channel.port1.close()
  channel.port2.close()

  const wildcard = subAppTransport({ hostOrigin: '*', targetWindow: { postMessage: () => undefined } })
  await assert.rejects(wildcard.call('ping', null, {}), (err: unknown) => isRpcError(err, 'sub_app_origin_required') && err.status === 403)
})

test('hybridTransport mirrors Rust RpcRouter prefix placement, offline 503, 426 callback, and 500 rpc_placement_conflict', async () => {
  const localCalls: string[] = []
  const remoteCalls: string[] = []
  let online = true
  let upgrades = 0
  let conflicts = 0

  const local = {
    async call(name: string) {
      localCalls.push(name)
      return { from: 'local', name }
    },
    async stream(name: string) {
      localCalls.push(name)
      return {
        single: { value: { from: 'local', name } },
        frames: (async function* () {
          yield { kind: 'item' as const, payload: name }
          yield { kind: 'done' as const }
        })(),
      }
    },
  }
  const remote = {
    async call(name: string) {
      remoteCalls.push(name)
      if (name === 'orders.upgrade') throw new RpcError(426, { status: 426, error: 'rpc_upgrade_required', message: 'upgrade' })
      return { from: 'remote', name }
    },
    async stream(name: string) {
      remoteCalls.push(name)
      return {
        frames: (async function* () {
          yield { kind: 'error' as const, payload: { status: 426, error: 'rpc_upgrade_required', message: 'upgrade stream' } }
        })(),
      }
    },
  }

  const hybrid = hybridTransport({
    local,
    remote,
    localPrefixes: ['fs.', 'device.'],
    internalProcedures: ['internal_sweep'],
    isOnline: () => online,
    onUpgradeRequired: () => {
      upgrades += 1
    },
    onPlacementConflict: () => {
      conflicts += 1
    },
  })

  assert.equal(hybrid.placement('fs.read'), 'local')
  assert.equal(hybrid.placement('internal_sweep'), 'local')
  assert.equal(hybrid.placement('orders.create'), 'remote')

  const rpc = createRpcClient<any>(
    { transport: hybrid },
    {
      'fs.read': { kind: 'query', stream: false },
      'orders.create': { kind: 'mutation', stream: false },
      'orders.upgrade': { kind: 'query', stream: false },
      'orders.feed': { kind: 'subscription', stream: true },
    },
  )

  assert.deepEqual(await rpc.fs.read({}), { from: 'local', name: 'fs.read' })
  assert.deepEqual(await rpc.orders.create({}), { from: 'remote', name: 'orders.create' })

  await assert.rejects(rpc.orders.upgrade({}), (err: unknown) => isRpcError(err, 'rpc_upgrade_required') && err.status === 426)
  await assert.rejects(collect(rpc.orders.feed({})), (err: unknown) => isRpcError(err, 'rpc_upgrade_required') && err.status === 426)
  assert.equal(upgrades, 2)

  online = false
  assert.deepEqual(await rpc.fs.read({}), { from: 'local', name: 'fs.read' }, 'local procedures still work offline')
  const beforeRemoteCount = remoteCalls.length
  await assert.rejects(rpc.orders.create({}), (err: unknown) => isRpcError(err, 'unavailable') && err.status === 503 && err.details.reason === 'offline')
  assert.equal(remoteCalls.length, beforeRemoteCount, 'offline remote call must fail immediately without calling remote')

  await hybrid.verifyPlacement({ localProcedures: ['fs.read', 'device.info'], remoteDescribe: { procedures: [{ name: 'orders.create' }] } })
  assert.equal(conflicts, 0)

  await assert.rejects(
    hybrid.verifyPlacement({
      localProcedures: ['fs.read', 'device.info', 'orders.orphan'],
      remoteDescribe: { procedures: [{ name: 'fs.read' }, { name: 'orders.create' }] },
    }),
    (err: unknown) => isRpcError(err, 'rpc_placement_conflict') && err.status === 500,
  )
  assert.equal(conflicts, 1)
})

test('tauriTransport stream cancels on early break and skips invoke when pre-aborted', async () => {
  const calls: { cmd: string; args?: Record<string, unknown> }[] = []
  class Channel {
    onmessage: (frame: Frame) => void = () => {}
  }
  const core: TauriCore = {
    Channel,
    async invoke(cmd, args = {}) {
      calls.push({ cmd, args })
      if (cmd === 'kxed_rpc') {
        const ch = args.onFrame as { onmessage: (f: Frame) => void } | undefined
        setTimeout(() => {
          ch?.onmessage({ kind: 'item', payload: 'a' })
          ch?.onmessage({ kind: 'item', payload: 'b' })
        })
      }
      return null
    },
  }
  const rpc = createRpcClient<any>({ transport: tauriTransport(core) }, { 'orders.feed': { kind: 'subscription', stream: true } })
  for await (const item of rpc.orders.feed({})) {
    assert.equal(item, 'a')
    break
  }
  assert.ok(calls.some((c) => c.cmd === 'kxed_rpc_cancel'))

  const preAborted = new AbortController()
  preAborted.abort()
  const beforeCount = calls.length
  for await (const _item of rpc.orders.feed({}, { signal: preAborted.signal })) {
    assert.fail('must not yield')
  }
  assert.equal(calls.length, beforeCount, 'pre-aborted stream must not call invoke')
})

test('subAppTransport passes appId to kxed_sub_rpc and forwards cancel on abort, while hybridTransport respects query vs mutation retry and idempotency key', async () => {
  const invoked: { cmd: string; args?: Record<string, unknown> }[] = []
  const cancelledIds: string[] = []
  const abort = new AbortController()
  const sub = subAppTransport({
    appId: 'game.wingo',
    bridge: {
      async invoke(cmd, args) {
        invoked.push({ cmd, args })
        abort.abort()
        return { ok: true }
      },
      cancel(id) {
        cancelledIds.push(id)
      },
    },
  })
  await sub.call('sub.profile.get', { x: 1 }, { signal: abort.signal, headers: { 'Idempotency-Key': 'sub-k1' } })
  assert.equal(invoked[0].cmd, 'kxed_sub_rpc')
  assert.equal(invoked[0].args?.appId, 'game.wingo')
  assert.equal(invoked[0].args?.idempotencyKey, 'sub-k1')
  assert.equal(cancelledIds.length, 1)

  let queryAttempts = 0
  let mutationAttempts = 0
  const remote = {
    async call(name: string, _input: unknown, opts: { headers?: Record<string, string> }) {
      return { name, key: opts.headers?.['Idempotency-Key'] }
    },
    async stream(name: string) {
      if (name === 'orders.export') {
        queryAttempts += 1
        return {
          kind: 'query' as const,
          frames: (async function* () {
            if (queryAttempts === 1) throw new RpcError(0, { error: 'rpc_disconnected' })
            yield { kind: 'item' as const, payload: 'ok' }
            yield { kind: 'done' as const }
          })(),
        }
      }
      mutationAttempts += 1
      return {
        kind: 'mutation' as const,
        frames: (async function* () {
          yield { kind: 'item' as const, payload: 'partial' }
          throw new RpcError(0, { error: 'rpc_disconnected' })
        })(),
      }
    },
  }
  const hybrid = hybridTransport({ remote, localPrefixes: ['fs.'] })
  const rpc = createRpcClient<any>(
    { transport: hybrid, reconnect: { baseMs: 1, maxMs: 2 } },
    {
      'orders.create': { kind: 'mutation', stream: false },
      'orders.export': { kind: 'query', stream: true },
      'orders.import': { kind: 'mutation', stream: true },
    },
  )
  assert.deepEqual(await rpc.orders.create({}, { headers: { 'Idempotency-Key': 'idem-99' } }), { name: 'orders.create', key: 'idem-99' })
  assert.deepEqual(await collect(rpc.orders.export({})), ['ok'])
  assert.equal(queryAttempts, 2)
  await assert.rejects(collect(rpc.orders.import({})), (err: unknown) => isRpcError(err, 'rpc_disconnected'))
  assert.equal(mutationAttempts, 1, 'mutation stream must never auto-retry')
})
