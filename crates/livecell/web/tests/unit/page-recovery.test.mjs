import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

function httpError(status, body = { error: 'app_error', message: 'rejected', status }) {
  return { ok: false, status, headers: new Headers(), json: async () => body }
}

function wireResponse(request, revision) {
  return { ok: true, json: async () => ({ version: 1, page: 'page-a', event_id: request.event_id, revision, returns: [request.calls[0]?.method], assets: [], effects: [] }) }
}

function startSession() {
  const browser = bootBrowser(makeRoot('{}', []))
  new PageSession(new KxedHooks()).start()
  return browser
}

const named = (events, type) => events.filter((event) => event.type === type)

test('an event rejected with 403 fails closed and reloads the page through the HTTP pipeline', async () => {
  const { httpRequests, events, assigned } = startSession()
  const pending = window.$kxed.send('save')
  const failure = assert.rejects(pending, /Livecell HTTP 403/)
  httpRequests[0].resolve(httpError(403))
  await failure
  await flush()

  assert.equal(named(events, 'livecell:unauthorized').length, 1)
  assert.deepEqual(assigned, ['http://example.test/a'])
  assert.equal(FakeWebSocket.instances[0].readyState, FakeWebSocket.CLOSING, 'the socket is stopped')
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
  assert.equal(httpRequests.length, 1, 'nothing more is sent for a rejected viewer')
})

test('a reload that is rejected again within the window only reports instead of looping', async () => {
  const { httpRequests, events, assigned } = startSession()
  const stored = new Map([['kxed:livecell:reauthenticate', String(Date.now())]])
  window.sessionStorage = { getItem: (key) => stored.get(key) ?? null, setItem: (key, value) => stored.set(key, value) }
  const failure = assert.rejects(window.$kxed.send('save'))
  httpRequests[0].resolve(httpError(401))
  await failure
  await flush()

  assert.deepEqual(assigned, [])
  assert.deepEqual(
    named(events, 'livecell:expired').map((event) => event.detail),
    [{ reason: 'unauthorized' }],
  )
})

test('an event answered with page_gone expires the page without reloading', async () => {
  const { httpRequests, events, assigned } = startSession()
  const failure = assert.rejects(window.$kxed.send('save'))
  httpRequests[0].resolve(httpError(404, { error: 'page_gone', message: 'the livecell page is no longer live on this process', status: 404 }))
  await failure
  await flush()

  assert.deepEqual(
    named(events, 'livecell:expired').map((event) => event.detail),
    [{ reason: 'gone' }],
  )
  assert.deepEqual(assigned, [])
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
})

test('a 404 without the page_gone code stays an ordinary command failure', async () => {
  const { httpRequests, events } = startSession()
  const failure = assert.rejects(window.$kxed.send('$notifications.close'))
  httpRequests[0].resolve(httpError(404, { error: 'app_error', message: 'the livecell notification is unknown or has already been consumed', status: 404 }))
  await failure
  await flush()

  assert.equal(named(events, 'livecell:expired').length, 0)
  void window.$kxed.send('later').catch(() => undefined)
  assert.equal(httpRequests.length, 2, 'the page keeps working')
})

test('a 403 on navigation keeps the current page', async () => {
  const { httpRequests, events, assigned } = startSession()
  const failure = assert.rejects(window.$kxed.navigate('/forbidden'))
  httpRequests[0].resolve(httpError(403))
  await failure
  await flush()

  assert.equal(named(events, 'livecell:unauthorized').length, 0)
  assert.deepEqual(assigned, [])
})

test('a revision conflict remounts to realign with the server page', async () => {
  const { httpRequests } = startSession()
  const failure = assert.rejects(window.$kxed.send('save'))
  httpRequests[0].resolve(httpError(409))
  await failure
  await flush()
  await flush()

  const remount = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remount, 'the diverged page is replaced through a remount')
})

test('a websocket connect answered with page_gone stops reconnecting and expires the page', async () => {
  const { events } = startSession()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  const connect = socket.sent[0]
  assert.equal(connect.kind, 'connect')
  socket.emit('message', {
    data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 3, assets: [], effects: [], error: { code: 'page_gone', message: 'the livecell page is no longer live', operation_index: 0, target: '$runtime' } }),
  })
  await flush()

  assert.equal(named(events, 'livecell:connected').length, 0, 'the handshake must not complete')
  assert.deepEqual(
    named(events, 'livecell:expired').map((event) => event.detail),
    [{ reason: 'gone' }],
  )
  assert.equal(socket.readyState, FakeWebSocket.CLOSING)
  assert.equal(FakeWebSocket.instances.length, 1, 'no reconnect is scheduled for a dead page')
})

function commandError(page, eventId, revision, code) {
  return JSON.stringify({ version: 1, page, event_id: eventId, revision, assets: [], effects: [], error: { code, message: code, operation_index: 0, target: '$runtime' } })
}

function openSocket() {
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  return socket
}

test('a websocket connect answered with unauthorized reloads through the HTTP pipeline instead of reconnecting', async () => {
  const { events, assigned } = startSession()
  const socket = openSocket()
  socket.emit('message', { data: commandError('page-a', socket.sent[0].event_id, 3, 'unauthorized') })
  await flush()
  socket.emit('close')
  await flush()

  assert.equal(named(events, 'livecell:connected').length, 0, 'the handshake must not complete')
  assert.equal(named(events, 'livecell:unauthorized').length, 1)
  assert.deepEqual(assigned, ['http://example.test/a'])
  assert.equal(FakeWebSocket.instances.length, 1, 'a revoked session is not retried as a network failure')
})

test('an unauthorized answer on an attached socket closes the page even though its event_id already settled', async () => {
  const { events, assigned } = startSession()
  const socket = openSocket()
  const connect = socket.sent[0].event_id
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect, revision: 3, assets: [], effects: [] }) })
  await flush()
  socket.emit('message', { data: commandError('page-a', connect, 3, 'unauthorized') })
  await flush()

  assert.equal(named(events, 'livecell:unauthorized').length, 1)
  assert.deepEqual(assigned, ['http://example.test/a'])
  assert.equal(socket.readyState, FakeWebSocket.CLOSING)
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
})

test('a websocket connect answered with revision_conflict remounts instead of completing the handshake', async () => {
  const { events, httpRequests } = startSession()
  const socket = openSocket()
  socket.emit('message', { data: commandError('page-a', socket.sent[0].event_id, 3, 'revision_conflict') })
  await flush()
  await flush()

  assert.equal(named(events, 'livecell:connected').length, 0)
  assert.ok(
    httpRequests.find((entry) => entry.request.kind === 'remount'),
    'the diverged page is replaced through a remount',
  )
})

test('a websocket command without an answer is posted again under the same event_id', async () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)
  assert.equal(sent.calls[0].method, 'save')
  assert.equal(browser.httpRequests.length, 0)
  // 网络切换留下的半开 socket 既不回包也不触发 close。
  timers.fire(8000)
  assert.equal(browser.httpRequests.length, 1)
  assert.equal(browser.httpRequests[0].request.event_id, sent.event_id)
  assert.equal(socket.readyState, FakeWebSocket.CLOSING, 'the half-open socket is abandoned')
  assert.equal(named(browser.events, 'livecell:disconnected').length, 1)

  browser.httpRequests[0].resolve(wireResponse(browser.httpRequests[0].request, 4))
  assert.equal((await pending).value, 'save')
  assert.equal(named(browser.events, 'livecell:error').length, 0)

  // 弃掉半开 socket 后按首档退避重连，握手回执里的整页 HTML 追平推送缺口。
  timers.fire(125)
  assert.equal(FakeWebSocket.instances.length, 2)
  const fresh = FakeWebSocket.instances[1]
  fresh.readyState = FakeWebSocket.OPEN
  fresh.emit('open')
  await flush()
  assert.equal(fresh.sent[0].kind, 'connect')
  assert.equal(fresh.sent[0].revision, 4)
  fresh.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: fresh.sent[0].event_id, revision: 4, assets: [], effects: [] }) })
  await flush()
  assert.equal(named(browser.events, 'livecell:connected').length, 2)
  assert.equal(named(browser.events, 'livecell:realtime-lagged').length, 0)
})

test('a websocket stuck before its handshake answer is abandoned at the client deadline', async () => {
  const browser = bootBrowser(makeRoot('{}', []))
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  assert.equal(socket.sent[0].kind, 'connect')

  timers.fire(10000)
  assert.equal(socket.readyState, FakeWebSocket.CLOSING)
  assert.equal(named(browser.events, 'livecell:disconnected').length, 1)
  timers.fire(125)
  assert.equal(FakeWebSocket.instances.length, 2)

  // 建连阶段同样有期限：黑洞网络上 open 永远不来。
  timers.fire(10000)
  assert.equal(FakeWebSocket.instances[1].readyState, FakeWebSocket.CLOSING)
  assert.equal(named(browser.events, 'livecell:disconnected').length, 2)
})

test('401/403 reauthenticate saves dirty form draft to sessionStorage before reloading', async () => {
  const { httpRequests, assigned } = startSession()
  const store = new Map()
  window.sessionStorage = {
    getItem: (key) => store.get(key) ?? null,
    setItem: (key, value) => store.set(key, String(value)),
    removeItem: (key) => store.delete(key),
  }
  class FakeInput {
    constructor() {
      this.type = 'text'
      this.name = 'title'
      this.value = 'Unsaved 401 draft'
      this.defaultValue = ''
      this.disabled = false
      this.readOnly = false
      this.dataset = {}
    }
    matches() {
      return false
    }
  }
  const prevInput = globalThis.HTMLInputElement
  globalThis.HTMLInputElement = FakeInput
  const draftInput = new FakeInput()
  document.body = { querySelectorAll: () => [draftInput] }
  try {
    const failure = assert.rejects(window.$kxed.send('save'), /Livecell HTTP 401/)
    httpRequests[0].resolve(httpError(401))
    await failure
    await flush()

    assert.deepEqual(assigned, ['http://example.test/a'])
    const saved = store.get('kxed:form-draft:/a')
    assert.ok(saved, 'dirty form draft must be saved before reauthenticate reload')
    assert.equal(JSON.parse(saved).entries['name:title'].value, 'Unsaved 401 draft')
  } finally {
    globalThis.HTMLInputElement = prevInput
  }
})
