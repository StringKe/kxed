import { PageSession } from '#runtime/session/page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { deferAlpine } from '#tests/alpine-boot'

export class FakeEl {
  constructor(tag, attrs = {}, textContent = '') {
    this.nodeName = tag.toUpperCase()
    this.attrs = new Map(Object.entries(attrs))
    this.children = []
    this.parentElement = null
    this.textContent = textContent
    this.dataset = {}
    this.rootDoc = false
  }
  get isConnected() {
    let cur = this
    while (cur.parentElement) cur = cur.parentElement
    return cur.rootDoc === true
  }
  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null
  }
  hasAttribute(name) {
    return this.attrs.has(name)
  }
  setAttribute(name, value) {
    this.attrs.set(name, String(value))
  }
  removeAttribute(name) {
    this.attrs.delete(name)
  }
  append(...nodes) {
    for (const node of nodes) {
      node.remove()
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  replaceChildren(...nodes) {
    for (const child of this.children.slice()) child.remove()
    this.append(...nodes)
  }
  remove() {
    if (!this.parentElement) return
    const list = this.parentElement.children
    const at = list.indexOf(this)
    if (at >= 0) list.splice(at, 1)
    this.parentElement = null
  }
  matches(selector) {
    if (selector === '[data-livecell-island-id][data-livecell-island-kind]') return this.hasAttribute('data-livecell-island-id') && this.hasAttribute('data-livecell-island-kind')
    if (selector === 'script[data-livecell-island-payload]') return this.nodeName === 'SCRIPT' && this.hasAttribute('data-livecell-island-payload')
    if (selector === '[data-livecell-ignore]') return this.hasAttribute('data-livecell-ignore')
    return false
  }
  querySelectorAll(selector) {
    const out = []
    for (const child of this.children) {
      if (child.matches(selector)) out.push(child)
      out.push(...child.querySelectorAll(selector))
    }
    return out
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
}

export function makeIslandNode({ id, kind, hash, payload, events, ignoreValue = '' }) {
  const attrs = { 'data-livecell-key': `island:${id}`, 'data-livecell-island-id': id, 'data-livecell-island-kind': kind, 'data-livecell-island-hash': hash }
  if (events !== undefined) attrs['data-livecell-island-events'] = JSON.stringify(events)
  const island = new FakeEl('div', attrs)
  const script = new FakeEl('script', { type: 'application/json', 'data-livecell-island-payload': '' }, payload)
  const mount = new FakeEl('div', { class: 'kxed-island-mount', 'data-livecell-key': `island-mount:${id}`, 'data-livecell-ignore': ignoreValue })
  island.append(script, mount)
  return { island, script, mount }
}

export function setupIslandHarness(initialIslands = []) {
  const errors = []
  const observerCallbacks = []
  const documentListeners = new Map()
  const windowListeners = new Map()
  const calls = []

  class FakeMutationObserver {
    constructor(cb) {
      this.cb = cb
      this.connected = false
      observerCallbacks.push(this)
    }
    observe() {
      this.connected = true
    }
    disconnect() {
      this.connected = false
    }
    triggerRemoved(nodes) {
      if (this.connected) this.cb([{ removedNodes: nodes }])
    }
  }

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances = []
    constructor() {
      this.readyState = FakeWebSocket.OPEN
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
      const parsed = JSON.parse(payload)
      this.sent.push(parsed)
      if (parsed.calls?.length) calls.push(parsed)
    }
    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  const root = new FakeEl('main', { id: 'lc-page-a' })
  root.rootDoc = true
  root.dataset = { livecellEndpoint: '/_livecell', livecellConnection: 'conn-1', livecellPage: 'page-a', livecellCsrf: 'csrf-1', livecellRevision: '0', livecellCommandTransport: 'websocket' }
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  root.dispatchEvent = () => true
  for (const node of initialIslands) root.append(node)

  globalThis.Element = FakeEl
  globalThis.HTMLElement = FakeEl
  globalThis.HTMLInputElement = class {}
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.MutationObserver = FakeMutationObserver
  globalThis.WebSocket = FakeWebSocket
  globalThis.CustomEvent = class {
    constructor(type, opts = {}) {
      this.type = type
      this.detail = opts.detail
    }
  }
  globalThis.document = {
    readyState: 'complete',
    activeElement: null,
    documentElement: root,
    createElement: (tag) => new FakeEl(tag),
    head: { querySelectorAll: () => [], appendChild() {} },
    addEventListener: (name, fn) => documentListeners.set(name, fn),
    removeEventListener: (name) => documentListeners.delete(name),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? root : root.querySelector(selector)),
    querySelectorAll: (selector) => root.querySelectorAll(selector),
    getElementById: (id) => (id === 'lc-page-a' ? root : null),
  }
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  globalThis.window = {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target, html, options) {
        if (typeof html === 'function') html(target, options)
        return target
      },
    },
    location: { href: 'http://example.test/', origin: 'http://example.test', pathname: '/', search: '', assign() {} },
    history: { pushState() {} },
    addEventListener: (name, fn) => windowListeners.set(name, fn),
    dispatchEvent(event) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  }
  globalThis.history = globalThis.window.history
  globalThis.requestAnimationFrame = (cb) => {
    setTimeout(() => cb(0), 0)
    return 1
  }
  globalThis.cancelAnimationFrame = () => {}
  globalThis.fetch = async () => ({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }) })

  deferAlpine(globalThis.window, globalThis.document)
  const hooks = new KxedHooks()
  const session = new PageSession(hooks)
  session.start()
  const socket = FakeWebSocket.instances.at(-1)
  socket.emit('open')
  const connect = socket.sent[0]
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 0, assets: [], effects: [] }) })

  return { hooks, session, root, socket, errors, calls, observerCallbacks, windowListeners }
}
