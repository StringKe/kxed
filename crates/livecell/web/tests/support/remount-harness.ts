// 重挂用例共用的浏览器替身：假 WebSocket、假 fetch、page root 与全局对象装配。
// 单个测试文件受形状门禁的行数约束，重挂链路的用例因此拆成多个文件共用这里。
import { vi } from 'vite-plus/test'
import type { WireMessage } from '#runtime/protocol/index'
import { deferAlpine } from './alpine-boot'

export class BrowserEvent {
  readonly type: string
  readonly detail: unknown

  constructor(type: string, options: { detail?: unknown } = {}) {
    this.type = type
    this.detail = options.detail
  }
}

export class FakeInput {
  readonly dataset: Record<string, string | undefined>
  readonly nodeType = 1
  readonly tagName = 'INPUT'
  type = 'text'
  value = 'Alice'
  defaultValue = ''
  checked = false
  defaultChecked = false
  isConnected = true

  constructor(dataset: Record<string, string | undefined> = { livecellRestore: 'field:name' }) {
    this.dataset = dataset
  }

  closest() {
    return null
  }
}

/** 发往服务端的一帧：命令，或带 `$kxed` 的探测。 */
export type SentFrame = WireMessage & { $kxed?: string; id?: string }

export class FakeWebSocket {
  static readonly OPEN = 1
  static readonly CLOSING = 2
  static readonly instances: FakeWebSocket[] = []
  readyState = 0
  readonly listeners = new Map<string, (payload: object) => void>()
  readonly sent: SentFrame[] = []

  constructor() {
    FakeWebSocket.instances.push(this)
  }

  addEventListener(name: string, handler: (payload: object) => void) {
    this.listeners.set(name, handler)
  }

  emit(name: string, payload = {}) {
    this.listeners.get(name)?.(payload)
  }

  send(payload: string) {
    this.sent.push(JSON.parse(payload) as SentFrame)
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
  const listeners = new Map<string, ((event: object) => void)[]>()
  return {
    add: (name: string, handler: (event: object) => void) => listeners.set(name, [...(listeners.get(name) ?? []), handler]),
    fire: (name: string, event = {}) => (listeners.get(name) ?? []).forEach((handler) => handler(event)),
  }
}

// 接管 window 计时器：命令 deadline、WS 退避与 capabilities 截止时间都走 window.setTimeout，flush 仍用全局 setTimeout 推进微任务与宏任务。
export function manualTimers() {
  const pending = new Map<number, { callback: () => void; delay?: number }>()
  let sequence = 0
  Object.assign(window, {
    setTimeout: (callback: () => void, delay?: number) => {
      pending.set(++sequence, { callback, delay })
      return sequence
    },
    clearTimeout: (id: number) => pending.delete(id),
  })
  return {
    // 只触发调用时已登记的计时器：回调里新登记的留给下一次 fire，被回调清掉的不再触发。
    fire(delay?: number) {
      const due = [...pending].filter(([, timer]) => delay === undefined || timer.delay === delay)
      for (const [id, timer] of due) {
        if (!pending.delete(id)) continue
        timer.callback()
      }
    },
  }
}

/** page root 的替身；缺省没有的成员由用例按需补上。 */
export interface FakeRoot {
  id?: string
  isConnected: boolean
  readonly dataset: Record<string, string | undefined>
  store: string | null
  controls: object[]
  proof?: string
  setAttribute(name: string, value: unknown): void
  getAttribute(name: string): string | null
  removeAttribute(name: string): void
  querySelector(selector: string): object | null
  querySelectorAll(selector: string): object[]
  contains(node?: unknown): boolean
  closest?(selector: string): object | null
  addEventListener?(name: string, handler: (event: object) => void): void
  removeEventListener?(name: string, handler: (event: object) => void): void
}

export function bootBrowser(root: FakeRoot) {
  const events: BrowserEvent[] = []
  const morphs: { target: unknown; html: string }[] = []
  const scrolled: [number, number][] = []
  const httpRequests: { request: WireMessage; resolve: (response: object) => void }[] = []
  const assigned: string[] = []
  const windowEvents = listenerRegistry()
  const documentEvents = listenerRegistry()
  FakeWebSocket.instances.length = 0
  // 退避与即时重连的抖动取固定中值：WS 首档退避 125ms、online/visible 重连 500ms，用例按这两个 delay 推进。
  Math.random = () => 0.5

  vi.stubGlobal('CustomEvent', BrowserEvent)
  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.stubGlobal('HTMLElement', class {})
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal('document', {
    head: { querySelectorAll: () => [] },
    addEventListener: documentEvents.add,
    visibilityState: 'visible',
    activeElement: null,
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? root : null),
    querySelectorAll: () => [],
    getElementById: (id: string) => (id === 'lc-page-a' || id === 'lc-page-b' ? root : null),
  })
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => setTimeout(() => callback(0), 0))
  vi.stubGlobal('cancelAnimationFrame', () => {})
  vi.stubGlobal('fetch', (_url: string, init?: { body?: string }) => {
    if (!init?.body) return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    const request = JSON.parse(init.body) as WireMessage
    return new Promise<object>((resolve) => {
      httpRequests.push({ request, resolve })
    })
  })
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target: unknown, html: string) {
        morphs.push({ target, html })
        return target
      },
    },
    location: { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign: (url: string) => assigned.push(url) },
    history: { pushState() {} },
    addEventListener: windowEvents.add,
    dispatchEvent(event: BrowserEvent) {
      events.push(event)
      return true
    },
    setTimeout,
    clearTimeout,
    scrollX: 12,
    scrollY: 34,
    scrollTo(x: number, y: number) {
      scrolled.push([x, y])
    },
  })
  vi.stubGlobal('history', window.history)
  vi.stubGlobal('navigator', { sendBeacon: () => true })
  deferAlpine(window, document)
  return { events, morphs, scrolled, httpRequests, assigned, windowEvents, documentEvents }
}

export function makeRoot(store: string | null, controls: object[], proof?: string): FakeRoot {
  const attributes = new Map<string, string>()
  return {
    isConnected: true,
    dataset: { livecellEndpoint: '/_livecell', livecellConnection: 'connection-a', livecellPage: 'page-a', livecellId: 'page-a', livecellCsrf: 'csrf-a', livecellRevision: '3' },
    store,
    controls,
    proof,
    setAttribute(name, value) {
      attributes.set(name, String(value as string | number | boolean))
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

export function remountResponse(request: WireMessage) {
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
