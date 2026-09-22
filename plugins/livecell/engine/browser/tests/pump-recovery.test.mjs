import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { CommandPump } from '../client/command-pump.ts'
import { TransportManager } from '../transports/index.ts'
import { LivecellHttpError } from '../transports/http.ts'
import { KxedHooks } from '../extensions/hooks.ts'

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
    return { ok: false, status: 429, json: async () => ({ error: 'rate limited' }) }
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
