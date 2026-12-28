import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { bootBrowser, flush, makeRoot } from './support/remount-harness.mjs'

const encoder = new TextEncoder()

function makePushRoot() {
  const root = makeRoot('{}', [])
  root.dataset.livecellPush = 'sse'
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  return root
}

function closedStream(chunks) {
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk))
      controller.close()
    },
  })
}

test('SSE first-frame page_gone after server restart stops reconnecting old page and reloads when remount is rejected', async () => {
  const root = makePushRoot()
  bootBrowser(root)
  let assignedUrl = null
  window.location = {
    href: 'https://hub.example/admin',
    pathname: '/admin',
    search: '',
    assign: (url) => {
      assignedUrl = url
    },
  }

  const streamPages = []
  let remountAttempts = 0
  globalThis.fetch = (url, init = {}) => {
    const target = String(url)
    if (target.endsWith('/stream')) {
      streamPages.push(init.headers['X-Livecell-Page'])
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
    const req = JSON.parse(init.body)
    if (req.kind === 'remount') {
      remountAttempts += 1
      return Promise.resolve({
        ok: false,
        status: 404,
        json: async () => ({ error: 'page_gone', message: 'recovery disabled' }),
      })
    }
    return Promise.resolve({ ok: true, json: async () => ({ version: 1, page: 'page-a', revision: 3, assets: [], effects: [] }) })
  }

  new PageSession(new KxedHooks()).start()
  await flush()
  await new Promise((r) => setTimeout(r, 80))

  assert.deepEqual(streamPages, ['page-a'])
  assert.equal(remountAttempts, 1)
  assert.equal(assignedUrl, 'https://hub.example/admin')
})

test('SSE first-frame remount signal stops reconnecting old page, remounts to new page, and reconnects stream on new page', async () => {
  const root = makePushRoot()
  bootBrowser(root)
  const notifications = { id: 'lc-livecell-notifications', dataset: {}, querySelectorAll: () => [], getAttribute: () => null, setAttribute() {}, removeAttribute() {} }
  globalThis.document.getElementById = (id) => (id === 'lc-livecell-notifications' ? notifications : id.startsWith('lc-') ? root : null)

  const streamPages = []
  let openController = null
  globalThis.fetch = (url, init = {}) => {
    const target = String(url)
    if (target.endsWith('/stream')) {
      const page = init.headers['X-Livecell-Page']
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
    const req = JSON.parse(init.body)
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
  }

  new PageSession(new KxedHooks()).start()
  await vi.waitFor(() => assert.ok(streamPages.length >= 2))
  assert.deepEqual(streamPages, ['page-a', 'page-b'])
  openController?.close()
})
