import { expect, it, vi } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import { TransportManager } from '#runtime/transport/manager'
import { LivecellHttpError } from '#runtime/transport/http'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { Command, WireEffect, WireMessage, WireResponse } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

interface Failure {
  eventId: string
  error: unknown
}
interface TransportFailureError extends Error {
  status?: number
  contentType?: string
}
interface Timer {
  callback: () => void
  delay: number
}

const reply = (revision: number, effects: WireEffect[] = []) => fake<WireResponse>({ returns: [], revision, effects })
const REQUIRED: WireEffect = { kind: 'validation', errors: { title: ['Required'] } }

const failureError = (failures: Failure[]) => defined(failures[0], '失败记录').error as TransportFailureError

class BrowserEvent {
  type: string
  detail: unknown

  constructor(type: string, options: { detail?: unknown } = {}) {
    this.type = type
    this.detail = options.detail
  }
}

function bootWindow(timers: Timer[]) {
  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('document', { addEventListener() {}, visibilityState: 'visible' })
  vi.stubGlobal('window', {
    location: { href: 'http://example.test/a' },
    addEventListener() {},
    dispatchEvent() {
      return true
    },
    setTimeout(callback: () => void, delay: number) {
      timers.push({ callback, delay })
      return timers.length
    },
    clearTimeout() {},
  })
}

// 只用到构造与 close 的 socket 替身。
function stubSocket() {
  vi.stubGlobal(
    'WebSocket',
    class {
      readyState = 0
      addEventListener() {}
      close() {}
    },
  )
}

function command(target: string): Command {
  return { scope: 'page-a', target, payload: {}, kind: 'event', loading: null, replace: false, operation: 'batch', preferredTransport: 'post' }
}

const envelope = (sent: unknown[]) => (item: Command, id?: string) => fake<WireMessage>({ ...item, event_id: id ?? 'e' + sent.length })

it('websocket 退避耗尽后，命令队列从 fatal 状态恢复为只走 HTTP', async () => {
  const timers: Timer[] = []
  bootWindow(timers)
  const sent: WireMessage[] = []
  const transports = fake<TransportManager>({
    websocketReady: () => false,
    websocketSend() {},
    post(message: WireMessage) {
      sent.push(message)
    },
    query() {},
    replayPost(message: WireMessage) {
      sent.push(message)
    },
    cancelPost() {},
    start() {},
    stop() {},
    websocketDegraded: () => false,
  })
  const hooks = new KxedHooks()
  const state = fake<ConstructorParameters<typeof CommandPump>[2]>({ page: 'page-a', read: () => true })
  const pump = new CommandPump(hooks, transports, state, envelope(sent))

  const first = pump.enqueue(command('save'))
  const firstFailure = expect(first).rejects.toThrow(/timed out/)
  expect(sent.length).toBe(1)
  // 两次 8s 超时后进 fatal：POST 重放一次，再超时整条队列冻结。
  const deadline = () =>
    defined(
      timers.findLast((timer) => timer.delay === 8000),
      '命令期限',
    )
  deadline().callback()
  deadline().callback()
  // 排队命令的 promise 要等服务端响应，测试只观察它是否被发出，不 await 它。
  void pump.enqueue(command('later')).catch(() => undefined)
  expect(sent.length, 'fatal 状态必须冻结队列').toBe(2)

  pump.resumeDegraded()
  expect(sent.length, '降级恢复后排队的命令必须经 HTTP 发出').toBe(3)
  expect(sent.at(-1)?.target).toBe('later')
  await firstFailure
})

it('429 重试耗尽后命令直接失败，不会挂到浏览器超时', async () => {
  const timers: Timer[] = []
  bootWindow(timers)
  stubSocket()
  const failures: Failure[] = []
  let attempts = 0
  vi.stubGlobal('fetch', async () => {
    attempts += 1
    return { ok: false, status: 429, headers: new Headers(), json: async () => ({ error: 'rate limited' }) }
  })
  const manager = new TransportManager(
    () => '/_livecell',
    () => {
      throw new Error('unreachable')
    },
    (eventId, error) => failures.push({ eventId, error }),
    { opened() {}, disconnected() {}, malformed() {}, exhausted() {} },
    () => 0,
  )

  await manager.post({ version: 1, connection: 'c', page: 'page-a', csrf: 'x', revision: 0, event_id: 'e1', kind: 'event', target: 'save', payload: {}, updates: [], calls: [] })
  expect(attempts, '429 在有限的重试预算内仍可重试').toBe(3)
  expect(failures.length).toBe(1)
  expect(failures[0]?.eventId).toBe('e1')
  expect(failureError(failures) instanceof LivecellHttpError).toBeTruthy()
  expect(failureError(failures).status).toBe(429)
})

// 5xx/408 可能发生在 handler 已写副作用之后；只有 Retry-After 的 503 表示服务端在执行前拒绝。
const POST_CASES: [number, Record<string, string>, number][] = [
  [500, {}, 1],
  [502, {}, 1],
  [504, {}, 1],
  [408, {}, 1],
  [503, {}, 1],
  [503, { 'retry-after': '1' }, 3],
]
for (const [status, headers, expected] of POST_CASES) {
  it(`POST 收到 ${status}${headers['retry-after'] ? ' + Retry-After' : ''} 时一共发送 ${expected} 次`, async () => {
    bootWindow([])
    stubSocket()
    const failures: Failure[] = []
    let attempts = 0
    vi.stubGlobal('fetch', async () => {
      attempts += 1
      return { ok: false, status, headers: new Headers(headers), json: async () => ({ error: 'failed' }) }
    })
    const manager = new TransportManager(
      () => '/_livecell',
      () => {
        throw new Error('unreachable')
      },
      (eventId, error) => failures.push({ eventId, error }),
      { opened() {}, disconnected() {}, malformed() {}, exhausted() {} },
      () => 0,
      async () => {},
    )

    await manager.post({ version: 1, connection: 'c', page: 'page-a', csrf: 'x', revision: 0, event_id: 'e1', kind: 'event', target: 'save', payload: {}, updates: [], calls: [] })
    expect(attempts).toBe(expected)
    expect(failures.length).toBe(1)
    expect(failureError(failures).status).toBe(status)
  })
}

// 服务端声明的 Retry-After 是重试间隔的下限；本地退避更长时按本地退避，过长的声明单次封顶，累计等待不越过命令期限。
const RETRY_CASES: [string | null, number[]][] = [
  [null, [250, 750]],
  ['2', [2000, 2000]],
  ['0', [250, 750]],
  ['600', [5000]],
]
for (const [retryAfter, expected] of RETRY_CASES) {
  it(`503 带 Retry-After ${retryAfter} 时各次尝试之间依次等待 ${expected.join('、')} ms`, async () => {
    bootWindow([])
    stubSocket()
    const waits: number[] = []
    let clock = 0
    vi.stubGlobal('fetch', async () => {
      const headers = retryAfter === null ? new Headers() : new Headers({ 'retry-after': retryAfter })
      return { ok: false, status: retryAfter === null ? 429 : 503, headers, json: async () => ({ error: 'busy' }) }
    })
    const manager = new TransportManager(
      () => '/_livecell',
      () => {
        throw new Error('unreachable')
      },
      () => {},
      { opened() {}, disconnected() {}, malformed() {}, exhausted() {} },
      () => 0.5,
      async (ms) => {
        waits.push(ms)
        clock += ms
      },
      () => clock,
    )

    await manager.post({ version: 1, connection: 'c', page: 'page-a', csrf: 'x', revision: 0, event_id: 'e1', kind: 'event', target: 'save', payload: {}, updates: [], calls: [] })
    expect(waits).toStrictEqual(expected)
  })
}

it('2xx 的 POST 响应体不是 JSON 时命令立即失败，不等超时', async () => {
  bootWindow([])
  stubSocket()
  const failures: Failure[] = []
  let attempts = 0
  vi.stubGlobal('fetch', async () => {
    attempts += 1
    return {
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'text/html; charset=utf-8' }),
      json: async () => JSON.parse('<!doctype html><title>Sign in</title>') as unknown,
    }
  })
  const manager = new TransportManager(
    () => '/_livecell',
    () => {
      throw new Error('unreachable')
    },
    (eventId, error) => failures.push({ eventId, error }),
    { opened() {}, disconnected() {}, malformed() {}, exhausted() {} },
    () => 0,
  )

  await manager.post({ version: 1, connection: 'c', page: 'page-a', csrf: 'x', revision: 0, event_id: 'e1', kind: 'event', target: 'save', payload: {}, updates: [], calls: [] })
  expect(attempts, '确定性的格式错误不能重放').toBe(1)
  expect(failures.length).toBe(1)
  expect(failures[0]?.eventId).toBe('e1')
  expect(failureError(failures).name).toBe('LivecellResponseFormatError')
  expect(failureError(failures).status).toBe(200)
  expect(failureError(failures).contentType).toBe('text/html; charset=utf-8')
})

it('已完成的命令区分校验失败与操作成功', async () => {
  bootWindow([])
  const sent: WireMessage[] = []
  const transports = fake<TransportManager>({ websocketReady: () => false, post: (message: WireMessage) => sent.push(message) })
  const hooks = new KxedHooks()
  const completed: { target: string; valid: boolean }[] = []
  hooks.hook('message.completed', (detail) => completed.push(detail as { target: string; valid: boolean }))
  const pump = new CommandPump(hooks, transports, fake<ConstructorParameters<typeof CommandPump>[2]>({ page: 'page-a', read: () => true }), envelope(sent))
  const invalid = pump.enqueue(command('rename'))
  pump.complete('e0', reply(1, [REQUIRED]))
  await invalid
  expect(completed[0]?.target).toBe('rename')
  expect(completed[0]?.valid).toBe(false)
  const valid = pump.enqueue(command('rename'))
  pump.complete('e1', reply(2))
  await valid
  expect(completed[1]?.valid).toBe(true)
})

it('拆成多条消息的操作在第一条报校验错误时就停下', async () => {
  bootWindow([])
  const sent: string[] = []
  const failed: Command[] = []
  const transports = fake<TransportManager>({ websocketReady: () => false, post: (message: WireMessage) => sent.push(message.target) })
  const hooks = new KxedHooks()
  const completed: boolean[] = []
  hooks.hook('message.completed', (detail) => completed.push((detail as { valid: boolean }).valid))
  const pump = new CommandPump(hooks, transports, fake<ConstructorParameters<typeof CommandPump>[2]>({ page: 'page-a', read: () => true }), envelope(sent), (item) => failed.push(item))
  const split = pump.enqueue({ ...command('save'), next: command('save') })
  const later = pump.enqueue(command('other'))
  pump.complete('e0', reply(1, [REQUIRED]))
  await expect(split).rejects.toThrow(/validation/)
  expect(sent, '该操作被丢弃，队列继续前进').toStrictEqual(['save', 'other'])
  expect(completed).toStrictEqual([false])
  expect(failed).toStrictEqual([])
  pump.complete('e1', reply(2))
  await later
})
