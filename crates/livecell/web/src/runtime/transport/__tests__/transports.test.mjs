import { expect, it } from 'vite-plus/test'
import { WebSocketTransport } from '../websocket'

it('websocket 传输层自己负责重连与分帧', () => {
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
  expect(String(first.url)).toBe('wss://example.test/_livecell')
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  expect(opened).toBe(1)
  expect(transport.currentState()).toBe('handshaking')
  expect(transport.ready()).toBe(false)
  expect(transport.send({ kind: 'event', event_id: 'blocked' })).toBe(false)
  expect(transport.send({ kind: 'remount', event_id: 'blocked' })).toBe(false)
  expect(transport.send({ kind: 'connect', event_id: 'connect' })).toBe(true)
  expect(transport.markReady()).toBe(true)
  expect(transport.currentState()).toBe('ready')
  expect(transport.send({ kind: 'event', event_id: 'one' })).toBe(true)
  expect(first.sent).toStrictEqual([
    { kind: 'connect', event_id: 'connect' },
    { kind: 'event', event_id: 'one' },
  ])
  first.emit('message', { data: '{"version":1}' })
  first.emit('message', { data: '{' })
  expect(received).toStrictEqual([{ version: 1 }])
  expect(malformed.length).toBe(1)

  first.emit('close')
  expect(disconnected).toBe(1)
  expect(transport.currentState()).toBe('backoff')
  // 建连与握手期限计时器（10s）之外只有一条重连退避。
  const backoffs = timers.filter((timer) => timer.delay !== 10000)
  expect(backoffs.length).toBe(1)
  backoffs[0].callback()
  expect(FakeWebSocket.instances.length).toBe(2)

  transport.stop()
  expect(transport.currentState()).toBe('stopped')
})
