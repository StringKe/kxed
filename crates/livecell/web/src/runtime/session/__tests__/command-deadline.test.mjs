import { expect, it } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import { KxedHooks } from '#runtime/behavior/hooks'
import { GetTransport } from '#runtime/transport/get'
import { HttpChannel } from '#runtime/transport/http'
import { WebSocketTransport } from '#runtime/transport/websocket'

class BrowserEvent {
  constructor(type, options = {}) {
    this.type = type
    this.detail = options.detail
  }
}

// 计时器与时钟一起受控：触发一个计时器时时钟前进它的 delay，命令剩余预算按这个时钟计算。
function bootWindow() {
  const timers = new Map()
  let sequence = 0
  let clock = 1_000_000
  performance.now = () => clock
  globalThis.CustomEvent = BrowserEvent
  globalThis.HTMLElement = class {}
  globalThis.document = { addEventListener() {}, visibilityState: 'visible' }
  globalThis.window = {
    location: { href: 'http://example.test/a' },
    addEventListener() {},
    dispatchEvent: () => true,
    setTimeout(callback, delay) {
      timers.set(++sequence, { callback, delay })
      return sequence
    },
    clearTimeout(id) {
      timers.delete(id)
    },
  }
  return {
    ids: () => [...timers.keys()],
    // 只取最近登记且仍有效的计时器：pump 每段只挂一个命令期限。
    latest() {
      const [id, timer] = [...timers].at(-1)
      timers.delete(id)
      return {
        delay: timer.delay,
        callback() {
          clock += timer.delay
          timer.callback()
        },
      }
    },
  }
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0))

function harness({ socketReady = false, commandTimeoutMs = 20000, commandTransport = 'http' } = {}) {
  const timers = bootWindow()
  const sent = []
  const transports = {
    websocketReady: () => socketReady,
    websocketSend: (message) => sent.push({ via: 'websocket', message }),
    websocketAbandon: () => sent.push({ via: 'abandon' }),
    post: (message) => sent.push({ via: 'post', message }),
    replayPost: (message) => sent.push({ via: 'replay', message }),
    query: (message) => sent.push({ via: 'query', message }),
    cancelPost() {},
    start() {},
    stop() {},
    websocketDegraded: () => false,
    capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024, ...(commandTimeoutMs ? { command_timeout_ms: commandTimeoutMs } : {}) } }),
  }
  const state = { page: 'page-a', revision: 0, commandTransport, read: () => true }
  const pump = new CommandPump(new KxedHooks(), transports, state, (item, id) => ({ ...item, event_id: id || 'e' + sent.length }))
  return { timers, sent, pump }
}

function command(preferredTransport, kind = 'event') {
  return { scope: 'page-a', target: 'save', payload: {}, kind, loading: null, replace: false, operation: 'batch', preferredTransport }
}

it('QUERY 超过首段 8s 不算失败，按服务端的命令预算继续等', async () => {
  const { timers, sent, pump } = harness()
  const pending = pump.enqueue(command('query', 'query'))
  const failure = expect(pending).rejects.toThrow(/timed out/)
  await flush()
  const first = timers.latest()
  expect(first.delay).toBe(8000)
  first.callback()
  // 默认 command_timeout 20s：等页锁与执行各 20s，加 2s 余量，减去已过的首段。
  const budget = timers.latest()
  expect(budget.delay).toBe(34000)
  expect(sent.length, 'QUERY 从不重放').toBe(1)
  budget.callback()
  await failure
})

it('POST 重放后继续等到服务端预算用完', async () => {
  const { timers, sent, pump } = harness()
  const failure = expect(pump.enqueue(command('post'))).rejects.toThrow(/timed out/)
  await flush()
  timers.latest().callback()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['post', 'replay'])
  const budget = timers.latest()
  expect(budget.delay).toBe(34000)
  budget.callback()
  await failure
})

it('服务端没有公布命令超时时，浏览器按固定的 8s 节奏判超时', async () => {
  const { timers, pump } = harness({ commandTimeoutMs: 0 })
  const failure = expect(pump.enqueue(command('query', 'query'))).rejects.toThrow(/timed out/)
  await flush()
  timers.latest().callback()
  await failure
})

it('WebSocket 命令收到回执后继续等服务端，不放弃连接', async () => {
  const { timers, sent, pump } = harness({ socketReady: true, commandTransport: 'websocket' })
  void pump.enqueue(command('auto')).catch(() => undefined)
  await flush()
  const eventId = sent[0].message.event_id
  pump.acknowledged(eventId)
  const budget = timers.latest()
  expect(budget.delay).toBe(42000)
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket'])
  // 确认之后过了服务端预算仍无回执：socket 在确认后才断，改走 POST 由服务端按 event_id 去重。
  budget.callback()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket', 'abandon', 'post'])
  expect(sent[2].message.event_id).toBe(eventId)
})

it('WebSocket 命令 8s 内没有回执时按半开连接处理，改走 POST', async () => {
  const { timers, sent, pump } = harness({ socketReady: true, commandTransport: 'websocket' })
  void pump.enqueue(command('auto')).catch(() => undefined)
  await flush()
  const first = timers.latest()
  expect(first.delay).toBe(8000)
  first.callback()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket', 'abandon', 'post'])
})

it('WebSocket 命令在 7.9s 断连时，首段 POST 仍有完整时长并重放一次', async () => {
  const { timers, sent, pump } = harness({ socketReady: true, commandTimeoutMs: 0, commandTransport: 'websocket' })
  const failure = expect(pump.enqueue(command('auto'))).rejects.toThrow(/timed out/)
  await flush()
  const [websocketSegment] = timers.ids()
  pump.transportDisconnected()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket', 'post'])
  expect(timers.ids().includes(websocketSegment), 'WebSocket 段的计时器不能提前截断 POST 段').toBe(false)
  const postSegment = timers.latest()
  expect(postSegment.delay).toBe(8000)
  postSegment.callback()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket', 'post', 'replay'])
  timers.latest().callback()
  await failure
})

it('握手时要求服务端发送接收回执', () => {
  const { sent, pump } = harness({ socketReady: true })
  pump.connection.opened()
  expect(sent[0].message.kind).toBe('connect')
  expect(sent[0].message.payload).toStrictEqual({ ack: true, region_patch: true })
})

it('ack 帧交给连接生命周期处理，不进响应解码', () => {
  bootWindow()
  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    constructor() {
      this.readyState = 0
      this.listeners = new Map()
      FakeWebSocket.socket = this
    }
    addEventListener(name, handler) {
      this.listeners.set(name, handler)
    }
    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }
  globalThis.WebSocket = FakeWebSocket
  const received = []
  const acknowledged = []
  const transport = new WebSocketTransport(
    () => '/_livecell',
    (value) => received.push(value),
    { opened() {}, disconnected() {}, malformed: (error) => received.push(error), exhausted() {}, acknowledged: (id) => acknowledged.push(id) },
    () => 0,
  )
  transport.start()
  FakeWebSocket.socket.listeners.get('message')({ data: JSON.stringify({ $kxed: 'ack', id: 'e-1' }) })
  expect(acknowledged).toStrictEqual(['e-1'])
  expect(received).toStrictEqual([])
})

it('capabilities 里合法的命令超时保留，格式错误的忽略', async () => {
  for (const [published, expected] of [
    [20000, 20000],
    ['20s', undefined],
    [undefined, undefined],
  ]) {
    globalThis.window = { setTimeout, clearTimeout }
    globalThis.fetch = async () => ({ ok: true, json: async () => ({ protocol: 1, transport: ['get'], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024, command_timeout_ms: published } }) })
    const capabilities = await new GetTransport(new HttpChannel(() => '/_livecell')).capabilities()
    expect(capabilities.limits.command_timeout_ms).toBe(expected)
    expect(capabilities.limits.operations).toBe(8)
  }
})
