import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

const connectResponse = (socket, revision) => ({ data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision, assets: [], effects: [] }) })

async function connectedSession() {
  const root = makeRoot('{}', [])
  const browser = bootBrowser(root)
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectResponse(socket, 3))
  await flush()
  return { ...browser, root, socket }
}

const named = (events, type) => events.filter((event) => event.type === type)

test('a push written after a newer command reply is applied without rewinding the revision', async () => {
  const { socket, root, events } = await connectedSession()
  const pending = window.$kxed.send('save')
  const request = socket.sent.at(-1)
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: request.event_id, revision: 4, returns: ['saved'], assets: [], effects: [] }) })
  assert.equal((await pending).value, 'saved')

  // 跨节点代理先写出命令回程，再写出 owner 在命令执行前投递的推送。
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'event', name: 'room:moved', payload: { seat: 2 } }] }) })
  await flush()
  assert.deepEqual(
    named(events, 'room:moved').map((event) => event.detail),
    [{ seat: 2 }],
  )
  assert.equal(root.dataset.livecellRevision, '4')

  void window.$kxed.send('again').catch(() => undefined)
  assert.equal(socket.sent.at(-1).revision, 4, 'the next command still carries the newest revision')
  assert.equal(named(events, 'livecell:error').length, 0)
})

test('a websocket reconnect reports the push gap once its handshake completes', async () => {
  const { events, windowEvents } = await connectedSession()
  assert.equal(named(events, 'livecell:realtime-lagged').length, 0, 'the first connection has no gap')

  const timers = manualTimers()
  FakeWebSocket.instances[0].emit('close')
  windowEvents.fire('online')
  timers.fire(500)
  const socket = FakeWebSocket.instances.at(-1)
  assert.equal(FakeWebSocket.instances.length, 2)
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  assert.equal(named(events, 'livecell:realtime-lagged').length, 0, 'the gap is reported only after the handshake')
  socket.emit('message', connectResponse(socket, 3))
  await flush()

  const lagged = named(events, 'livecell:realtime-lagged')
  assert.equal(lagged.length, 1)
  assert.deepEqual(lagged[0].detail, {})
  assert.ok(events.indexOf(named(events, 'livecell:connected').at(-1)) < events.indexOf(lagged[0]))
})

test('online on a ready connection abandons the socket and reports the push gap after reconnecting', async () => {
  const { events, windowEvents } = await connectedSession()
  const timers = manualTimers()
  windowEvents.fire('online')
  assert.equal(FakeWebSocket.instances[0].readyState, FakeWebSocket.CLOSING, 'a ready socket may be half-open once the network returns')
  assert.equal(named(events, 'livecell:disconnected').length, 1)

  timers.fire(500)
  assert.equal(FakeWebSocket.instances.length, 2)
  const socket = FakeWebSocket.instances[1]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', connectResponse(socket, 3))
  await flush()
  assert.equal(named(events, 'livecell:realtime-lagged').length, 1)
})

test('a visible page probes its ready connection and reconnects when the probe goes unanswered', async () => {
  const { events, documentEvents, socket } = await connectedSession()
  const timers = manualTimers()
  documentEvents.fire('visibilitychange')
  assert.deepEqual(socket.sent.at(-1), { $kxed: 'ping', id: 'probe' })
  assert.equal(named(events, 'livecell:disconnected').length, 0)

  timers.fire(8000)
  assert.equal(socket.readyState, FakeWebSocket.CLOSING, 'an unanswered probe means the idle socket is half-open')
  assert.equal(named(events, 'livecell:disconnected').length, 1)
  timers.fire(500)
  const next = FakeWebSocket.instances[1]
  next.readyState = FakeWebSocket.OPEN
  next.emit('open')
  next.emit('message', connectResponse(next, 3))
  await flush()
  assert.equal(named(events, 'livecell:realtime-lagged').length, 1)
})

test('a visible page does not probe while a websocket command is in flight', async () => {
  const { events, documentEvents, socket } = await connectedSession()
  manualTimers()
  void window.$kxed.send('save').catch(() => undefined)
  socket.emit('message', { data: JSON.stringify({ $kxed: 'ack', id: socket.sent.at(-1).event_id }) })
  documentEvents.fire('visibilitychange')
  assert.ok(!socket.sent.some((frame) => frame.$kxed === 'ping'), 'the server reads the next frame only after the command returns')
  assert.equal(socket.readyState, FakeWebSocket.OPEN)
  assert.equal(named(events, 'livecell:disconnected').length, 0)
})

test('a visible page does not probe while a POST or QUERY command holds the page lock', async () => {
  for (const send of [() => window.$kxed.request.post({ calls: [{ method: 'save' }] }), () => window.$kxed.request.query({ calls: [{ method: 'lookup' }] })]) {
    const { events, documentEvents, socket, httpRequests } = await connectedSession()
    manualTimers()
    void send().catch(() => undefined)
    await flush()
    assert.equal(httpRequests.length, 1)
    documentEvents.fire('visibilitychange')
    assert.ok(!socket.sent.some((frame) => frame.$kxed === 'ping'), 'a push waiting on the page lock stops the server from reading frames')
    assert.equal(socket.readyState, FakeWebSocket.OPEN)
    assert.equal(named(events, 'livecell:disconnected').length, 0)
  }
})

test('an acknowledged probe keeps the connection without reporting a push gap', async () => {
  const { events, documentEvents, socket } = await connectedSession()
  const timers = manualTimers()
  documentEvents.fire('visibilitychange')
  assert.equal(socket.sent.at(-1).$kxed, 'ping')
  socket.emit('message', { data: JSON.stringify({ $kxed: 'ack', id: 'probe' }) })
  timers.fire(8000)
  assert.equal(socket.readyState, FakeWebSocket.OPEN)
  assert.equal(FakeWebSocket.instances.length, 1)
  assert.equal(named(events, 'livecell:disconnected').length, 0)
  assert.equal(named(events, 'livecell:realtime-lagged').length, 0)
})
