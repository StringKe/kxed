import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { KxedHooks } from '../extensions/hooks.ts'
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

const morphResponse = (request, revision, html) => ({ ok: true, json: async () => wireResponse(request, revision, { effects: [{ kind: 'morph', target: 'page-a', html }] }) })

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
