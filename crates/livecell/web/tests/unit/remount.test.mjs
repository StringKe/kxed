import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { RemountController } from '../../src/client/page-remount.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { LivecellHttpError } from '../../src/transports/http.ts'
import { LivecellTimeoutError } from '../../src/client/command-deadline.ts'
import { BrowserEvent, FakeInput, FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers, remountResponse, settleFrames } from './support/remount-harness.mjs'

test('remount carries the store snapshot with dirty overrides and adopts the new page', async () => {
  for (let i = 0; i < 8; i++) {
    const dirty = new FakeInput()
    dirty.defaultValue = `before-${i}`
    const draft = i === 0 ? '' : `Alice ${i} 中文`
    dirty.value = draft
    const proof = i.toString(16).repeat(64)
    const wizard = { step: i }
    const root = makeRoot(JSON.stringify({ name: dirty.defaultValue, wizard }), [dirty], proof)
    root.dataset.livecellCommandTransport = 'websocket'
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
    assert.deepEqual(remountPost.request.payload, { recovery_proof: proof })
    assert.deepEqual(remountPost.request.calls, [])
    assert.deepEqual(remountPost.request.updates, [
      { path: 'field:name', value: draft },
      { path: 'field:wizard.step', value: i },
    ])

    remountPost.resolve(remountResponse(remountPost.request))
    await settleFrames()

    assert.equal(root.dataset.livecellPage, 'page-b')
    assert.equal(root.dataset.livecellConnection, 'connection-b')
    // Alpine.morph 的第一个实参是被替换的 page region 元素（lc-page-a），不是 token 字符串。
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
  }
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
  assert.deepEqual(remountPost.request.payload, {})
  assert.deepEqual(remountPost.request.updates, [])
  remountPost.resolve(remountResponse(remountPost.request))
  await settleFrames()
  assert.equal(root.dataset.livecellPage, 'page-b')
  assert.deepEqual(
    events.filter((event) => event.type === 'livecell:remounted').map((event) => event.detail),
    [{ restored: 0, truncated: [], store: false }],
  )
})

test('a transiently failed remount waits out its backoff although the reconnected socket reports Remount again', async () => {
  const proof = '1'.repeat(64)
  const root = makeRoot(null, [], proof)
  const { httpRequests } = bootBrowser(root)
  const timers = manualTimers()
  const session = new PageSession(new KxedHooks())
  session.start()
  const remounts = () => httpRequests.filter((entry) => entry.request.kind === 'remount')
  const connectToDeadPage = async (socket) => {
    socket.readyState = FakeWebSocket.OPEN
    socket.emit('open')
    socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'unavailable' }] }) })
    await flush()
  }

  await connectToDeadPage(FakeWebSocket.instances[0])
  assert.equal(remounts().length, 1)
  assert.deepEqual(remounts()[0].request.payload, { recovery_proof: proof })
  remounts()[0].resolve({ ok: false, status: 502, headers: { get: () => null }, json: async () => ({}) })
  await flush()

  // 暂时失败后 WS 立即用重挂前的 page token 重连，connect 再回 Remount 信号。
  assert.equal(FakeWebSocket.instances.length, 2)
  await connectToDeadPage(FakeWebSocket.instances[1])
  assert.equal(remounts().length, 1, 'the Remount signal must not cut the transient backoff short')

  // 首档退避：Retry-After 0 加 500ms 的 full jitter（抖动取 0.5）。
  root.proof = '2'.repeat(64)
  timers.fire(250)
  await flush()
  assert.equal(remounts().length, 2)
  assert.equal(remounts()[1].request.event_id, remounts()[0].request.event_id)
  assert.deepEqual(remounts()[1].request.payload, remounts()[0].request.payload)
})

function budgetHarness(jitter = () => 1) {
  const events = []
  const scheduled = []
  const delays = []
  const live = new Map()
  const state = { enqueued: 0, commands: [] }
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
      live.set(scheduled.length, callback)
      return scheduled.length
    },
    clearTimeout: (id) => live.delete(id),
    addEventListener() {},
  }

  const hooks = new KxedHooks()
  const controller = new RemountController(
    {
      hooks,
      state: { root: () => null, page: 'page-a', read: () => true },
      pump: {
        activeEventId: () => '',
        pauseForRemount() {},
        resumeFromRemount() {},
        enqueue: async (command) => {
          state.commands.push(command)
          state.enqueued += 1
        },
      },
      interactions: { flushPendingTimers: () => [] },
      transports: { capabilities: async () => ({ protocol: 1, transport: [], limits: { operations: 8, request_bytes: 4096, store_bytes: 1024 } }), start() {}, stop() {} },
      abortUploads() {},
    },
    jitter,
  )
  const fail = async (attempt, error) => {
    const pending = controller.request()
    await flush()
    // 暂时失败后的重挂只由退避计时器发出，退避期内的 request() 只登记等待。
    for (const [id, callback] of live) {
      live.delete(id)
      callback()
    }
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
  // Retry-After 是下限，其上叠加整档退避的 full jitter（测试抖动取 1），封顶 30s。
  assert.deepEqual(delays, [1500, 2000, 3000, 5000, 9000, 17000, 30000, 30000])
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 0)
  const pending = controller.request()
  await flush()
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 0, 'the budget is still intact')
  void pending
})

test('gateway errors, network failures and timeouts keep a remount retrying without spending the budget', async () => {
  const { events, scheduled, delays, state, controller, fail } = budgetHarness(() => 0.5)
  const unreachable = [new LivecellHttpError(502), new LivecellHttpError(504), new LivecellHttpError(503), new TypeError('Failed to fetch'), new LivecellTimeoutError(), new LivecellHttpError(502, true, '', 2000)]
  for (const [attempt, error] of unreachable.entries()) {
    await fail(attempt, error)
    assert.equal(scheduled.length, attempt + 1)
  }
  assert.deepEqual(delays, [250, 500, 1000, 2000, 4000, 2000 + 8000])
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 0)

  // 结构性失败照常计入预算：三次之后页面过期。
  for (let attempt = 0; attempt < 3; attempt += 1) await fail(unreachable.length + attempt, new LivecellHttpError(500))
  assert.equal(await controller.request(), false)
  assert.equal(state.enqueued, unreachable.length + 3)
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 1)
})

test('a remount with an unknown outcome is resent under the same event id until a structural failure', async () => {
  const { state, fail } = budgetHarness()
  await fail(0, new TypeError('Failed to fetch'))
  await fail(1, new LivecellTimeoutError())
  await fail(2, new LivecellHttpError(422))
  await fail(3, new LivecellHttpError(503, true))
  assert.deepEqual(
    state.commands.map((command) => command.resendEventId),
    [undefined, 'r0', 'r1', undefined],
  )
})

test('structural remount retries spread their backoff with jitter', async () => {
  const { delays, fail } = budgetHarness(() => 0)
  await fail(0, new LivecellHttpError(422))
  await fail(1, new LivecellHttpError(422))
  assert.deepEqual(delays, [250, 500])
})
