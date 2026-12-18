import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, fetchTransport, isRpcError, type ProcedureInfo } from '../src/runtime.ts'

type Sent = { url: string; init: RequestInit }

function json(value: unknown, status = 200): Response {
  return new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } })
}

function rawSse(chunks: string[], options: { kind?: string; cut?: boolean } = {}): Response {
  const encoder = new TextEncoder()
  const pending = [...chunks]
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      const next = pending.shift()
      if (next !== undefined) controller.enqueue(encoder.encode(next))
      else if (options.cut) controller.error(new TypeError('network error'))
      else controller.close()
    },
  })
  return new Response(body, { headers: { 'content-type': 'text/event-stream', 'x-kxed-kind': options.kind ?? 'subscription' } })
}

function server(replies: (() => Response)[]) {
  const sent: Sent[] = []
  const fetch = (async (url: string, init: RequestInit) => {
    sent.push({ url, init })
    const reply = replies.shift()
    if (!reply) throw new TypeError('no more replies')
    return reply()
  }) as unknown as typeof globalThis.fetch
  return { sent, fetch }
}

const fast = { baseMs: 1, maxMs: 2 }
const lastEventId = (sent: Sent) => (sent.init.headers as Record<string, string>)['last-event-id']

async function collect(iterable: AsyncIterable<unknown>): Promise<unknown[]> {
  const items: unknown[] = []
  for await (const item of iterable) items.push(item)
  return items
}

const drained = 'event: error\ndata: {"kind":"error","payload":{"status":503,"error":"unavailable","message":"draining"}}\n\n'

test('a subscription reconnects after the server drains it with 503 unavailable, a mutation stream does not', async () => {
  const procedures: Record<string, ProcedureInfo> = { 'orders.feed': { kind: 'subscription', stream: true }, 'orders.import': { kind: 'mutation', stream: true } }
  const reading = server([() => rawSse(['id: 4\ndata: {"kind":"item","payload":"a","seq":4}\n\n', drained]), () => rawSse(['data: {"kind":"item","payload":"b","seq":5}\n\n', 'data: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch: reading.fetch }), reconnect: fast }, procedures)
  assert.deepEqual(await collect(rpc.orders.feed({})), ['a', 'b'])
  assert.equal(reading.sent.length, 2)
  assert.equal(lastEventId(reading.sent[1]), '4')

  const writing = server([() => rawSse(['data: {"kind":"item","payload":1}\n\n', drained], { kind: 'mutation' }), () => rawSse(['data: {"kind":"done"}\n\n'])])
  const writer = createRpcClient<any>({ transport: fetchTransport('', { fetch: writing.fetch }), reconnect: fast }, procedures)
  await assert.rejects(collect(writer.orders.import({})), (error: unknown) => isRpcError(error, 'unavailable'))
  assert.equal(writing.sent.length, 1, 'a mutation stream is never called twice')
})

test('the reconnect cursor carries the topic epoch so the server can tell a reset topic', async () => {
  const { sent, fetch } = server([() => rawSse(['id: e7:3\ndata: {"kind":"item","payload":"a","seq":3,"epoch":"e7"}\n\n'], { cut: true }), () => rawSse(['data: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({})), ['a'])
  assert.equal(lastEventId(sent[1]), 'e7:3')
})

test('an epoch-qualified SSE id becomes the cursor when the frame body has no seq', async () => {
  const { sent, fetch } = server([() => rawSse(['id: e9:12\ndata: {"kind":"item","payload":"a"}\n\n'], { cut: true }), () => rawSse(['data: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({})), ['a'])
  assert.equal(lastEventId(sent[1]), 'e9:12')
})

test('SSE frames separated by CRLF, including a CRLF split across chunks, are parsed', async () => {
  const { fetch } = server([() => rawSse(['id: 1\r\ndata: {"kind":"item","payload":"a"}\r\n\r', '\nid: 2\r\ndata: {"kind":"item","payload":"b"}\r\n\r\n', 'data: {"kind":"done"}\r\n\r\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }) })
  assert.deepEqual(await collect(rpc.orders.feed({})), ['a', 'b'])
})

test('reconnect waits leave no abort listener behind on the caller signal', async () => {
  const controller = new AbortController()
  let live = 0
  const add = controller.signal.addEventListener.bind(controller.signal)
  const remove = controller.signal.removeEventListener.bind(controller.signal)
  controller.signal.addEventListener = ((type: string, listener: EventListener, options?: AddEventListenerOptions) => {
    if (type === 'abort') live++
    add(type, listener, options)
  }) as typeof controller.signal.addEventListener
  controller.signal.removeEventListener = ((type: string, listener: EventListener, options?: EventListenerOptions) => {
    if (type === 'abort') live--
    remove(type, listener, options)
  }) as typeof controller.signal.removeEventListener
  const cut = () => rawSse(['data: {"kind":"item","payload":"x"}\n\n'], { cut: true })
  const { sent, fetch } = server([cut, cut, cut, () => rawSse(['data: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({}, { signal: controller.signal })), ['x', 'x', 'x'])
  assert.equal(sent.length, 4)
  assert.equal(live, 0)
})

test('a procedure name is sent as one encoded path segment', async () => {
  const { sent, fetch } = server([() => json({ ok: true })])
  await fetchTransport('https://api.example.com', { fetch }).call('storage./../account.delete', {}, {})
  assert.equal(sent[0].url, 'https://api.example.com/_rpc/storage.%2F..%2Faccount.delete')
  assert.equal(new URL(sent[0].url).pathname, '/_rpc/storage.%2F..%2Faccount.delete')
})
