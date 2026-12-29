import type { WireMessage } from '#runtime/protocol/index'
import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { WebSocketTransport, type WebSocketLifecycle } from '../websocket'

const frame = (kind: WireMessage['kind'], eventId: string) => fake<WireMessage>({ kind, event_id: eventId })

it('websocket 传输层自己负责重连与分帧', () => {
  const timers: { callback: () => void; delay: number }[] = []
  const received: unknown[] = []
  const malformed: unknown[] = []
  let opened = 0
  let disconnected = 0

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances: FakeWebSocket[] = []

    url: URL
    readyState = 0
    listeners = new Map<string, (event: object) => void>()
    sent: unknown[] = []

    constructor(url: URL) {
      this.url = url
      FakeWebSocket.instances.push(this)
    }

    addEventListener(name: string, handler: (event: object) => void) {
      this.listeners.set(name, handler)
    }

    emit(name: string, detail = {}) {
      this.listeners.get(name)?.(detail)
    }

    send(data: string) {
      this.sent.push(JSON.parse(data))
    }

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal('window', {
    location: { href: 'https://example.test/page' },
    addEventListener() {},
    setTimeout(callback: () => void, delay: number) {
      timers.push({ callback, delay })
      return timers.length
    },
    clearTimeout() {},
  })
  vi.stubGlobal('document', {
    visibilityState: 'visible',
    addEventListener() {},
  })

  const transport = new WebSocketTransport(
    () => '/_livecell',
    (message) => void received.push(message),
    fake<WebSocketLifecycle>({
      opened: () => (opened += 1),
      disconnected: () => (disconnected += 1),
      malformed: (error: unknown) => malformed.push(error),
    }),
  )

  transport.start()
  const first = defined(FakeWebSocket.instances[0], '第一个 socket')
  expect(String(first.url)).toBe('wss://example.test/_livecell')
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  expect(opened).toBe(1)
  expect(transport.currentState()).toBe('handshaking')
  expect(transport.ready()).toBe(false)
  expect(transport.send(frame('event', 'blocked'))).toBe(false)
  expect(transport.send(frame('remount', 'blocked'))).toBe(false)
  expect(transport.send(frame('connect', 'connect'))).toBe(true)
  expect(transport.markReady()).toBe(true)
  expect(transport.currentState()).toBe('ready')
  expect(transport.send(frame('event', 'one'))).toBe(true)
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
  defined(backoffs[0], '重连退避').callback()
  expect(FakeWebSocket.instances.length).toBe(2)

  transport.stop()
  expect(transport.currentState()).toBe('stopped')
})
