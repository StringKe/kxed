import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, settleFrames } from './support/remount-harness.mjs'

const connectReply = (page, eventId, revision) => ({
  data: JSON.stringify({ version: 1, page, event_id: eventId, revision, returns: [], assets: [], effects: [] }),
})

const navJson = (request, nextPage, revision = 0) => ({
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
      { kind: 'morph', target: nextPage, html: `<main id="lc-${nextPage}">${nextPage}</main>` },
      { kind: 'navigate', url: `/${nextPage}` },
    ],
  }),
})

const eventJson = (request, page, revision, html) => ({
  ok: true,
  json: async () => ({
    version: 1,
    page,
    event_id: request.event_id,
    revision,
    returns: ['ok'],
    assets: [],
    effects: html ? [{ kind: 'morph', target: page, html }] : [],
  }),
})

function makeNavRoot(commandTransport) {
  const root = makeRoot('{}', [])
  if (commandTransport) root.dataset.livecellCommandTransport = commandTransport
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

function bootNavBrowser(root) {
  const browser = bootBrowser(root)
  const notifications = { id: 'lc-livecell-notifications', dataset: {}, querySelectorAll: () => [], getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  globalThis.document.getElementById = (id) => (id === 'lc-livecell-notifications' ? notifications : id.startsWith('lc-') ? root : null)
  return browser
}

const named = (events, type) => events.filter((event) => event.type === type)

test('default command transport routes navigate and events over POST even when WS is ready, and rebinds WS in-place', async () => {
  const root = makeNavRoot()
  const { httpRequests, events } = bootNavBrowser(root)
  new PageSession(new KxedHooks()).start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectReply('page-a', socket.sent[0].event_id, 3))
  await flush()
  assert.equal(named(events, 'livecell:connected').length, 1)

  // WS 已就绪，默认模式仍走 HTTP POST 发命令与切页，WS 仅收发 connect 与服务端推送。
  const ev = window.$kxed.send('save')
  assert.equal(httpRequests.length, 1)
  assert.equal(httpRequests[0].request.kind, 'event')
  assert.equal(socket.sent.length, 1)
  httpRequests[0].resolve(eventJson(httpRequests[0].request, 'page-a', 4))
  await ev

  // 连续 3 次切页全部走 POST，且全程复用同一条 WS 发送新页 connect 切绑，零 TCP/TLS 重连。
  for (const [index, nextPage] of ['page-b', 'page-c', 'page-d'].entries()) {
    const nav = window.$kxed.navigate(`/${nextPage}`)
    const req = httpRequests.at(-1)
    assert.equal(req.request.kind, 'navigate')
    req.resolve(navJson(req.request, nextPage, 0))
    await nav
    await flush()

    assert.equal(FakeWebSocket.instances.length, 1, 'same WebSocket reused across POST navigations')
    const rebind = socket.sent.at(-1)
    assert.equal(rebind.kind, 'connect')
    assert.equal(rebind.page, nextPage)
    socket.emit('message', connectReply(nextPage, rebind.event_id, 0))
    await flush()
    assert.equal(named(events, 'livecell:connected').length, index + 2)
  }

  // 显式指定 transport: 'websocket' 的命令仍可走 WS。
  const wsExplicit = window.$kxed.request.websocket({
    calls: [{ method: 'ping_ws', params: [], metadata: {} }],
  })
  const wsFrame = socket.sent.at(-1)
  assert.equal(wsFrame.kind, 'event')
  assert.equal(wsFrame.calls[0].method, 'ping_ws')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-d', event_id: wsFrame.event_id, revision: 1, returns: ['pong'], assets: [], effects: [] }),
  })
  assert.equal((await wsExplicit).value, 'pong')
  assert.equal(named(events, 'livecell:disconnected').length, 0)
  assert.equal(named(events, 'livecell:error').length, 0)
})

test('concurrent WS push and POST response stay ordered by page and revision without clobbering newer POST DOM', async () => {
  const root = makeNavRoot()
  const { httpRequests, events, morphs } = bootNavBrowser(root)
  new PageSession(new KxedHooks()).start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectReply('page-a', socket.sent[0].event_id, 3))
  await flush()

  // 1) 同页内：POST 将 revision 推进到 4 并更新 DOM；随后慢 WS 到达 rev 3 的旧页面 morph 推送，不得覆盖 rev 4 DOM。
  const save = window.$kxed.send('save')
  httpRequests[0].resolve(eventJson(httpRequests[0].request, 'page-a', 4, '<main id="lc-page-a">post-rev-4</main>'))
  await save
  await flush()
  assert.equal(root.dataset.livecellRevision, '4')
  const morphsAfterPost = morphs.length

  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      revision: 3,
      assets: [],
      effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">stale-push-rev-3</main>' }],
    }),
  })
  await flush()
  assert.equal(morphs.length, morphsAfterPost, 'low-revision page morph push must never overwrite newer POST DOM')
  assert.equal(root.dataset.livecellRevision, '4')

  // 低 revision 推送中的通知区更新仍可送达且不回退 revision。
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      revision: 3,
      assets: [],
      effects: [{ kind: 'morph', target: 'livecell-notifications', html: '<div id="lc-livecell-notifications">notice</div>' }],
    }),
  })
  await settleFrames()
  assert.equal(morphs.length, morphsAfterPost + 1)
  assert.equal(morphs.at(-1).target.id, 'lc-livecell-notifications')
  assert.equal(root.dataset.livecellRevision, '4')

  // 2) 跨页：POST 切到 page-b 后，WS 尚在切绑中，旧 page-a 推送到达时被静默丢弃、不覆盖 DOM 且不报错。
  const nav = window.$kxed.navigate('/page-b')
  httpRequests[1].resolve(navJson(httpRequests[1].request, 'page-b', 0))
  await nav
  await flush()
  const morphsOnPageB = morphs.length

  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      revision: 4,
      assets: [],
      effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">old-page-push</main>' }],
    }),
  })
  await flush()
  assert.equal(root.dataset.livecellPage, 'page-b')
  assert.equal(morphs.length, morphsOnPageB, 'stale cross-page push must be dropped silently')
  assert.equal(named(events, 'livecell:error').length, 0)
})

test('WS disconnect does not block user navigation or commands under default HTTP transport', async () => {
  const root = makeNavRoot()
  const { httpRequests, events } = bootNavBrowser(root)
  new PageSession(new KxedHooks()).start()

  const socket = FakeWebSocket.instances[0]
  socket.emit('close')
  await flush()

  const nav = window.$kxed.navigate('/page-b')
  assert.equal(httpRequests.length, 1)
  httpRequests[0].resolve(navJson(httpRequests[0].request, 'page-b', 0))
  await nav
  assert.equal(root.dataset.livecellPage, 'page-b')
  assert.equal(named(events, 'livecell:error').length, 0)
})

test('simulated CloudFront latency benchmark: 5 consecutive navigations (WS 280ms RTT + 900ms connect vs POST 180ms RTT)', async () => {
  // 真实时间缩放 10x（28ms = 280ms, 90ms = 900ms, 18ms = 180ms）保持单测快速，同时精确测出端到端比例与换算毫秒。
  const SCALE = 10
  const WS_CONNECT_MS = 900
  const WS_RTT_MS = 280
  const POST_RTT_MS = 180
  const PAGES = ['users', 'audit-logs', 'profile', 'tokens', 'settings']

  async function measure(mode) {
    const root = makeNavRoot(mode)
    bootNavBrowser(root)
    globalThis.fetch = (_url, init) => {
      if (!init?.body) {
        return Promise.resolve({
          ok: true,
          json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }),
        })
      }
      const req = JSON.parse(init.body)
      const nextPage = req.target.replace(/^\//, 'page-')
      return new Promise((resolve) => {
        setTimeout(() => resolve(navJson(req, nextPage, 0)), POST_RTT_MS / SCALE)
      })
    }

    new PageSession(new KxedHooks()).start()
    const socket = FakeWebSocket.instances.at(-1)
    const origSend = socket.send.bind(socket)
    socket.send = (raw) => {
      origSend(raw)
      const msg = JSON.parse(raw)
      if (msg.kind === 'connect') {
        setTimeout(() => socket.emit('message', connectReply(msg.page, msg.event_id, msg.revision)), WS_RTT_MS / SCALE)
      } else if (msg.kind === 'navigate') {
        const nextPage = msg.target.replace(/^\//, 'page-')
        setTimeout(
          () =>
            socket.emit('message', {
              data: JSON.stringify({
                version: 1,
                page: nextPage,
                connection: `conn-${nextPage}`,
                csrf: `csrf-${nextPage}`,
                event_id: msg.event_id,
                revision: 0,
                returns: [],
                assets: [],
                effects: [{ kind: 'navigate', url: msg.target }],
              }),
            }),
          WS_RTT_MS / SCALE,
        )
      }
    }

    // 模拟生产 WS 建连 900ms：WS 模式下等待 WS 就绪（或在就绪后测连续 5 页），POST 模式下不等待 WS 建连。
    const openTimer = setTimeout(() => {
      socket.readyState = FakeWebSocket.OPEN
      socket.emit('open')
    }, WS_CONNECT_MS / SCALE)

    if (mode === 'websocket') {
      await new Promise((resolve) => setTimeout(resolve, (WS_CONNECT_MS + WS_RTT_MS + 30) / SCALE))
    }

    const perPage = []
    for (const slug of PAGES) {
      const t0 = performance.now()
      await window.$kxed.navigate(`/${slug}`)
      perPage.push(Math.round((performance.now() - t0) * SCALE))
    }
    clearTimeout(openTimer)
    return { perPage, total: perPage.reduce((a, b) => a + b, 0), wsInstances: FakeWebSocket.instances.length }
  }

  const wsResult = await measure('websocket')
  const postResult = await measure('http')

  // POST 模式每页稳定快于 WS 模式（~180ms vs ~280ms），且 5 页总耗时显著降低。
  assert.ok(postResult.total < wsResult.total, `expected POST (${postResult.total}ms) < WS (${wsResult.total}ms)`)
  for (let i = 0; i < PAGES.length; i += 1) {
    assert.ok(postResult.perPage[i] < wsResult.perPage[i], `page ${PAGES[i]}: POST ${postResult.perPage[i]}ms < WS ${wsResult.perPage[i]}ms`)
  }
  assert.equal(postResult.wsInstances, 1, 'POST mode keeps at most 1 WS socket without reconnecting on page switches')
  // eslint-disable-next-line no-console
  console.log('[benchmark 5-page nav]', JSON.stringify({ ws: wsResult, post: postResult }))
})
