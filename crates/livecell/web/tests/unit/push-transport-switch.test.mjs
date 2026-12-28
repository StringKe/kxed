import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { bootstrap } from '../../src/bootstrap.ts'
import { ClientRegistry, HttpClient, SseClient, WebTransportClient, WsClient, clients, composeClient } from '../../src/clients/index.ts'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, settleFrames } from './support/remount-harness.mjs'

const encoder = new TextEncoder()

const connected = (events) => events.filter((event) => event.type === 'livecell:connected').length

function makePushRoot(pushMode, extra = {}) {
  const root = makeRoot('{}', [])
  if (pushMode !== undefined) root.dataset.livecellPush = pushMode
  Object.assign(root.dataset, extra)
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

function bootPushBrowser(root) {
  const browser = bootBrowser(root)
  const notifications = { id: 'lc-livecell-notifications', dataset: {}, querySelectorAll: () => [], getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  globalThis.document.getElementById = (id) => (id === 'lc-livecell-notifications' ? notifications : id.startsWith('lc-') ? root : null)
  return browser
}

const navResponse = (request, nextPage, nextPush, revision = 0) => ({
  ok: true,
  json: async () => ({
    version: 1,
    page: nextPage,
    connection: `conn-${nextPage}`,
    csrf: `csrf-${nextPage}`,
    event_id: request.event_id,
    revision,
    returns: [],
    assets: [],
    effects: [
      { kind: 'morph', target: nextPage, html: `<div id="lc-${nextPage}" data-livecell-push="${nextPush}">${nextPage}</div>` },
      { kind: 'navigate', url: `/${nextPage}` },
    ],
  }),
})

test('data-livecell-push="none" opens zero long-lived connections and sends commands over HTTP POST', async () => {
  const root = makePushRoot('none')
  const { httpRequests, events } = bootPushBrowser(root)
  const origFetch = globalThis.fetch
  const streamUrls = []
  globalThis.fetch = (url, init) => {
    if (String(url).includes('/stream')) streamUrls.push(url)
    return origFetch(url, init)
  }

  new PageSession(new KxedHooks()).start()
  await flush()

  assert.equal(FakeWebSocket.instances.length, 0)
  assert.equal(streamUrls.length, 0)
  assert.equal(connected(events), 1)

  const pending = window.$kxed.send('save')
  assert.equal(httpRequests.length, 1)
  assert.equal(httpRequests[0].request.kind, 'event')
  httpRequests[0].resolve({
    ok: true,
    json: async () => ({ version: 1, page: 'page-a', event_id: httpRequests[0].request.event_id, revision: 4, returns: ['saved'], assets: [], effects: [] }),
  })
  assert.equal((await pending).value, 'saved')
  assert.equal(FakeWebSocket.instances.length, 0)
  assert.equal(streamUrls.length, 0)
  assert.equal(events.filter((e) => e.type === 'livecell:offline' || e.type === 'livecell:disconnected').length, 0)
})

const rebindCases = [...Array.from({ length: 8 }, (_, mask) => ['sse', mask]), ['webtransport', 0]]

test.each(rebindCases)('%s via SSE dispatches connected exactly once per open stream, rebind mask %i', async (mode, mask) => {
  const root = makePushRoot(mode, { livecellGuard: 'admin' })
  const { events, morphs, httpRequests } = bootPushBrowser(root)
  const origFetch = globalThis.fetch
  const streams = []
  const rebinds = []
  let rebound = false
  globalThis.fetch = (url, init = {}) => {
    if (String(url).endsWith('/stream/rebind')) {
      rebinds.push(init)
      return Promise.resolve({ ok: rebound, status: rebound ? 200 : 409, json: async () => ({ rebound }) })
    }
    if (!String(url).endsWith('/stream')) return origFetch(url, init)
    return new Promise((resolve) => streams.push({ headers: init.headers, resolve }))
  }

  let opens = 0
  async function open(page) {
    assert.equal(streams.length, opens + 1)
    assert.equal(connected(events), opens)
    const { headers, resolve } = streams.at(-1)
    assert.equal(headers['X-Livecell-Page'], page)
    const { readable, writable } = new TransformStream()
    resolve(new Response(readable, { headers: { 'x-livecell-stream-id': `sse-${++opens}`, 'content-type': 'text/event-stream' } }))
    await flush()
    assert.equal(connected(events), opens)
    return writable.getWriter()
  }

  new PageSession(new KxedHooks()).start()
  await flush()
  let writer = await open('page-a')
  assert.equal(FakeWebSocket.instances.length, 0)
  assert.equal(streams[0].headers['X-Livecell-Connection'], 'connection-a')
  assert.equal(streams[0].headers['X-Livecell-Csrf'], 'csrf-a')
  assert.equal(streams[0].headers['X-Livecell-Revision'], '3')
  assert.equal(streams[0].headers['X-Livecell-Guard'], 'admin')

  const connect = { version: 1, page: 'page-a', event_id: 'sse-connect', revision: 3, returns: [], assets: [], effects: [] }
  const push = { version: 1, page: 'page-a', revision: 4, returns: [], assets: [], effects: [{ kind: 'morph', target: 'page-a', html: '<div id="lc-page-a">推送🍵</div>' }] }
  const frames = encoder.encode(`id: 1\r\ndata: ${JSON.stringify(connect)}\r\n\r\nid: 2\ndata: ${JSON.stringify(push)}\n\n`)
  const width = mask + 1
  for (let i = 0; i < frames.length; i += width) await writer.write(frames.subarray(i, i + width))
  await settleFrames()
  assert.equal(root.dataset.livecellRevision, '4')
  assert.equal(morphs.filter((m) => m.html.includes('推送🍵')).length, 1)
  assert.equal(connected(events), 1)

  const unauthorized = encoder.encode('event: kxed.unauthorized\ndata: unauthorized\n\n')
  let denied = 0
  const dispatch = window.dispatchEvent
  window.dispatchEvent = (event) => {
    if (event.type !== 'livecell:unauthorized') return dispatch(event)
    denied += 1
    return false
  }
  for (const [index, page] of ['page-b', 'page-c', 'page-d'].entries()) {
    rebound = Boolean(mask & (1 << index))
    const nav = window.$kxed.navigate(`/${page}`)
    const post = httpRequests.at(-1)
    post.resolve(navResponse(post.request, page, mode))
    await nav
    await flush()
    if (mode === 'sse') {
      assert.equal(rebinds.length, index + 1)
      const { method, headers } = rebinds.at(-1)
      assert.equal(method, 'POST')
      assert.equal(headers['X-Livecell-Stream-Id'], `sse-${opens}`)
      assert.equal(headers['X-Livecell-Page'], page)
    } else {
      assert.equal(rebinds.length, 0)
    }
    if (!rebound) {
      await writer.write(unauthorized)
      writer = await open(page)
    }
    assert.equal(denied, 0)
    assert.equal(streams.length, opens)
    assert.equal(connected(events), opens)
  }
  await writer.write(unauthorized)
  await flush()
  assert.equal(denied, 1)
  assert.equal(streams.length, opens)
  assert.equal(connected(events), opens)
  assert.equal(events.filter((e) => e.type === 'livecell:error').length, 0)
})

test('SPA navigation dynamically switches push transport across none -> websocket -> none', async () => {
  const root = makePushRoot('none')
  const { httpRequests } = bootPushBrowser(root)

  new PageSession(new KxedHooks()).start()
  const origPatch = window.Kxed.patchDomTree
  window.Kxed.patchDomTree = (target, html) => {
    const out = origPatch(target, html)
    const match = html.match(/data-livecell-push="([^"]+)"/)
    if (match) root.dataset.livecellPush = match[1]
    return out
  }
  await flush()
  assert.equal(FakeWebSocket.instances.length, 0)

  // none -> websocket：自动建连 WS
  const navToWs = window.$kxed.navigate('/dashboard')
  httpRequests.at(-1).resolve(navResponse(httpRequests.at(-1).request, 'page-dash', 'websocket', 0))
  await navToWs
  await settleFrames()
  assert.equal(FakeWebSocket.instances.length, 1)
  const ws = FakeWebSocket.instances[0]
  assert.notEqual(ws.readyState, FakeWebSocket.CLOSING)

  // websocket -> none：自动关闭并释放 WS
  const navToNone = window.$kxed.navigate('/list')
  httpRequests.at(-1).resolve(navResponse(httpRequests.at(-1).request, 'page-list', 'none', 0))
  await navToNone
  await settleFrames()
  assert.equal(ws.readyState, FakeWebSocket.CLOSING)
  assert.equal(FakeWebSocket.instances.length, 1)
})

test('bootstrap exposes window.Kxed.clients with all protocol clients and default shared registry', async () => {
  const root = makePushRoot('none')
  bootPushBrowser(root)
  globalThis.document.querySelectorAll = () => []
  globalThis.document.documentElement = { dataset: {}, getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  globalThis.Element = class {}
  globalThis.HTMLElement = class extends globalThis.Element {}
  globalThis.HTMLTableElement = class extends globalThis.HTMLElement {}
  globalThis.ResizeObserver = class {
    observe() {}
    disconnect() {}
  }
  delete window.__kxedRuntime
  delete window.Kxed

  bootstrap([])
  await import('../../src/bundles/clients.ts')

  assert.ok(window.Kxed?.clients)
  assert.equal(window.Kxed.clients.HttpClient, HttpClient)
  assert.equal(window.Kxed.clients.SseClient, SseClient)
  assert.equal(window.Kxed.clients.WsClient, WsClient)
  assert.equal(window.Kxed.clients.WebTransportClient, WebTransportClient)
  assert.equal(window.Kxed.clients.ClientRegistry, ClientRegistry)
  assert.equal(window.Kxed.clients.composeClient, composeClient)
  assert.equal(window.Kxed.clients.clients, clients)
  assert.equal(typeof window.Kxed.clients.acquire, 'function')
  assert.equal(typeof window.Kxed.clients.createStandalone, 'function')
  assert.equal(typeof window.Kxed.clients.closeAll, 'function')
})
