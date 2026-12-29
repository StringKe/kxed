import { expect, it, vi } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import type { LivecellPageState } from '../page-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import { GetTransport } from '#runtime/transport/get'
import { HttpChannel } from '#runtime/transport/http'
import type { TransportManager } from '#runtime/transport/manager'
import { WebSocketTransport } from '#runtime/transport/websocket'
import type { Command, CommandKind, WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

class BrowserEvent {
  type: string
  detail: unknown

  constructor(type: string, options: { detail?: unknown } = {}) {
    this.type = type
    this.detail = options.detail
  }
}

// 计时器与时钟一起受控：触发一个计时器时时钟前进它的 delay，命令剩余预算按这个时钟计算。
function bootWindow() {
  const timers = new Map<number, { callback: () => void; delay: number }>()
  let sequence = 0
  let clock = 1_000_000
  performance.now = () => clock
  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('document', { addEventListener() {}, visibilityState: 'visible' })
  vi.stubGlobal('window', {
    location: { href: 'http://example.test/a' },
    addEventListener() {},
    dispatchEvent: () => true,
    setTimeout(callback: () => void, delay: number) {
      timers.set(++sequence, { callback, delay })
      return sequence
    },
    clearTimeout(id: number) {
      timers.delete(id)
    },
  })
  return {
    ids: () => [...timers.keys()],
    // 只取最近登记且仍有效的计时器：pump 每段只挂一个命令期限。
    latest() {
      const [id, timer] = defined([...timers].at(-1), '计时器')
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

interface HarnessOptions {
  socketReady?: boolean
  commandTimeoutMs?: number
  commandTransport?: LivecellPageState['commandTransport']
}

function harness({ socketReady = false, commandTimeoutMs = 20000, commandTransport = 'http' }: HarnessOptions = {}) {
  const timers = bootWindow()
  const sent: { via: string; message?: WireMessage }[] = []
  const transports = fake<TransportManager>({
    websocketReady: () => socketReady,
    websocketSend: (message: WireMessage) => sent.push({ via: 'websocket', message }),
    websocketAbandon: () => sent.push({ via: 'abandon' }),
    post: (message: WireMessage) => sent.push({ via: 'post', message }),
    replayPost: (message: WireMessage) => sent.push({ via: 'replay', message }),
    query: (message: WireMessage) => sent.push({ via: 'query', message }),
    cancelPost() {},
    start() {},
    stop() {},
    websocketDegraded: () => false,
    capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024, ...(commandTimeoutMs ? { command_timeout_ms: commandTimeoutMs } : {}) } }),
  })
  const state = fake<LivecellPageState>({ page: 'page-a', revision: 0, commandTransport, read: () => true })
  const pump = new CommandPump(new KxedHooks(), transports, state, (item, id) => fake<WireMessage>({ ...item, event_id: id ?? 'e' + sent.length }))
  const message = (index: number) => defined(sent[index]?.message, '发出的消息')
  return { timers, sent, pump, message }
}

function command(preferredTransport: NonNullable<Command['preferredTransport']>, kind: CommandKind = 'event'): Command {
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
  const { timers, sent, pump, message } = harness({ socketReady: true, commandTransport: 'websocket' })
  void pump.enqueue(command('auto')).catch(() => undefined)
  await flush()
  const eventId = message(0).event_id
  pump.acknowledged(eventId)
  const budget = timers.latest()
  expect(budget.delay).toBe(42000)
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket'])
  // 确认之后过了服务端预算仍无回执：socket 在确认后才断，改走 POST 由服务端按 event_id 去重。
  budget.callback()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket', 'abandon', 'post'])
  expect(message(2).event_id).toBe(eventId)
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
  expect(timers.ids().includes(defined(websocketSegment, 'WebSocket 段计时器')), 'WebSocket 段的计时器不能提前截断 POST 段').toBe(false)
  const postSegment = timers.latest()
  expect(postSegment.delay).toBe(8000)
  postSegment.callback()
  expect(sent.map((entry) => entry.via)).toStrictEqual(['websocket', 'post', 'replay'])
  timers.latest().callback()
  await failure
})

it('握手时要求服务端发送接收回执', () => {
  const { pump, message } = harness({ socketReady: true })
  pump.connection.opened()
  expect(message(0).kind).toBe('connect')
  expect(message(0).payload).toStrictEqual({ ack: true, region_patch: true })
})

it('ack 帧交给连接生命周期处理，不进响应解码', () => {
  bootWindow()
  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static socket?: FakeWebSocket
    readyState = 0
    listeners = new Map<string, (event: { data: string }) => void>()

    constructor() {
      FakeWebSocket.socket = this
    }

    addEventListener(name: string, handler: (event: { data: string }) => void) {
      this.listeners.set(name, handler)
    }

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }
  vi.stubGlobal('WebSocket', FakeWebSocket)
  const received: unknown[] = []
  const acknowledged: string[] = []
  const transport = new WebSocketTransport(
    () => '/_livecell',
    (value) => void received.push(value),
    { opened() {}, disconnected() {}, malformed: (error) => void received.push(error), exhausted() {}, acknowledged: (id) => void acknowledged.push(id) },
    () => 0,
  )
  transport.start()
  defined(FakeWebSocket.socket?.listeners.get('message'), 'message 监听')({ data: JSON.stringify({ $kxed: 'ack', id: 'e-1' }) })
  expect(acknowledged).toStrictEqual(['e-1'])
  expect(received).toStrictEqual([])
})

it('capabilities 里合法的命令超时保留，格式错误的忽略', async () => {
  for (const [published, expected] of [
    [20000, 20000],
    ['20s', undefined],
    [undefined, undefined],
  ] as const) {
    vi.stubGlobal('window', { setTimeout, clearTimeout })
    vi.stubGlobal('fetch', async () => ({ ok: true, json: async () => ({ protocol: 1, transport: ['get'], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024, command_timeout_ms: published } }) }))
    const capabilities = await new GetTransport(new HttpChannel(() => '/_livecell')).capabilities()
    expect(capabilities.limits?.command_timeout_ms).toBe(expected)
    expect(defined(capabilities.limits).operations).toBe(8)
  }
})
