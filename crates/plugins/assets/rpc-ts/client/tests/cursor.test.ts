import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, fetchTransport, isRpcError } from '../src/runtime.ts'
import { collect, fast, json, rawSse, server, sse } from './http.ts'

const done = 'event: done\ndata: {"kind":"done"}\n\n'

function ids(headers: HeadersInit | undefined) {
  return Object.entries(headers as Record<string, string>).filter(([k]) => k.toLowerCase() === 'last-event-id')
}

for (const described of [false, true]) {
  test(`topic_lagged clears all cursor spellings before a fresh subscription (described=${described})`, async () => {
    for (const channel of ['http', 'sse']) {
      for (const name of ['Last-Event-ID', 'last-event-id', 'LAST-EVENT-ID', 'LaSt-EvEnT-Id']) {
        for (const override of [false, true]) {
          const lagged = { status: 503, error: 'topic_lagged', message: 'topic fell behind its retention window' }
          const { sent, fetch } = server([() => (channel === 'http' ? json(lagged, 503) : sse([{ kind: 'error', payload: lagged }])), () => rawSse(['id: 99\nevent: item\ndata: {"kind":"item","payload":"snapshot"}\n\n', done])])
          const headers = override ? { 'LAST-EVENT-ID': '3' } : { [name]: '7' }
          const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch, headers }), reconnect: fast }, described ? { 'orders.feed': { kind: 'subscription', stream: true } } : {})
          assert.deepEqual(await collect(rpc.orders.feed({}, override ? { headers: { [name]: '7' } } : {})), ['snapshot'])
          assert.deepEqual(
            sent.map(({ init }) => ids(init.headers)),
            [[[name, '7']], []],
          )
        }
      }
    }
  })
}

test('resume carries the latest epoch and sequence across chunk boundaries and clears both after lag', async () => {
  for (const epoch of ['', 'e', 'A-_9'.repeat(16)]) {
    for (const seq of [1, 42, Number.MAX_SAFE_INTEGER]) {
      const cursor = epoch ? `${epoch}:${seq}` : String(seq)
      const frame = { kind: 'item', payload: '更新', seq, epoch: epoch || undefined }
      for (const wire of [`id: ${cursor}\ndata: {"kind":"item","payload":"更新"}\n\n`, `data: ${JSON.stringify(frame)}\n\n`, `id: ${cursor}\r\nevent: item\r\ndata: ${JSON.stringify(frame)}\r\n\r\n`]) {
        const bytes = Array.from(new TextEncoder().encode(wire), (byte) => Uint8Array.of(byte))
        const { sent, fetch } = server([() => rawSse(bytes, true, 'subscription'), () => json({ error: 'topic_lagged' }, 503), () => json({ code: 'topic_lagged' }, 503), () => rawSse(['id: 99\nevent: item\ndata: {"kind":"item","payload":"fresh"}\n\n', done])])
        const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
        assert.deepEqual(await collect(rpc.orders.feed({})), ['更新', 'fresh'])
        assert.deepEqual(
          sent.map(({ init }) => ids(init.headers)),
          [[], [['last-event-id', cursor]], [], []],
          wire,
        )
      }
    }
  }
})

test('oversized SSE cursors never resume at rounded positions, valid JSON seq takes precedence', async () => {
  for (const seq of ['9007199254740992', '9007199254740993', '18446744073709551615']) {
    for (const fields of ['', `,"seq":${seq}`, ',"seq":7']) {
      const { sent, fetch } = server([() => rawSse([`id: e:${seq}\ndata: {"kind":"item","payload":1${fields}}\n\n`], true, 'subscription'), () => rawSse([done])])
      const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
      const pending = collect(rpc.orders.feed({}))
      if (fields === ',"seq":7') {
        assert.deepEqual(await pending, [1])
        assert.deepEqual(ids(sent[1].init.headers), [['last-event-id', '7']])
      } else {
        await assert.rejects(pending, (error: unknown) => isRpcError(error, 'rpc_invalid_frame') && error.status === 400)
        assert.equal(sent.length, 1)
      }
    }
  }
})

test('fetch SSE parses wire id lines and sends Last-Event-ID on reconnect', async () => {
  const { sent, fetch } = server([() => rawSse(['id: 1\nevent: item\ndata: {"kind":"item","payload":"m1"}\n\n'], true, 'subscription'), () => rawSse(['id: 2\nevent: item\ndata: {"kind":"item","payload":"m2","seq":2}\n\n', 'event: done\ndata: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({})), ['m1', 'm2'])
  assert.equal(sent.length, 2)
  assert.equal((sent[0].init.headers as Record<string, string>)['last-event-id'], undefined)
  assert.equal((sent[1].init.headers as Record<string, string>)['last-event-id'], '1')
})

test('fetch SSE overwrites Last-Event-ID case-insensitively across call and transport headers', async () => {
  const { sent, fetch } = server([() => rawSse(['id: 5\nevent: item\ndata: {"kind":"item","payload":"m5"}\n\n'], true, 'subscription'), () => rawSse(['id: 6\nevent: item\ndata: {"kind":"item","payload":"m6"}\n\n', 'event: done\ndata: {"kind":"done"}\n\n'])])
  const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch, headers: { 'LAST-EVENT-ID': '1' } }), reconnect: fast })
  assert.deepEqual(await collect(rpc.orders.feed({}, { headers: { 'Last-Event-ID': '4' } })), ['m5', 'm6'])
  assert.deepEqual(
    sent.map(({ init }) => ids(init.headers)),
    [[['Last-Event-ID', '4']], [['last-event-id', '5']]],
  )
})
