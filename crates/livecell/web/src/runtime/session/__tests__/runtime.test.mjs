import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { deferAlpine } from '#tests/alpine-boot'

it('runtime 在切页前后让页面作用域、扩展、插件与返回值保持一致', async () => {
  const listeners = new Map()
  const errors = []
  const morphs = []
  const historyUrls = []
  const httpRequests = []
  const assignedUrls = []
  const applicationOrder = []
  let pendingInput = null
  const root = {
    isConnected: true,
    dataset: {
      livecellEndpoint: '/_livecell',
      livecellConnection: 'connection-a',
      livecellPage: 'page-a',
      livecellCommandTransport: 'websocket',
      livecellCsrf: 'csrf-a',
      livecellRevision: '3',
      livecellGuard: 'admin',
    },
    setAttribute() {},
    addEventListener() {},
    removeEventListener() {},
    querySelectorAll: () => [],
    dispatchEvent(event) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
  }
  const notifications = { isConnected: true, dataset: {}, setAttribute() {}, querySelectorAll: () => [] }

  class BrowserEvent {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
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
      this.sent.push(JSON.parse(payload))
    }

    close() {
      this.readyState = FakeWebSocket.CLOSING
    }
  }

  class FakeInput {
    constructor() {
      this.checked = false
      this.dataset = { livecellModel: 'name', livecellEvents: 'input', livecellDebounce: '20', livecellProbe: 'ready' }
      this.isConnected = true
      this.type = 'text'
      this.value = 'Alice'
    }

    closest(selector) {
      return selector === '[data-livecell-model]' || selector === '[data-livecell-probe]' ? this : null
    }

    setAttribute() {}
  }

  globalThis.CustomEvent = BrowserEvent
  globalThis.WebSocket = FakeWebSocket
  globalThis.HTMLInputElement = FakeInput
  globalThis.Element = FakeInput
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.document = {
    activeElement: null,
    head: {
      querySelectorAll() {
        return []
      },
      appendChild(element) {
        applicationOrder.push(`asset:${element.getAttribute('data-kxed-asset')}`)
        queueMicrotask(() => element.listeners.get(element.href?.includes('broken') ? 'error' : 'load')?.())
      },
    },
    createElement() {
      const attributes = new Map()
      const listeners = new Map()
      return {
        listeners,
        setAttribute(name, value) {
          attributes.set(name, value)
        },
        getAttribute(name) {
          return attributes.get(name) || null
        },
        addEventListener(name, handler) {
          listeners.set(name, handler)
        },
        remove() {},
      }
    },
    addEventListener(name, handler) {
      listeners.set(name, handler)
    },
    querySelector(selector) {
      return selector === '[data-livecell-page]' ? root : null
    },
    querySelectorAll: () => [],
    getElementById(id) {
      if (id === 'lc-page-a' || id === `lc-${root.dataset.livecellPage}`) return root
      return id === 'lc-livecell-notifications' ? notifications : null
    },
  }
  Object.defineProperty(globalThis, 'navigator', {
    value: {
      sendBeacon() {
        return true
      },
    },
    configurable: true,
  })
  globalThis.window = {
    matchMedia: () => new EventTarget(),
    Alpine: {
      magic() {},
    },
    Kxed: {
      patchDomTree(target, html) {
        applicationOrder.push('morph')
        morphs.push({ target, html })
        if (pendingInput) pendingInput.isConnected = false
        return target
      },
    },
    location: { href: 'http://example.test/a', origin: 'http://example.test', pathname: '/a', search: '', assign: (url) => assignedUrls.push(url) },
    history: {
      pushState(_state, _title, url) {
        historyUrls.push(url)
      },
    },
    addEventListener(name, handler) {
      listeners.set(name, handler)
    },
    dispatchEvent(event) {
      if (event.type === 'livecell:error') errors.push(event.detail)
      return true
    },
    setTimeout,
    clearTimeout,
  }
  globalThis.history = globalThis.window.history
  globalThis.requestAnimationFrame = (callback) => {
    setTimeout(() => callback(0), 0)
    return 1
  }
  globalThis.cancelAnimationFrame = () => {}
  globalThis.fetch = async (_url, init = {}) => {
    httpRequests.push(init.method || 'GET')
    if (!init.body) return { ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }) }
    const outgoing = JSON.parse(init.body)
    const revision = Number(root.dataset.livecellRevision) + (init.method === 'QUERY' ? 0 : 1)
    return { ok: true, json: async () => ({ version: 1, page: root.dataset.livecellPage, event_id: outgoing.event_id, revision, returns: [init.method], assets: [], effects: [] }) }
  }

  deferAlpine(globalThis.window, globalThis.document)
  const hooks = new KxedHooks()
  new PageSession(hooks).start()

  const socket = FakeWebSocket.instances[0]
  socket.emit('open')
  const connect = socket.sent[0]
  expect(connect.guard).toBe('admin')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 3, assets: [], effects: [] }) })
  await new Promise((resolve) => setTimeout(resolve, 0))

  let received = 0
  let directiveExpression = ''
  let pluginSetups = 0
  let pluginCleanups = 0
  window.$kxed.hook('message.received', () => {
    received += 1
  })
  window.$kxed.directive('probe', ['change'], (_element, _event, expression) => {
    directiveExpression = expression
  })
  const plugin = {
    name: 'test:probe',
    setup() {
      pluginSetups += 1
      return () => {
        pluginCleanups += 1
      }
    },
  }
  const disposePlugin = window.$kxed.use(plugin)
  expect(window.$kxed.use(plugin)).toBe(disposePlugin)
  listeners.get('change')({ target: new FakeInput() })
  pendingInput = new FakeInput()
  listeners.get('input')({ target: pendingInput })
  const navigationResult = window.$kxed.navigate('/b')
  const navigate = socket.sent[1]
  expect(navigate.kind).toBe('navigate')
  expect(socket.sent.length).toBe(2)
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-b',
      connection: 'connection-b',
      csrf: 'csrf-b',
      event_id: navigate.event_id,
      revision: 0,
      returns: ['page-b'],
      assets: [{ kind: 'style', key: 'style:file:page-b', source: { kind: 'file', url: 'assets/0123456789abcdef/page-b.css' } }],
      effects: [
        { kind: 'morph', target: 'page-a', html: '<main id="lc-page-b">B</main>' },
        { kind: 'morph', target: 'livecell-notifications', html: '<div id="lc-livecell-notifications"></div>' },
        { kind: 'navigate', url: '/b' },
      ],
    }),
  })

  await new Promise((resolve) => setTimeout(resolve, 40))
  expect(await navigationResult).toStrictEqual({ value: 'page-b', returns: ['page-b'], revision: 0 })

  expect(root.dataset.livecellPage).toBe('page-b')
  expect(root.dataset.livecellRevision).toBe('0')
  expect(historyUrls).toStrictEqual(['/b'])
  expect(morphs.length).toBe(2)
  expect(applicationOrder.slice(0, 3)).toStrictEqual(['asset:style:file:page-b', 'morph', 'morph'])
  expect(morphs[1].target).toBe(notifications)
  expect(morphs[1].html.includes('data-notification-id')).toBe(false)
  expect(errors.length).toBe(0)
  expect(socket.sent.length).toBe(2)
  expect(received).toBe(1)
  expect(directiveExpression).toBe('ready')
  expect(pluginSetups).toBe(1)
  disposePlugin()
  expect(pluginCleanups).toBe(1)

  expect(await window.$kxed.request.get()).toStrictEqual({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] })
  expect((await window.$kxed.request.post({ calls: [{ method: 'save' }] })).value).toBe('POST')
  expect((await window.$kxed.request.query({ calls: [{ method: 'lookup' }] })).value).toBe('QUERY')
  const wsResult = window.$kxed.request.websocket({ calls: [{ method: 'refresh' }] })
  const wsRequest = socket.sent.at(-1)
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-b', event_id: wsRequest.event_id, revision: 2, returns: ['WS'], assets: [], effects: [] }) })
  expect((await wsResult).value).toBe('WS')
  const batchResult = window.$kxed.request.batch(
    {
      updates: [{ path: 'filters.status', value: 'active' }],
      calls: [{ method: 'refresh', params: [142, { page: 2 }], metadata: { source: 'test' } }],
    },
    { transport: 'websocket' },
  )
  const batchRequest = socket.sent.at(-1)
  expect(batchRequest.updates).toStrictEqual([{ path: 'filters.status', value: 'active' }])
  expect(batchRequest.calls).toStrictEqual([{ method: 'refresh', params: [142, { page: 2 }], metadata: { source: 'test' } }])
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-b', event_id: batchRequest.event_id, revision: 3, returns: ['BATCH'], assets: [], effects: [] }) })
  expect((await batchResult).value).toBe('BATCH')

  const failedCommand = window.$kxed.request.websocket({ calls: [{ method: 'first' }, { method: 'fail' }] })
  const failedCommandRequest = socket.sent.at(-1)
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-b',
      event_id: failedCommandRequest.event_id,
      revision: 4,
      returns: [1],
      error: { code: 'component_error', message: 'second call failed', operation_index: 1, target: 'fail' },
      assets: [],
      effects: [{ kind: 'morph', target: 'page-b', html: '<main id="lc-page-b">failed state</main>' }],
    }),
  })
  await expect(failedCommand).rejects.toSatisfy((error) => error.name === 'KxedCommandError' && error.code === 'component_error' && error.operationIndex === 1 && error.target === 'fail' && error.revision === 4 && error.returns[0] === 1)
  expect(root.dataset.livecellRevision).toBe('4')
  expect(morphs.at(-1).html.includes('failed state')).toBe(true)

  const morphCount = morphs.length
  const errorCount = errors.length
  const failedNavigation = window.$kxed.navigate('/broken')
  const failedRequest = socket.sent.at(-1)
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-broken',
      connection: 'connection-broken',
      csrf: 'csrf-broken',
      event_id: failedRequest.event_id,
      revision: 0,
      assets: [{ kind: 'style', key: 'style:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.css' } }],
      effects: [
        { kind: 'morph', target: 'page-b', html: '<main id="lc-page-broken">broken</main>' },
        { kind: 'navigate', url: '/broken' },
      ],
    }),
  })
  await expect(failedNavigation).rejects.toThrow(/failed to load/)
  expect(root.dataset.livecellPage).toBe('page-b')
  expect(morphs.length).toBe(morphCount)
  expect(errors.length).toBe(errorCount + 1)
  expect(assignedUrls).toStrictEqual(['http://example.test/broken'])
  expect(httpRequests).toStrictEqual(['GET', 'POST', 'QUERY'])
})
