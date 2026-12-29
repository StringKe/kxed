import { expect, it } from 'vite-plus/test'
import { ClientRegistry, composeClient, type ClientState, type CommandTransportClient } from '../index'

function createFakeClient(protocol: string, url: string) {
  let state: ClientState = 'open'
  let closedCount = 0
  const sent: unknown[] = []
  const msgListeners = new Set<(payload: unknown) => void>()
  const stateListeners = new Set<(state: ClientState) => void>()
  const send = async (payload: unknown) => {
    sent.push(payload)
    return { via: protocol, payload }
  }
  return {
    protocol,
    url,
    sent,
    get closedCount() {
      return closedCount
    },
    state: () => state,
    onState(fn: (state: ClientState) => void) {
      stateListeners.add(fn)
      return () => stateListeners.delete(fn)
    },
    connect() {
      state = 'open'
    },
    onMessage(fn: (payload: unknown) => void) {
      msgListeners.add(fn)
      return () => msgListeners.delete(fn)
    },
    emitMessage(payload: unknown) {
      for (const fn of msgListeners) fn(payload)
    },
    // 接口的 send 由调用方指定返回类型，回声值只能按接口声明交出去。
    send: send as CommandTransportClient['send'],
    close() {
      closedCount += 1
      state = 'closed'
      for (const fn of stateListeners) fn('closed')
    },
  }
}

it('ClientRegistry 按 protocol、url、scope 复用客户端，空闲 5000ms 后才关闭，独立客户端互不共享', () => {
  const scheduled: { id: number; fn: () => void; delay: number; active: boolean }[] = []
  const cleared: unknown[] = []
  const registry = new ClientRegistry({
    setTimeout: ((fn: () => void, delay: number) => {
      const id = scheduled.length + 1
      scheduled.push({ id, fn, delay, active: true })
      return id
    }) as typeof setTimeout,
    clearTimeout: (id: unknown) => {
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

  expect(created).toBe(1)
  expect(h1.client).toBe(h2.client)
  expect(h1.client).not.toBe(otherScope.client)
  expect(registry.refCount(key)).toBe(2)

  h1.release()
  h1.release()
  expect(registry.refCount(key)).toBe(1)
  expect(scheduled.length).toBe(0)

  h2.release()
  expect(registry.refCount(key)).toBe(0)
  expect(scheduled.length).toBe(1)
  expect(scheduled[0].delay).toBe(5000)
  expect(h1.client.closedCount).toBe(0)

  const h3 = registry.acquire(key, () => {
    throw new Error('should reuse during idle grace')
  })
  expect(h3.client).toBe(h1.client)
  expect(cleared.includes(scheduled[0].id)).toBe(true)
  expect(registry.refCount(key)).toBe(1)

  h3.release()
  expect(scheduled.length).toBe(2)
  scheduled[1].fn()
  expect(h1.client.closedCount).toBe(1)
  expect(registry.has(key)).toBe(false)

  const s1 = registry.createStandalone(() => createFakeClient('sse', '/events'))
  const s2 = registry.createStandalone(() => createFakeClient('sse', '/events'))
  expect(s1.pooled).toBe(false)
  expect(s1.client).not.toBe(s2.client)
  s1.release()
  expect(s1.client.closedCount).toBe(1)
  expect(s2.client.closedCount).toBe(0)

  otherScope.release()
  s2.release()
  registry.closeAll()
})

it('composeClient 支持任意槽位组合、自定义协议、共用一个双工客户端与运行时换客户端', async () => {
  const registry = new ClientRegistry({ idleReleaseMs: 0 })
  const httpOnly = composeClient({ command: createFakeClient('http', '/api') })
  expect(httpOnly.protocols()).toStrictEqual({ command: 'http' })
  expect(await httpOnly.send({ op: 'list' })).toStrictEqual({ via: 'http', payload: { op: 'list' } })
  httpOnly.close()

  const http1 = registry.acquire({ protocol: 'http', url: '/api', scope: 'main' }, () => createFakeClient('http', '/api'))
  const sse1 = registry.acquire({ protocol: 'sse', url: '/events', scope: 'main' }, () => createFakeClient('sse', '/events'))
  const tcpExtra = createFakeClient('tcp', 'tcp://bridge.local:9000')

  const composed = composeClient({
    command: http1,
    push: sse1,
    extras: { tcp: tcpExtra },
  })
  expect(composed.protocols()).toStrictEqual({ command: 'http', push: 'sse', tcp: 'tcp' })
  expect(composed.slot('tcp')).toBe(tcpExtra)

  const received: unknown[] = []
  composed.onPush((msg) => received.push(msg))
  sse1.client.emitMessage({ from: 'sse', seq: 1 })

  const ws1 = registry.acquire({ protocol: 'ws', url: 'wss://example.test/ws', scope: 'main' }, () => createFakeClient('ws', 'wss://example.test/ws'))
  composed.setPush(ws1)
  expect(sse1.client.closedCount).toBe(1)
  sse1.client.emitMessage({ from: 'sse-stale', seq: 2 })
  ws1.client.emitMessage({ from: 'ws', seq: 3 })

  const wt1 = registry.acquire({ protocol: 'webtransport', url: 'https://example.test/wt', scope: 'main' }, () => createFakeClient('webtransport', 'https://example.test/wt'))
  composed.setPush(wt1)
  expect(ws1.client.closedCount).toBe(1)
  wt1.client.emitMessage({ from: 'wt', seq: 4 })
  expect(received).toStrictEqual([
    { from: 'sse', seq: 1 },
    { from: 'ws', seq: 3 },
    { from: 'wt', seq: 4 },
  ])

  const http2 = registry.acquire({ protocol: 'http', url: '/api-v2', scope: 'main' }, () => createFakeClient('http', '/api-v2'))
  composed.setCommand(http2)
  expect(http1.client.closedCount).toBe(1)
  expect(await composed.send({ op: 'save' })).toStrictEqual({ via: 'http', payload: { op: 'save' } })
  composed.close()
  expect(http2.client.closedCount).toBe(1)
  expect(wt1.client.closedCount).toBe(1)
  expect(tcpExtra.closedCount).toBe(1)

  const sharedWs = createFakeClient('ws', 'wss://example.test/duplex')
  const duplex = composeClient({ command: sharedWs, push: sharedWs })
  duplex.setPush(undefined)
  expect(sharedWs.closedCount).toBe(0)
  duplex.close()
  expect(sharedWs.closedCount).toBe(1)
})
