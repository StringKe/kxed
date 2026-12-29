import { expect, it } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { type BrowserEvent, FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from '#tests/remount-harness'

const at = <T>(list: readonly T[], index: number) => defined(list.at(index), `第 ${index} 项`)

const reply = (page: string, eventId: string, revision: number) => JSON.stringify({ version: 1, page, event_id: eventId, revision, returns: [], assets: [], effects: [] })
const conflict = (eventId: string, revision: number) => JSON.stringify({ version: 1, page: 'page-a', event_id: eventId, revision, assets: [], effects: [], error: { code: 'revision_conflict', message: 'revision_conflict', operation_index: 0, target: '$runtime' } })
const wireResponse = (request: WireMessage, revision: number) => ({ ok: true, json: async () => JSON.parse(reply('page-a', request.event_id, revision)) as unknown })
const named = (events: BrowserEvent[], type: string) => events.filter((event) => event.type === type)

async function connectedSession(commandTransport = 'websocket') {
  const root = makeRoot('{}', [])
  if (commandTransport === 'websocket') root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = at(FakeWebSocket.instances, 0)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: reply('page-a', at(socket.sent, 0).event_id, 3) })
  await flush()
  return { ...browser, timers }
}

// online 之后的重连错开 0-1s，测试抖动固定为中值 500ms。
async function reconnect(windowEvents: ReturnType<typeof bootBrowser>['windowEvents'], timers: ReturnType<typeof manualTimers>) {
  at(FakeWebSocket.instances, -1).emit('close')
  windowEvents.fire('online')
  timers.fire(500)
  const socket = at(FakeWebSocket.instances, -1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  await flush()
  return socket
}

it('重连等经 POST 重发的命令返回后，再以推进后的 revision 握手', async () => {
  const { httpRequests, events, windowEvents, timers } = await connectedSession()
  const pending = window.$kxed.send('save')
  const sent = at(at(FakeWebSocket.instances, 0).sent, -1)

  const socket = await reconnect(windowEvents, timers)
  expect(FakeWebSocket.instances.length).toBe(2)
  expect(httpRequests.length, '没有回应的命令经 POST 重发').toBe(1)
  expect(at(httpRequests, 0).request.event_id).toBe(sent.event_id)
  expect(socket.sent.length, '握手等重发的命令返回').toBe(0)

  at(httpRequests, 0).resolve(wireResponse(at(httpRequests, 0).request, 4))
  expect((await pending).revision).toBe(4)
  await flush()
  expect(socket.sent.length).toBe(1)
  expect(at(socket.sent, 0).kind).toBe('connect')
  expect(at(socket.sent, 0).revision).toBe(4)

  socket.emit('message', { data: reply('page-a', at(socket.sent, 0).event_id, 4) })
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(2)
  expect(!httpRequests.some((entry) => entry.request.kind === 'remount'), '已执行的命令不能被重挂载抹掉').toBeTruthy()
})

it('握手期间经 HTTP 完成的命令造成 connect 冲突时，重试握手', async () => {
  const { httpRequests, events, windowEvents, timers } = await connectedSession()
  const socket = await reconnect(windowEvents, timers)
  expect(at(socket.sent, 0).revision).toBe(3)

  const pending = window.$kxed.send('save')
  expect(httpRequests.length, '握手完成前命令走 POST').toBe(1)
  socket.emit('message', { data: conflict(at(socket.sent, 0).event_id, 4) })
  await flush()
  expect(socket.sent.length, '重试要等推进了 revision 的命令返回').toBe(1)

  at(httpRequests, 0).resolve(wireResponse(at(httpRequests, 0).request, 4))
  await pending
  await flush()
  expect(socket.sent.length).toBe(2)
  expect(at(socket.sent, 1).kind).toBe('connect')
  expect(at(socket.sent, 1).revision).toBe(4)
  socket.emit('message', { data: reply('page-a', at(socket.sent, 1).event_id, 4) })
  await flush()

  expect(named(events, 'livecell:connected').length).toBe(2)
  expect(!httpRequests.some((entry) => entry.request.kind === 'remount')).toBeTruthy()
})

const navResponse = (request: WireMessage, nextPage: string, revision = 0) => ({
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
    effects: [{ kind: 'navigate', url: `/${nextPage}` }],
  }),
})

const navRoot = (commandTransport = 'http') => {
  const root = makeRoot('{}', [])
  if (commandTransport === 'websocket') root.dataset.livecellCommandTransport = 'websocket'
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

it('WebSocket 还在连接时导航立即走 HTTP POST，连上后切回 WebSocket', async () => {
  const { httpRequests, events } = bootBrowser(navRoot('websocket'))
  manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = at(FakeWebSocket.instances, 0)
  expect(socket.readyState).toBe(0)

  // WS 仍在 connecting 态：切页立即走 HTTP POST，绝不干等 WS 建连。
  const nav = window.$kxed.navigate('/users')
  expect(httpRequests.length, 'WS 连接中 navigate 立即走 HTTP POST').toBe(1)
  expect(at(httpRequests, 0).request.kind).toBe('navigate')
  expect(at(httpRequests, 0).request.page).toBe('page-a')
  expect(socket.sent.length).toBe(0)

  at(httpRequests, 0).resolve(navResponse(at(httpRequests, 0).request, 'page-b', 0))
  await nav
  await flush()

  // 切页完成后 WS 才 open：直接带新 page-b 完成握手，不浪费重连。
  expect(FakeWebSocket.instances.length).toBe(1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  expect(socket.sent.length).toBe(1)
  expect(at(socket.sent, 0).kind).toBe('connect')
  expect(at(socket.sent, 0).page).toBe('page-b')
  expect(at(socket.sent, 0).connection).toBe('conn-page-b')

  socket.emit('message', { data: reply('page-b', at(socket.sent, 0).event_id, 0) })
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(1)

  // WS 就绪后下一次切页无缝切回 WS 通道。
  const secondNav = window.$kxed.navigate('/audit-logs')
  expect(httpRequests.length, '之后的导航走 WS，不再走 POST').toBe(1)
  expect(socket.sent.length).toBe(2)
  expect(at(socket.sent, 1).kind).toBe('navigate')
  expect(at(socket.sent, 1).page).toBe('page-b')
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-c',
      connection: 'conn-page-c',
      csrf: 'csrf-page-c',
      event_id: at(socket.sent, 1).event_id,
      revision: 0,
      returns: [],
      assets: [],
      effects: [{ kind: 'navigate', url: '/audit-logs' }],
    }),
  })
  await secondNav
})

it('WebSocket 握手中经 HTTP POST 导航后，原连接直接改绑新页面，不停顿', async () => {
  const { httpRequests, events } = bootBrowser(navRoot())
  manualTimers()
  new PageSession(new KxedHooks()).start()
  const first = at(FakeWebSocket.instances, 0)
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  expect(at(first.sent, 0).kind).toBe('connect')
  expect(at(first.sent, 0).page).toBe('page-a')

  // WS 处于 handshaking 态（connect(page-a) 在途），点击切页立刻走 HTTP POST。
  const nav = window.$kxed.navigate('/users')
  expect(httpRequests.length).toBe(1)
  expect(at(httpRequests, 0).request.kind).toBe('navigate')

  // POST 切页先于旧 connect 返回：优先在同一条已打开的 WS 上发新 connect(page-b) 切绑，免去 TCP/TLS 重连。
  at(httpRequests, 0).resolve(navResponse(at(httpRequests, 0).request, 'page-b', 0))
  await nav
  await flush()

  expect(FakeWebSocket.instances.length, 'WS 在已打开的连接上原地改绑').toBe(1)
  expect(first.sent.length).toBe(2)
  expect(at(first.sent, 1).kind).toBe('connect')
  expect(at(first.sent, 1).page).toBe('page-b')
  first.emit('message', { data: reply('page-b', at(first.sent, 1).event_id, 0) })
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(1)

  // 默认 HTTP 模式下就绪后的交互仍走 POST，WS 专注推送。
  void window.$kxed.send('refresh')
  expect(httpRequests.length).toBe(2)
  expect(at(httpRequests, 1).request.kind).toBe('event')
  expect(at(httpRequests, 1).request.page).toBe('page-b')
})

it.each([1, 2, 3, 7, 31, 1024])('旧 connect 在 revision %i 回 remount 时，不打断 HTTP POST 导航', async (revision) => {
  const { httpRequests, events } = bootBrowser(navRoot())
  manualTimers()
  new PageSession(new KxedHooks()).start()
  const first = at(FakeWebSocket.instances, 0)
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  const connectEventId = at(first.sent, 0).event_id

  const nav = window.$kxed.navigate('/users')
  expect(httpRequests.length).toBe(1)

  // 服务端因 POST 切页已回收 page-a，对旧 connect 回 remount 并关闭旧 socket；不得打断在途 POST 切页。
  first.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-a',
      event_id: connectEventId,
      revision,
      returns: [],
      assets: [],
      effects: [{ kind: 'remount', reason: 'gone' }],
    }),
  })
  first.emit('close')
  await flush()
  expect(!httpRequests.some((entry) => entry.request.kind === 'remount'), 'HTTP 导航期间旧 connect 的 remount 不能触发重挂载').toBeTruthy()

  at(httpRequests, 0).resolve(navResponse(at(httpRequests, 0).request, 'page-b', 0))
  await nav
  await flush()

  const next = at(FakeWebSocket.instances, -1)
  expect(next, 'HTTP 导航完成后立即为 page-b 打开新连接').not.toBe(first)
  next.readyState = FakeWebSocket.OPEN
  next.emit('open')
  expect(at(next.sent, 0).page).toBe('page-b')
  next.emit('message', { data: reply('page-b', at(next.sent, 0).event_id, 0) })
  await flush()
  expect(named(events, 'livecell:connected').length).toBe(1)
})
