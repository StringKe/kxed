import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { deferAlpine } from '#tests/alpine-boot'
import { defined } from '#tests/defined'

function response(request: WireMessage, revision: number) {
  return { version: 1, page: 'page-a', event_id: request.event_id, revision, returns: [request.target], assets: [], effects: [] }
}

async function flush() {
  await Promise.resolve()
  await Promise.resolve()
  await new Promise((resolve) => setTimeout(resolve, 0))
}

it('WebSocket 未就绪时，自动写操作用同一个 event_id 只 POST 一次', async () => {
  const requests: { request: WireMessage; body: string; method: string; resolve: (body: object) => void }[] = []
  const errors: unknown[] = []
  const timers = new Map<number, { callback: () => void; delay: number }>()
  let timerSequence = 0
  const root = {
    isConnected: true,
    dataset: { livecellEndpoint: '/_livecell', livecellConnection: 'connection-a', livecellPage: 'page-a', livecellCsrf: 'csrf-a', livecellRevision: '0' },
    setAttribute() {},
  }

  class BrowserEvent {
    type: string
    detail: unknown

    constructor(type: string, options: { detail?: unknown } = {}) {
      this.type = type
      this.detail = options.detail
    }
  }

  class FakeElement {}
  class FakeWebSocket {
    static readonly OPEN = 1
    static readonly CLOSING = 2
    static readonly instances: FakeWebSocket[] = []
    readyState = 0
    listeners = new Map<string, (payload: object) => void>()
    sent: WireMessage[] = []

    constructor() {
      FakeWebSocket.instances.push(this)
    }
    addEventListener(name: string, handler: (payload: object) => void) {
      this.listeners.set(name, handler)
    }
    send(payload: string) {
      this.sent.push(JSON.parse(payload) as WireMessage)
    }
    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLInputElement', class extends FakeElement {})
  vi.stubGlobal('HTMLSelectElement', class extends FakeElement {})
  vi.stubGlobal('HTMLTextAreaElement', class extends FakeElement {})
  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal('document', {
    head: { querySelectorAll: () => [] },
    addEventListener() {},
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : null),
  })
  vi.stubGlobal('navigator', { sendBeacon: () => true })
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    Alpine: { magic() {}, morph() {} },
    location: { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign() {} },
    history: { pushState() {} },
    addEventListener() {},
    dispatchEvent(event: BrowserEvent) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout(callback: () => void, delay: number) {
      const id = ++timerSequence
      timers.set(id, { callback, delay })
      return id
    },
    clearTimeout(id: number) {
      timers.delete(id)
    },
  })
  vi.stubGlobal('history', window.history)
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => setTimeout(() => callback(0), 0))
  vi.stubGlobal('cancelAnimationFrame', (id: number) => clearTimeout(id))
  vi.stubGlobal('fetch', (_url: string, init: { body: string; method: string }) => {
    const request = JSON.parse(init.body) as WireMessage
    const { promise, resolve } = Promise.withResolvers<object>()
    requests.push({ request, body: init.body, method: init.method, resolve: (body) => resolve({ ok: true, json: async () => body }) })
    return promise
  })

  deferAlpine(window, document)
  const session = new PageSession(new KxedHooks())
  session.start()
  const socket = () => defined(FakeWebSocket.instances[0], 'socket')
  expect(FakeWebSocket.instances.length).toBe(1)
  expect(socket().readyState).toBe(0)
  expect(socket().sent.length).toBe(0)

  const pending = window.$kxed.send('save')
  expect(requests.length).toBe(1)
  const first = defined(requests[0], '首个请求')
  expect(first.method).toBe('POST')
  expect(first.request.target).toBe('save')
  expect('guard' in first.request).toBe(false)
  const eventId = first.request.event_id
  expect(typeof eventId).toBe('string')
  expect(eventId).toBeTruthy()
  expect(socket().sent.length).toBe(0)

  await flush()
  expect(requests.length).toBe(1)
  expect(first.request.event_id).toBe(eventId)
  expect(first.body).toBe(JSON.stringify(first.request))
  expect(socket().sent.some((frame) => frame.event_id === eventId)).toBe(false)

  first.resolve(response(first.request, 1))
  await flush()
  expect(await pending).toStrictEqual({ value: 'save', returns: ['save'], revision: 1 })
  expect(requests.length).toBe(1)
  expect(errors.length).toBe(0)
})
