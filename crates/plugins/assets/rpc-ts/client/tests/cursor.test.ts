import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, fetchTransport } from '../src/runtime.ts'

type Sent = { url: string; init: RequestInit }

function json(value: unknown, status = 200): Response {
  return new Response(JSON.stringify(value), { status, headers: { 'content-type': 'application/json' } })
}

function rawSse(chunks: string[], cut = false): Response {
  const encoder = new TextEncoder()
  const pending = [...chunks]
  const body = new ReadableStream<Uint8Array>({
    pull(controller) {
      const next = pending.shift()
      if (next) controller.enqueue(encoder.encode(next))
      else if (cut) controller.error(new TypeError('network error'))
      else controller.close()
    },
  })
  return new Response(body, { headers: { 'content-type': 'text/event-stream', 'x-kxed-kind': 'subscription' } })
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

async function collect(iterable: AsyncIterable<unknown>): Promise<unknown[]> {
  const items: unknown[] = []
  for await (const item of iterable) items.push(item)
  return items
}

test('HTTP 503 topic_lagged strips Last-Event-ID configured in global fetchTransport headers', async () => {
  const { sent, fetch } = server([() => json({ error: 'topic_lagged', status: 503, message: 'topic fell behind its retention window' }, 503), () => rawSse(['id: 99\nevent: item\ndata: {"kind":"item","payload":"snapshot"}\n\n', 'event: done\ndata: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch, headers: { 'Last-Event-ID': '7' } }), reconnect: fast }, { 'orders.feed': { kind: 'subscription', stream: true } })
  assert.deepEqual(await collect(rpc.orders.feed({})), ['snapshot'])
  assert.equal(sent.length, 2)
  const firstIds = Object.entries(sent[0].init.headers as Record<string, string>).filter(([k]) => k.toLowerCase() === 'last-event-id')
  const secondIds = Object.entries(sent[1].init.headers as Record<string, string>).filter(([k]) => k.toLowerCase() === 'last-event-id')
  assert.deepEqual(firstIds, [['Last-Event-ID', '7']])
  assert.deepEqual(secondIds, [])
})

test('undescribed client recovers when first cursor request returns HTTP 503 topic_lagged', async () => {
  const { sent, fetch } = server([() => json({ error: 'topic_lagged', status: 503, message: 'topic fell behind its retention window' }, 503), () => rawSse(['id: 42\nevent: item\ndata: {"kind":"item","payload":"fresh"}\n\n', 'event: done\ndata: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch, headers: { 'LAST-EVENT-ID': '3' } }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({}, { headers: { 'Last-Event-ID': '7' } })), ['fresh'])
  assert.equal(sent.length, 2)
  const firstIds = Object.entries(sent[0].init.headers as Record<string, string>).filter(([k]) => k.toLowerCase() === 'last-event-id')
  const secondIds = Object.entries(sent[1].init.headers as Record<string, string>).filter(([k]) => k.toLowerCase() === 'last-event-id')
  assert.deepEqual(firstIds, [['Last-Event-ID', '7']])
  assert.deepEqual(secondIds, [])
})
