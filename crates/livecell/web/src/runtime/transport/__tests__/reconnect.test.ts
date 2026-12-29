import type { WireMessage } from '#runtime/protocol/index'
import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { WebSocketTransport } from '../websocket'

function harness(jitter: () => number) {
  const scheduled: { callback: () => void; delay: number; id: number }[] = []
  const windowListeners = new Map<string, () => void>()
  const documentListeners = new Map<string, () => void>()
  const malformed: unknown[] = []
  const exhausted: number[] = []
  const events = { opened: 0, disconnected: 0, malformed, exhausted }

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances: FakeWebSocket[] = []

    readyState = 0
    listeners = new Map<string, (event: object) => void>()
    sent: unknown[] = []

    constructor() {
      FakeWebSocket.instances.push(this)
    }

    addEventListener(name: string, handler: (event: object) => void) {
      this.listeners.set(name, handler)
    }

    emit(name: string) {
      this.listeners.get(name)?.({})
    }

    send() {}

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal('window', {
    location: { href: 'https://example.test/page' },
    addEventListener: (name: string, handler: () => void) => windowListeners.set(name, handler),
    setTimeout: (callback: () => void, delay: number) => {
      const entry = { callback, delay, id: scheduled.length + 1 }
      scheduled.push(entry)
      return entry.id
    },
    clearTimeout: (id: number) => {
      const index = scheduled.findIndex((entry) => entry.id === id)
      if (index >= 0) scheduled.splice(index, 1)
    },
  })
  vi.stubGlobal('document', {
    visibilityState: 'visible',
    addEventListener: (name: string, handler: () => void) => documentListeners.set(name, handler),
  })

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
    defined(FakeWebSocket.instances.at(-1), '当前 socket').emit('close')
    expect(backoffs().length).toBe(before + 1)
    return defined(backoffs().at(-1), '退避计时器').delay
  }

  const fireBackoff = () => {
    const entry = defined(backoffs().at(-1), '退避计时器')
    scheduled.splice(scheduled.indexOf(entry), 1)
    entry.callback()
  }

  return { transport, scheduled, backoffs, windowListeners, documentListeners, events, FakeWebSocket, closeOnce, fireBackoff }
}

const HANDSHAKE_TIMEOUT_MS = 10000

const frame = (kind: WireMessage['kind'], eventId: string) => fake<WireMessage>({ kind, event_id: eventId })

it('重连退避按指数上限做全抖动，并有硬上限', () => {
  const high = harness(() => 1)
  high.transport.start()
  const delays: number[] = []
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
    const entry = defined(deadline(), '建连期限')
    scheduled.splice(scheduled.indexOf(entry), 1)
    entry.callback()
  }
  fireDeadline()
  expect(FakeWebSocket.instances[0]?.readyState).toBe(FakeWebSocket.CLOSING)
  expect(events.disconnected).toBe(1)
  expect(transport.currentState()).toBe('backoff')

  transport.stop()
  transport.start()
  const socket = defined(FakeWebSocket.instances.at(-1), '当前 socket')
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(deadline(), 'open 清除建连期限').toBe(undefined)
  expect(transport.send(frame('connect', 'connect'))).toBe(true)
  fireDeadline()
  expect(socket.readyState).toBe(FakeWebSocket.CLOSING)
  expect(events.disconnected).toBe(2)
  transport.stop()
})

it('即使 websocket 已就绪，remount 也不走 websocket', () => {
  const { transport, FakeWebSocket } = harness(() => 0)
  transport.start()
  const socket = defined(FakeWebSocket.instances[0], '第一个 socket')
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(transport.send(frame('connect', 'connect'))).toBe(true)
  expect(transport.markReady()).toBe(true)
  expect(transport.send(frame('event', 'one'))).toBe(true)
  expect(transport.send(frame('remount', 'two'))).toBe(false)
  transport.stop()
})
