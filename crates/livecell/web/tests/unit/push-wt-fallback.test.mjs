import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { WebTransportClient } from '../../src/clients/index.ts'
import { PageSession } from '../../src/client/page-session.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { bootBrowser, makeRoot } from './support/remount-harness.mjs'

// 屏蔽 UDP 的网络里构造器存在，握手永远失败。
class BlockedWebTransport {
  static instances = []

  constructor(url) {
    this.url = url
    this.ready = Promise.reject(new Error('QUIC handshake blocked'))
    this.ready.catch(() => {})
    this.closed = new Promise(() => {})
    BlockedWebTransport.instances.push(this)
  }

  close() {}
}

test('a WebTransport handshake that keeps failing falls back to SSE instead of leaving the page without push', async () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellPush = 'webtransport'
  root.dataset.livecellWtUrl = 'https://wt.example/livecell'
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  bootBrowser(root)
  globalThis.WebTransport = BlockedWebTransport
  window.Kxed = { clients: { WebTransportClient } }
  BlockedWebTransport.instances.length = 0

  const streams = []
  globalThis.fetch = (url, init = {}) => {
    if (String(url).endsWith('/stream')) {
      streams.push(init.headers['X-Livecell-Page'])
      return Promise.resolve({ ok: true, status: 200, headers: new Headers({ 'x-livecell-stream-id': 'sse-1' }), body: new ReadableStream({ start() {} }) })
    }
    return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: {} }) })
  }

  new PageSession(new KxedHooks()).start()
  await vi.waitFor(() => assert.equal(streams.length, 1), { timeout: 3000 })
  assert.equal(streams[0], 'page-a')
  assert.equal(BlockedWebTransport.instances.length, 1, 'the failed handshake is not retried forever in the background')
})
