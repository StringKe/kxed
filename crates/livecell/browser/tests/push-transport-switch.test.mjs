import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { bootstrap } from '../bootstrap.ts'
import { ClientRegistry, HttpClient, SseClient, WebTransportClient, WsClient, clients, composeClient } from '../clients/index.ts'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, settleFrames } from './support/remount-harness.mjs'

const encoder = new TextEncoder()

function makeSseStream() {
  let controller
  const body = new ReadableStream({
    start(ctrl) {
      controller = ctrl
    },
  })
  return {
    body,
    push(chunk) {
      controller.enqueue(encoder.encode(chunk))
    },
    close() {
      try {
        controller.close()
      } catch {
        // ignore closed stream
      }
    },
  }
}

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

test('data-livecell-push="sse" connects /stream, applies push, hot-rebinds via /stream/rebind, and stops on kxed.unauthorized', async () => {
  const root = makePushRoot('sse', { livecellGuard: 'admin' })
  const { events, morphs } = bootPushBrowser(root)
  const streamCalls = []
  const rebindCalls = []
  const postCalls = []
  let rebindSucceeds = true
  let activeStream = null

  globalThis.fetch = (url, init = {}) => {
    const target = String(url)
    if (target.endsWith('/stream/rebind')) {
      rebindCalls.push({ url: target, method: init.method, headers: init.headers })
      return Promise.resolve({
        ok: rebindSucceeds,
        status: rebindSucceeds ? 200 : 409,
        json: async () => ({ rebound: rebindSucceeds }),
      })
    }
    if (target.endsWith('/stream')) {
      activeStream = makeSseStream()
      const streamId = `sse-${streamCalls.length + 1}`
      streamCalls.push({ url: target, headers: init.headers, streamId, stream: activeStream })
      return Promise.resolve({
        ok: true,
        status: 200,
        headers: new Headers({ 'x-livecell-stream-id': streamId }),
        body: activeStream.body,
      })
    }
    if (!init.body) {
      return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    }
    const request = JSON.parse(init.body)
    let resolve
    const promise = new Promise((done) => {
      resolve = done
    })
    postCalls.push({ request, resolve })
    return promise
  }

  new PageSession(new KxedHooks()).start()
  await flush()

  assert.equal(FakeWebSocket.instances.length, 0)
  assert.equal(streamCalls.length, 1)
  assert.equal(streamCalls[0].headers['X-Livecell-Page'], 'page-a')
  assert.equal(streamCalls[0].headers['X-Livecell-Connection'], 'connection-a')
  assert.equal(streamCalls[0].headers['X-Livecell-Csrf'], 'csrf-a')
  assert.equal(streamCalls[0].headers['X-Livecell-Revision'], '3')
  assert.equal(streamCalls[0].headers['X-Livecell-Guard'], 'admin')

  // 首帧 connect 与实时推送经 ResponseApply 生效
  activeStream.push(`id: 1\ndata: ${JSON.stringify({ version: 1, page: 'page-a', event_id: 'sse-connect', revision: 3, returns: [], assets: [], effects: [] })}\n\n`)
  activeStream.push(`id: 2\ndata: ${JSON.stringify({ version: 1, page: 'page-a', revision: 4, returns: [], assets: [], effects: [{ kind: 'morph', target: 'page-a', html: '<div id="lc-page-a">pushed</div>' }] })}\n\n`)
  await settleFrames()
  assert.equal(root.dataset.livecellRevision, '4')
  assert.ok(morphs.some((m) => m.html.includes('pushed')))

  // POST 切页触发同流热切绑 POST /stream/rebind，不重建 GET /stream
  const nav1 = window.$kxed.navigate('/page-b')
  postCalls.at(-1).resolve(navResponse(postCalls.at(-1).request, 'page-b', 'sse', 0))
  await nav1
  await flush()
  assert.equal(rebindCalls.length, 1)
  assert.equal(rebindCalls[0].method, 'POST')
  assert.equal(rebindCalls[0].headers['X-Livecell-Stream-Id'], 'sse-1')
  assert.equal(rebindCalls[0].headers['X-Livecell-Page'], 'page-b')
  assert.equal(streamCalls.length, 1, 'hot rebind reuses the active SSE stream')

  // rebind 返回失败时自动重连新页 GET /stream
  rebindSucceeds = false
  const nav2 = window.$kxed.navigate('/page-c')
  postCalls.at(-1).resolve(navResponse(postCalls.at(-1).request, 'page-c', 'sse', 0))
  await nav2
  await flush()
  assert.equal(rebindCalls.length, 2)
  assert.equal(streamCalls.length, 2, 'failed rebind falls back to opening a new SSE stream')
  assert.equal(streamCalls[1].headers['X-Livecell-Page'], 'page-c')

  // 收到 kxed.unauthorized 立即停止重连并走失效路径
  let unauthorizedFired = false
  const origDispatch = window.dispatchEvent
  window.dispatchEvent = (event) => {
    if (event.type === 'livecell:unauthorized') {
      unauthorizedFired = true
      return false
    }
    return origDispatch(event)
  }
  activeStream.push('event: kxed.unauthorized\ndata: unauthorized\n\n')
  await flush()
  assert.equal(unauthorizedFired, true)
  assert.equal(streamCalls.length, 2, 'kxed.unauthorized stops reconnecting')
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

test('data-livecell-push="webtransport" degrades to SseClient when WebTransport or wt-url is unavailable', async () => {
  const root = makePushRoot('webtransport')
  bootPushBrowser(root)
  const streamCalls = []
  globalThis.fetch = (url, init = {}) => {
    const target = String(url)
    if (target.endsWith('/stream')) {
      const s = makeSseStream()
      streamCalls.push({ url: target, headers: init.headers })
      return Promise.resolve({ ok: true, status: 200, headers: new Headers({ 'x-livecell-stream-id': 'sse-fallback' }), body: s.body })
    }
    return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: {} }) })
  }

  new PageSession(new KxedHooks()).start()
  await flush()
  assert.equal(FakeWebSocket.instances.length, 0)
  assert.equal(streamCalls.length, 1)
  assert.equal(streamCalls[0].headers['X-Livecell-Page'], 'page-a')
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

  bootstrap()
  await import('../bundles/clients.ts')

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
