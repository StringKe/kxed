import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpc, fetchTransport, hybridTransport, PROCEDURES, type Change, type CreateOrder, type FrameStream, type orders_Order, type Transport } from './generated/kxed-rpc.ts'
import { fast, server, sse } from './http.ts'

const order: orders_Order = { id: 7, sku: 'A-1', status: { status: 'shipped', carrier: 'SF' }, note: null }

function transport() {
  const calls: { name: string; input: unknown; headers?: Record<string, string> }[] = []
  const fake: Transport = {
    async call(name, input, options) {
      calls.push({ name, input, headers: options.headers })
      return order
    },
    async stream(name, input, options): Promise<FrameStream> {
      calls.push({ name, input, headers: options.headers })
      async function* frames() {
        yield { kind: 'item' as const, payload: { order } satisfies Change }
        yield { kind: 'done' as const }
      }
      return { frames: frames() }
    },
  }
  return { calls, fake }
}

test('the generated client calls each procedure by its wire name with the api version header', async () => {
  const { calls, fake } = transport()
  const rpc = createRpc({ transport: fake })
  const input: CreateOrder = { sku: 'A-1', qty: 2 }
  const created = await rpc.orders.create(input)
  if (created.status.status === 'shipped') assert.equal(created.status.carrier, 'SF')
  await rpc.createOrder(input)
  await rpc.session.current()
  assert.deepEqual(
    calls.map((call) => call.name),
    ['orders.create', 'create_order', 'session.current'],
  )
  assert.equal(calls[0].headers?.['x-kxed-api'], '4')
})

test('a generated subscription is an AsyncIterable of its element type', async () => {
  const { fake } = transport()
  const rpc = createRpc({ transport: fake })
  const seen: number[] = []
  for await (const change of rpc.orders.feed({ shop_id: 1 })) seen.push(change.order.id)
  assert.deepEqual(seen, [7])
})

test('the generated subscription keeps the topic epoch and the API version when reconnecting', async () => {
  const { sent, fetch } = server([() => sse([{ kind: 'item', payload: { order } satisfies Change, seq: 7, epoch: 'orders-v2' }], { cut: true }), () => sse([{ kind: 'done' }])])
  const rpc = createRpc({ transport: fetchTransport('', { fetch }), reconnect: fast })
  const seen: number[] = []
  for await (const change of rpc.orders.feed({ shop_id: 1 })) seen.push(change.order.id)
  assert.deepEqual(seen, [7])
  assert.equal(sent.length, 2)
  const headers = new Headers(sent[1].init.headers)
  assert.equal(headers.get('last-event-id'), 'orders-v2:7')
  assert.equal(headers.get('x-kxed-api'), '4')
})

test('generated client works with embedded hybridTransport and PROCEDURES metadata', async () => {
  const { calls: localCalls, fake: local } = transport()
  const { calls: remoteCalls, fake: remote } = transport()
  const hybrid = hybridTransport({
    local,
    remote,
    localPrefixes: ['session.'],
    knownProcedures: PROCEDURES,
  })
  const rpc = createRpc({ transport: hybrid })
  await rpc.session.current()
  await rpc.orders.create({ sku: 'A-1', qty: 1 })
  assert.deepEqual(
    localCalls.map((c) => c.name),
    ['session.current'],
  )
  assert.deepEqual(
    remoteCalls.map((c) => c.name),
    ['orders.create'],
  )
})
