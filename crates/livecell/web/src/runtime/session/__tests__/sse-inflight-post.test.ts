import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { defined } from '#tests/defined'
import { bootBrowser, flush, makeRoot } from '#tests/remount-harness'

const encoder = new TextEncoder()

interface Post {
  succeed: () => void
  fail: () => void
}

function frame(payload: object) {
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

  const streams: (string | undefined)[] = []
  const remounts: WireMessage[] = []
  let firstStream = null as ReadableStreamDefaultController | null
  let post = null as Post | null
  vi.stubGlobal('fetch', (url: string, init: { headers?: Record<string, string>; body?: string } = {}) => {
    if (url.endsWith('/stream')) {
      streams.push(init.headers?.['X-Livecell-Revision'])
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
    const request = JSON.parse(init.body) as WireMessage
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
  })

  const session = new PageSession(new KxedHooks())
  session.start()
  await vi.waitFor(() => expect(firstStream).toBeTruthy())
  const saved = session.send('save')
  await vi.waitFor(() => expect(post).toBeTruthy())
  defined(firstStream, '首个推送流').close()

  await vi.waitFor(() => expect(streams.length).toBe(2), { timeout: 3000 })
  await flush()
  await new Promise((resolve) => setTimeout(resolve, 100))
  expect(remounts.length, '已执行的 POST 不能因重挂载而失败').toBe(0)
  return { streams, remounts, post: defined(post, 'POST'), saved }
}

it('POST 在途时 SSE 重连遇到 revision_conflict 不重挂载，之后用 POST 产生的 revision 重开推送流', async () => {
  const { streams, remounts, post, saved } = await scenario()
  post.succeed()
  const result = await saved
  expect(result.revision).toBe(4)
  await vi.waitFor(() => expect(streams.length).toBe(3), { timeout: 3000 })
  expect(streams[2]).toBe('4')
  expect(remounts.length).toBe(0)
})

it('POST 以普通 HTTP 错误失败时，仍重开因冲突停掉的推送流，不重挂载', async () => {
  const { streams, remounts, post, saved } = await scenario()
  const failure = expect(saved).rejects.toThrow()
  post.fail()
  await failure
  await vi.waitFor(() => expect(streams.length).toBe(3), { timeout: 3000 })
  expect(streams[2], '没有应用任何回执，页面 revision 没有前进').toBe('3')
  expect(remounts.length).toBe(0)
})
