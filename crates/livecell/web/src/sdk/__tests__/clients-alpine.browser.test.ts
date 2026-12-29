import type { Browser } from 'playwright-core'
import { afterAll, beforeAll, expect, it } from 'vite-plus/test'
import { launchBrowser, openPage } from '#tests/real-browser'
import type { KxedClientsApi } from '../index'

let browser: Browser
beforeAll(async () => {
  browser = await launchBrowser()
})
afterAll(async () => {
  await browser?.close()
})

// window.Kxed.clients 是公开接口，页面会把客户端存进 Alpine 组件状态，也可能继承这些类。
it('SDK 客户端与其子类放进 Alpine 组件状态后仍可用', async () => {
  const opened = await openPage(browser, '<div></div>', { files: { '/api': { type: 'application/json', body: '{"ok":true}' } } })
  try {
    const result = await opened.page.evaluate(async () => {
      const { HttpClient, SseClient, WsClient, WebTransportClient, ClientRegistry, SseParser, composeClient } = window.defined(window.Kxed?.clients) as KxedClientsApi
      class TaggedClient extends HttpClient {
        tag = 'mine'
      }
      const events: string[] = []
      const state = window.defined(
        window.Alpine.reactive?.bind(window.Alpine),
        'Alpine.reactive',
      )({
        http: new TaggedClient({ url: '/api' }),
        sse: new SseClient({ url: '/events' }),
        ws: new WsClient({ url: '/ws' }),
        wt: new WebTransportClient({ url: 'https://kxed.test/wt' }),
        registry: new ClientRegistry(),
        parser: new SseParser({ onEvent: (event) => events.push(event.data) }),
        composed: composeClient({ command: new HttpClient({ url: '/api' }) }),
      })
      const reply = await state.http.request('/api')
      const composed = await state.composed.send({})
      state.parser.feed('data: hi\n\n')
      const handle = state.registry.acquire('shared', () => new HttpClient())
      const refs = state.registry.refCount('shared')
      handle.release()
      state.registry.closeAll()
      const initial = [state.sse.state(), state.ws.state(), state.wt.state()]
      for (const client of [state.http, state.sse, state.ws, state.wt, state.composed]) client.close()
      return { reply, composed, events, refs, tag: state.http.tag, initial, closed: [state.http.state(), state.sse.state(), state.ws.state(), state.wt.state()] }
    })
    expect(result).toStrictEqual({
      reply: { ok: true },
      composed: { ok: true },
      events: ['hi'],
      refs: 1,
      tag: 'mine',
      initial: ['idle', 'idle', 'idle'],
      closed: ['closed', 'closed', 'closed', 'closed'],
    })
    expect(await opened.failures()).toStrictEqual([])
  } finally {
    await opened.close()
  }
})
