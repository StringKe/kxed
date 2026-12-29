import type { WireMessage } from '#runtime/protocol/index'
import { afterEach, expect, it, vi } from 'vite-plus/test'
import { GetTransport } from '../get'
import { HttpChannel } from '../http'
import { PostTransport } from '../post'
import { QueryTransport } from '../query'

afterEach(() => vi.unstubAllGlobals())

interface SentInit {
  method: string
  headers: Record<string, string>
  signal: AbortSignal
}

function message(eventId: string, target: string, kind: WireMessage['kind'] = 'event'): WireMessage {
  return { version: 1, connection: 'connection', page: 'page', csrf: 'csrf', revision: 0, event_id: eventId, kind, target, payload: {}, updates: [], calls: [] }
}

it('GET、QUERY、POST 适配器各自处理自己的 HTTP 行为', async () => {
  const requests: SentInit[] = []
  let firstQuerySignal: AbortSignal | undefined
  let rejectFirstQuery: ((reason: unknown) => void) | undefined
  vi.stubGlobal('window', { setTimeout, clearTimeout })
  vi.stubGlobal('fetch', async (_url: string, init: SentInit) => {
    requests.push(init)
    if (init.method === 'GET') return { ok: true, json: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }) }
    if (init.method === 'QUERY' && !firstQuerySignal) {
      firstQuerySignal = init.signal
      return new Promise((_resolve, reject) => {
        rejectFirstQuery = reject
        init.signal.addEventListener('abort', () => reject(new DOMException('replaced', 'AbortError')))
      })
    }
    return { ok: true, json: async () => ({ method: init.method }) }
  })

  const channel = new HttpChannel(() => '/_livecell')
  const get = new GetTransport(channel)
  const query = new QueryTransport(channel)
  const post = new PostTransport(channel)

  const firstCapabilities = await get.capabilities()
  const secondCapabilities = await get.capabilities()
  expect(firstCapabilities).toBe(secondCapabilities)
  expect(requests.filter(({ method }) => method === 'GET').length).toBe(1)

  const replaced = query.send(message('query-one', 'lookup', 'query'))
  const latest = query.send(message('query-two', 'lookup', 'query'))
  await expect(replaced).rejects.toMatchObject({ name: 'AbortError' })
  expect(firstQuerySignal?.aborted).toBe(true)
  expect(rejectFirstQuery instanceof Function).toBe(true)
  expect(await latest).toStrictEqual({ method: 'QUERY' })
  expect(await post.send(message('post-one', 'save'))).toStrictEqual({ method: 'POST' })
  expect(requests.at(-1)?.headers['x-csrf-token']).toBe('csrf')
})

it('HttpChannel 把响应头或错误体里的 x-request-id 带到 LivecellHttpError 上', async () => {
  const channel = new HttpChannel(() => '/_livecell')
  for (const header of ['req-hdr-42', '   ', null]) {
    for (const body of [' req-body-99 ', '', null]) {
      for (const [status, code] of [
        [503, 'unavailable'],
        [500, 'app_error'],
      ]) {
        const headers = new Headers()
        if (header !== null) headers.set('x-request-id', header)
        if (status === 503) headers.set('retry-after', '2')
        vi.stubGlobal('fetch', async () => ({ ok: false, status, headers, json: async () => ({ error: code, request_id: body }) }))
        const requestId = header === 'req-hdr-42' ? header : body ? 'req-body-99' : ''
        await expect(channel.get()).rejects.toMatchObject({ name: 'LivecellHttpError', status, code, requestId, retryAfter: status === 503, retryAfterMs: status === 503 ? 2000 : 0 })
      }
    }
  }
})

it('响应缺少 headers 时，HTTP 错误仍保留状态码、业务码与请求编号', async () => {
  const channel = new HttpChannel(() => '/_livecell')
  for (const headers of [undefined, null]) {
    for (const [status, code] of [
      [404, 'page_missing'],
      [503, 'unavailable'],
    ]) {
      vi.stubGlobal('fetch', async () => ({ ok: false, status, headers, json: async () => ({ error: code, request_id: 'req-body' }) }))
      await expect(channel.get()).rejects.toMatchObject({ name: 'LivecellHttpError', status, code, requestId: 'req-body', retryAfter: false, retryAfterMs: 0 })
    }
  }
})
