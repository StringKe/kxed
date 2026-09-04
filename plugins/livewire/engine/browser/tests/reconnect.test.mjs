import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { WebSocketTransport } from '../transports/websocket.ts'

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
    () => '/_livewire',
    () => {},
    {
      opened: () => (events.opened += 1),
      disconnected: () => (events.disconnected += 1),
      malformed: (error) => events.malformed.push(error),
      exhausted: (attempts) => events.exhausted.push(attempts),
    },
    jitter,
  )

  // 关闭当前 socket 触发一次退避调度，返回记录到的 delay。
  const closeOnce = () => {
    const before = scheduled.length
    FakeWebSocket.instances.at(-1).emit('close')
    assert.equal(scheduled.length, before + 1)
    return scheduled.at(-1).delay
  }

  const fireBackoff = () => {
    const entry = scheduled.pop()
    entry.callback()
  }

  return { transport, scheduled, windowListeners, documentListeners, events, FakeWebSocket, closeOnce, fireBackoff }
}

test('reconnect backoff grows exponentially with jitter bounds and a hard base cap', () => {
  const low = harness(() => 0)
  low.transport.start()
  const delays = []
  for (let attempt = 0; attempt < 8; attempt += 1) {
    delays.push(low.closeOnce())
    low.fireBackoff()
  }
  assert.deepEqual(delays, [188, 375, 750, 1500, 3000, 6000, 12000, 22500])
  low.transport.stop()

  const high = harness(() => 1)
  high.transport.start()
  assert.equal(high.closeOnce(), 313)
  high.transport.stop()
})

test('reconnect gives up into http-only mode and keeps retrying from a shorter backoff', () => {
  const { transport, events, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 0)
  transport.start()
  for (let attempt = 0; attempt < 8; attempt += 1) {
    closeOnce()
    fireBackoff()
  }
  assert.deepEqual(events.exhausted, [])
  // 第 9 次失败触发 exhausted：只降级为 HTTP-only，attempt 重置为上限的一半，退避从 4s 档继续。
  assert.equal(closeOnce(), 3000)
  assert.deepEqual(events.exhausted, [8])
  assert.equal(transport.currentState(), 'backoff')
  fireBackoff()
  assert.equal(FakeWebSocket.instances.length, 10)
  assert.equal(closeOnce(), 6000)
  transport.stop()
})

test('online and visibility reset the backoff and reconnect immediately', () => {
  const { transport, scheduled, windowListeners, documentListeners, FakeWebSocket, closeOnce } = harness(() => 0)
  transport.start()
  closeOnce()
  assert.equal(scheduled.length, 1)
  windowListeners.get('online')?.()
  assert.equal(scheduled.length, 0)
  assert.equal(FakeWebSocket.instances.length, 2)
  assert.equal(transport.currentState(), 'connecting')

  closeOnce()
  documentListeners.get('visibilitychange')?.()
  assert.equal(scheduled.length, 0)
  assert.equal(FakeWebSocket.instances.length, 3)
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
