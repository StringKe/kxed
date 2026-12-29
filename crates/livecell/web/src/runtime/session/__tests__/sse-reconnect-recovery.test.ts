import { expect, it, vi } from 'vite-plus/test'
import { PageSession } from '../page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import type { WireMessage } from '#runtime/protocol/index'
import { bootBrowser, flush, makeRoot } from '#tests/remount-harness'

const encoder = new TextEncoder()

interface FetchInit {
  headers?: Record<string, string>
  body?: string
}

function makePushRoot() {
  const root = makeRoot('{}', [])
  root.dataset.livecellPush = 'sse'
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

function closedStream(chunks: string[]) {
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk))
      controller.close()
    },
  })
}

it('服务重启后 SSE 首帧返回 page_gone 时停止重连旧页面，重挂载被拒后重新加载', async () => {
  const root = makePushRoot()
  bootBrowser(root)
  let assignedUrl = null as string | null
  Object.assign(window, {
    location: {
      href: 'https://hub.example/admin',
      pathname: '/admin',
      search: '',
      assign: (url: string) => {
        assignedUrl = url
      },
    },
  })

  const streamPages: (string | undefined)[] = []
  let remountAttempts = 0
  vi.stubGlobal('fetch', (target: string, init: FetchInit = {}) => {
    if (target.endsWith('/stream')) {
      streamPages.push(init.headers?.['X-Livecell-Page'])
      const body = JSON.stringify({
        version: 1,
        page: 'page-a',
        revision: 3,
        event_id: 'sse-connect',
        assets: [],
        effects: [],
        error: {
          code: 'page_gone',
          message: 'the livecell page is no longer live',
          operation_index: 0,
          target: '$runtime',
        },
      })
      return Promise.resolve({
        ok: true,
        status: 200,
        headers: new Headers({ 'x-livecell-stream-id': 'sse-1' }),
        body: closedStream([`data: ${body}\n\n`]),
      })
    }
    if (!init.body) {
      return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    }
    const req = JSON.parse(init.body) as WireMessage
    if (req.kind === 'remount') {
      remountAttempts += 1
      return Promise.resolve({
        ok: false,
        status: 404,
        json: async () => ({ error: 'page_gone', message: 'recovery disabled' }),
      })
    }
    return Promise.resolve({ ok: true, json: async () => ({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [] }) })
  })

  new PageSession(new KxedHooks()).start()
  await flush()
  await new Promise((r) => setTimeout(r, 80))

  expect(streamPages).toStrictEqual(['page-a'])
  expect(remountAttempts).toBe(1)
  expect(assignedUrl).toBe('https://hub.example/admin')
})

it('SSE 首帧带 remount 信号时停止重连旧页面，重挂载到新页面并在新页面上重连推送流', async () => {
  const root = makePushRoot()
  bootBrowser(root)
  const notifications = { id: 'lc-livecell-notifications', dataset: {}, querySelectorAll: () => [], getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  Object.assign(document, { getElementById: (id: string) => (id === 'lc-livecell-notifications' ? notifications : id.startsWith('lc-') ? root : null) })

  const streamPages: (string | undefined)[] = []
  let openController = null as ReadableStreamDefaultController | null
  vi.stubGlobal('fetch', (target: string, init: FetchInit = {}) => {
    if (target.endsWith('/stream')) {
      const page = init.headers?.['X-Livecell-Page']
      streamPages.push(page)
      if (page === 'page-a') {
        const body = JSON.stringify({
          version: 1,
          page: 'page-a',
          revision: 3,
          event_id: 'sse-connect',
          assets: [],
          effects: [{ kind: 'remount', reason: 'gone' }],
        })
        return Promise.resolve({
          ok: true,
          status: 200,
          headers: new Headers({ 'x-livecell-stream-id': 'sse-old' }),
          body: closedStream([`data: ${body}\n\n`]),
        })
      }
      return Promise.resolve({
        ok: true,
        status: 200,
        headers: new Headers({ 'x-livecell-stream-id': 'sse-new' }),
        body: new ReadableStream({
          start(controller) {
            openController = controller
          },
        }),
      })
    }
    if (!init.body) {
      return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: { operations: 128, request_bytes: 65536, store_bytes: 262144 } }) })
    }
    const req = JSON.parse(init.body) as WireMessage
    if (req.kind === 'remount') {
      return Promise.resolve({
        ok: true,
        status: 200,
        json: async () => ({
          version: 1,
          page: 'page-b',
          connection: 'connection-b',
          csrf: 'csrf-b',
          event_id: req.event_id,
          revision: 1,
          returns: [],
          assets: [],
          effects: [{ kind: 'morph', target: req.page, html: '<div id="lc-page-b" data-livecell-id="page-b" data-livecell-push="sse">recovered</div>' }],
        }),
      })
    }
    return Promise.resolve({ ok: true, json: async () => ({ version: 1, page: 'page-b', revision: 1, assets: [], effects: [] }) })
  })

  new PageSession(new KxedHooks()).start()
  await vi.waitFor(() => expect(streamPages.length >= 2).toBeTruthy())
  expect(streamPages).toStrictEqual(['page-a', 'page-b'])
  openController?.close()
})
