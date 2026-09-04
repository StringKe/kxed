// 重挂用例共用的浏览器替身：假 WebSocket、假 fetch、page root 与全局对象装配。
// 单个 .mjs 文件受形状门禁约束，重挂链路的用例因此拆成多个文件共用这里。

export class BrowserEvent {
  constructor(type, options = {}) {
    this.type = type
    this.detail = options.detail
  }
}

export class FakeInput {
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

export class FakeWebSocket {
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

export async function flush() {
  await Promise.resolve()
  await Promise.resolve()
  await new Promise((resolve) => setTimeout(resolve, 0))
}

// morph 经 rAF 帧调度，帧回调排在 flush 的 0ms 定时器之后，需要更长的宏任务等待。
export async function settleFrames() {
  await new Promise((resolve) => setTimeout(resolve, 40))
}

export function bootBrowser(root) {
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

export function makeRoot(store, controls) {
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

export function remountResponse(request) {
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
