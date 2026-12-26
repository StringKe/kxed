import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { capacitorTransport, createRpcClient, hybridTransport, type CapacitorRpcPlugin } from '../src/runtime.ts'
import { wsTransport } from '../src/ws.ts'
import { sockets, tick } from './socket.ts'

test('capacitorTransport rechecks AbortSignal after async online check and listener registration', async () => {
  // call 等待 isOnline 期间取消，不调用原生桥
  {
    let sent = 0
    let resolveOnline!: (v: boolean) => void
    const ac = new AbortController()
    const plugin: CapacitorRpcPlugin = {
      async call() {
        sent += 1
        return { status: 200, result: 42 }
      },
      async startStream() {
        return { kind: 'subscription' }
      },
      async cancelStream() {},
      async ackStream() {},
    }
    const transport = capacitorTransport({
      plugin,
      isOnline: () =>
        new Promise<boolean>((r) => {
          resolveOnline = r
        }),
    })
    const pending = transport.call('example.save', {}, { signal: ac.signal })
    ac.abort()
    resolveOnline(true)
    await assert.rejects(pending)
    assert.equal(sent, 0)
  }

  // stream 等待 addListener 期间取消，清理监听器且不调用 startStream
  {
    let started = 0
    let removed = 0
    let markEntered!: () => void
    const entered = new Promise<void>((r) => {
      markEntered = r
    })
    let resolveListener!: (h: { remove(): Promise<void> }) => void
    const ac = new AbortController()
    const plugin: CapacitorRpcPlugin = {
      async call() {
        return { status: 200, result: 42 }
      },
      async startStream() {
        started += 1
        return { kind: 'subscription', single: { value: 42 } }
      },
      async cancelStream() {},
      async ackStream() {},
      addListener() {
        markEntered()
        return new Promise((r) => {
          resolveListener = r
        })
      },
    }
    const transport = capacitorTransport({ plugin, isOnline: () => true })
    const pending = transport.stream('audit.events', {}, { signal: ac.signal })
    await entered
    ac.abort()
    resolveListener({
      async remove() {
        removed += 1
      },
    })
    await assert.rejects(pending)
    assert.equal(removed, 1)
    assert.equal(started, 0)
  }
})

test('hybridTransport preserves noAutoReconnect and stream control fields from wsTransport', async () => {
  for (const wrap of [false, true]) {
    const { opened, socket } = sockets()
    const base = wsTransport('ws://test/_rpc/ws', {
      socket,
      reconnect: { baseMs: 1, maxMs: 2 },
      unsequencedStream: { onDone: 'resubscribe', onRecoverableError: 'resubscribe', maxResubscribeAttempts: 2 },
    })
    const transport = wrap ? hybridTransport({ remote: base }) : base
    const controller = new AbortController()
    const client = createRpcClient<any>({ transport, reconnect: { baseMs: 1, maxMs: 2 } }, { 'feed.no_retry': { kind: 'subscription', stream: true } })
    const outcome = (async () => {
      for await (const _ of client.feed.noRetry({}, { signal: controller.signal, unsequenced: { onRecoverableError: 'error' } })) {
        // 无数据项
      }
    })().then(
      () => 'done',
      (err) => String(err?.message ?? 'closed'),
    )
    await tick()
    opened[0].open()
    await tick()
    opened[0].close(1006, 'drop')
    await tick(40)
    assert.equal(opened.length, 1, `wrap=${wrap} must not reconnect when onRecoverableError is 'error'`)
    controller.abort()
    const result = await outcome
    assert.notEqual(result, 'done')
  }
})
