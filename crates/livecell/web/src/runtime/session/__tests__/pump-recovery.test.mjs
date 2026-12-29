import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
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

test('the command pump leaves fatal for HTTP-only once the websocket backoff is exhausted', async () => {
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
  const firstFailure = assert.rejects(first, /timed out/)
  assert.equal(sent.length, 1)
  // 两次 8s 超时后进 fatal：POST 重放一次，再超时整条队列冻结。
  const deadline = () => timers.filter((timer) => timer.delay === 8000).pop()
  deadline().callback()
  deadline().callback()
  // 排队命令的 promise 要等服务端响应，测试只观察它是否被发出，不 await 它。
  void pump.enqueue(command('later')).catch(() => undefined)
  assert.equal(sent.length, 2, 'fatal must freeze the queue')

  pump.resumeDegraded()
  assert.equal(sent.length, 3, 'the queued command must go out over HTTP after the degraded resume')
  assert.equal(sent.at(-1).target, 'later')
  await firstFailure
})

test('an exhausted 429 fails the command instead of hanging until the browser timeout', async () => {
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
  assert.equal(attempts, 3, '429 stays retryable for the bounded retry budget')
  assert.equal(failures.length, 1)
  assert.equal(failures[0].eventId, 'e1')
  assert.ok(failures[0].error instanceof LivecellHttpError)
  assert.equal(failures[0].error.status, 429)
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
  test(`a POST answered with ${status}${headers['retry-after'] ? ' + Retry-After' : ''} is sent ${expected} time(s)`, async () => {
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
    assert.equal(attempts, expected)
    assert.equal(failures.length, 1)
    assert.equal(failures[0].error.status, status)
  })
}

// 服务端声明的 Retry-After 是重试间隔的下限；本地退避更长时按本地退避，过长的声明单次封顶，累计等待不越过命令期限。
for (const [retryAfter, expected] of /** @type {Array<[string | null, number[]]>} */ ([
  [null, [250, 750]],
  ['2', [2000, 2000]],
  ['0', [250, 750]],
  ['600', [5000]],
])) {
  test(`a 503 with Retry-After ${retryAfter} waits ${expected.join(' then ')} ms between attempts`, async () => {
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
    assert.deepEqual(waits, expected)
  })
}

test('a 2xx POST whose body is not JSON fails the command at once instead of waiting for the timeout', async () => {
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
  assert.equal(attempts, 1, 'a deterministic format error must not be replayed')
  assert.equal(failures.length, 1)
  assert.equal(failures[0].eventId, 'e1')
  assert.equal(failures[0].error.name, 'LivecellResponseFormatError')
  assert.equal(failures[0].error.status, 200)
  assert.equal(failures[0].error.contentType, 'text/html; charset=utf-8')
})

test('completed commands distinguish validation failure from a successful action', async () => {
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
  assert.equal(completed[0].target, 'rename')
  assert.equal(completed[0].valid, false)
  const valid = pump.enqueue(command('rename'))
  pump.complete('e1', { returns: [], revision: 2, effects: [] })
  await valid
  assert.equal(completed[1].valid, true)
})

test('an action split over messages stops at the first one that reports validation errors', async () => {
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
  await assert.rejects(split, /validation/)
  assert.deepEqual(sent, ['save', 'other'], 'the action is dropped and the queue moves on')
  assert.deepEqual(completed, [false])
  assert.deepEqual(failed, [])
  pump.complete('e1', { returns: [], revision: 2, effects: [] })
  await later
})
