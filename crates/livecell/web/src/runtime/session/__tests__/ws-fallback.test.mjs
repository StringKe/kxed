import { expect, it } from 'vite-plus/test'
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

it('WebSocket 未就绪时，自动写操作用同一个 event_id 只 POST 一次', async () => {
  const requests = []
  const errors = []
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
    send(payload) {
      this.sent.push(JSON.parse(payload))
    }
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
    requests.push({ request, body: init.body, method: init.method, resolve })
    return promise
  }

  deferAlpine(globalThis.window, globalThis.document)
  const session = new PageSession(new KxedHooks())
  session.start()
  expect(FakeWebSocket.instances.length).toBe(1)
  expect(FakeWebSocket.instances[0].readyState).toBe(0)
  expect(FakeWebSocket.instances[0].sent.length).toBe(0)

  const pending = window.$kxed.send('save')
  expect(requests.length).toBe(1)
  expect(requests[0].method).toBe('POST')
  expect(requests[0].request.target).toBe('save')
  expect('guard' in requests[0].request).toBe(false)
  const eventId = requests[0].request.event_id
  expect(typeof eventId).toBe('string')
  expect(eventId).toBeTruthy()
  expect(FakeWebSocket.instances[0].sent.length).toBe(0)

  await flush()
  expect(requests.length).toBe(1)
  expect(requests[0].request.event_id).toBe(eventId)
  expect(requests[0].body).toBe(JSON.stringify(requests[0].request))
  expect(FakeWebSocket.instances[0].sent.some((frame) => frame.event_id === eventId)).toBe(false)

  requests[0].resolve(response(requests[0].request, 1))
  await flush()
  expect(await pending).toStrictEqual({ value: 'save', returns: ['save'], revision: 1 })
  expect(requests.length).toBe(1)
  expect(errors.length).toBe(0)
})
