import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedInteractions } from '../interactions'
import { KxedHooks } from '#runtime/behavior/hooks'
import { LivecellResponseFormatError } from '#runtime/transport/http'
import { FakeWebSocket, bootBrowser, flush, makeRoot } from '#tests/remount-harness'

function startSession() {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  new PageSession(new KxedHooks()).start()
  return browser
}

it('设了 data-livecell-base 时，面板前缀之外的链接走浏览器原生跳转', () => {
  const listeners = new Map()
  const navigations = []
  const assigned = []
  installGlobals(listeners, assigned)
  const page = new FakeElement({ livecellPage: 'page-a', livecellBase: '/admin/' })
  document.pageRoot = page
  const link = new FakeElement({ livecellNavigate: '' }, page)
  link.download = ''
  link.target = ''

  new KxedInteractions({ navigate: (url) => (navigations.push(url), Promise.resolve()) }).start()

  link.href = 'http://example.test/admin'
  const rootMatch = clickEvent(link)
  listeners.get('click')(rootMatch)
  expect(rootMatch.prevented).toBe(1)

  link.href = 'http://example.test/admin/users?page=2'
  const inside = clickEvent(link)
  listeners.get('click')(inside)
  expect(inside.prevented).toBe(1)

  for (const outsideHref of ['http://example.test/sitemap.xml', 'http://example.test/', 'http://example.test/administrator']) {
    link.href = outsideHref
    const event = clickEvent(link)
    listeners.get('click')(event)
    expect(event.prevented, `${outsideHref} 不能被拦截`).toBe(0)
  }
  expect(navigations).toStrictEqual(['/admin', '/admin/users?page=2'])
  expect(assigned).toStrictEqual([])
})

it('点击后 host.navigate 因非 Livecell 响应而拒绝时，回退到 window.location.assign', async () => {
  const listeners = new Map()
  const assigned = []
  installGlobals(listeners, assigned)
  const page = new FakeElement({ livecellPage: 'page-a' })
  document.pageRoot = page
  const link = new FakeElement({ livecellNavigate: '' }, page)
  link.href = 'http://example.test/docs?lang=zh'
  link.download = ''
  link.target = ''

  new KxedInteractions({
    navigate: () => Promise.reject(new LivecellResponseFormatError(200, 'text/html; charset=utf-8')),
  }).start()

  const event = clickEvent(link)
  listeners.get('click')(event)
  expect(event.prevented).toBe(1)
  await flush()
  expect(assigned).toStrictEqual(['http://example.test/docs?lang=zh'])
})

it('navigate 收到 HTML 或 XML 等非 Livecell 响应时回退为整页跳转', async () => {
  for (const [path, contentType, body] of [
    ['/docs', 'text/html; charset=utf-8', '<!doctype html><html><body>SSR</body></html>'],
    ['/sitemap.xml', 'application/xml; charset=utf-8', '<?xml version="1.0"?><urlset/>'],
  ]) {
    const { httpRequests, assigned } = startSession()
    const failure = expect(window.$kxed.navigate(path)).rejects.toThrow(/not JSON/)
    httpRequests[0].resolve({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': contentType }),
      json: async () => JSON.parse(body),
    })
    await failure
    await flush()
    expect(assigned).toStrictEqual([`http://example.test${path}`])
  }
})

it('navigate 收到不带 Livecell 标记的 JSON 响应时回退为整页跳转', async () => {
  const { httpRequests, assigned } = startSession()
  const failure = expect(window.$kxed.navigate('/api/status')).rejects.toThrow()
  httpRequests[0].resolve({
    ok: true,
    status: 200,
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => ({ ok: true }),
  })
  await failure
  await flush()
  expect(assigned).toStrictEqual(['http://example.test/api/status'])
})

it('navigate 遇到 websocket 的 not_found 或 HTTP 404 时回退为整页跳转', async () => {
  const wsBrowser = startSession()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }),
  })
  await flush()

  const wsFailure = expect(window.$kxed.navigate('/outside')).rejects.toSatisfy((error) => {
    expect(error.name).toBe('KxedCommandError')
    expect(error.code).toBe('not_found')
    return true
  })
  const nav = socket.sent.at(-1)
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      event_id: nav.event_id,
      revision: 3,
      assets: [],
      effects: [],
      error: { code: 'not_found', message: 'not found', operation_index: 0, target: '/outside' },
    }),
  })
  await wsFailure
  await flush()
  expect(wsBrowser.assigned).toStrictEqual(['http://example.test/outside'])

  const httpBrowser = startSession()
  const notFound = expect(window.$kxed.navigate('/legacy')).rejects.toThrow()
  httpBrowser.httpRequests[0].resolve({
    ok: false,
    status: 404,
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => ({ error: 'not_found', message: 'not found', status: 404 }),
  })
  await notFound
  await flush()
  expect(httpBrowser.assigned).toStrictEqual(['http://example.test/legacy'])
})

class FakeElement {
  constructor(dataset = {}, parentElement = null) {
    this.dataset = dataset
    this.parentElement = parentElement
    this.isConnected = true
  }

  closest(selector) {
    let element = this
    while (element) {
      if (selector === '[data-livecell-page]' && Object.hasOwn(element.dataset, 'livecellPage')) return element
      if (selector === '[data-livecell-navigate]' && Object.hasOwn(element.dataset, 'livecellNavigate')) return element
      element = element.parentElement
    }
    return null
  }
}

function installGlobals(listeners, assigned) {
  globalThis.Element = FakeElement
  globalThis.HTMLElement = FakeElement
  globalThis.HTMLInputElement = class {}
  globalThis.HTMLSelectElement = class {}
  globalThis.HTMLTextAreaElement = class {}
  globalThis.document = {
    pageRoot: null,
    addEventListener: (name, handler) => listeners.set(name, handler),
    querySelector: (selector) => (selector === '[data-livecell-page]' ? globalThis.document.pageRoot : null),
  }
  globalThis.window = {
    matchMedia: () => new EventTarget(),
    location: {
      href: 'http://example.test/admin/dashboard',
      origin: 'http://example.test',
      pathname: '/admin/dashboard',
      assign: (url) => assigned.push(url),
    },
    dispatchEvent: () => true,
    setTimeout,
    clearTimeout,
  }
}

function clickEvent(target) {
  return {
    target,
    button: 0,
    metaKey: false,
    ctrlKey: false,
    shiftKey: false,
    altKey: false,
    defaultPrevented: false,
    prevented: 0,
    preventDefault() {
      this.defaultPrevented = true
      this.prevented += 1
    },
  }
}
