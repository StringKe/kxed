import type { DomPatchOptions } from '#runtime/dom/dom-tree-patch'
import type { WireMessage } from '#runtime/protocol/index'
import { vi } from 'vite-plus/test'
import { PageSession } from '#runtime/session/page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { deferAlpine } from '#tests/alpine-boot'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

export class FakeEl {
  nodeName: string
  attrs: Map<string, string>
  children: FakeEl[] = []
  parentElement: FakeEl | null = null
  textContent: string
  dataset: Record<string, string> = {}
  rootDoc = false
  addEventListener?: () => void
  removeEventListener?: () => void
  dispatchEvent?: () => boolean
  declare _echartsInstance?: { alive: boolean }

  constructor(tag: string, attrs: Record<string, string> = {}, textContent = '') {
    this.nodeName = tag.toUpperCase()
    this.attrs = new Map(Object.entries(attrs))
    this.textContent = textContent
  }
  get isConnected() {
    let cur: FakeEl = this
    while (cur.parentElement) cur = cur.parentElement
    return cur.rootDoc === true
  }
  getAttribute(name: string) {
    return this.attrs.get(name) ?? null
  }
  hasAttribute(name: string) {
    return this.attrs.has(name)
  }
  setAttribute(name: string, value: string) {
    this.attrs.set(name, String(value))
  }
  removeAttribute(name: string) {
    this.attrs.delete(name)
  }
  append(...nodes: FakeEl[]) {
    for (const node of nodes) {
      node.remove()
      node.parentElement = this
      this.children.push(node)
    }
    return this
  }
  replaceChildren(...nodes: FakeEl[]) {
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
  matches(selector: string) {
    if (selector === '[data-livecell-island-id][data-livecell-island-kind]') return this.hasAttribute('data-livecell-island-id') && this.hasAttribute('data-livecell-island-kind')
    if (selector === 'script[data-livecell-island-payload]') return this.nodeName === 'SCRIPT' && this.hasAttribute('data-livecell-island-payload')
    if (selector === '[data-livecell-ignore]') return this.hasAttribute('data-livecell-ignore')
    return false
  }
  querySelectorAll(selector: string) {
    const out: FakeEl[] = []
    for (const child of this.children) {
      if (child.matches(selector)) out.push(child)
      out.push(...child.querySelectorAll(selector))
    }
    return out
  }
  querySelector(selector: string) {
    return this.querySelectorAll(selector)[0] ?? null
  }
}

export function makeIslandNode({ id, kind, hash, payload, events, ignoreValue = '' }: { id: string; kind: string; hash: string; payload: string; events?: string[]; ignoreValue?: string }) {
  const attrs: Record<string, string> = { 'data-livecell-key': `island:${id}`, 'data-livecell-island-id': id, 'data-livecell-island-kind': kind, 'data-livecell-island-hash': hash }
  if (events !== undefined) attrs['data-livecell-island-events'] = JSON.stringify(events)
  const island = new FakeEl('div', attrs)
  const script = new FakeEl('script', { type: 'application/json', 'data-livecell-island-payload': '' }, payload)
  const mount = new FakeEl('div', { class: 'kxed-island-mount', 'data-livecell-key': `island-mount:${id}`, 'data-livecell-ignore': ignoreValue })
  island.append(script, mount)
  return { island, script, mount }
}

export function setupIslandHarness(initialIslands: FakeEl[] = []) {
  const errors: unknown[] = []
  const observerCallbacks: FakeMutationObserver[] = []
  const documentListeners = new Map<string, () => void>()
  const windowListeners = new Map<string, () => void>()
  const calls: WireMessage[] = []
  let pendingPatch: ((options: DomPatchOptions) => void) | undefined

  class FakeMutationObserver {
    cb: (records: { removedNodes: FakeEl[] }[]) => void
    connected = false

    constructor(cb: (records: { removedNodes: FakeEl[] }[]) => void) {
      this.cb = cb
      observerCallbacks.push(this)
    }
    observe() {
      this.connected = true
    }
    disconnect() {
      this.connected = false
    }
    triggerRemoved(nodes: FakeEl[]) {
      if (this.connected) this.cb([{ removedNodes: nodes }])
    }
  }

  class FakeWebSocket {
    static OPEN = 1
    static CLOSING = 2
    static instances: FakeWebSocket[] = []

    readyState = FakeWebSocket.OPEN
    listeners = new Map<string, (event: object) => void>()
    sent: WireMessage[] = []

    constructor() {
      FakeWebSocket.instances.push(this)
    }
    addEventListener(name: string, handler: (event: object) => void) {
      this.listeners.set(name, handler)
    }
    emit(name: string, payload = {}) {
      this.listeners.get(name)?.(payload)
    }
    send(payload: string) {
      const parsed: WireMessage = JSON.parse(payload)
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

  vi.stubGlobal('Element', FakeEl)
  vi.stubGlobal('HTMLElement', FakeEl)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal('MutationObserver', FakeMutationObserver)
  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown

      constructor(type: string, opts: { detail?: unknown } = {}) {
        this.type = type
        this.detail = opts.detail
      }
    },
  )
  vi.stubGlobal('document', {
    readyState: 'complete',
    activeElement: null,
    documentElement: root,
    createElement: (tag: string) => new FakeEl(tag),
    head: { querySelectorAll: () => [], appendChild() {} },
    addEventListener: (name: string, fn: () => void) => documentListeners.set(name, fn),
    removeEventListener: (name: string) => documentListeners.delete(name),
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : root.querySelector(selector)),
    querySelectorAll: (selector: string) => root.querySelectorAll(selector),
    getElementById: (id: string) => (id === 'lc-page-a' ? root : null),
  })
  vi.stubGlobal('navigator', { sendBeacon: () => true })
  const history = { pushState() {} }
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target: FakeEl, _html: string, options: DomPatchOptions) {
        const patch = pendingPatch
        pendingPatch = undefined
        patch?.(options)
        return target
      },
    },
    location: { href: 'http://example.test/', origin: 'http://example.test', pathname: '/', search: '', assign() {} },
    history,
    addEventListener: (name: string, fn: () => void) => windowListeners.set(name, fn),
    dispatchEvent(event: { type: string; detail: unknown }) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  })
  vi.stubGlobal('history', history)
  vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
    setTimeout(() => cb(0), 0)
    return 1
  })
  vi.stubGlobal('cancelAnimationFrame', () => {})
  vi.stubGlobal('fetch', async () => ({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }) }))

  deferAlpine(window, document)
  const hooks = new KxedHooks()
  const session = new PageSession(hooks)
  session.start()
  const socket = defined(FakeWebSocket.instances.at(-1), '会话 socket')
  socket.emit('open')
  const connect = defined(socket.sent[0], '握手帧')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 0, assets: [], effects: [] }) })

  // 对页面根做一次 morph；patch 代替新 HTML，在打补丁的位置改动替身 DOM。
  const morph = (patch: (options: DomPatchOptions) => void) => {
    pendingPatch = patch
    hooks.morph('page-a', fake<Element>(root), '')
  }

  return { hooks, session, root, socket, errors, calls, observerCallbacks, windowListeners, morph }
}
