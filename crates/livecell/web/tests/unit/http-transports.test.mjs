import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { GetTransport } from '../../src/transports/get.ts'
import { HttpChannel } from '../../src/transports/http.ts'
import { PostTransport } from '../../src/transports/post.ts'
import { QueryTransport } from '../../src/transports/query.ts'

afterEach(() => vi.unstubAllGlobals())

function message(eventId, target, kind = 'event') {
  return { version: 1, connection: 'connection', page: 'page', csrf: 'csrf', revision: 0, event_id: eventId, kind, target, payload: {}, updates: [], calls: [] }
}

test('GET, QUERY and POST adapters own their HTTP behavior', async () => {
  const requests = []
  let firstQuerySignal
  let rejectFirstQuery
  vi.stubGlobal('window', { setTimeout, clearTimeout })
  vi.stubGlobal('fetch', async (_url, init) => {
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
  assert.equal(firstCapabilities, secondCapabilities)
  assert.equal(requests.filter(({ method }) => method === 'GET').length, 1)

  const replaced = query.send(message('query-one', 'lookup', 'query'))
  const latest = query.send(message('query-two', 'lookup', 'query'))
  await assert.rejects(replaced, { name: 'AbortError' })
  assert.equal(firstQuerySignal.aborted, true)
  assert.equal(rejectFirstQuery instanceof Function, true)
  assert.deepEqual(await latest, { method: 'QUERY' })
  assert.deepEqual(await post.send(message('post-one', 'save')), { method: 'POST' })
  assert.equal(requests.at(-1).headers['x-csrf-token'], 'csrf')
})

test('HttpChannel attaches x-request-id from response header or error body to LivecellHttpError', async () => {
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
        await assert.rejects(channel.get(), { name: 'LivecellHttpError', status, code, requestId, retryAfter: status === 503, retryAfterMs: status === 503 ? 2000 : 0 })
      }
    }
  }
})

test('响应缺少 headers 时，HTTP 错误仍保留状态码、业务码与请求编号', async () => {
  const channel = new HttpChannel(() => '/_livecell')
  for (const headers of [undefined, null]) {
    for (const [status, code] of [
      [404, 'page_missing'],
      [503, 'unavailable'],
    ]) {
      vi.stubGlobal('fetch', async () => ({ ok: false, status, headers, json: async () => ({ error: code, request_id: 'req-body' }) }))
      await assert.rejects(channel.get(), { name: 'LivecellHttpError', status, code, requestId: 'req-body', retryAfter: false, retryAfterMs: 0 })
    }
  }
})
