import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { FakeWebSocket, bootBrowser, flush, makeRoot, manualTimers } from './support/remount-harness.mjs'

function wireResponse(request, revision, extra = {}) {
  return { version: 1, page: 'page-a', event_id: request.event_id, revision, returns: [request.calls[0]?.method], assets: [], effects: [], ...extra }
}

// `prepare` 在 session 启动之前运行：runtime 在首屏就取 capability，GET 的替身要先装好。
async function connectedSession(prepare = () => ({})) {
  const root = makeRoot('{"name":"alice"}', [])
  root.dataset.livecellCommandTransport = 'websocket'
  const browser = bootBrowser(root)
  const prepared = prepare()
  new PageSession(new KxedHooks()).start()
  const socket = FakeWebSocket.instances[0]
  socket.readyState = FakeWebSocket.OPEN
  socket.emit('open')
  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: socket.sent[0].event_id, revision: 3, assets: [], effects: [] }) })
  await flush()
  return { ...browser, ...prepared, root, socket }
}

function captureBeacons() {
  const beacons = []
  Object.defineProperty(globalThis, 'navigator', { value: { sendBeacon: (_url, body) => beacons.push(body) }, configurable: true })
  return beacons
}

test('a beforeunload that never unloads the document leaves the page live', async () => {
  const { socket, windowEvents } = await connectedSession()
  const beacons = captureBeacons()
  // 导航最终成为下载，或被其他 beforeunload 处理器取消：文档留在原处。
  windowEvents.fire('beforeunload')

  const pending = window.$kxed.send('save')
  const request = socket.sent.at(-1)
  assert.equal(request.kind, 'event')
  assert.equal(request.calls[0].method, 'save')
  socket.emit('message', { data: JSON.stringify(wireResponse(request, 4)) })
  assert.equal((await pending).value, 'save')
  assert.equal(beacons.length, 0)
})

test('pagehide drops the server page and a back-forward cache restore loads the document again', async () => {
  const { windowEvents, assigned } = await connectedSession()
  const beacons = captureBeacons()
  windowEvents.fire('pageshow', { persisted: false })
  assert.deepEqual(assigned, [])

  windowEvents.fire('pagehide', { persisted: true })
  assert.equal(beacons.length, 1)
  const drop = JSON.parse(await beacons[0].text())
  assert.equal(drop.kind, 'drop')
  assert.equal(drop.page, 'page-a')

  windowEvents.fire('pageshow', { persisted: true })
  assert.deepEqual(assigned, ['http://example.test/a'])
  windowEvents.fire('pagehide', { persisted: false })
  assert.equal(beacons.length, 1, 'a page is dropped once')
})

const httpError = (status, body = { error: 'app_error', message: 'rejected', status }) => ({ ok: false, status, headers: new Headers(), json: async () => body })
const remountPosts = (httpRequests) => httpRequests.filter((entry) => entry.request.kind === 'remount')

function httpSession() {
  const browser = bootBrowser(makeRoot('{}', []))
  const session = new PageSession(new KxedHooks())
  session.start()
  return { ...browser, session }
}

test('a dropped page rejects the command in flight, sends nothing more and refuses to remount', async () => {
  const { httpRequests, windowEvents, session } = httpSession()
  const beacons = captureBeacons()
  const inflight = assert.rejects(window.$kxed.send('save'), /Livecell page closed/)
  assert.equal(httpRequests.length, 1)

  windowEvents.fire('pagehide', { persisted: false })
  await inflight
  assert.equal(beacons.length, 1)
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
  assert.equal(await session.remount(), false)
  await flush()
  assert.equal(httpRequests.length, 1, 'neither the command nor a remount goes out after the drop')
})

test('a page that failed closed still drops once on pagehide and reloads from the back-forward cache', async () => {
  const { httpRequests, events, assigned, windowEvents, session } = httpSession()
  const failure = assert.rejects(window.$kxed.send('save'))
  httpRequests[0].resolve(httpError(404, { error: 'page_gone', message: 'gone', status: 404 }))
  await failure
  await flush()
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 1)
  assert.equal(await session.remount(), false)
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
  assert.equal(httpRequests.length, 1, 'a failed page sends neither commands nor remounts')

  const beacons = captureBeacons()
  windowEvents.fire('pagehide', { persisted: true })
  assert.equal(beacons.length, 1, 'failing closed does not skip the drop beacon')
  assert.deepEqual(assigned, [])
  windowEvents.fire('pageshow', { persisted: true })
  assert.deepEqual(assigned, ['http://example.test/a'])
  windowEvents.fire('pagehide', { persisted: false })
  assert.equal(beacons.length, 1)
})

test('a remount rejected with 403 settles false and its retry never fires once the page failed closed', async () => {
  const { httpRequests, session } = httpSession()
  const timers = manualTimers()
  const settled = session.remount()
  await flush()
  assert.equal(remountPosts(httpRequests).length, 1)

  remountPosts(httpRequests)[0].resolve(httpError(403))
  assert.equal(await settled, false)
  timers.fire()
  await flush()
  assert.equal(remountPosts(httpRequests).length, 1, 'the failure backoff must not remount a closed page')
  await assert.rejects(window.$kxed.send('later'), /Livecell page closed/)
})

const morphResponse = (request, revision, html) => ({ ok: true, json: async () => wireResponse(request, revision, { effects: [{ kind: 'morph', target: 'page-a', html }] }) })

for (const code of ['page_gone', 'unauthorized']) {
  test(`a ${code} answer applied only after pagehide neither notifies, reloads nor sends`, async () => {
    const { httpRequests, events, assigned, windowEvents } = bootBrowser(makeRoot('{}', []))
    const frames = []
    globalThis.requestAnimationFrame = (callback) => frames.push(callback)
    new PageSession(new KxedHooks()).start()
    const socket = FakeWebSocket.instances[0]
    socket.readyState = FakeWebSocket.OPEN
    socket.emit('open')
    const connect = socket.sent[0]
    // 前一条回执的 morph 等着绘制帧，connect 的失败回执排在它后面，pagehide 之后才轮到应用。
    const saved = window.$kxed.send('save').catch(() => undefined)
    httpRequests[0].resolve(morphResponse(httpRequests[0].request, 4, '<main id="lc-page-a">saved</main>'))
    await flush()
    assert.equal(frames.length, 1)
    socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', event_id: connect.event_id, revision: 3, assets: [], effects: [], error: { code, message: 'rejected', operation_index: 0, target: '$runtime' } }) })
    captureBeacons()
    windowEvents.fire('pagehide', { persisted: false })
    frames.splice(0).forEach((frame) => frame(0))
    await saved
    await flush()

    assert.equal(events.filter((event) => event.type === 'livecell:expired' || event.type === 'livecell:unauthorized').length, 0)
    assert.deepEqual(assigned, [])
    assert.equal(httpRequests.length, 1)
  })
}

test('a page that failed closed before its root appeared never opens the push connection', async () => {
  const { httpRequests, events } = bootBrowser(makeRoot('{}', []))
  const findRoot = document.querySelector
  document.querySelector = () => null
  // 留住 alpine:init，等页面失败关闭之后再派发，模拟 Alpine 晚于根节点出现。
  let alpineInit
  const listen = document.addEventListener
  document.addEventListener = function (name, handler, options) {
    if (name === 'alpine:init') return void (alpineInit = () => listen.call(this, name, handler, options))
    return listen.call(this, name, handler, options)
  }
  const session = new PageSession(new KxedHooks())
  session.start()
  assert.equal(FakeWebSocket.instances.length, 0)

  document.querySelector = findRoot
  // capabilities 先读一次根节点上的凭据，命令才会带上当前 page。
  await session.capabilities()
  const failure = assert.rejects(session.send('save'))
  httpRequests[0].resolve(httpError(404, { error: 'page_gone', message: 'gone', status: 404 }))
  await failure
  await flush()
  assert.equal(events.filter((event) => event.type === 'livecell:expired').length, 1)

  alpineInit()
  await flush()
  assert.equal(FakeWebSocket.instances.length, 0, 'a closed page must not connect once Alpine starts')
})

test('a hidden tab applies consecutive responses without waiting for a paint frame', async () => {
  const root = makeRoot('{}', [])
  const { httpRequests, events, morphs } = bootBrowser(root)
  const timers = manualTimers()
  const frames = []
  globalThis.requestAnimationFrame = (callback) => frames.push(callback)
  document.visibilityState = 'hidden'
  new PageSession(new KxedHooks()).start()

  const first = window.$kxed.send('save')
  httpRequests[0].resolve(morphResponse(httpRequests[0].request, 4, '<main id="lc-page-a">saved</main>'))
  await flush()
  assert.equal(frames.length, 0, 'a hidden tab never paints, so the morph must not wait for a frame')
  assert.equal((await first).value, 'save')

  const second = window.$kxed.send('next')
  assert.equal(httpRequests.length, 2, 'the queue moves on without a frame')
  httpRequests[1].resolve(morphResponse(httpRequests[1].request, 5, '<main id="lc-page-a">next</main>'))
  assert.equal((await second).value, 'next')
  timers.fire(8000)
  assert.equal(httpRequests.length, 2, 'a completed command is never replayed')
  assert.deepEqual(
    morphs.map((morph) => morph.html),
    ['<main id="lc-page-a">saved</main>', '<main id="lc-page-a">next</main>'],
  )
  assert.equal(events.filter((event) => event.type === 'livecell:error').length, 0)
})

test('a morph frame still pending when the tab hides commits at once', async () => {
  const root = makeRoot('{}', [])
  const { httpRequests, morphs, documentEvents } = bootBrowser(root)
  manualTimers()
  const frames = []
  globalThis.requestAnimationFrame = (callback) => frames.push(callback)
  new PageSession(new KxedHooks()).start()

  const pending = window.$kxed.send('save')
  httpRequests[0].resolve(morphResponse(httpRequests[0].request, 4, '<main id="lc-page-a">saved</main>'))
  await flush()
  assert.equal(frames.length, 1, 'a visible tab commits the morph on the next paint')
  assert.equal(morphs.length, 0)

  document.visibilityState = 'hidden'
  documentEvents.fire('visibilitychange')
  assert.equal((await pending).value, 'save')
  assert.deepEqual(
    morphs.map((morph) => morph.html),
    ['<main id="lc-page-a">saved</main>'],
  )
})

test('remount falls back to default restore limits when the capabilities GET never answers', async () => {
  let gets = 0
  const { socket, httpRequests, timers } = await connectedSession(() => {
    const timers = manualTimers()
    const post = globalThis.fetch
    globalThis.fetch = (url, init) => {
      if (init?.body) return post(url, init)
      gets += 1
      // 被 SIGSTOP 的节点完成了 TCP 握手却永不应答：只有 abort 能结束这次 GET。
      return new Promise((_resolve, reject) => init?.signal?.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError'))))
    }
    return { timers }
  })
  assert.equal(gets, 1, 'the first screen asks for the capabilities once')

  socket.emit('message', { data: JSON.stringify({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [{ kind: 'remount', reason: 'gone' }] }) })
  await flush()
  assert.equal(gets, 1)
  assert.equal(
    httpRequests.some((entry) => entry.request.kind === 'remount'),
    false,
  )

  timers.fire()
  await flush()
  const remount = httpRequests.find((entry) => entry.request.kind === 'remount')
  assert.ok(remount, 'the remount POST must go out once the capabilities deadline passes')
  assert.deepEqual(remount.request.updates, [{ path: 'field:name', value: 'alice' }])
})

test('a command timeout after the websocket is declared unavailable resumes HTTP-only at once', async () => {
  const root = makeRoot('{}', [])
  const { httpRequests, events, documentEvents } = bootBrowser(root)
  const timers = manualTimers()
  new PageSession(new KxedHooks()).start()
  // 代理屏蔽 Upgrade：每次连接立即关闭，第 9 次失败时退避耗尽、宣告 HTTP-only。
  for (let attempt = 0; attempt < 8; attempt += 1) {
    FakeWebSocket.instances.at(-1).emit('close')
    timers.fire()
  }
  FakeWebSocket.instances.at(-1).emit('close')
  assert.equal(events.filter((event) => event.type === 'livecell:offline').length, 1)
  // 降级后的首次交互立即再探一次 WS，探测失败不能抹掉「WS 不可用」的结论。
  const sockets = FakeWebSocket.instances.length
  documentEvents.fire('pointerdown')
  assert.equal(FakeWebSocket.instances.length, sockets + 1)
  FakeWebSocket.instances.at(-1).emit('close')

  const first = window.$kxed.send('save')
  const firstFailure = assert.rejects(first, /timed out/)
  timers.fire(8000)
  timers.fire(8000)
  await firstFailure
  assert.equal(httpRequests.length, 2)

  void window.$kxed.send('later').catch(() => undefined)
  assert.equal(httpRequests.length, 3, 'the queue must continue over HTTP without waiting for another backoff cycle')
  assert.equal(httpRequests[2].request.calls[0].method, 'later')
})
