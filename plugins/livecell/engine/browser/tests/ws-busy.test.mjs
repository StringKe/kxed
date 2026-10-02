import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

const named = (events, type) => events.filter((event) => event.type === type)

function frame(body) {
  return { data: JSON.stringify(body) }
}

function busy(eventId) {
  return frame({ version: 1, page: 'page-a', event_id: eventId, revision: 3, assets: [], effects: [], error: { code: 'busy', message: 'livecell busy', operation_index: 0, target: '$runtime', retry_after: '1' } })
}

async function attached() {
  const browser = bootBrowser(makeRoot('{}', []))
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', frame({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }))
  await flush()
  return { browser, timers, socket }
}

function assertConnectionKept(browser, socket) {
  assert.equal(socket.readyState, FakeWebSocket.OPEN)
  assert.equal(FakeWebSocket.instances.length, 1)
  assert.equal(browser.httpRequests.length, 0, 'a busy command is not moved to POST')
  assert.equal(named(browser.events, 'livecell:disconnected').length, 0)
  assert.equal(named(browser.events, 'livecell:realtime-lagged').length, 0)
}

test('a websocket command answered busy is resent on the same socket after Retry-After', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)
  assert.equal(sent.calls[0].method, 'save')

  socket.emit('message', busy(sent.event_id))
  await flush()
  assert.equal(socket.sent.length, 2, 'the resend waits for the backoff')
  // Retry-After 1 s 高于首档本地退避 250 ms，是这次等待的下限。
  timers.fire(1000)
  assert.equal(socket.sent.length, 3)
  assert.deepEqual(socket.sent[2], sent)

  socket.emit('message', frame({ version: 1, page: 'page-a', event_id: sent.event_id, revision: 4, returns: ['save'], assets: [], effects: [] }))
  assert.equal((await pending).value, 'save')
  assertConnectionKept(browser, socket)
  assert.equal(named(browser.events, 'livecell:error').length, 0)
})

test('a websocket command still busy after the bounded retries fails as a command error and keeps the socket', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const failure = assert.rejects(pending, (error) => error.name === 'KxedCommandError' && error.code === 'busy')
  const sent = socket.sent.at(-1)

  for (const resends of [3, 4]) {
    socket.emit('message', busy(sent.event_id))
    await flush()
    timers.fire(1000)
    assert.equal(socket.sent.length, resends)
  }
  socket.emit('message', busy(sent.event_id))
  await failure
  assert.equal(socket.sent.length, 4, 'retries are bounded like the POST 503 retries')
  assertConnectionKept(browser, socket)
})
