import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { WebSocketTransport } from '../../src/transports/websocket.ts'

test('websocket transport owns reconnect and framing', () => {
  const timers = []
  const received = []
  const malformed = []
  let opened = 0
  let disconnected = 0

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances = []

    constructor(url) {
      this.url = url
      this.readyState = 0
      this.listeners = new Map()
      this.sent = []
      FakeWebSocket.instances.push(this)
    }

    addEventListener(name, handler) {
      this.listeners.set(name, handler)
    }

    emit(name, detail = {}) {
      this.listeners.get(name)?.(detail)
    }

    send(frame) {
      this.sent.push(JSON.parse(frame))
    }

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  globalThis.WebSocket = FakeWebSocket
  globalThis.window = {
    location: { href: 'https://example.test/page' },
    addEventListener() {},
    setTimeout(callback, delay) {
      timers.push({ callback, delay })
      return timers.length
    },
    clearTimeout() {},
  }
  globalThis.document = {
    visibilityState: 'visible',
    addEventListener() {},
  }

  const transport = new WebSocketTransport(
    () => '/_livecell',
    (message) => received.push(message),
    {
      opened: () => (opened += 1),
      disconnected: () => (disconnected += 1),
      malformed: (error) => malformed.push(error),
    },
  )

  transport.start()
  const first = FakeWebSocket.instances[0]
  assert.equal(String(first.url), 'wss://example.test/_livecell')
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  assert.equal(opened, 1)
  assert.equal(transport.currentState(), 'handshaking')
  assert.equal(transport.ready(), false)
  assert.equal(transport.send({ kind: 'event', event_id: 'blocked' }), false)
  assert.equal(transport.send({ kind: 'remount', event_id: 'blocked' }), false)
  assert.equal(transport.send({ kind: 'connect', event_id: 'connect' }), true)
  assert.equal(transport.markReady(), true)
  assert.equal(transport.currentState(), 'ready')
  assert.equal(transport.send({ kind: 'event', event_id: 'one' }), true)
  assert.deepEqual(first.sent, [
    { kind: 'connect', event_id: 'connect' },
    { kind: 'event', event_id: 'one' },
  ])
  first.emit('message', { data: '{"version":1}' })
  first.emit('message', { data: '{' })
  assert.deepEqual(received, [{ version: 1 }])
  assert.equal(malformed.length, 1)

  first.emit('close')
  assert.equal(disconnected, 1)
  assert.equal(transport.currentState(), 'backoff')
  // 建连与握手期限计时器（10s）之外只有一条重连退避。
  const backoffs = timers.filter((timer) => timer.delay !== 10000)
  assert.equal(backoffs.length, 1)
  backoffs[0].callback()
  assert.equal(FakeWebSocket.instances.length, 2)

  transport.stop()
  assert.equal(transport.currentState(), 'stopped')
})
