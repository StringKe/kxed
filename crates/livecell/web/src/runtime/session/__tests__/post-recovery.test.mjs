import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { deferAlpine } from '#tests/alpine-boot'

function response(request, revision) {
  return { version: 1, page: 'page-a', event_id: request.event_id, revision, returns: [request.target], assets: [], effects: [] }
}

async function flush() {
  await Promise.resolve()
  await Promise.resolve()
  await new Promise((resolve) => setTimeout(resolve, 0))
}

test('timed out POST replays once before later revisions advance and then fails closed', async () => {
  const errors = []
  const requests = []
  const timers = new Map()
  let timerSequence = 0
  const root = {
    isConnected: true,
    dataset: { livecellEndpoint: '/_livecell', livecellConnection: 'connection-a', livecellPage: 'page-a', livecellCsrf: 'csrf-a', livecellRevision: '0' },
    setAttribute() {},
  }

  class BrowserEvent {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }

  class FakeElement {}
  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    constructor() {
      this.readyState = 0
      this.listeners = new Map()
    }
    addEventListener(name, handler) {
      this.listeners.set(name, handler)
    }
    send() {}
    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  globalThis.CustomEvent = BrowserEvent
  globalThis.Element = FakeElement
  globalThis.HTMLInputElement = class extends FakeElement {}
  globalThis.HTMLSelectElement = class extends FakeElement {}
  globalThis.HTMLTextAreaElement = class extends FakeElement {}
  globalThis.WebSocket = FakeWebSocket
  globalThis.document = {
    head: { querySelectorAll: () => [] },
    addEventListener() {},
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null),
  }
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  globalThis.window = {
    matchMedia: () => new EventTarget(),
    Alpine: { magic() {}, morph() {} },
    location: { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign() {} },
    history: { pushState() {} },
    addEventListener() {},
    dispatchEvent(event) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout(callback, delay) {
      const id = ++timerSequence
      timers.set(id, { callback, delay })
      return id
    },
    clearTimeout(id) {
      timers.delete(id)
    },
  }
  globalThis.history = globalThis.window.history
  globalThis.requestAnimationFrame = (callback) => setTimeout(() => callback(0), 0)
  globalThis.cancelAnimationFrame = (id) => clearTimeout(id)
  globalThis.fetch = (_url, init) => {
    const request = JSON.parse(init.body)
    let resolve
    const promise = new Promise((done) => {
      resolve = (body) => done({ ok: true, json: async () => body })
    })
    requests.push({ request, body: init.body, signal: init.signal, resolve })
    return promise
  }

  deferAlpine(globalThis.window, globalThis.document)
  const session = new PageSession(new KxedHooks())
  session.start()
  const first = window.$kxed.request.post({ calls: [{ method: 'save' }] })
  const second = window.$kxed.request.post({ calls: [{ method: 'next' }] })
  assert.equal(requests.length, 1)

  const timeout = [...timers.entries()].find(([, timer]) => timer.delay === 8000)
  assert.ok(timeout)
  timers.delete(timeout[0])
  timeout[1].callback()
  assert.equal(requests.length, 2)
  assert.equal(requests[0].signal.aborted, true)
  assert.equal(requests[1].body, requests[0].body)
  assert.equal(requests[1].request.event_id, requests[0].request.event_id)
  assert.equal(requests[1].request.revision, 0)

  requests[1].resolve(response(requests[1].request, 1))
  await flush()
  assert.deepEqual(await first, { value: 'save', returns: ['save'], revision: 1 })
  assert.equal(root.dataset.livecellRevision, '1')
  assert.equal(requests.length, 3)
  assert.equal(requests[2].request.revision, 1)

  requests[0].resolve(response(requests[0].request, 1))
  await flush()
  assert.equal(errors.length, 0)

  requests[2].resolve(response(requests[2].request, 2))
  await flush()
  assert.deepEqual(await second, { value: 'next', returns: ['next'], revision: 2 })
  assert.equal(root.dataset.livecellRevision, '2')
  assert.equal(errors.length, 0)

  const failed = window.$kxed.request.post({ calls: [{ method: 'unavailable' }] })
  const queued = window.$kxed.request.post({ calls: [{ method: 'must-not-run' }] })
  const failedResult = assert.rejects(failed, /Livecell command timed out/)
  const queuedResult = assert.rejects(queued, /Livecell command timed out/)
  assert.equal(requests.length, 4)

  const firstDeadline = [...timers.entries()].find(([, timer]) => timer.delay === 8000)
  assert.ok(firstDeadline)
  timers.delete(firstDeadline[0])
  firstDeadline[1].callback()
  assert.equal(requests.length, 5)
  assert.equal(requests[4].request.event_id, requests[3].request.event_id)

  const finalDeadline = [...timers.entries()].find(([, timer]) => timer.delay === 8000)
  assert.ok(finalDeadline)
  timers.delete(finalDeadline[0])
  finalDeadline[1].callback()
  await Promise.all([failedResult, queuedResult])
  assert.equal(requests[4].signal.aborted, true)
  assert.equal(requests.length, 5)
  assert.equal(root.dataset.kxedBusy, 'false')
  assert.equal(errors.length, 1)
})
