import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

const reply = (page, eventId, revision) => JSON.stringify({ version: 1, page, event_id: eventId, revision, returns: [], assets: [], effects: [] })
const conflict = (eventId, revision) => JSON.stringify({ version: 1, page: 'page-a', event_id: eventId, revision, assets: [], effects: [], error: { code: 'revision_conflict', message: 'revision_conflict', operation_index: 0, target: '$runtime' } })
const wireResponse = (request, revision) => ({ ok: true, json: async () => JSON.parse(reply('page-a', request.event_id, revision)) })
const named = (events, type) => events.filter((event) => event.type === type)

async function connectedSession() {
  const browser = bootBrowser(makeRoot('{}', []))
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
