import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { RemountController } from '../../src/client/page-remount.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { BrowserEvent, FakeInput, FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers, remountResponse, settleFrames } from './support/remount-harness.mjs'

// 服务端合成的 gone 信号体（forward.rs remount_body）在 event_id 缺失时也必须让在途命令失败，否则 CommandPump 的 active 守卫会把 remount 命令永久卡在队列里。
function goneSignal(page, revision) {
  return { version: 1, page, revision, assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }
}

test('a gone signal without event_id still issues the remount POST and recovers the page', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const rejected = assert.rejects(pending, /remounting/)
  await flush()
  socket.emit('message', { data: JSON.stringify(goneSignal('page-a', 3)) })
  await flush()
  await rejected

  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'remount POST must be issued for a gone signal without event_id')
  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()
  assert.equal(root.dataset.livecellPage, 'page-b')
})

test('request() settles true through the real command pump instead of hanging', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const settled = session.remount()
  await flush()
  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'remount POST must be issued')
  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()
  const timeout = new Promise((resolve) => setTimeout(() => resolve('pending'), 50))
  assert.equal(await Promise.race([settled, timeout]), true)
})

test('a remount requested outside a response fails the in-flight WebSocket command and sends the remount at once', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()

  const pending = window.$kxed.send('save')
  const rejected = assert.rejects(pending, /remounting/)
  await flush()
  assert.equal(socket.sent.at(-1).kind, 'event')

  const settled = session.remount()
  await flush()
  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'the remount POST must not wait behind the aborted command')
  await rejected
  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()
  assert.equal(await settled, true)
})

test('a remount requested while another is in flight waits for the same outcome', async () => {
  const root = makeRoot('{"name":"alice"}', [])
  const { httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  const first = session.remount()
  const second = session.remount()
  await flush()
  const remounts = httpRequests.filter((entry) => entry.request.kind === 'remount')
  assert.equal(remounts.length, 1, 'a concurrent request joins instead of starting another remount')
  remounts[0].resolve(remountResponse(remounts[0].request))
  await settleFrames()
  assert.equal(await first, true)
  assert.equal(await second, true)
})

function isolatedWindow(events, scheduled) {
  globalThis.CustomEvent = BrowserEvent
  globalThis.HTMLElement = class {}
  globalThis.document = { activeElement: null, addEventListener() {} }
  globalThis.window = {
    location: { pathname: '/a', search: '' },
    scrollX: 0,
    scrollY: 0,
    scrollTo() {},
    dispatchEvent(event) {
      events.push(event)
      return true
    },
    setTimeout: (callback) => {
      scheduled.push(callback)
      return scheduled.length
    },
    clearTimeout() {},
    addEventListener() {},
  }
}

test('a remount whose capture throws resumes the page and frees the controller', async () => {
  const events = []
  isolatedWindow(events, [])
  let flushes = 0
  let enqueued = 0
  const resumed = []
  const started = []
  const controller = new RemountController({
    hooks: new KxedHooks(),
    state: { root: () => null, page: 'page-a', read: () => true },
    pump: { activeEventId: () => '', pauseForRemount() {}, resumeFromRemount: () => resumed.push(1), enqueue: async () => (enqueued += 1) },
    interactions: {
      flushPendingTimers: () => {
        if ((flushes += 1) === 1) throw new Error('pending timer failed')
        return []
      },
    },
    transports: { capabilities: async () => ({ protocol: 1, transport: [] }), start: () => started.push(1), stop() {} },
    abortUploads() {},
  })

  assert.equal(await controller.request(), false)
  assert.equal(resumed.length, 1, 'the command pump leaves the remount pause')
  assert.equal(started.length, 1)
  assert.ok(events.some((event) => event.type === 'livecell:error' && /pending timer failed/.test(event.detail?.message || '')))
  void controller.request()
  await flush()
  assert.equal(enqueued, 1, 'the controller accepts the next remount')
})

test('a remount command rejected before it is sent returns false and frees the controller', async () => {
  const events = []
  const scheduled = []
  let enqueued = 0
  isolatedWindow(events, scheduled)

  const started = []
  const controller = new RemountController({
    hooks: new KxedHooks(),
    state: { root: () => null, page: 'page-a', read: () => true },
    pump: {
      activeEventId: () => '',
      pauseForRemount() {},
      resumeFromRemount() {},
      enqueue: async () => {
        enqueued += 1
        throw new Error('Livecell page changed')
      },
    },
    interactions: { flushPendingTimers: () => [] },
    transports: {
      capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024 } }),
      start() {
        started.push(1)
      },
      stop() {},
    },
    abortUploads() {},
  })

  assert.equal(await controller.request(), false)
  assert.equal(enqueued, 1)
  assert.equal(started.length, 1, 'a rejected remount must put the transport back on the reconnect path')
  // active 必须复位：不复位时下一次 request() 恒返回 false 且不再 enqueue。
  assert.equal(await controller.request(), false)
  assert.equal(enqueued, 2)
})

function httpError(status, body = { error: 'app_error', message: 'rejected', status }) {
  return { ok: false, status, headers: new Headers(), json: async () => body }
}

test('#2.2 transient 502 on first reconcile remount retries on backoff without closing the page and keeps draft', async () => {
  const dirty = new FakeInput()
  dirty.type = 'text'
  dirty.disabled = false
  dirty.readOnly = false
  dirty.value = 'draft'
  const root = makeRoot('{"name":"initial"}', [dirty])
  const { httpRequests, events, assigned } = bootBrowser(root)
  const timers = manualTimers()
  document.activeElement = dirty
  new PageSession(new KxedHooks()).start()

  const failure = assert.rejects(window.$kxed.send('increment'), /Livecell HTTP 409/)
  httpRequests[0].resolve(httpError(409))
  await failure
  await flush()
  await flush()

  const remounts = () => httpRequests.filter((entry) => entry.request.kind === 'remount')
  assert.equal(remounts().length, 1)
  assert.deepEqual(remounts()[0].request.updates, [{ path: 'field:name', value: 'draft' }])

  // 首笔重挂遇到瞬时 502：不得误关页或触发重载，必须等待退避重试。
  remounts()[0].resolve(httpError(502, { error: 'bad_gateway', message: 'temporarily unavailable', status: 502 }))
  await flush()
  await flush()
  assert.equal(events.filter((e) => e.type === 'livecell:expired').length, 0, 'transient 502 must not expire the page')
  assert.deepEqual(assigned, [], 'transient 502 must not reload the page')

  // 退避到期后以同一 event_id 与草稿重试，服务恢复返回 200。
  timers.fire(250)
  await flush()
  await flush()
  assert.equal(remounts().length, 2)
  assert.equal(remounts()[1].request.event_id, remounts()[0].request.event_id)
  assert.deepEqual(remounts()[1].request.updates, [{ path: 'field:name', value: 'draft' }])

  remounts()[1].resolve(remountResponse(remounts()[1].request))
  await settleFrames()
  assert.equal(root.dataset.livecellPage, 'page-b')
  assert.equal(dirty.value, 'draft')

  const next = window.$kxed.send('increment')
  await flush()
  const cmd = httpRequests.at(-1)
  assert.equal(cmd.request.kind, 'event')
  assert.equal(cmd.request.page, 'page-b')
  cmd.resolve({ ok: true, json: async () => ({ version: 1, page: 'page-b', event_id: cmd.request.event_id, revision: 1, returns: ['increment'], assets: [], effects: [] }) })
  assert.equal((await next).value, 'increment')
})

test('#2.2 terminal 409 after transient 502 remount still expires a dirty page', async () => {
  const dirty = new FakeInput()
  dirty.type = 'text'
  dirty.disabled = false
  dirty.readOnly = false
  dirty.value = 'draft'
  const root = makeRoot('{"name":"initial"}', [dirty])
  const { httpRequests, events } = bootBrowser(root)
  const timers = manualTimers()
  document.activeElement = dirty
  new PageSession(new KxedHooks()).start()

  const failure = assert.rejects(window.$kxed.send('increment'), /Livecell HTTP 409/)
  httpRequests[0].resolve(httpError(409))
  await failure
  await flush()
  await flush()

  const remounts = () => httpRequests.filter((entry) => entry.request.kind === 'remount')
  remounts()[0].resolve(httpError(502))
  await flush()
  await flush()
  assert.equal(events.filter((e) => e.type === 'livecell:expired').length, 0)

  timers.fire(250)
  await flush()
  await flush()
  assert.equal(remounts().length, 2)
  remounts()[1].resolve(httpError(409))
  await flush()
  await flush()

  assert.deepEqual(
    events.filter((e) => e.type === 'livecell:expired').map((event) => event.detail),
    [{ reason: 'remount' }],
  )
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
})
