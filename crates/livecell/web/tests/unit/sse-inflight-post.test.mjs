import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { bootBrowser, flush, makeRoot } from './support/remount-harness.mjs'

const encoder = new TextEncoder()

function frame(payload) {
  return new ReadableStream({
    start(controller) {
      controller.enqueue(encoder.encode(`data: ${JSON.stringify(payload)}\n\n`))
      controller.close()
    },
  })
}

// SSE 推送下发出一条 POST 并让它悬停；推送断开后以旧 revision 重连，服务端回 revision_conflict（POST 已让 revision 前进）。
async function scenario() {
  const root = makeRoot('{}', [])
  root.dataset.livecellPush = 'sse'
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  bootBrowser(root)

  const streams = []
  const remounts = []
  let firstStream = null
  let post = null
  globalThis.fetch = (url, init = {}) => {
    if (String(url).endsWith('/stream')) {
      streams.push(init.headers['X-Livecell-Revision'])
      const headers = new Headers({ 'x-livecell-stream-id': `sse-${streams.length}` })
      if (streams.length === 1) {
        const body = new ReadableStream({
          start(controller) {
            firstStream = controller
          },
        })
        return Promise.resolve({ ok: true, status: 200, headers, body })
      }
      if (streams.length === 2) {
        const error = { code: 'revision_conflict', message: 'revision moved', operation_index: 0, target: '$runtime' }
        return Promise.resolve({ ok: true, status: 200, headers, body: frame({ version: 1, page: 'page-a', revision: 4, event_id: 'sse-connect', assets: [], effects: [], error }) })
      }
      return Promise.resolve({ ok: true, status: 200, headers, body: new ReadableStream({ start() {} }) })
    }
    if (!init.body) return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    const request = JSON.parse(init.body)
    if (request.kind === 'remount') {
      remounts.push(request)
      return Promise.resolve({ ok: false, status: 404, json: async () => ({ error: 'page_gone', message: 'recovery disabled' }) })
    }
    return new Promise((resolve) => {
      post = {
        succeed: () => resolve({ ok: true, status: 200, json: async () => ({ version: 1, page: 'page-a', revision: 4, event_id: request.event_id, returns: [], assets: [], effects: [] }) }),
        fail: () => resolve({ ok: false, status: 500, headers: new Headers(), json: async () => ({ error: 'internal', message: 'boom' }) }),
      }
    })
  }

  const session = new PageSession(new KxedHooks())
  session.start()
  await vi.waitFor(() => assert.ok(firstStream))
  const saved = session.send('save')
  await vi.waitFor(() => assert.ok(post))
  firstStream.close()

  await vi.waitFor(() => assert.equal(streams.length, 2), { timeout: 3000 })
  await flush()
  await new Promise((resolve) => setTimeout(resolve, 100))
  assert.equal(remounts.length, 0, 'the executed POST must not be failed by a remount')
  return { streams, remounts, post, saved }
}

test('an SSE reconnect that hits revision_conflict while a POST is in flight does not remount, and the stream reopens with the revision the POST produced', async () => {
  const { streams, remounts, post, saved } = await scenario()
  post.succeed()
  const result = await saved
  assert.equal(result.revision, 4)
  await vi.waitFor(() => assert.equal(streams.length, 3), { timeout: 3000 })
  assert.equal(streams[2], '4')
  assert.equal(remounts.length, 0)
})

test('a POST that fails with a plain HTTP error still reopens the stream stopped by the conflict, without a remount', async () => {
  const { streams, remounts, post, saved } = await scenario()
  const failure = assert.rejects(saved)
  post.fail()
  await failure
  await vi.waitFor(() => assert.equal(streams.length, 3), { timeout: 3000 })
  assert.equal(streams[2], '3', 'the page revision did not move because no receipt was applied')
  assert.equal(remounts.length, 0)
})
