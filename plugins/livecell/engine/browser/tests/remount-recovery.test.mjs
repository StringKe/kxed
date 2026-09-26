import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { PageSession } from '../client/page-session.ts'
import { RemountController } from '../client/page-remount.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { BrowserEvent, FakeWebSocket, bootBrowser, flush, makeRoot, remountResponse, settleFrames } from './support/remount-harness.mjs'

// 服务端合成的 gone 信号体（forward.rs remount_body）在 event_id 缺失时也必须让在途命令失败，
// 否则 CommandPump 的 active 守卫会把 remount 命令永久卡在队列里。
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

test('a remount command rejected before it is sent returns false and frees the controller', async () => {
  const events = []
  const scheduled = []
  let enqueued = 0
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
