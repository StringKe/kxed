import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { deferAlpine } from '#tests/alpine-boot'

it('普通 morph 失败时关闭连接并报错，不整页重载', async () => {
  const errors = []
  const assigned = []
  const browser = installBrowser(errors, assigned)
  const root = browser.root
  const session = new PageSession(new KxedHooks())
  session.start()
  const socket = FakeWebSocket.instances.at(-1)
  socket.emit('open')
  const connect = socket.sent[0]
  socket.respond(response(connect, root, []))
  await until(() => socket.ready)

  const result = session.send('explode')
  const request = socket.sent[1]
  socket.respond(response(request, root, [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">fail-morph</main>' }], 1))

  await expect(result).rejects.toThrow(/morph exploded/)
  expect(assigned).toStrictEqual([])
  expect(errors.length).toBe(1)
  expect(errors[0].message).toMatch(/morph exploded/)
  expect(socket.closed).toBe(1)
})

it('导航 morph 之后 self dispatch 派发到当前页面根节点', async () => {
  const errors = []
  const assigned = []
  const browser = installBrowser(errors, assigned)
  const session = new PageSession(new KxedHooks())
  session.start()
  const socket = FakeWebSocket.instances.at(-1)
  socket.emit('open')
  const connect = socket.sent[0]
  socket.respond(response(connect, browser.root, []))
  await until(() => socket.ready)

  const result = session.navigate('/b')
  const request = socket.sent[1]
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
  expect(current.events[0].type).toBe('page-ready')
  expect(current.events[0].detail).toStrictEqual(['page-b'])
  expect(assigned).toStrictEqual([])
  expect(errors).toStrictEqual([])
})

class FakeElement {
  constructor() {
    this.id = 'lc-page-a'
    this.isConnected = true
    this.events = []
    this.dataset = {
      livecellEndpoint: '/_livecell',
      livecellConnection: 'connection-a',
      livecellPage: 'page-a',
      livecellCommandTransport: 'websocket',
      livecellCsrf: 'csrf-a',
      livecellRevision: '0',
    }
  }

  setAttribute() {}

  addEventListener() {}

  removeEventListener() {}

  querySelectorAll() {
    return []
  }

  dispatchEvent(event) {
    this.events.push(event)
    return true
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
    this.ready = false
    this.closed = 0
    FakeWebSocket.instances.push(this)
  }

  addEventListener(name, handler) {
    this.listeners.set(name, handler)
  }

  emit(name, payload = {}) {
    this.listeners.get(name)?.(payload)
  }

  respond(value) {
    this.emit('message', { data: JSON.stringify(value) })
  }

  send(value) {
    this.sent.push(JSON.parse(value))
  }

  close() {
    this.closed += 1
    this.readyState = FakeWebSocket.CLOSING
  }
}

function installBrowser(errors, assigned) {
  const root = new FakeElement()
  let currentRoot = root
  const documentListeners = new Map()
  const windowListeners = new Map()
  globalThis.Element = FakeElement
  globalThis.HTMLElement = FakeElement
  globalThis.HTMLInputElement = class {}
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.HTMLButtonElement = class {}
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.document = {
    activeElement: null,
    head: { querySelectorAll: () => [], appendChild() {} },
    addEventListener: (name, handler) => documentListeners.set(name, handler),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? currentRoot : null),
    querySelectorAll: () => [],
    getElementById: (id) => (id === currentRoot.id ? currentRoot : null),
  }
  const location = { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign: (url) => assigned.push(url) }
  globalThis.window = {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target, html) {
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
    history: { pushState() {} },
    addEventListener: (name, handler) => windowListeners.set(name, handler),
    dispatchEvent(event) {
      if (event.type === 'livecell:connected') FakeWebSocket.instances.at(-1).ready = true
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  }
  globalThis.history = window.history
  globalThis.requestAnimationFrame = (callback) => setTimeout(() => callback(0), 0)
  globalThis.cancelAnimationFrame = clearTimeout
  globalThis.WebSocket = FakeWebSocket
  deferAlpine(globalThis.window, globalThis.document)
  return { root, currentRoot: () => currentRoot }
}

function response(request, root, effects, revision = 0) {
  return { version: 1, page: root.dataset.livecellPage, event_id: request.event_id, revision, returns: [], dispatches: [], assets: [], effects }
}

async function until(predicate) {
  for (let attempt = 0; attempt < 50; attempt += 1) {
    if (predicate()) return
    await new Promise((resolve) => setTimeout(resolve, 0))
  }
  expect.unreachable('条件一直没有满足')
}
