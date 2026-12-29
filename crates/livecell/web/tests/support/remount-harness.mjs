// 重挂用例共用的浏览器替身：假 WebSocket、假 fetch、page root 与全局对象装配。
// 单个 .mjs 文件受形状门禁约束，重挂链路的用例因此拆成多个文件共用这里。
import { deferAlpine } from './alpine-boot.mjs'

export class BrowserEvent {
  constructor(type, options = {}) {
    this.type = type
    this.detail = options.detail
  }
}

export class FakeInput {
  constructor(dataset = { livecellRestore: 'field:name' }) {
    this.dataset = dataset
    this.nodeType = 1
    this.tagName = 'INPUT'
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

function listenerRegistry() {
  const listeners = new Map()
  return {
    add: (name, handler) => listeners.set(name, [...(listeners.get(name) || []), handler]),
    fire: (name, event = {}) => (listeners.get(name) || []).forEach((handler) => handler(event)),
  }
}

// 接管 window 计时器：命令 deadline、WS 退避与 capabilities 截止时间都走 window.setTimeout，flush 仍用全局 setTimeout 推进微任务与宏任务。
export function manualTimers() {
  const pending = new Map()
  let sequence = 0
  window.setTimeout = (callback, delay) => {
    pending.set(++sequence, { callback, delay })
    return sequence
  }
  window.clearTimeout = (id) => pending.delete(id)
  return {
    // 只触发调用时已登记的计时器：回调里新登记的留给下一次 fire，被回调清掉的不再触发。
    fire(delay) {
      const due = [...pending].filter(([, timer]) => delay === undefined || timer.delay === delay)
      for (const [id, timer] of due) {
        if (!pending.delete(id)) continue
        timer.callback()
      }
    },
  }
}

export function bootBrowser(root) {
  const events = []
  const morphs = []
  const scrolled = []
  const httpRequests = []
  const assigned = []
  const windowEvents = listenerRegistry()
  const documentEvents = listenerRegistry()
  FakeWebSocket.instances.length = 0
  // 退避与即时重连的抖动取固定中值：WS 首档退避 125ms、online/visible 重连 500ms，用例按这两个 delay 推进。
  Math.random = () => 0.5

  globalThis.CustomEvent = BrowserEvent
  globalThis.WebSocket = FakeWebSocket
  globalThis.HTMLElement = class {}
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.document = {
    head: { querySelectorAll: () => [] },
    addEventListener: documentEvents.add,
    visibilityState: 'visible',
    activeElement: null,
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : null),
    querySelectorAll: () => [],
    getElementById: (id) => (id === 'lc-page-a' || id === 'lc-page-b' ? root : null),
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
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target, html) {
        morphs.push({ target, html })
        return target
      },
    },
    location: { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign: (url) => assigned.push(url) },
    history: { pushState() {} },
    addEventListener: windowEvents.add,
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
  deferAlpine(globalThis.window, globalThis.document)
  return { events, morphs, scrolled, httpRequests, assigned, windowEvents, documentEvents }
}

export function makeRoot(store, controls, proof) {
  const attributes = new Map()
  return {
    isConnected: true,
    dataset: { livecellEndpoint: '/_livecell', livecellConnection: 'connection-a', livecellPage: 'page-a', livecellId: 'page-a', livecellCsrf: 'csrf-a', livecellRevision: '3' },
    store,
    controls,
    proof,
    setAttribute(name, value) {
      attributes.set(name, String(value))
    },
    getAttribute(name) {
      return attributes.get(name) ?? null
    },
    removeAttribute(name) {
      attributes.delete(name)
    },
    querySelector(selector) {
      if (selector === '[data-livecell-recovery-proof]' && this.proof) return { dataset: { livecellRecoveryProof: this.proof } }
      return selector === 'script[data-livecell-store]' && this.store !== null ? { textContent: this.store } : null
    },
    querySelectorAll(selector) {
      return selector === '[data-livecell-restore]' ? this.controls : []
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
      effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-b">B</main>' }],
    }),
  }
}
