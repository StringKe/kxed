import { expect, it, vi } from 'vite-plus/test'
import { bootstrap } from '#runtime/session/bootstrap'
import { ClientRegistry, HttpClient, SseClient, WebTransportClient, WsClient, clients, composeClient, type KxedClientsApi } from '#sdk'
import { PageSession } from '#runtime/session/page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { FakeWebSocket, bootBrowser, flush, makeRoot, settleFrames, type BrowserEvent, type FakeRoot } from '#tests/remount-harness'

const encoder = new TextEncoder()

const connected = (events: BrowserEvent[]) => events.filter((event) => event.type === 'livecell:connected').length

function makePushRoot(pushMode: string, extra = {}) {
  const root = makeRoot('{}', [])
  root.dataset.livecellPush = pushMode
  Object.assign(root.dataset, extra)
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

function bootPushBrowser(root: FakeRoot) {
  const browser = bootBrowser(root)
  const notifications = { id: 'lc-livecell-notifications', dataset: {}, querySelectorAll: () => [], getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  Object.assign(document, { getElementById: (id: string) => (id === 'lc-livecell-notifications' ? notifications : id.startsWith('lc-') ? root : null) })
  return browser
}

const navResponse = (request: WireMessage, nextPage: string, nextPush: string, revision = 0) => ({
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

it('data-livecell-push="none" 时不建任何长连接，命令走 HTTP POST', async () => {
  const root = makePushRoot('none')
  const { httpRequests, events } = bootPushBrowser(root)
  const origFetch = globalThis.fetch
  const streamUrls: string[] = []
  vi.stubGlobal('fetch', (url: string, init?: RequestInit) => {
    if (url.includes('/stream')) streamUrls.push(url)
    return origFetch(url, init)
  })

  new PageSession(new KxedHooks()).start()
  await flush()

  expect(FakeWebSocket.instances.length).toBe(0)
  expect(streamUrls.length).toBe(0)
  expect(connected(events)).toBe(1)

  const pending = window.$kxed.send('save')
  expect(httpRequests.length).toBe(1)
  expect(httpRequests[0].request.kind).toBe('event')
  httpRequests[0].resolve({
    ok: true,
    json: async () => ({ version: 1, page: 'page-a', event_id: httpRequests[0].request.event_id, revision: 4, returns: ['saved'], assets: [], effects: [] }),
  })
  expect((await pending).value).toBe('saved')
  expect(FakeWebSocket.instances.length).toBe(0)
  expect(streamUrls.length).toBe(0)
  expect(events.filter((e) => e.type === 'livecell:offline' || e.type === 'livecell:disconnected').length).toBe(0)
})

const rebindCases: [string, number][] = [...Array.from({ length: 8 }, (_, mask): [string, number] => ['sse', mask]), ['webtransport', 0]]

it.each(rebindCases)('%s 经 SSE 推送时每条打开的流只派发一次 connected，rebind 掩码 %i', async (mode, mask) => {
  const root = makePushRoot(mode, { livecellGuard: 'admin' })
  const { events, morphs, httpRequests } = bootPushBrowser(root)
  const origFetch = globalThis.fetch
  type Init = RequestInit & { headers: Record<string, string> }
  const streams: { headers: Init['headers']; resolve: (response: Response) => void }[] = []
  const rebinds: Init[] = []
  let rebound = false
  vi.stubGlobal('fetch', (url: string, init: Init) => {
    if (url.endsWith('/stream/rebind')) {
      rebinds.push(init)
      return Promise.resolve({ ok: rebound, status: rebound ? 200 : 409, json: async () => ({ rebound }) })
    }
    if (!url.endsWith('/stream')) return origFetch(url, init)
    return new Promise<Response>((resolve) => streams.push({ headers: init.headers, resolve }))
  })

  let opens = 0
  async function open(page: string) {
    expect(streams.length).toBe(opens + 1)
    expect(connected(events)).toBe(opens)
    const { headers, resolve } = defined(streams.at(-1), '推送流')
    expect(headers['X-Livecell-Page']).toBe(page)
    const { readable, writable } = new TransformStream()
    resolve(new Response(readable, { headers: { 'x-livecell-stream-id': `sse-${++opens}`, 'content-type': 'text/event-stream' } }))
    await flush()
    expect(connected(events)).toBe(opens)
    return writable.getWriter()
  }

  new PageSession(new KxedHooks()).start()
  await flush()
  let writer = await open('page-a')
  expect(FakeWebSocket.instances.length).toBe(0)
  expect(streams[0].headers['X-Livecell-Connection']).toBe('connection-a')
  expect(streams[0].headers['X-Livecell-Csrf']).toBe('csrf-a')
  expect(streams[0].headers['X-Livecell-Revision']).toBe('3')
  expect(streams[0].headers['X-Livecell-Guard']).toBe('admin')

  const connect = { version: 1, page: 'page-a', event_id: 'sse-connect', revision: 3, returns: [], assets: [], effects: [] }
  const push = { version: 1, page: 'page-a', revision: 4, returns: [], assets: [], effects: [{ kind: 'morph', target: 'page-a', html: '<div id="lc-page-a">推送🍵</div>' }] }
  const frames = encoder.encode(`id: 1\r\ndata: ${JSON.stringify(connect)}\r\n\r\nid: 2\ndata: ${JSON.stringify(push)}\n\n`)
  const width = mask + 1
  for (let i = 0; i < frames.length; i += width) await writer.write(frames.subarray(i, i + width))
  await settleFrames()
  expect(root.dataset.livecellRevision).toBe('4')
  expect(morphs.filter((m) => m.html.includes('推送🍵')).length).toBe(1)
  expect(connected(events)).toBe(1)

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
    const post = defined(httpRequests.at(-1), '导航请求')
    post.resolve(navResponse(post.request, page, mode))
    await nav
    await flush()
    if (mode === 'sse') {
      expect(rebinds.length).toBe(index + 1)
      const { method, headers } = defined(rebinds.at(-1), 'rebind 请求')
      expect(method).toBe('POST')
      expect(headers['X-Livecell-Stream-Id']).toBe(`sse-${opens}`)
      expect(headers['X-Livecell-Page']).toBe(page)
    } else {
      expect(rebinds.length).toBe(0)
    }
    if (!rebound) {
      await writer.write(unauthorized)
      writer = await open(page)
    }
    expect(denied).toBe(0)
    expect(streams.length).toBe(opens)
    expect(connected(events)).toBe(opens)
  }
  await writer.write(unauthorized)
  await flush()
  expect(denied).toBe(1)
  expect(streams.length).toBe(opens)
  expect(connected(events)).toBe(opens)
  expect(events.filter((e) => e.type === 'livecell:error').length).toBe(0)
})

it('SPA 导航时推送传输按 none -> websocket -> none 动态切换', async () => {
  const root = makePushRoot('none')
  const { httpRequests } = bootPushBrowser(root)

  new PageSession(new KxedHooks()).start()
  const kxed = defined(window.Kxed)
  const origPatch = defined(kxed.patchDomTree)
  kxed.patchDomTree = (target, html) => {
    const out = origPatch(target, html)
    const match = html.match(/data-livecell-push="([^"]+)"/)
    if (match) root.dataset.livecellPush = match[1]
    return out
  }
  await flush()
  expect(FakeWebSocket.instances.length).toBe(0)

  // none -> websocket：自动建连 WS
  const navToWs = window.$kxed.navigate('/dashboard')
  const toWs = defined(httpRequests.at(-1), '导航请求')
  toWs.resolve(navResponse(toWs.request, 'page-dash', 'websocket', 0))
  await navToWs
  await settleFrames()
  expect(FakeWebSocket.instances.length).toBe(1)
  const ws = FakeWebSocket.instances[0]
  expect(ws.readyState).not.toBe(FakeWebSocket.CLOSING)

  // websocket -> none：自动关闭并释放 WS
  const navToNone = window.$kxed.navigate('/list')
  const toNone = defined(httpRequests.at(-1), '导航请求')
  toNone.resolve(navResponse(toNone.request, 'page-list', 'none', 0))
  await navToNone
  await settleFrames()
  expect(ws.readyState).toBe(FakeWebSocket.CLOSING)
  expect(FakeWebSocket.instances.length).toBe(1)
})

it('bootstrap 在 window.Kxed.clients 上暴露全部协议客户端与默认共享注册表', async () => {
  const root = makePushRoot('none')
  bootPushBrowser(root)
  Object.assign(document, { querySelectorAll: () => [], documentElement: { dataset: {}, getAttribute: () => null, setAttribute() {}, removeAttribute() {} } })
  vi.stubGlobal('Element', class {})
  vi.stubGlobal('HTMLElement', class extends Element {})
  vi.stubGlobal('HTMLTableElement', class extends HTMLElement {})
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  delete window.__kxedRuntime
  delete window.Kxed

  bootstrap([])
  await import('../../src/entries/clients')

  const api = (window as Window).Kxed?.clients as KxedClientsApi
  expect(api).toBeTruthy()
  expect(api.HttpClient).toBe(HttpClient)
  expect(api.SseClient).toBe(SseClient)
  expect(api.WsClient).toBe(WsClient)
  expect(api.WebTransportClient).toBe(WebTransportClient)
  expect(api.ClientRegistry).toBe(ClientRegistry)
  expect(api.composeClient).toBe(composeClient)
  expect(api.clients).toBe(clients)
  expect(typeof api.acquire).toBe('function')
  expect(typeof api.createStandalone).toBe('function')
  expect(typeof api.closeAll).toBe('function')
})
