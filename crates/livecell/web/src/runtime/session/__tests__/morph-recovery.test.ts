import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { deferAlpine } from '#tests/alpine-boot'
import { defined } from '#tests/defined'

const lastSocket = () => defined(FakeWebSocket.instances.at(-1), 'WebSocket')
const sentAt = (socket: FakeWebSocket, index: number) => defined(socket.sent[index], `第 ${index} 帧`)

it('普通 morph 失败时关闭连接并报错，不整页重载', async () => {
  const errors: unknown[] = []
  const assigned: string[] = []
  const browser = installBrowser(errors, assigned)
  const root = browser.root
  const session = new PageSession(new KxedHooks())
  session.start()
  const socket = lastSocket()
  socket.emit('open')
  const connect = sentAt(socket, 0)
  socket.respond(response(connect, root, []))
  await until(() => socket.ready)

  const result = session.send('explode')
  const request = sentAt(socket, 1)
  socket.respond(response(request, root, [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">fail-morph</main>' }], 1))

  await expect(result).rejects.toThrow(/morph exploded/)
  expect(assigned).toStrictEqual([])
  expect(errors.length).toBe(1)
  expect((errors[0] as Error).message).toMatch(/morph exploded/)
  expect(socket.closed).toBe(1)
})

it('导航 morph 之后 self dispatch 派发到当前页面根节点', async () => {
  const errors: unknown[] = []
  const assigned: string[] = []
  const browser = installBrowser(errors, assigned)
  const session = new PageSession(new KxedHooks())
  session.start()
  const socket = lastSocket()
  socket.emit('open')
  const connect = sentAt(socket, 0)
  socket.respond(response(connect, browser.root, []))
  await until(() => socket.ready)

  const result = session.navigate('/b')
  const request = sentAt(socket, 1)
  socket.respond({
    version: 1,
    page: 'page-b',
    connection: 'connection-b',
    csrf: 'csrf-b',
    event_id: request.event_id,
    revision: 0,
    returns: [],
    dispatches: [{ name: 'page-ready', params: ['page-b'], self: true }],
    assets: [],
    effects: [
      { kind: 'morph', target: 'page-a', html: '<main id="lc-page-b">replace-root</main>' },
      { kind: 'navigate', url: '/b' },
    ],
  })

  await result
  const current = browser.currentRoot()
  expect(current).not.toBe(browser.root)
  expect(browser.root.events).toStrictEqual([])
  expect(current.events[0]?.type).toBe('page-ready')
  expect(current.events[0]?.detail).toStrictEqual(['page-b'])
  expect(assigned).toStrictEqual([])
  expect(errors).toStrictEqual([])
})

interface DispatchedEvent {
  type: string
  detail: unknown
}

class FakeElement {
  id = 'lc-page-a'
  isConnected = true
  events: DispatchedEvent[] = []
  dataset: Record<string, string> = {
    livecellEndpoint: '/_livecell',
    livecellConnection: 'connection-a',
    livecellPage: 'page-a',
    livecellCommandTransport: 'websocket',
    livecellCsrf: 'csrf-a',
    livecellRevision: '0',
  }

  setAttribute() {}

  addEventListener() {}

  removeEventListener() {}

  querySelectorAll() {
    return []
  }

  dispatchEvent(event: DispatchedEvent) {
    this.events.push(event)
    return true
  }
}

class FakeWebSocket {
  static OPEN = 1
  static CLOSING = 2
  static instances: FakeWebSocket[] = []
  readyState = FakeWebSocket.OPEN
  listeners = new Map<string, (payload: object) => void>()
  sent: WireMessage[] = []
  ready = false
  closed = 0

  constructor() {
    FakeWebSocket.instances.push(this)
  }

  addEventListener(name: string, handler: (payload: object) => void) {
    this.listeners.set(name, handler)
  }

  emit(name: string, payload = {}) {
    this.listeners.get(name)?.(payload)
  }

  respond(value: object) {
    this.emit('message', { data: JSON.stringify(value) })
  }

  send(value: string) {
    this.sent.push(JSON.parse(value) as WireMessage)
  }

  close() {
    this.closed += 1
    this.readyState = FakeWebSocket.CLOSING
  }
}

function installBrowser(errors: unknown[], assigned: string[]) {
  const root = new FakeElement()
  let currentRoot = root
  const documentListeners = new Map<string, (event: object) => void>()
  const windowListeners = new Map<string, (event: object) => void>()
  vi.stubGlobal('Element', FakeElement)
  vi.stubGlobal('HTMLElement', FakeElement)
  vi.stubGlobal('HTMLInputElement', class {})
  vi.stubGlobal('HTMLSelectElement', class {})
  vi.stubGlobal('HTMLTextAreaElement', class {})
  vi.stubGlobal('HTMLButtonElement', class {})
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown

      constructor(type: string, options: { detail?: unknown } = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  vi.stubGlobal('document', {
    activeElement: null,
    head: { querySelectorAll: () => [], appendChild() {} },
    addEventListener: (name: string, handler: (event: object) => void) => documentListeners.set(name, handler),
    querySelector: (selector: string) => (selector === '[data-livecell-page]' ? currentRoot : null),
    querySelectorAll: () => [],
    getElementById: (id: string) => (id === currentRoot.id ? currentRoot : null),
  })
  const location = { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign: (url: string) => assigned.push(url) }
  const history = { pushState() {} }
  vi.stubGlobal('window', {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target: FakeElement, html: string) {
        if (html.includes('fail-morph')) throw new Error('morph exploded')
        if (html.includes('replace-root')) {
          const replacement = new FakeElement()
          replacement.id = 'lc-page-b'
          replacement.dataset = { ...target.dataset }
          target.isConnected = false
          currentRoot = replacement
          return replacement
        }
        return target
      },
    },
    location,
    history,
    addEventListener: (name: string, handler: (event: object) => void) => windowListeners.set(name, handler),
    dispatchEvent(event: { type: string; detail: unknown }) {
      if (event.type === 'livecell:connected') lastSocket().ready = true
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  })
  vi.stubGlobal('history', history)
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => setTimeout(() => callback(0), 0))
  vi.stubGlobal('cancelAnimationFrame', clearTimeout)
  vi.stubGlobal('WebSocket', FakeWebSocket)
  deferAlpine(window, document)
  return { root, currentRoot: () => currentRoot }
}

function response(request: WireMessage, root: FakeElement, effects: object[], revision = 0) {
  return { version: 1, page: root.dataset['livecellPage'], event_id: request.event_id, revision, returns: [], dispatches: [], assets: [], effects }
}

async function until(predicate: () => boolean) {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    if (predicate()) return
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
  expect.unreachable('条件一直没有满足')
}
