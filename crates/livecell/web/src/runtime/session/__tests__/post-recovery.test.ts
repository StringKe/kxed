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

it('超时的 POST 在后续 revision 前进之前只重放一次，之后失败关闭', async () => {
  const errors: unknown[] = []
  const requests: { request: WireMessage; body: string; signal: AbortSignal; resolve: (body: object) => void }[] = []
  const timers = new Map<number, { callback: () => void; delay: number }>()
  let timerSequence = 0
  const root = {
    isConnected: true,
    dataset: { livecellEndpoint: '/_livecell', livecellConnection: 'connection-a', livecellPage: 'page-a', livecellCsrf: 'csrf-a', livecellRevision: '0', kxedBusy: undefined as string | undefined },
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
    readyState = 0
    listeners = new Map<string, (payload: object) => void>()

    addEventListener(name: string, handler: (payload: object) => void) {
      this.listeners.set(name, handler)
    }
    send() {}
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
  vi.stubGlobal('fetch', (_url: string, init: { body: string; signal: AbortSignal }) => {
    const request = JSON.parse(init.body) as WireMessage
    const { promise, resolve } = Promise.withResolvers<object>()
    requests.push({ request, body: init.body, signal: init.signal, resolve: (body) => resolve({ ok: true, json: async () => body }) })
    return promise
  })

  deferAlpine(window, document)
  const session = new PageSession(new KxedHooks())
  session.start()
  const first = window.$kxed.request.post({ calls: [{ method: 'save' }] })
  const second = window.$kxed.request.post({ calls: [{ method: 'next' }] })
  expect(requests.length).toBe(1)
  const sent = (index: number) => defined(requests[index], `第 ${index} 个请求`)
  const deadline = () => [...timers.entries()].find(([, timer]) => timer.delay === 8000)

  const timeout = deadline()
  expect(timeout).toBeTruthy()
  const [timeoutId, expired] = defined(timeout, '首个期限')
  timers.delete(timeoutId)
  expired.callback()
  expect(requests.length).toBe(2)
  expect(sent(0).signal.aborted).toBe(true)
  expect(sent(1).body).toBe(sent(0).body)
  expect(sent(1).request.event_id).toBe(sent(0).request.event_id)
  expect(sent(1).request.revision).toBe(0)

  sent(1).resolve(response(sent(1).request, 1))
  await flush()
  expect(await first).toStrictEqual({ value: 'save', returns: ['save'], revision: 1 })
  expect(root.dataset.livecellRevision).toBe('1')
  expect(requests.length).toBe(3)
  expect(sent(2).request.revision).toBe(1)

  sent(0).resolve(response(sent(0).request, 1))
  await flush()
  expect(errors.length).toBe(0)

  sent(2).resolve(response(sent(2).request, 2))
  await flush()
  expect(await second).toStrictEqual({ value: 'next', returns: ['next'], revision: 2 })
  expect(root.dataset.livecellRevision).toBe('2')
  expect(errors.length).toBe(0)

  const failed = window.$kxed.request.post({ calls: [{ method: 'unavailable' }] })
  const queued = window.$kxed.request.post({ calls: [{ method: 'must-not-run' }] })
  const failedResult = expect(failed).rejects.toThrow(/Livecell command timed out/)
  const queuedResult = expect(queued).rejects.toThrow(/Livecell command timed out/)
  expect(requests.length).toBe(4)

  const firstDeadline = deadline()
  expect(firstDeadline).toBeTruthy()
  const [firstId, firstTimer] = defined(firstDeadline, '第一次期限')
  timers.delete(firstId)
  firstTimer.callback()
  expect(requests.length).toBe(5)
  expect(sent(4).request.event_id).toBe(sent(3).request.event_id)

  const finalDeadline = deadline()
  expect(finalDeadline).toBeTruthy()
  const [finalId, finalTimer] = defined(finalDeadline, '最后期限')
  timers.delete(finalId)
  finalTimer.callback()
  await Promise.all([failedResult, queuedResult])
  expect(sent(4).signal.aborted).toBe(true)
  expect(requests.length).toBe(5)
  expect(root.dataset.kxedBusy).toBe('false')
  expect(errors.length).toBe(1)
})
