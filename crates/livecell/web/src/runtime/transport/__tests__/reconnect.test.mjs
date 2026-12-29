import { expect, it } from 'vite-plus/test'
import { WebSocketTransport } from '../websocket'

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
    expect(backoffs().length).toBe(before + 1)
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

it('重连退避按指数上限做全抖动，并有硬上限', () => {
  const high = harness(() => 1)
  high.transport.start()
  const delays = []
  for (let attempt = 0; attempt < 8; attempt += 1) {
    delays.push(high.closeOnce())
    high.fireBackoff()
  }
  expect(delays).toStrictEqual([250, 500, 1000, 2000, 4000, 8000, 16000, 30000])
  high.transport.stop()

  const low = harness(() => 0)
  low.transport.start()
  expect(low.closeOnce()).toBe(0)
  low.transport.stop()

  const middle = harness(() => 0.5)
  middle.transport.start()
  expect(middle.closeOnce()).toBe(125)
  middle.transport.stop()
})

it('重连放弃后降级为 HTTP-only，并从更短的退避继续重试', () => {
  const { transport, events, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 1)
  transport.start()
  for (let attempt = 0; attempt < 8; attempt += 1) {
    closeOnce()
    fireBackoff()
  }
  expect(events.exhausted).toStrictEqual([])
  // 第 9 次失败触发 exhausted：只降级为 HTTP-only，attempt 重置为上限的一半，退避从 4s 档继续。
  expect(closeOnce()).toBe(4000)
  expect(events.exhausted).toStrictEqual([8])
  expect(transport.currentState()).toBe('backoff')
  fireBackoff()
  expect(FakeWebSocket.instances.length).toBe(10)
  expect(closeOnce()).toBe(8000)
  transport.stop()
})

it('online 与可见性变化时重置退避，在最多一秒的打散后重连', () => {
  const { transport, backoffs, windowListeners, documentListeners, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 0.5)
  transport.start()
  closeOnce()
  expect(backoffs().length).toBe(1)
  windowListeners.get('online')?.()
  expect(backoffs().map((entry) => entry.delay)).toStrictEqual([500])
  expect(FakeWebSocket.instances.length).toBe(1)
  fireBackoff()
  expect(FakeWebSocket.instances.length).toBe(2)
  expect(transport.currentState()).toBe('connecting')

  closeOnce()
  documentListeners.get('visibilitychange')?.()
  expect(backoffs().map((entry) => entry.delay)).toStrictEqual([500])
  fireBackoff()
  expect(FakeWebSocket.instances.length).toBe(3)
  transport.stop()
})

it('降级后第一次交互不做打散，直接探测 websocket', () => {
  const { transport, backoffs, documentListeners, FakeWebSocket, closeOnce, fireBackoff } = harness(() => 1)
  transport.start()
  for (let attempt = 0; attempt < 9; attempt += 1) {
    closeOnce()
    if (attempt < 8) fireBackoff()
  }
  expect(transport.isDegraded()).toBe(true)
  documentListeners.get('pointerdown')?.()
  expect(backoffs().length).toBe(0)
  expect(FakeWebSocket.instances.length).toBe(10)
  transport.stop()
})

it('socket 一直没打开或一直没回握手时，到期限放弃', () => {
  const { transport, scheduled, events, FakeWebSocket } = harness(() => 1)
  transport.start()
  const deadline = () => scheduled.find((entry) => entry.delay === HANDSHAKE_TIMEOUT_MS)
  const fireDeadline = () => {
    const entry = deadline()
    scheduled.splice(scheduled.indexOf(entry), 1)
    entry.callback()
  }
  fireDeadline()
  expect(FakeWebSocket.instances[0].readyState).toBe(FakeWebSocket.CLOSING)
  expect(events.disconnected).toBe(1)
  expect(transport.currentState()).toBe('backoff')

  transport.stop()
  transport.start()
  const socket = FakeWebSocket.instances.at(-1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(deadline(), 'open 清除建连期限').toBe(undefined)
  expect(transport.send({ kind: 'connect', event_id: 'connect' })).toBe(true)
  fireDeadline()
  expect(socket.readyState).toBe(FakeWebSocket.CLOSING)
  expect(events.disconnected).toBe(2)
  transport.stop()
})

it('即使 websocket 已就绪，remount 也不走 websocket', () => {
  const { transport, FakeWebSocket } = harness(() => 0)
  transport.start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(transport.send({ kind: 'connect', event_id: 'connect' })).toBe(true)
  expect(transport.markReady()).toBe(true)
  expect(transport.send({ kind: 'event', event_id: 'one' })).toBe(true)
  expect(transport.send({ kind: 'remount', event_id: 'two' })).toBe(false)
  transport.stop()
})
