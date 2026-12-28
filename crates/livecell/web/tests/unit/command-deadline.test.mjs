import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { CommandPump } from '../../src/client/command-pump.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { GetTransport } from '../../src/transports/get.ts'
import { HttpChannel } from '../../src/transports/http.ts'
import { WebSocketTransport } from '../../src/transports/websocket.ts'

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

test('a QUERY waits for the server command budget instead of failing at the first 8s segment', async () => {
  const { timers, sent, pump } = harness()
  const pending = pump.enqueue(command('query', 'query'))
  const failure = assert.rejects(pending, /timed out/)
  await flush()
  const first = timers.latest()
  assert.equal(first.delay, 8000)
  first.callback()
  // 默认 command_timeout 20s：等页锁与执行各 20s，加 2s 余量，减去已过的首段。
  const budget = timers.latest()
  assert.equal(budget.delay, 34000)
  assert.equal(sent.length, 1, 'a QUERY is never replayed')
  budget.callback()
  await failure
})

test('a replayed POST keeps waiting until the server budget runs out', async () => {
  const { timers, sent, pump } = harness()
  const failure = assert.rejects(pump.enqueue(command('post')), /timed out/)
  await flush()
  timers.latest().callback()
  assert.deepEqual(
    sent.map((entry) => entry.via),
    ['post', 'replay'],
  )
  const budget = timers.latest()
  assert.equal(budget.delay, 34000)
  budget.callback()
  await failure
})

test('without a published command timeout the browser keeps the fixed 8s cadence', async () => {
  const { timers, pump } = harness({ commandTimeoutMs: 0 })
  const failure = assert.rejects(pump.enqueue(command('query', 'query')), /timed out/)
  await flush()
  timers.latest().callback()
  await failure
})

test('an acknowledged WebSocket command waits for the server instead of abandoning the socket', async () => {
  const { timers, sent, pump } = harness({ socketReady: true, commandTransport: 'websocket' })
  void pump.enqueue(command('auto')).catch(() => undefined)
  await flush()
  const eventId = sent[0].message.event_id
  pump.acknowledged(eventId)
  const budget = timers.latest()
  assert.equal(budget.delay, 42000)
  assert.deepEqual(
    sent.map((entry) => entry.via),
    ['websocket'],
  )
  // 确认之后过了服务端预算仍无回执：socket 在确认后才断，改走 POST 由服务端按 event_id 去重。
  budget.callback()
  assert.deepEqual(
    sent.map((entry) => entry.via),
    ['websocket', 'abandon', 'post'],
  )
  assert.equal(sent[2].message.event_id, eventId)
})

test('an unacknowledged WebSocket command is treated as a half-open socket after 8s', async () => {
  const { timers, sent, pump } = harness({ socketReady: true, commandTransport: 'websocket' })
  void pump.enqueue(command('auto')).catch(() => undefined)
  await flush()
  const first = timers.latest()
  assert.equal(first.delay, 8000)
  first.callback()
  assert.deepEqual(
    sent.map((entry) => entry.via),
    ['websocket', 'abandon', 'post'],
  )
})

test('a WebSocket command that disconnects at 7.9s still gets a full first POST segment and one replay', async () => {
  const { timers, sent, pump } = harness({ socketReady: true, commandTimeoutMs: 0, commandTransport: 'websocket' })
  const failure = assert.rejects(pump.enqueue(command('auto')), /timed out/)
  await flush()
  const [websocketSegment] = timers.ids()
  pump.transportDisconnected()
  assert.deepEqual(
    sent.map((entry) => entry.via),
    ['websocket', 'post'],
  )
  assert.equal(timers.ids().includes(websocketSegment), false, 'the WebSocket segment must not cut the POST segment short')
  const postSegment = timers.latest()
  assert.equal(postSegment.delay, 8000)
  postSegment.callback()
  assert.deepEqual(
    sent.map((entry) => entry.via),
    ['websocket', 'post', 'replay'],
  )
  timers.latest().callback()
  await failure
})

test('the handshake asks for receipt acknowledgements', () => {
  const { sent, pump } = harness({ socketReady: true })
  pump.transportOpened()
  assert.equal(sent[0].message.kind, 'connect')
  assert.deepEqual(sent[0].message.payload, { ack: true, region_patch: true })
})

test('an ack frame reaches the lifecycle and never the response decoder', () => {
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
  assert.deepEqual(acknowledged, ['e-1'])
  assert.deepEqual(received, [])
})

test('capabilities keep a valid command timeout and ignore a malformed one', async () => {
  for (const [published, expected] of [
    [20000, 20000],
    ['20s', undefined],
    [undefined, undefined],
  ]) {
    globalThis.window = { setTimeout, clearTimeout }
    globalThis.fetch = async () => ({ ok: true, json: async () => ({ protocol: 1, transport: ['get'], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024, command_timeout_ms: published } }) })
    const capabilities = await new GetTransport(new HttpChannel(() => '/_livecell')).capabilities()
    assert.equal(capabilities.limits.command_timeout_ms, expected)
    assert.equal(capabilities.limits.operations, 8)
  }
})
