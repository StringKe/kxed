import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

const named = (events, type) => events.filter((event) => event.type === type)

function frame(body) {
  return { data: JSON.stringify(body) }
}

function busy(eventId) {
  return frame({ version: 1, page: 'page-a', event_id: eventId, revision: 3, assets: [], effects: [], error: { code: 'busy', message: 'livecell busy', operation_index: 0, target: '$runtime' } })
}

// runtime 在首屏取 capability：要改下发的 limits，必须在 session 启动之前换掉 GET 的应答。
async function attached(limits) {
  const root = makeRoot('{}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const timers = manualTimers()
  if (limits) {
    const base = globalThis.fetch
    globalThis.fetch = (url, init) => (init?.body ? base(url, init) : Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'], limits }) }))
  }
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
}

test('a websocket command answered busy is resent on the same socket after the backoff', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)
  assert.equal(sent.calls[0].method, 'save')

  socket.emit('message', busy(sent.event_id))
  await flush()
  assert.equal(socket.sent.length, 2, 'the resend waits for the backoff')
  // harness 把 Math.random 固定为 0.5，首档退避恰为 250 ms。
  timers.fire(250)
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

  for (const [resends, backoff] of [
    [3, 250],
    [4, 750],
  ]) {
    socket.emit('message', busy(sent.event_id))
    await flush()
    timers.fire(backoff)
    assert.equal(socket.sent.length, resends)
  }
  socket.emit('message', busy(sent.event_id))
  await failure
  assert.equal(socket.sent.length, 4, 'retries are bounded like the POST 503 retries')
  assertConnectionKept(browser, socket)
})

test('a websocket command busy again once the budget cannot cover another lock wait fails as a busy command error without moving to POST', async () => {
  const { browser, timers, socket } = await attached({ operations: 128, request_bytes: 65536, store_bytes: 262144, command_timeout_ms: 20000 })
  const now = performance.now
  let clock = 1_000_000
  performance.now = () => clock
  try {
    const pending = window.$kxed.send('save')
    const failure = assert.rejects(pending, (error) => error.name === 'KxedCommandError' && error.code === 'busy')
    await flush()
    const sent = socket.sent.at(-1)
    socket.emit('message', frame({ $kxed: 'ack', id: sent.event_id }))

    // 服务端每回一次 busy 都先等满 20s 页锁：第一次时剩余预算还容得下再等一轮，第二次已容不下。
    clock += 20000
    socket.emit('message', busy(sent.event_id))
    await flush()
    clock += 250
    timers.fire(250)
    assert.equal(socket.sent.length, 3)

    clock += 20000
    socket.emit('message', busy(sent.event_id))
    await flush()
    timers.fire()
    assert.equal(socket.sent.length, 3, 'the command is not resent once the budget cannot cover another lock wait')
    assertConnectionKept(browser, socket)
    await failure
  } finally {
    performance.now = now
  }
})

test('a busy answer applied after the command fell back to POST is dropped and the POST result settles it', async () => {
  const { browser, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)

  // 前一条推送等 morph 帧时 busy 回执排在响应链上，随后 socket 断开、命令以同一 event_id 改走 POST。
  socket.emit('message', frame({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'morph', target: 'page-a', html: '<main id="lc-page-a">push</main>' }] }))
  socket.emit('message', busy(sent.event_id))
  socket.emit('close')
  await flush()
  assert.equal(browser.httpRequests.length, 1)
  assert.equal(browser.httpRequests[0].request.event_id, sent.event_id)

  const { request, resolve } = browser.httpRequests[0]
  resolve({ ok: true, status: 200, headers: { get: () => 'application/json' }, json: async () => ({ version: 1, page: 'page-a', event_id: request.event_id, revision: 4, returns: ['save'], assets: [], effects: [] }) })
  const result = await pending
  assert.equal(result.revision, 4)
  assert.equal(result.value, 'save')
})

test('a socket lost during the busy backoff hands the command to POST and the timer does not resend it', async () => {
  const { browser, timers, socket } = await attached()
  const pending = window.$kxed.send('save')
  const sent = socket.sent.at(-1)
  socket.emit('message', busy(sent.event_id))
  await flush()
  socket.emit('close')
  timers.fire(250)
  assert.equal(socket.sent.length, 2, 'the woken backoff does not resend on any socket')
  assert.equal(browser.httpRequests.length, 1)

  const { request, resolve } = browser.httpRequests[0]
  assert.equal(request.event_id, sent.event_id)
  resolve({ ok: true, status: 200, headers: { get: () => 'application/json' }, json: async () => ({ version: 1, page: 'page-a', event_id: request.event_id, revision: 4, returns: ['save'], assets: [], effects: [] }) })
  assert.equal((await pending).revision, 4)
})

test('a page hidden during the busy backoff rejects the command and the timer does not resend it', async () => {
  const { browser, timers, socket } = await attached()
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: () => true }, configurable: true })
  const pending = window.$kxed.send('save')
  const closed = assert.rejects(pending, /Livecell page closed/)
  socket.emit('message', busy(socket.sent.at(-1).event_id))
  await flush()
  browser.windowEvents.fire('pagehide', { persisted: false })
  await closed
  timers.fire(250)
  assert.equal(socket.sent.length, 2)
  assert.equal(browser.httpRequests.length, 0)
})
