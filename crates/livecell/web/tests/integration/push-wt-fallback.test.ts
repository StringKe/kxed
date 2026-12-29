import { expect, it, vi } from 'vite-plus/test'
import { WebTransportClient } from '#sdk'
import { PageSession } from '#runtime/session/page-session'
import { KxedHooks } from '#runtime/behavior/hooks'
import { bootBrowser, makeRoot } from '#tests/remount-harness'

// 屏蔽 UDP 的网络里构造器存在，握手永远失败。
class BlockedWebTransport {
  static instances: BlockedWebTransport[] = []
  url: string
  ready: Promise<never>
  closed: Promise<never>

  constructor(url: string) {
    this.url = url
    this.ready = Promise.reject(new Error('QUIC handshake blocked'))
    this.ready.catch(() => {})
    this.closed = new Promise(() => {})
    BlockedWebTransport.instances.push(this)
  }

  close() {}
}

it('WebTransport 握手一直失败时退回 SSE，页面不会没有推送', async () => {
  const root = makeRoot('{}', [])
  root.dataset.livecellPush = 'webtransport'
  root.dataset.livecellWtUrl = 'https://wt.example/livecell'
  root.addEventListener = () => {}
  root.removeEventListener = () => {}
  bootBrowser(root)
  vi.stubGlobal('WebTransport', BlockedWebTransport)
  Object.assign(window, { Kxed: { clients: { WebTransportClient } } })
  BlockedWebTransport.instances.length = 0

  const streams: (string | undefined)[] = []
  vi.stubGlobal('fetch', (url: string, init: { headers?: Record<string, string> } = {}) => {
    if (url.endsWith('/stream')) {
      streams.push(init.headers?.['X-Livecell-Page'])
      return Promise.resolve({ ok: true, status: 200, headers: new Headers({ 'x-livecell-stream-id': 'sse-1' }), body: new ReadableStream({ start() {} }) })
    }
    return Promise.resolve({ ok: true, json: async () => ({ protocol: 1, transport: ['get', 'post', 'sse'], limits: {} }) })
  })

  new PageSession(new KxedHooks()).start()
  await vi.waitFor(() => expect(streams.length).toBe(1), { timeout: 3000 })
  expect(streams[0]).toBe('page-a')
  expect(BlockedWebTransport.instances.length, '握手失败后不在后台无限重试').toBe(1)
})
