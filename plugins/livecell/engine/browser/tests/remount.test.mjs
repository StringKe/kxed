import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { RemountController } from '../client/page-remount.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { LivecellHttpError } from '../transports/http.ts'
import { BrowserEvent, FakeInput, FakeWebSocket, bootBrowser, flush, makeRoot, remountResponse, settleFrames } from './support/remount-harness.mjs'

test('remount carries the store snapshot with dirty overrides and adopts the new page', async () => {
  const dirty = new FakeInput()
  const root = makeRoot('{"name":"alice","wizard":{"step":2}}', [dirty])
  const { events, morphs, scrolled, httpRequests } = bootBrowser(root)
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
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[1].event_id, revision: 4, returns: ['save'], assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }) })
  await flush()

  await rejected
  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'remount command must go out via HTTP POST')
  assert.equal(remountPost.request.target, '/a')
  assert.deepEqual(remountPost.request.calls, [])
  assert.deepEqual(remountPost.request.updates, [
    { path: 'field:name', value: 'Alice' },
    { path: 'field:wizard.step', value: 2 },
  ])

  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()

  assert.equal(root.dataset.livecellPage, 'page-b')
  assert.equal(root.dataset.livecellConnection, 'connection-b')
  // Alpine.morph 的第一个实参是被替换的旧 page root 元素（lc-page-a），不是 token 字符串。
  assert.equal(morphs.length, 1)
  assert.equal(morphs[0].target, root)
  assert.equal(morphs[0].html, '<main id="lc-page-b">B</main>')
  const remounted = events.filter((event) => event.type === 'livecell:remounted')
  assert.deepEqual(
    remounted.map((event) => event.detail),
    [{ restored: 2, truncated: [], store: false }],
  )
  assert.deepEqual(scrolled, [[12, 34]])
  assert.equal(events.filter((event) => event.type === 'livecell:error' && /remounting/.test(event.detail?.message || '')).length, 1)

  assert.equal(FakeWebSocket.instances.length, 2)
  const fresh = FakeWebSocket.instances[1]
  fresh.readyState = FakeWebSocket.OPEN
  fresh.emit('open')
  await flush()
  assert.equal(fresh.sent[0].kind, 'connect')
  assert.equal(fresh.sent[0].page, 'page-b')
  fresh.emit('message', { data: JSON.stringify({ version: 1, page: 'page-b', event_id: fresh.sent[0].event_id, revision: 0, assets: [], effects: [] }) })
  await settleFrames()
  assert.equal(events.filter((event) => event.type === 'livecell:connected').length, 2)
})

test('remount without a store snapshot degrades to an empty restore and still recovers', async () => {
  const root = makeRoot(null, [])
  const { events, httpRequests } = bootBrowser(root)
  const session = new PageSession(new KxedHooks())
  session.start()

  // WS connect 命中已死 page：服务端用一条 Remount 信号帧替代握手响应。
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'unavailable' }] }) })
  await flush()

  const remountPost = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remountPost, 'degraded remount must still be requested')
  assert.deepEqual(remountPost.request.updates, [])
  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()
  assert.equal(root.dataset.livecellPage, 'page-b')
  assert.deepEqual(
    events.filter((event) => event.type === 'livecell:remounted').map((event) => event.detail),
    [{ restored: 0, truncated: [], store: false }],
  )
})

function budgetHarness() {
  const events = []
  const scheduled = []
  const delays = []
  const state = { enqueued: 0 }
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
    setTimeout: (callback, ms) => {
      scheduled.push(callback)
      delays.push(ms)
      return scheduled.length
    },
    clearTimeout() {},
    addEventListener() {},
  }

  const hooks = new KxedHooks()
  const controller = new RemountController({
    hooks,
    state: { root: () => null, page: 'page-a', read: () => true },
    pump: { activeEventId: () => '', pauseForRemount() {}, resumeFromRemount() {}, enqueue: async () => (state.enqueued += 1) },
    interactions: { flushPendingTimers: () => [] },
    transports: { capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024 } }), start() {}, stop() {} },
    abortUploads() {},
  })
  const fail = async (attempt, error) => {
    const pending = controller.request()
    await flush()
    assert.equal(state.enqueued, attempt + 1)
    hooks.emit('message.sent', { kind: 'remount', event_id: 'r' + attempt })
    hooks.emit('message.failed', { eventId: 'r' + attempt, error })
    assert.equal(await pending, false)
  }
  return { events, scheduled, delays, state, controller, fail }
}

test('remount budget stops further remounts after repeated failures within the window', async () => {
  const { events, scheduled, state, controller, fail } = budgetHarness()
  for (let attempt = 0; attempt < 3; attempt += 1) await fail(attempt, new LivecellHttpError(422))
  scheduled.length = 0
  assert.equal(await controller.request(), false)
  assert.equal(state.enqueued, 3)
  assert.equal(events.filter((event) => event.type === 'livecell:error' && /budget/.test(event.detail?.message || '')).length, 1)
  assert.deepEqual(
    events.filter((event) => event.type === 'livecell:expired').map((event) => event.detail),
    [{ reason: 'remount' }],
  )
})

test('remounts rejected before execution keep retrying on Retry-After without spending the budget', async () => {
  const { events, scheduled, delays, controller, fail } = budgetHarness()
  for (let attempt = 0; attempt < 8; attempt += 1) {
    await fail(attempt, new LivecellHttpError(503, true, '', 1000))
    assert.equal(scheduled.length, attempt + 1, 'every transient rejection schedules another remount')
  }
  assert.deepEqual(delays, [1000, 1000, 2000, 4000, 8000, 16000, 30000, 30000])
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 0)
  const pending = controller.request()
  await flush()
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 0, 'the budget is still intact')
  void pending
})
