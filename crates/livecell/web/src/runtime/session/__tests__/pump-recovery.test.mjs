import { expect, it } from 'vite-plus/test'
import { CommandPump } from '../command-pump'
import { TransportManager } from '#runtime/transport/manager'
import { LivecellHttpError } from '#runtime/transport/http'
import { KxedHooks } from '#runtime/behavior/hooks'

class BrowserEvent {
  constructor(type, options = {}) {
    this.type = type
    this.detail = options.detail
  }
}

function bootWindow(timers) {
  globalThis.CustomEvent = BrowserEvent
  globalThis.HTMLElement = class {}
  globalThis.document = { addEventListener() {}, visibilityState: 'visible' }
  globalThis.window = {
    location: { href: 'http://example.test/a' },
    addEventListener() {},
    dispatchEvent() {
      return true
    },
    setTimeout(callback, delay) {
      timers.push({ callback, delay })
      return timers.length
    },
    clearTimeout() {},
  }
}

function command(target) {
  return { scope: 'page-a', target, payload: {}, kind: 'event', loading: null, replace: false, operation: 'batch', preferredTransport: 'post' }
}

it('websocket 退避耗尽后，命令队列从 fatal 状态恢复为只走 HTTP', async () => {
  const timers = []
  bootWindow(timers)
  const sent = []
  const transports = {
    websocketReady: () => false,
    websocketSend() {},
    post(message) {
      sent.push(message)
    },
    query() {},
    replayPost(message) {
      sent.push(message)
    },
    cancelPost() {},
    start() {},
    stop() {},
    websocketDegraded: () => false,
  }
  const hooks = new KxedHooks()
  const state = { page: 'page-a', read: () => true }
  const pump = new CommandPump(hooks, transports, state, (item, id) => ({ ...item, event_id: id || 'e' + sent.length }))

  const first = pump.enqueue(command('save'))
  const firstFailure = expect(first).rejects.toThrow(/timed out/)
  expect(sent.length).toBe(1)
  // 两次 8s 超时后进 fatal：POST 重放一次，再超时整条队列冻结。
  const deadline = () => timers.filter((timer) => timer.delay === 8000).pop()
  deadline().callback()
  deadline().callback()
  // 排队命令的 promise 要等服务端响应，测试只观察它是否被发出，不 await 它。
  void pump.enqueue(command('later')).catch(() => undefined)
  expect(sent.length, 'fatal 状态必须冻结队列').toBe(2)

  pump.resumeDegraded()
  expect(sent.length, '降级恢复后排队的命令必须经 HTTP 发出').toBe(3)
  expect(sent.at(-1).target).toBe('later')
  await firstFailure
})

it('429 重试耗尽后命令直接失败，不会挂到浏览器超时', async () => {
  const timers = []
  bootWindow(timers)
  globalThis.WebSocket = class {
    constructor() {
      this.readyState = 0
    }
    addEventListener() {}
    close() {}
  }
  const failures = []
  let attempts = 0
  globalThis.fetch = async () => {
    attempts += 1
    return { ok: false, status: 429, headers: new Headers(), json: async () => ({ error: 'rate limited' }) }
  }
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
  expect(failures[0].eventId).toBe('e1')
  expect(failures[0].error instanceof LivecellHttpError).toBeTruthy()
  expect(failures[0].error.status).toBe(429)
})

// 5xx/408 可能发生在 handler 已写副作用之后；只有 Retry-After 的 503 表示服务端在执行前拒绝。
for (const [status, headers, expected] of /** @type {Array<[number, Record<string, string>, number]>} */ ([
  [500, {}, 1],
  [502, {}, 1],
  [504, {}, 1],
  [408, {}, 1],
  [503, {}, 1],
  [503, { 'retry-after': '1' }, 3],
])) {
  it(`POST 收到 ${status}${headers['retry-after'] ? ' + Retry-After' : ''} 时一共发送 ${expected} 次`, async () => {
    bootWindow([])
    globalThis.WebSocket = class {
      constructor() {
        this.readyState = 0
      }
      addEventListener() {}
      close() {}
    }
    const failures = []
    let attempts = 0
    globalThis.fetch = async () => {
      attempts += 1
      return { ok: false, status, headers: new Headers(headers), json: async () => ({ error: 'failed' }) }
    }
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
    expect(failures[0].error.status).toBe(status)
  })
}

// 服务端声明的 Retry-After 是重试间隔的下限；本地退避更长时按本地退避，过长的声明单次封顶，累计等待不越过命令期限。
for (const [retryAfter, expected] of /** @type {Array<[string | null, number[]]>} */ ([
  [null, [250, 750]],
  ['2', [2000, 2000]],
  ['0', [250, 750]],
  ['600', [5000]],
])) {
  it(`503 带 Retry-After ${retryAfter} 时各次尝试之间依次等待 ${expected.join('、')} ms`, async () => {
    bootWindow([])
    globalThis.WebSocket = class {
      constructor() {
        this.readyState = 0
      }
      addEventListener() {}
      close() {}
    }
    const waits = []
    let clock = 0
    globalThis.fetch = async () => {
      const headers = retryAfter === null ? new Headers() : new Headers({ 'retry-after': retryAfter })
      return { ok: false, status: retryAfter === null ? 429 : 503, headers, json: async () => ({ error: 'busy' }) }
    }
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
  globalThis.WebSocket = class {
    constructor() {
      this.readyState = 0
    }
    addEventListener() {}
    close() {}
  }
  const failures = []
  let attempts = 0
  globalThis.fetch = async () => {
    attempts += 1
    return {
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'text/html; charset=utf-8' }),
      json: async () => JSON.parse('<!doctype html><title>Sign in</title>'),
    }
  }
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
  expect(failures[0].eventId).toBe('e1')
  expect(failures[0].error.name).toBe('LivecellResponseFormatError')
  expect(failures[0].error.status).toBe(200)
  expect(failures[0].error.contentType).toBe('text/html; charset=utf-8')
})

it('已完成的命令区分校验失败与操作成功', async () => {
  bootWindow([])
  const sent = []
  const transports = { websocketReady: () => false, post: (message) => sent.push(message) }
  const hooks = new KxedHooks()
  const completed = []
  hooks.hook('message.completed', (detail) => completed.push(detail))
  const pump = new CommandPump(hooks, transports, { page: 'page-a', read: () => true }, (item) => ({ ...item, event_id: 'e' + sent.length }))
  const invalid = pump.enqueue(command('rename'))
  pump.complete('e0', { returns: [], revision: 1, effects: [{ kind: 'validation', errors: { title: ['Required'] } }] })
  await invalid
  expect(completed[0].target).toBe('rename')
  expect(completed[0].valid).toBe(false)
  const valid = pump.enqueue(command('rename'))
  pump.complete('e1', { returns: [], revision: 2, effects: [] })
  await valid
  expect(completed[1].valid).toBe(true)
})

it('拆成多条消息的操作在第一条报校验错误时就停下', async () => {
  bootWindow([])
  const sent = []
  const failed = []
  const transports = { websocketReady: () => false, post: (message) => sent.push(message.target) }
  const hooks = new KxedHooks()
  const completed = []
  hooks.hook('message.completed', (detail) => completed.push(detail.valid))
  const pump = new CommandPump(
    hooks,
    transports,
    { page: 'page-a', read: () => true },
    (item) => ({ ...item, event_id: 'e' + sent.length }),
    (item) => failed.push(item),
  )
  const split = pump.enqueue({ ...command('save'), next: command('save') })
  const later = pump.enqueue(command('other'))
  pump.complete('e0', { returns: [], revision: 1, effects: [{ kind: 'validation', errors: { title: ['Required'] } }] })
  await expect(split).rejects.toThrow(/validation/)
  expect(sent, '该操作被丢弃，队列继续前进').toStrictEqual(['save', 'other'])
  expect(completed).toStrictEqual([false])
  expect(failed).toStrictEqual([])
  pump.complete('e1', { returns: [], revision: 2, effects: [] })
  await later
})
