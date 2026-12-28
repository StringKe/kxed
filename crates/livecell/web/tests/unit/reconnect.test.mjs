import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { WebSocketTransport } from '../../src/transports/websocket.ts'

function harness(jitter) {
  const scheduled = []
  const windowListeners = new Map()
  const documentListeners = new Map()
  const events = { opened: 0, disconnected: 0, malformed: [], exhausted: [] }

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances = []

    constructor() {
      this.readyState = 0
      this.listeners = new Map()
      this.sent = []
      FakeWebSocket.instances.push(this)
    }

    addEventListener(name, handler) {
      this.listeners.set(name, handler)
    }

    emit(name) {
      this.listeners.get(name)?.({})
    }

    send() {}

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  globalThis.WebSocket = FakeWebSocket
  globalThis.window = {
    location: { href: 'https://example.test/page' },
    addEventListener: (name, handler) => windowListeners.set(name, handler),
    setTimeout: (callback, delay) => {
      const entry = { callback, delay, id: scheduled.length + 1 }
      scheduled.push(entry)
      return entry.id
    },
    clearTimeout: (id) => {
      const index = scheduled.findIndex((entry) => entry.id === id)
      if (index >= 0) scheduled.splice(index, 1)
    },
  }
  globalThis.document = {
    visibilityState: 'visible',
    addEventListener: (name, handler) => documentListeners.set(name, handler),
  }

  const transport = new WebSocketTransport(
    () => '/_livecell',
    () => {},
    {
      opened: () => (events.opened += 1),
      disconnected: () => (events.disconnected += 1),
      malformed: (error) => events.malformed.push(error),
      exhausted: (attempts) => events.exhausted.push(attempts),
    },
    jitter,
  )

  // 建连与握手期限的计时器与退避共用 setTimeout，这里只看非期限的那一个。
  const backoffs = () => scheduled.filter((entry) => entry.delay !== HANDSHAKE_TIMEOUT_MS)

  // 关闭当前 socket 触发一次退避调度，返回记录到的 delay。
  const closeOnce = () => {
    const before = backoffs().length
    FakeWebSocket.instances.at(-1).emit('close')
    assert.equal(backoffs().length, before + 1)
    return backoffs().at(-1).delay
  }

  const fireBackoff = () => {
    const entry = backoffs().at(-1)
    scheduled.splice(scheduled.indexOf(entry), 1)
    entry.callback()
  }

  return { transport, scheduled, backoffs, windowListeners, documentListeners, events, FakeWebSocket, closeOnce, fireBackoff }
}

const HANDSHAKE_TIMEOUT_MS = 10000

test('reconnect backoff uses full jitter under an exponential base with a hard cap', () => {
  const high = harness(() => 1)
  high.transport.start()
  const delays = []
  for (let attempt = 0; attempt < 8; attempt += 1) {
    delays.push(high.closeOnce())
    high.fireBackoff()
  }
  assert.deepEqual(delays, [250, 500, 1000, 2000, 4000, 8000, 16000, 30000])
  high.transport.stop()

  const low = harness(() => 0)
  low.transport.start()
  assert.equal(low.closeOnce(), 0)
  low.transport.stop()

  const middle = harness(() => 0.5)
  middle.transport.start()
  assert.equal(middle.closeOnce(), 125)
  middle.transport.stop()
})

test('reconnect gives up into http-only mode and keeps retrying from a shorter backoff', () => {
  const { transport, events, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 1)
  transport.start()
  for (let attempt = 0; attempt < 8; attempt += 1) {
    closeOnce()
    fireBackoff()
  }
  assert.deepEqual(events.exhausted, [])
  // 第 9 次失败触发 exhausted：只降级为 HTTP-only，attempt 重置为上限的一半，退避从 4s 档继续。
  assert.equal(closeOnce(), 4000)
  assert.deepEqual(events.exhausted, [8])
  assert.equal(transport.currentState(), 'backoff')
  fireBackoff()
  assert.equal(FakeWebSocket.instances.length, 10)
  assert.equal(closeOnce(), 8000)
  transport.stop()
})

test('online and visibility reset the backoff and reconnect after a spread of up to one second', () => {
  const { transport, backoffs, windowListeners, documentListeners, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 0.5)
  transport.start()
  closeOnce()
  assert.equal(backoffs().length, 1)
  windowListeners.get('online')?.()
  assert.deepEqual(
    backoffs().map((entry) => entry.delay),
    [500],
  )
  assert.equal(FakeWebSocket.instances.length, 1)
  fireBackoff()
  assert.equal(FakeWebSocket.instances.length, 2)
  assert.equal(transport.currentState(), 'connecting')

  closeOnce()
  documentListeners.get('visibilitychange')?.()
  assert.deepEqual(
    backoffs().map((entry) => entry.delay),
    [500],
  )
  fireBackoff()
  assert.equal(FakeWebSocket.instances.length, 3)
  transport.stop()
})

test('the first interaction after degrading probes the websocket without a spread', () => {
  const { transport, backoffs, documentListeners, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 1)
  transport.start()
  for (let attempt = 0; attempt < 9; attempt += 1) {
    closeOnce()
    if (attempt < 8) fireBackoff()
  }
  assert.equal(transport.isDegraded(), true)
  documentListeners.get('pointerdown')?.()
  assert.equal(backoffs().length, 0)
  assert.equal(FakeWebSocket.instances.length, 10)
  transport.stop()
})

test('a socket that never opens or never answers the handshake is abandoned at the deadline', () => {
  const { transport, scheduled, events, FakeWebSocket } = harness(() => 1)
  transport.start()
  const deadline = () => scheduled.find((entry) => entry.delay === HANDSHAKE_TIMEOUT_MS)
  const fireDeadline = () => {
    const entry = deadline()
    scheduled.splice(scheduled.indexOf(entry), 1)
    entry.callback()
  }
  fireDeadline()
  assert.equal(FakeWebSocket.instances[0].readyState, FakeWebSocket.CLOSING)
  assert.equal(events.disconnected, 1)
  assert.equal(transport.currentState(), 'backoff')

  transport.stop()
  transport.start()
  const socket = FakeWebSocket.instances.at(-1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  assert.equal(deadline(), undefined, 'open clears the connecting deadline')
  assert.equal(transport.send({ kind: 'connect', event_id: 'connect' }), true)
  fireDeadline()
  assert.equal(socket.readyState, FakeWebSocket.CLOSING)
  assert.equal(events.disconnected, 2)
  transport.stop()
})

test('remount never rides the websocket even when ready', () => {
  const { transport, FakeWebSocket } = harness(() => 0)
  transport.start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  assert.equal(transport.send({ kind: 'connect', event_id: 'connect' }), true)
  assert.equal(transport.markReady(), true)
  assert.equal(transport.send({ kind: 'event', event_id: 'one' }), true)
  assert.equal(transport.send({ kind: 'remount', event_id: 'two' }), false)
  transport.stop()
})
