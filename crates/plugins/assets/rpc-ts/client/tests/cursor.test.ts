import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, fetchTransport, isRpcError } from '../src/runtime.ts'
import { sseFrames } from '../src/shared.ts'
import { collect, fast, json, rawSse, server, sse } from './http.ts'

const done = 'event: done\ndata: {"kind":"done"}\n\n'

function ids(headers: HeadersInit | undefined) {
  return Object.entries(headers as Record<string, string>).filter(([k]) => k.toLowerCase() === 'last-event-id')
}

for (const described of [false, true]) {
  for (const source of ['call', 'transport', 'both']) {
    test(`topic_lagged clears all cursor spellings before a fresh subscription (described=${described}) from ${source}`, async () => {
      const names = ['Last-Event-ID', 'last-event-id', 'LAST-EVENT-ID', 'LaSt-EvEnT-Id']
      const lagged = { status: 503, error: 'topic_lagged', message: 'topic fell behind its retention window' }
      for (let route = 0; route < 8; route++) {
        const name = names[route % names.length]
        const failures = [4, 2, 1].map((bit) => () => (route & bit ? json(lagged, 503) : sse([{ kind: 'error', payload: lagged }])))
        const { sent, fetch } = server([...failures, () => rawSse(['id: 99\nevent: item\ndata: {"kind":"item","payload":"snapshot"}\n\n', done])])
        const headers: Record<string, string> = source === 'call' ? {} : source === 'both' ? { 'LAST-EVENT-ID': '3' } : { [name]: '7' }
        const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch, headers }), reconnect: fast }, described ? { 'orders.feed': { kind: 'subscription', stream: true } } : {})
        assert.deepEqual(await collect(rpc.orders.feed({}, source === 'transport' ? {} : { headers: { [name]: '7' } })), ['snapshot'])
        assert.deepEqual(
          sent.map(({ init }) => ids(init.headers)),
          [[[name, '7']], [], [], []],
          `route=${route}`,
        )
      }
    })
  }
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
  const name = (mask: number) => ['Last', 'Event', 'ID'].map((word, i) => (mask & (1 << i) ? word.toLowerCase() : word)).join('-')
  for (let mask = 0; mask < 8; mask++) {
    const start = 4 + mask
    const event = (id: number) => `id: ${id}\nevent: item\ndata: {"kind":"item","payload":${id}}\n\n`
    const { sent, fetch } = server([() => rawSse([event(start + 1)], true, 'subscription'), () => rawSse([event(start + 2)], true, 'subscription'), () => rawSse([event(start + 3), done])])
    const rpc = createRpcClient<any>({ transport: fetchTransport('', { fetch, headers: { [mask === 0 ? 'LAST-EVENT-ID' : name(mask ^ 7)]: '1' } }), reconnect: fast })
    assert.deepEqual(await collect(rpc.orders.feed({}, { headers: { [name(mask)]: String(start) } })), [start + 1, start + 2, start + 3])
    assert.deepEqual(
      sent.map(({ init }) => ids(init.headers)),
      [[[name(mask), String(start)]], [['last-event-id', String(start + 1)]], [['last-event-id', String(start + 2)]]],
    )
  }
})

for (const inline of ['', ',"seq":42'])
  test(`SSE preserves epoch and UTF-8 at every byte split (inline=${inline})`, async () => {
    for (const ending of ['\n', '\r\n', '\r']) {
      const wire = ['id: new:42', 'data: {"kind":"item",', `data: "payload":"更新"${inline}}`, '', ''].join(ending)
      const bytes = new TextEncoder().encode(wire)
      for (let split = 0; split <= bytes.length; split++) {
        const response = rawSse([bytes.slice(0, split), new Uint8Array(), bytes.slice(split)])
        const frames = await collect(sseFrames(response))
        assert.deepEqual(frames, [{ kind: 'item', payload: '更新', seq: 42, epoch: 'new' }], JSON.stringify([ending, split]))
      }
    }
  })
