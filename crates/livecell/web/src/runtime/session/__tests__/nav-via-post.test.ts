import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { type BrowserEvent, type FakeRoot, FakeWebSocket, bootBrowser, flush, makeRoot, settleFrames } from '#tests/remount-harness'

const at = <T>(list: readonly T[], index: number) => defined(list.at(index), `第 ${index} 项`)

const connectReply = (page: string, eventId: string, revision: number) => ({
  data: JSON.stringify({ version: 1, page, event_id: eventId, revision, returns: [], assets: [], effects: [] }),
})

const navJson = (request: WireMessage, nextPage: string, revision = 0) => ({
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

const eventJson = (request: WireMessage, page: string, revision: number, html?: string) => ({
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

function makeNavRoot(commandTransport?: string) {
  const root = makeRoot('{}', [])
  const attributes = new Map<string, string>()
  root.setAttribute = (key: string, value: string) => attributes.set(key, value)
  root.getAttribute = (key) => attributes.get(key) ?? null
  root.removeAttribute = (key) => attributes.delete(key)
  if (commandTransport) root.dataset.livecellCommandTransport = commandTransport
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

function bootNavBrowser(root: FakeRoot) {
  const browser = bootBrowser(root)
  const notifications = { id: 'lc-livecell-notifications', dataset: {}, querySelectorAll: () => [], getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  Object.assign(globalThis.document, { getElementById: (id: string) => (id === 'lc-livecell-notifications' ? notifications : id.startsWith('lc-') ? root : null) })
  return browser
}

const named = (events: BrowserEvent[], type: string) => events.filter((event) => event.type === type)

it('命令默认走 POST：WS 已就绪时切页与事件仍经 POST，并在原 WS 上原地换绑', async () => {
  const root = makeNavRoot()
  const { httpRequests, events } = bootNavBrowser(root)
  new PageSession(new KxedHooks()).start()

  const socket = at(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectReply('page-a', at(socket.sent, 0).event_id, 3))
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(1)

  // WS 已就绪，默认模式仍走 HTTP POST 发命令与切页，WS 仅收发 connect 与服务端推送。
  const ev = window.$kxed.send('save')
  expect(httpRequests.length).toBe(1)
  expect(at(httpRequests, 0).request.kind).toBe('event')
  expect(socket.sent.length).toBe(1)
  at(httpRequests, 0).resolve(eventJson(at(httpRequests, 0).request, 'page-a', 4))
  await ev

  // 连续 3 次切页全部走 POST，且全程复用同一条 WS 发送新页 connect 切绑，零 TCP/TLS 重连。
  for (const [index, nextPage] of ['page-b', 'page-c', 'page-d'].entries()) {
    const nav = window.$kxed.navigate(`/${nextPage}`)
    const req = at(httpRequests, -1)
    expect(req.request.kind).toBe('navigate')
    req.resolve(navJson(req.request, nextPage, 0))
    await nav
    await flush()

    expect(FakeWebSocket.instances.length, '多次 POST 切页复用同一条 WebSocket').toBe(1)
    const rebind = at(socket.sent, -1)
    expect(rebind.kind).toBe('connect')
    expect(rebind.page).toBe(nextPage)
    socket.emit('message', connectReply(nextPage, rebind.event_id, 0))
    await flush()
    expect(named(events, 'livecell:connected').length).toBe(index + 2)
  }

  // 显式指定 transport: 'websocket' 的命令仍可走 WS。
  const wsExplicit = window.$kxed.request.websocket({
    calls: [{ method: 'ping_ws', params: [], metadata: {} }],
  })
  const wsFrame = at(socket.sent, -1)
  expect(wsFrame.kind).toBe('event')
  expect(at(wsFrame.calls, 0).method).toBe('ping_ws')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-d', event_id: wsFrame.event_id, revision: 1, returns: ['pong'], assets: [], effects: [] }),
  })
  expect((await wsExplicit).value).toBe('pong')
  expect(named(events, 'livecell:disconnected').length).toBe(0)
  expect(named(events, 'livecell:error').length).toBe(0)
})

it('WS 推送与 POST 响应并发时按页面与 revision 定序，不覆盖 POST 写入的较新 DOM', async () => {
  const root = makeNavRoot()
  const { httpRequests, events, morphs } = bootNavBrowser(root)
  new PageSession(new KxedHooks()).start()

  const socket = at(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectReply('page-a', at(socket.sent, 0).event_id, 3))
  await flush()

  // 1) 同页内：POST 将 revision 推进到 4 并更新 DOM；随后慢 WS 到达 rev 3 的旧页面 morph 推送，不得覆盖 rev 4 DOM。
  const save = window.$kxed.send('save')
  at(httpRequests, 0).resolve(eventJson(at(httpRequests, 0).request, 'page-a', 4, '<main id="lc-page-a">post-rev-4</main>'))
  await save
  await flush()
  expect(root.dataset.livecellRevision).toBe('4')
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
  expect(morphs.length, '低 revision 的页面 morph 推送不能覆盖 POST 写入的较新 DOM').toBe(morphsAfterPost)
  expect(root.dataset.livecellRevision).toBe('4')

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
  expect(morphs.length).toBe(morphsAfterPost + 1)
  expect((at(morphs, -1).target as { id: string }).id).toBe('lc-livecell-notifications')
  expect(root.dataset.livecellRevision).toBe('4')

  // 2) 跨页：POST 切到 page-b 后，WS 尚在切绑中，旧 page-a 推送到达时被静默丢弃、不覆盖 DOM 且不报错。
  const nav = window.$kxed.navigate('/page-b')
  at(httpRequests, 1).resolve(navJson(at(httpRequests, 1).request, 'page-b', 0))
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
  expect(root.dataset.livecellPage).toBe('page-b')
  expect(morphs.length, '过期的跨页推送静默丢弃').toBe(morphsOnPageB)
  expect(named(events, 'livecell:error').length).toBe(0)
})

it('默认走 HTTP 时，WS 断开不阻塞用户切页与命令', async () => {
  const root = makeNavRoot()
  const { httpRequests, events } = bootNavBrowser(root)
  new PageSession(new KxedHooks()).start()

  const socket = at(FakeWebSocket.instances, 0)
  socket.emit('close')
  await flush()

  const nav = window.$kxed.navigate('/page-b')
  expect(httpRequests.length).toBe(1)
  at(httpRequests, 0).resolve(navJson(at(httpRequests, 0).request, 'page-b', 0))
  await nav
  expect(root.dataset.livecellPage).toBe('page-b')
  expect(named(events, 'livecell:error').length).toBe(0)
})

it('连续五次切页每页只花一个模拟往返，POST 模式不等 WS 连接', async ({ onTestFinished }) => {
  vi.useFakeTimers()
  onTestFinished(() => void vi.useRealTimers())
  const WS_CONNECT_MS = 900
  const WS_RTT_MS = 280
  const POST_RTT_MS = 180
  const PAGES = ['users', 'audit-logs', 'profile', 'tokens', 'settings']

  async function measure(mode: string) {
    const root = makeNavRoot(mode)
    bootNavBrowser(root)
    vi.stubGlobal('fetch', (_url: string, init?: { body?: string }) => {
      if (!init?.body) {
        return Promise.resolve({
          ok: true,
          json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }),
        })
      }
      const req = JSON.parse(init.body) as WireMessage
      const nextPage = req.target.replace(/^\//, 'page-')
      return new Promise((resolve) => {
        setTimeout(() => resolve(navJson(req, nextPage, 0)), POST_RTT_MS)
      })
    })

    new PageSession(new KxedHooks()).start()
    const socket = at(FakeWebSocket.instances, -1)
    const origSend = socket.send.bind(socket)
    socket.send = (raw) => {
      origSend(raw)
      const msg = JSON.parse(raw) as WireMessage
      if (msg.kind === 'connect') {
        setTimeout(() => socket.emit('message', connectReply(msg.page, msg.event_id, msg.revision)), WS_RTT_MS)
      } else if (msg.kind === 'navigate') {
        const nextPage = msg.target.replace(/^\//, 'page-')
        setTimeout(async () => socket.emit('message', { data: JSON.stringify(await navJson(msg, nextPage).json()) }), WS_RTT_MS)
      }
    }

    // WS 模式等握手确认，POST 模式在连接建立前就可发起导航。
    const openTimer = setTimeout(() => {
      socket.readyState = FakeWebSocket.OPEN
      socket.emit('open')
    }, WS_CONNECT_MS)

    if (mode === 'websocket') {
      await vi.advanceTimersByTimeAsync(WS_CONNECT_MS + WS_RTT_MS)
    }

    const perPage: number[] = []
    for (const [index, slug] of PAGES.entries()) {
      const t0 = Date.now()
      const navigation = window.$kxed.navigate(`/${slug}`).then(() => perPage.push(Date.now() - t0))
      const rtt = mode === 'websocket' ? WS_RTT_MS : POST_RTT_MS
      // DOM 更新由测试环境用嵌套的零延时计时器模拟，虚拟时钟在下一毫秒执行它。
      await vi.advanceTimersByTimeAsync(rtt + 1)
      expect(perPage.length, `${mode} 模式切到 ${slug} 没有在一个 RTT 内完成`).toBe(index + 1)
      await navigation
      const spent = at(perPage, index)
      expect(spent >= rtt && spent <= rtt + 1).toBeTruthy()
      expect(root.dataset.livecellPage).toBe(`page-${slug}`)
    }
    clearTimeout(openTimer)
    return { perPage, total: perPage.reduce((a, b) => a + b, 0), wsInstances: FakeWebSocket.instances.length }
  }

  const wsResult = await measure('websocket')
  vi.clearAllTimers()
  const postResult = await measure('http')

  expect(postResult.perPage.every((ms, index) => ms < at(wsResult.perPage, index))).toBeTruthy()
  expect(postResult.total < wsResult.total).toBeTruthy()
  expect(postResult.wsInstances, 'POST 模式切页不重连，最多保留 1 条 WS').toBe(1)
})
