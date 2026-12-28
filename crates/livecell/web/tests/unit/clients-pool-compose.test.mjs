import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { ClientRegistry, composeClient } from '../../src/clients/index.ts'

function createFakeClient(protocol, url) {
  let state = 'open'
  let closedCount = 0
  const sent = []
  const msgListeners = new Set()
  const stateListeners = new Set()
  return {
    protocol,
    url,
    sent,
    get closedCount() {
      return closedCount
    },
    state: () => state,
    onState(fn) {
      stateListeners.add(fn)
      return () => stateListeners.delete(fn)
    },
    connect() {
      state = 'open'
    },
    onMessage(fn) {
      msgListeners.add(fn)
      return () => msgListeners.delete(fn)
    },
    emitMessage(payload) {
      for (const fn of msgListeners) fn(payload)
    },
    async send(payload) {
      sent.push(payload)
      return { via: protocol, payload }
    },
    close() {
      closedCount += 1
      state = 'closed'
      for (const fn of stateListeners) fn('closed')
    },
  }
}

test('ClientRegistry reuses by protocol+url+scope, applies 5000ms idle grace, and isolates standalone clients', () => {
  const scheduled = []
  const cleared = []
  const registry = new ClientRegistry({
    setTimeout: (fn, delay) => {
      const id = scheduled.length + 1
      scheduled.push({ id, fn, delay, active: true })
      return id
    },
    clearTimeout: (id) => {
      cleared.push(id)
      const entry = scheduled.find((item) => item.id === id)
      if (entry) entry.active = false
    },
  })

  let created = 0
  const key = { protocol: 'sse', url: '/events', scope: 'workspace-a' }
  const h1 = registry.acquire(key, () => {
    created += 1
    return createFakeClient('sse', '/events')
  })
  const h2 = registry.acquire(key, () => {
    created += 1
    return createFakeClient('sse', '/events')
  })
  const otherScope = registry.acquire({ protocol: 'sse', url: '/events', scope: 'workspace-b' }, () => createFakeClient('sse', '/events'))

  assert.equal(created, 1)
  assert.equal(h1.client, h2.client)
  assert.notEqual(h1.client, otherScope.client)
  assert.equal(registry.refCount(key), 2)

  h1.release()
  h1.release()
  assert.equal(registry.refCount(key), 1)
  assert.equal(scheduled.length, 0)

  h2.release()
  assert.equal(registry.refCount(key), 0)
  assert.equal(scheduled.length, 1)
  assert.equal(scheduled[0].delay, 5000)
  assert.equal(h1.client.closedCount, 0)

  const h3 = registry.acquire(key, () => {
    throw new Error('should reuse during idle grace')
  })
  assert.equal(h3.client, h1.client)
  assert.equal(cleared.includes(scheduled[0].id), true)
  assert.equal(registry.refCount(key), 1)

  h3.release()
  assert.equal(scheduled.length, 2)
  scheduled[1].fn()
  assert.equal(h1.client.closedCount, 1)
  assert.equal(registry.has(key), false)

  const s1 = registry.createStandalone(() => createFakeClient('sse', '/events'))
  const s2 = registry.createStandalone(() => createFakeClient('sse', '/events'))
  assert.equal(s1.pooled, false)
  assert.notEqual(s1.client, s2.client)
  s1.release()
  assert.equal(s1.client.closedCount, 1)
  assert.equal(s2.client.closedCount, 0)

  otherScope.release()
  s2.release()
  registry.closeAll()
})

test('composeClient supports arbitrary combinations, open custom protocols, shared duplex and runtime hot-swap', async () => {
  const registry = new ClientRegistry({ idleReleaseMs: 0 })
  const httpOnly = composeClient({ command: createFakeClient('http', '/api') })
  assert.deepEqual(httpOnly.protocols(), { command: 'http' })
  assert.deepEqual(await httpOnly.send({ op: 'list' }), { via: 'http', payload: { op: 'list' } })
  httpOnly.close()

  const http1 = registry.acquire({ protocol: 'http', url: '/api', scope: 'main' }, () => createFakeClient('http', '/api'))
  const sse1 = registry.acquire({ protocol: 'sse', url: '/events', scope: 'main' }, () => createFakeClient('sse', '/events'))
  const tcpExtra = createFakeClient('tcp', 'tcp://bridge.local:9000')

  const composed = composeClient({
    command: http1,
    push: sse1,
    extras: { tcp: tcpExtra },
  })
  assert.deepEqual(composed.protocols(), { command: 'http', push: 'sse', tcp: 'tcp' })
  assert.equal(composed.slot('tcp'), tcpExtra)

  const received = []
  composed.onPush((msg) => received.push(msg))
  sse1.client.emitMessage({ from: 'sse', seq: 1 })

  const ws1 = registry.acquire({ protocol: 'ws', url: 'wss://example.test/ws', scope: 'main' }, () => createFakeClient('ws', 'wss://example.test/ws'))
  composed.setPush(ws1)
  assert.equal(sse1.client.closedCount, 1)
  sse1.client.emitMessage({ from: 'sse-stale', seq: 2 })
  ws1.client.emitMessage({ from: 'ws', seq: 3 })

  const wt1 = registry.acquire({ protocol: 'webtransport', url: 'https://example.test/wt', scope: 'main' }, () => createFakeClient('webtransport', 'https://example.test/wt'))
  composed.setPush(wt1)
  assert.equal(ws1.client.closedCount, 1)
  wt1.client.emitMessage({ from: 'wt', seq: 4 })
  assert.deepEqual(received, [
    { from: 'sse', seq: 1 },
    { from: 'ws', seq: 3 },
    { from: 'wt', seq: 4 },
  ])

  const http2 = registry.acquire({ protocol: 'http', url: '/api-v2', scope: 'main' }, () => createFakeClient('http', '/api-v2'))
  composed.setCommand(http2)
  assert.equal(http1.client.closedCount, 1)
  assert.deepEqual(await composed.send({ op: 'save' }), { via: 'http', payload: { op: 'save' } })
  composed.close()
  assert.equal(http2.client.closedCount, 1)
  assert.equal(wt1.client.closedCount, 1)
  assert.equal(tcpExtra.closedCount, 1)

  const sharedWs = createFakeClient('ws', 'wss://example.test/duplex')
  const duplex = composeClient({ command: sharedWs, push: sharedWs })
  duplex.setPush(undefined)
  assert.equal(sharedWs.closedCount, 0)
  duplex.close()
  assert.equal(sharedWs.closedCount, 1)
})
