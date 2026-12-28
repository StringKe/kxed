import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedInteractions } from '../../src/dom/interactions.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { LivecellResponseFormatError } from '../../src/transports/http.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot } from './support/remount-harness.mjs'

function startSession() {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  new PageSession(new KxedHooks()).start()
  return browser
}

test('data-livecell-base lets links outside the panel prefix perform native navigation', () => {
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
  assert.equal(rootMatch.prevented, 1)

  link.href = 'http://example.test/admin/users?page=2'
  const inside = clickEvent(link)
  listeners.get('click')(inside)
  assert.equal(inside.prevented, 1)

  for (const outsideHref of ['http://example.test/sitemap.xml', 'http://example.test/', 'http://example.test/administrator']) {
    link.href = outsideHref
    const event = clickEvent(link)
    listeners.get('click')(event)
    assert.equal(event.prevented, 0, `${outsideHref} must not be intercepted`)
  }
  assert.deepEqual(navigations, ['/admin', '/admin/users?page=2'])
  assert.deepEqual(assigned, [])
})

test('interactions click falls back to window.location.assign when host.navigate rejects with a non-Livecell response', async () => {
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
  assert.equal(event.prevented, 1)
  await flush()
  assert.deepEqual(assigned, ['http://example.test/docs?lang=zh'])
})

test('navigate falls back to full-page navigation on HTML and XML non-Livecell responses', async () => {
  for (const [path, contentType, body] of [
    ['/docs', 'text/html; charset=utf-8', '<!doctype html><html><body>SSR</body></html>'],
    ['/sitemap.xml', 'application/xml; charset=utf-8', '<?xml version="1.0"?><urlset/>'],
  ]) {
    const { httpRequests, assigned } = startSession()
    const failure = assert.rejects(window.$kxed.navigate(path), /not JSON/)
    httpRequests[0].resolve({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': contentType }),
      json: async () => JSON.parse(body),
    })
    await failure
    await flush()
    assert.deepEqual(assigned, [`http://example.test${path}`])
  }
})

test('navigate falls back to full-page navigation when JSON response lacks Livecell markers', async () => {
  const { httpRequests, assigned } = startSession()
  const failure = assert.rejects(window.$kxed.navigate('/api/status'))
  httpRequests[0].resolve({
    ok: true,
    status: 200,
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => ({ ok: true }),
  })
  await failure
  await flush()
  assert.deepEqual(assigned, ['http://example.test/api/status'])
})

test('navigate falls back on websocket not_found and HTTP 404 but keeps current page on 403', async () => {
  const wsBrowser = startSession()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }),
  })
  await flush()

  const wsFailure = assert.rejects(window.$kxed.navigate('/outside'), (error) => {
    assert.equal(error.name, 'KxedCommandError')
    assert.equal(error.code, 'not_found')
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
  assert.deepEqual(wsBrowser.assigned, ['http://example.test/outside'])

  const httpBrowser = startSession()
  const notFound = assert.rejects(window.$kxed.navigate('/legacy'))
  httpBrowser.httpRequests[0].resolve({
    ok: false,
    status: 404,
    headers: new Headers({ 'content-type': 'application/json' }),
    json: async () => ({ error: 'not_found', message: 'not found', status: 404 }),
  })
  await notFound
  await flush()
  assert.deepEqual(httpBrowser.assigned, ['http://example.test/legacy'])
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
