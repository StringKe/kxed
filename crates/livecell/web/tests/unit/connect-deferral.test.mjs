import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

const reply = (page, eventId, revision) => JSON.stringify({ version: 1, page, event_id: eventId, revision, returns: [], assets: [], effects: [] })
const conflict = (eventId, revision) => JSON.stringify({ version: 1, page: 'page-a', event_id: eventId, revision, assets: [], effects: [], error: { code: 'revision_conflict', message: 'revision_conflict', operation_index: 0, target: '$runtime' } })
const wireResponse = (request, revision) => ({ ok: true, json: async () => JSON.parse(reply('page-a', request.event_id, revision)) })
const named = (events, type) => events.filter((event) => event.type === type)

async function connectedSession(commandTransport = 'websocket') {
  const root = makeRoot('{}', [])
  if (commandTransport === 'websocket') root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: reply('page-a', socket.sent[0].event_id, 3) })
  await flush()
  return { ...browser, timers }
}

// online 之后的重连错开 0-1s，测试抖动固定为中值 500ms。
async function reconnect(windowEvents, timers) {
  FakeWebSocket.instances.at(-1).emit('close')
  windowEvents.fire('online')
  timers.fire(500)
  const socket = FakeWebSocket.instances.at(-1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  await flush()
  return socket
}

test('a reconnect waits for the command resent over POST and then connects with the advanced revision', async () => {
  const { httpRequests, events, windowEvents, timers } = await connectedSession()
  const pending = window.$kxed.send('save')
  const sent = FakeWebSocket.instances[0].sent.at(-1)

  const socket = await reconnect(windowEvents, timers)
  assert.equal(FakeWebSocket.instances.length, 2)
  assert.equal(httpRequests.length, 1, 'the unanswered command is resent over POST')
  assert.equal(httpRequests[0].request.event_id, sent.event_id)
  assert.equal(socket.sent.length, 0, 'the handshake waits for the resent command')

  httpRequests[0].resolve(wireResponse(httpRequests[0].request, 4))
  assert.equal((await pending).revision, 4)
  await flush()
  assert.equal(socket.sent.length, 1)
  assert.equal(socket.sent[0].kind, 'connect')
  assert.equal(socket.sent[0].revision, 4)

  socket.emit('message', { data: reply('page-a', socket.sent[0].event_id, 4) })
  await flush()
  assert.equal(named(events, 'livecell:connected').length, 2)
  assert.ok(!httpRequests.some((entry) => entry.request.kind === 'remount'), 'the executed command is not remounted away')
})

test('a connect conflict caused by a command settled over HTTP during the handshake retries the handshake', async () => {
  const { httpRequests, events, windowEvents, timers } = await connectedSession()
  const socket = await reconnect(windowEvents, timers)
  assert.equal(socket.sent[0].revision, 3)

  const pending = window.$kxed.send('save')
  assert.equal(httpRequests.length, 1, 'commands go over POST until the handshake completes')
  socket.emit('message', { data: conflict(socket.sent[0].event_id, 4) })
  await flush()
  assert.equal(socket.sent.length, 1, 'the retry waits for the command that advanced the revision')

  httpRequests[0].resolve(wireResponse(httpRequests[0].request, 4))
  await pending
  await flush()
  assert.equal(socket.sent.length, 2)
  assert.equal(socket.sent[1].kind, 'connect')
  assert.equal(socket.sent[1].revision, 4)
  socket.emit('message', { data: reply('page-a', socket.sent[1].event_id, 4) })
  await flush()

  assert.equal(named(events, 'livecell:connected').length, 2)
  assert.ok(!httpRequests.some((entry) => entry.request.kind === 'remount'))
})

const navResponse = (request, nextPage, revision = 0) => ({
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

test('navigation while WebSocket is still connecting immediately uses HTTP POST and switches to WebSocket once open', async () => {
  const { httpRequests, events } = bootBrowser(navRoot('websocket'))
  manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  assert.equal(socket.readyState, 0)

  // WS 仍在 connecting 态：切页立即走 HTTP POST，绝不干等 WS 建连。
  const nav = window.$kxed.navigate('/users')
  assert.equal(httpRequests.length, 1, 'navigate goes over HTTP POST immediately while WS is connecting')
  assert.equal(httpRequests[0].request.kind, 'navigate')
  assert.equal(httpRequests[0].request.page, 'page-a')
  assert.equal(socket.sent.length, 0)

  httpRequests[0].resolve(navResponse(httpRequests[0].request, 'page-b', 0))
  await nav
  await flush()

  // 切页完成后 WS 才 open：直接带新 page-b 完成握手，不浪费重连。
  assert.equal(FakeWebSocket.instances.length, 1)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  assert.equal(socket.sent.length, 1)
  assert.equal(socket.sent[0].kind, 'connect')
  assert.equal(socket.sent[0].page, 'page-b')
  assert.equal(socket.sent[0].connection, 'conn-page-b')

  socket.emit('message', { data: reply('page-b', socket.sent[0].event_id, 0) })
  await flush()
  assert.equal(named(events, 'livecell:connected').length, 1)

  // WS 就绪后下一次切页无缝切回 WS 通道。
  const secondNav = window.$kxed.navigate('/audit-logs')
  assert.equal(httpRequests.length, 1, 'subsequent navigation uses WS instead of POST')
  assert.equal(socket.sent.length, 2)
  assert.equal(socket.sent[1].kind, 'navigate')
  assert.equal(socket.sent[1].page, 'page-b')
  socket.emit('message', {
    data: JSON.stringify({
      version: 1,
      page: 'page-c',
      connection: 'conn-page-c',
      csrf: 'csrf-page-c',
      event_id: socket.sent[1].event_id,
      revision: 0,
      returns: [],
      assets: [],
      effects: [{ kind: 'navigate', url: '/audit-logs' }],
    }),
  })
  await secondNav
})

test('navigation via HTTP POST while WebSocket is handshaking cleanly rebinds WS to the new page without stalling', async () => {
  const { httpRequests, events } = bootBrowser(navRoot())
  manualTimers()
  new PageSession(new KxedHooks()).start()
  const first = FakeWebSocket.instances[0]
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  assert.equal(first.sent[0].kind, 'connect')
  assert.equal(first.sent[0].page, 'page-a')

  // WS 处于 handshaking 态（connect(page-a) 在途），点击切页立刻走 HTTP POST。
  const nav = window.$kxed.navigate('/users')
  assert.equal(httpRequests.length, 1)
  assert.equal(httpRequests[0].request.kind, 'navigate')

  // POST 切页先于旧 connect 返回：优先在同一条已打开的 WS 上发新 connect(page-b) 切绑，免去 TCP/TLS 重连。
  httpRequests[0].resolve(navResponse(httpRequests[0].request, 'page-b', 0))
  await nav
  await flush()

  assert.equal(FakeWebSocket.instances.length, 1, 'WS rebinds in-place on the existing open socket')
  assert.equal(first.sent.length, 2)
  assert.equal(first.sent[1].kind, 'connect')
  assert.equal(first.sent[1].page, 'page-b')
  first.emit('message', { data: reply('page-b', first.sent[1].event_id, 0) })
  await flush()
  assert.equal(named(events, 'livecell:connected').length, 1)

  // 默认 HTTP 模式下就绪后的交互仍走 POST，WS 专注推送。
  void window.$kxed.send('refresh')
  assert.equal(httpRequests.length, 2)
  assert.equal(httpRequests[1].request.kind, 'event')
  assert.equal(httpRequests[1].request.page, 'page-b')
})

test.each([1, 2, 3, 7, 31, 1024])('a stale connect remount at revision %i does not abort HTTP POST navigation', async (revision) => {
  const { httpRequests, events } = bootBrowser(navRoot())
  manualTimers()
  new PageSession(new KxedHooks()).start()
  const first = FakeWebSocket.instances[0]
  first.readyState = FakeWebSocket.OPEN
  first.emit('open')
  const connectEventId = first.sent[0].event_id

  const nav = window.$kxed.navigate('/users')
  assert.equal(httpRequests.length, 1)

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
  assert.ok(!httpRequests.some((entry) => entry.request.kind === 'remount'), 'stale connect remount must not trigger remount during HTTP navigation')

  httpRequests[0].resolve(navResponse(httpRequests[0].request, 'page-b', 0))
  await nav
  await flush()

  const next = FakeWebSocket.instances.at(-1)
  assert.notEqual(next, first, 'new WS opens immediately for page-b after HTTP navigation settles')
  next.readyState = FakeWebSocket.OPEN
  next.emit('open')
  assert.equal(next.sent[0].page, 'page-b')
  next.emit('message', { data: reply('page-b', next.sent[0].event_id, 0) })
  await flush()
  assert.equal(named(events, 'livecell:connected').length, 1)
})
