import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { RemountController } from '../client/page-remount.ts'
import { KxedHooks } from '../extensions/hooks.ts'

class BrowserEvent {
  constructor(type, options = {}) {
    this.type = type
    this.detail = options.detail
  }
}

class FakeInput {
  constructor(dataset = { livewireRestore: 'field:name' }) {
    this.dataset = dataset
    this.type = 'text'
    this.value = 'Alice'
    this.defaultValue = ''
    this.checked = false
    this.defaultChecked = false
    this.isConnected = true
  }

  closest() {
    return null
  }
}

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

  emit(name, payload = {}) {
    this.listeners.get(name)?.(payload)
  }

  send(payload) {
    this.sent.push(JSON.parse(payload))
  }

  close() {
    this.readyState = FakeWebSocket.CLOSING
  }
}

async function flush() {
  await Promise.resolve()
  await Promise.resolve()
  await new Promise((resolve) => setTimeout(resolve, 0))
}

// morph 经 rAF 帧调度，帧回调排在 flush 的 0ms 定时器之后，需要更长的宏任务等待。
async function settleFrames() {
  await new Promise((resolve) => setTimeout(resolve, 40))
}

function bootBrowser(root) {
  const events = []
  const morphs = []
  const scrolled = []
  const httpRequests = []
  FakeWebSocket.instances.length = 0

  globalThis.CustomEvent = BrowserEvent
  globalThis.WebSocket = FakeWebSocket
  globalThis.HTMLElement = class {}
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.document = {
    head: { querySelectorAll: () => [] },
    addEventListener() {},
    visibilityState: 'visible',
    activeElement: null,
    querySelector: (selector) => (selector === '[data-livewire-page]' ? root : null),
    getElementById: (id) => (id === 'lw-page-a' || id === 'lw-page-b' ? root : null),
  }
  globalThis.requestAnimationFrame = (callback) => setTimeout(() => callback(0), 0)
  globalThis.cancelAnimationFrame = () => {}
  globalThis.fetch = (_url, init) => {
    if (!init?.body) return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    const request = JSON.parse(init.body)
    return new Promise((resolve) => {
      httpRequests.push({ request, resolve })
    })
  }
  globalThis.window = {
    Alpine: {
      magic() {},
      morph(target, html) {
        morphs.push({ target, html })
      },
    },
    location: { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '' },
    history: { pushState() {} },
    addEventListener() {},
    dispatchEvent(event) {
      events.push(event)
      return true
    },
    setTimeout,
    clearTimeout,
    scrollX: 12,
    scrollY: 34,
    scrollTo(x, y) {
      scrolled.push([x, y])
    },
  }
  globalThis.history = globalThis.window.history
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  return { events, morphs, scrolled, httpRequests }
}

function makeRoot(store, controls) {
  return {
    isConnected: true,
    dataset: { livewireEndpoint: '/_livewire', livewireConnection: 'connection-a', livewirePage: 'page-a', livewireCsrf: 'csrf-a', livewireRevision: '3' },
    store,
    controls,
    toggleAttribute() {},
    querySelector(selector) {
      return selector === 'script[data-livewire-store]' && this.store !== null ? { textContent: this.store } : null
    },
    querySelectorAll(selector) {
      return selector === '[data-livewire-restore]' ? this.controls : []
    },
    contains() {
      return false
    },
  }
}

function remountResponse(request) {
  return {
    ok: true,
    json: async () => ({
      version: 1,
      page: 'page-b',
      connection: 'connection-b',
      csrf: 'csrf-b',
      event_id: request.event_id,
      revision: 0,
      returns: [],
      assets: [],
      effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lw-page-b">B</main>' }],
    }),
  }
}

test('remount carries the store snapshot with dirty overrides and adopts the new page', async () => {
  const dirty = new FakeInput()
  const root = makeRoot('{"name":"alice","wizard":{"step":2}}', [dirty])
  const { events, morphs, scrolled, httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const rejected = assert.rejects(pending, /remounting/)
  await flush()
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[1].event_id, revision: 4, returns: ['save'], assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }) })
  await flush()

  await rejected
  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'remount command must go out via HTTP POST')
  assert.equal(remountPost.request.target, '/a')
  assert.deepEqual(remountPost.request.calls, [])
  assert.deepEqual(remountPost.request.updates, [
    { path: 'field:name', value: 'Alice' },
    { path: 'field:wizard.step', value: 2 },
  ])

  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()

  assert.equal(root.dataset.livewirePage, 'page-b')
  assert.equal(root.dataset.livewireConnection, 'connection-b')
  // Alpine.morph 的第一个实参是被替换的旧 page root 元素（lw-page-a），不是 token 字符串。
  assert.equal(morphs.length, 1)
  assert.equal(morphs[0].target, root)
  assert.equal(morphs[0].html, '<main id="lw-page-b">B</main>')
  const remounted = events.filter((event) => event.type === 'livewire:remounted')
  assert.deepEqual(
    remounted.map((event) => event.detail),
    [{ restored: 2, truncated: [] }],
  )
  assert.deepEqual(scrolled, [[12, 34]])
  assert.equal(events.filter((event) => event.type === 'livewire:error' && /remounting/.test(event.detail?.message || '')).length, 1)

  assert.equal(FakeWebSocket.instances.length, 2)
  const fresh = FakeWebSocket.instances[1]
  fresh.readyState = FakeWebSocket.OPEN
  fresh.emit('open')
  await flush()
  assert.equal(fresh.sent[0].kind, 'connect')
  assert.equal(fresh.sent[0].page, 'page-b')
  fresh.emit('message', { data: JSON.stringify({ version: 1, page: 'page-b', event_id: fresh.sent[0].event_id, revision: 0, assets: [], effects: [] }) })
  await settleFrames()
  assert.equal(events.filter((event) => event.type === 'livewire:connected').length, 2)
})

test('remount without a store snapshot degrades to an empty restore and still recovers', async () => {
  const root = makeRoot(null, [])
  const { events, httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  // WS connect 命中已死 page：服务端用一条 Remount 信号帧替代握手响应。
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'unavailable' }] }) })
  await flush()

  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'degraded remount must still be requested')
  assert.deepEqual(remountPost.request.updates, [])
  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()
  assert.equal(root.dataset.livewirePage, 'page-b')
  assert.deepEqual(
    events.filter((event) => event.type === 'livewire:remounted').map((event) => event.detail),
    [{ restored: 0, truncated: [] }],
  )
})

test('remount budget stops further remounts after repeated failures within the window', async () => {
  const events = []
  const scheduled = []
  let enqueued = 0
  globalThis.CustomEvent = BrowserEvent
  globalThis.HTMLElement = class {}
  globalThis.document = { activeElement: null, addEventListener() {} }
  globalThis.window = {
    location: { pathname: '/a', search: '' },
    scrollX: 0,
    scrollY: 0,
    scrollTo() {},
    dispatchEvent(event) {
      events.push(event)
      return true
    },
    setTimeout: (callback) => {
      scheduled.push(callback)
      return scheduled.length
    },
    clearTimeout() {},
    addEventListener() {},
  }

  const hooks = new KxedHooks()
  const controller = new RemountController({
    hooks,
    state: { root: () => null, page: 'page-a', read: () => true },
    pump: { pauseForRemount() {}, resumeFromRemount() {}, enqueue: async () => (enqueued += 1) },
    interactions: { flushPendingTimers: () => [] },
    transports: { capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024 } }), start() {}, stop() {} },
    abortUploads() {},
  })

  for (let attempt = 0; attempt < 3; attempt += 1) {
    const pending = controller.request()
    await flush()
    assert.equal(enqueued, attempt + 1)
    hooks.emit('message.sent', { kind: 'remount', event_id: 'r' + attempt })
    hooks.emit('message.failed', { eventId: 'r' + attempt })
    assert.equal(await pending, false)
  }
  scheduled.length = 0
  assert.equal(await controller.request(), false)
  assert.equal(enqueued, 3)
  assert.equal(events.filter((event) => event.type === 'livewire:error' && /budget/.test(event.detail?.message || '')).length, 1)
})
