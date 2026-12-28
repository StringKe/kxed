import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot } from './support/remount-harness.mjs'

test('an unserializable payload rejects only its own command and keeps the WebSocket and queue working', async () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const { events, httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  await assert.rejects(window.$kxed.send('save', { id: 1n }), /not JSON serializable/)
  assert.equal(socket.readyState, FakeWebSocket.OPEN, 'a payload error must not close a healthy socket')
  assert.ok(events.some((event) => event.type === 'livecell:error' && /not JSON serializable/.test(event.detail.message)))

  const next = window.$kxed.send('save', { id: 1 })
  await flush()
  const sent = socket.sent.at(-1)
  assert.equal(sent.kind, 'event')
  assert.equal(httpRequests.length, 0)
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: sent.event_id, revision: 4, returns: [true], assets: [], effects: [] }) })
  assert.equal((await next).value, true)
})
