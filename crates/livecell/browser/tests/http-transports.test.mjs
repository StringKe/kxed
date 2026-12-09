import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { GetTransport } from '../transports/get.ts'
import { HttpChannel } from '../transports/http.ts'
import { PostTransport } from '../transports/post.ts'
import { QueryTransport } from '../transports/query.ts'

function message(eventId, target, kind = 'event') {
  return { version: 1, connection: 'connection', page: 'page', csrf: 'csrf', revision: 0, event_id: eventId, kind, target, payload: {}, updates: [], calls: [] }
}

test('GET, QUERY and POST adapters own their HTTP behavior', async () => {
  const requests = []
  let firstQuerySignal
  let rejectFirstQuery
  globalThis.window = { setTimeout, clearTimeout }
  globalThis.fetch = async (_url, init) => {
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
  }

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
  globalThis.fetch = async () => ({
    ok: false,
    status: 503,
    headers: new Headers({ 'x-request-id': 'req-hdr-42', 'retry-after': '2' }),
    json: async () => ({ error: 'unavailable', request_id: 'req-body-99' }),
  })
  const channel = new HttpChannel(() => '/_livecell')
  await assert.rejects(
    channel.get(),
    (error) =>
      error.name === 'LivecellHttpError' &&
      error.status === 503 &&
      error.code === 'unavailable' &&
      error.requestId === 'req-hdr-42',
  )

  globalThis.fetch = async () => ({
    ok: false,
    status: 500,
    headers: new Headers(),
    json: async () => ({ error: 'app_error', request_id: 'req-body-99' }),
  })
  await assert.rejects(
    channel.get(),
    (error) => error.name === 'LivecellHttpError' && error.requestId === 'req-body-99',
  )
})
