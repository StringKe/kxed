import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createRpcClient, isRpcError } from '../src/runtime.ts'
import { autoTransport, wsTransport } from '../src/ws.ts'
import { FakeSocket, sockets, tick, type Sent } from './socket.ts'

test('an unsafe WebSocket sequence cancels the stream instead of resuming from a rounded value', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  const opening = transport.stream('orders.feed', {}, {})
  opened[0].open()
  const { frames } = await opening
  opened[0].receive({ corr: 1, kind: 'item', payload: 1, seq: Number.MAX_SAFE_INTEGER + 1, epoch: 'e' })
  await assert.rejects(frames.next(), (error: unknown) => isRpcError(error, 'rpc_invalid_frame') && error.status === 400)
  assert.deepEqual(opened[0].sent[1], { corr: 1, kind: 'cancel' })
  assert.equal(opened.length, 1)
})

for (const described of [false, true])
  test(`failed reconnect resumes until lag resets the cursor (described=${described})`, async () => {
    const calls: Sent[] = []
    let attempts = 0
    const transport = wsTransport('ws://test/_rpc/ws', {
      reconnect: { baseMs: 1, maxMs: 2 },
      socket(url, protocols) {
        const ws = new FakeSocket(url, protocols)
        if (++attempts === 2) {
          if (described) throw new TypeError('handshake failed')
          queueMicrotask(() => ws.fail())
          return ws as unknown as WebSocket
        }
        ws.send = (raw) => {
          const frame = JSON.parse(raw) as Sent
          calls.push(frame)
          const corr = frame.corr
          if (calls.length === 1) {
            ws.receive({ corr, kind: 'item', payload: 1, seq: 42, epoch: 'e' })
            ws.close(1006)
          } else if (calls.length === 2) {
            ws.receive({ corr, kind: 'error', payload: { error: 'topic_lagged', status: 503 } })
          } else ws.receive({ corr, kind: 'done' })
        }
        queueMicrotask(() => ws.open())
        return ws as unknown as WebSocket
      },
    })
    const rpc = createRpcClient<any>({ transport: autoTransport(transport, { call: () => assert.fail('HTTP fallback'), stream: () => assert.fail('HTTP fallback') }), reconnect: { baseMs: 1, maxMs: 2 } }, described ? { 'orders.feed': { kind: 'subscription', stream: true } } : {})
    const seen: unknown[] = []
    for await (const item of rpc.orders.feed({}, { headers: { 'Last-Event-ID': 'old:3' } })) seen.push(item)
    assert.deepEqual(seen, [1])
    assert.equal(attempts, 3)
    assert.deepEqual(
      calls.map(({ resume_epoch, resume_from }) => [resume_epoch, resume_from]),
      [
        ['old', 3],
        ['e', 42],
        [undefined, undefined],
      ],
    )
  })

test('ordinary streams never replay a mutation or an undescribed call on disconnect', async () => {
  for (const described of [false, true]) {
    const { opened, socket } = sockets()
    const transport = wsTransport('ws://test/_rpc/ws', { socket })
    const rpc = createRpcClient<any>({ transport, reconnect: { baseMs: 1, maxMs: 2 } }, described ? { 'orders.import': { kind: 'mutation', stream: true } } : {})
    const stream = rpc.orders.import({})[Symbol.asyncIterator]()
    const first = stream.next()
    opened[0].open()
    await tick()
    opened[0].receive({ corr: 1, kind: 'item', payload: 1 })
    opened[0].close(1006)
    assert.equal((await first).value, 1)
    await assert.rejects(stream.next(), (error: unknown) => isRpcError(error, 'rpc_disconnected'))
    assert.equal(opened.length, 1)
  }
})

test('a mutation cannot be replayed even if its server mistakenly attaches a reliable sequence', async () => {
  const { opened, socket } = sockets()
  const rpc = createRpcClient<any>({ transport: wsTransport('ws://test/_rpc/ws', { socket }) }, { 'orders.import': { kind: 'mutation', stream: true } })
  const stream = rpc.orders.import({})[Symbol.asyncIterator]()
  const first = stream.next()
  opened[0].open()
  await tick()
  opened[0].receive({ corr: 1, kind: 'item', payload: 1, seq: 3, epoch: 'e' })
  await assert.rejects(first, (error: unknown) => isRpcError(error, 'rpc_invalid_frame'))
  assert.deepEqual(opened[0].sent[1], { corr: 1, kind: 'cancel' })
  opened[0].close(1006)
  assert.equal(opened.length, 1)
})

test('invalid initial cursors do not send a WebSocket call or downgrade to a fresh subscription', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket })
  for (const value of ['bad id:1', 'e:9007199254740992', '-1']) {
    const opening = transport.stream('orders.feed', {}, { headers: { 'Last-Event-ID': value } })
    opened[0].open()
    const stream = await opening
    await assert.rejects(stream.frames.next(), (error: unknown) => isRpcError(error, 'invalid_last_event_id'))
    assert.deepEqual(opened[0].sent, [])
  }
})

test('a second disconnect before data resumes from the same cursor with backoff', async () => {
  const calls: Sent[] = []
  const attempts: number[] = []
  const transport = wsTransport('ws://test/_rpc/ws', {
    reconnect: { baseMs: 1, maxMs: 2 },
    onSubscriptionState(event) {
      if (event.state === 'reconnecting') attempts.push(event.attempt)
    },
    socket(url, protocols) {
      const ws = new FakeSocket(url, protocols)
      ws.send = (raw) => {
        const frame = JSON.parse(raw) as Sent
        calls.push(frame)
        const { corr } = frame
        if (calls.length === 1) ws.receive({ corr, kind: 'item', payload: 1, seq: 3, epoch: 'e' })
        if (calls.length < 3) ws.close(1006)
        else ws.receive({ corr, kind: 'done' })
      }
      queueMicrotask(() => ws.open())
      return ws as unknown as WebSocket
    },
  })
  const { frames } = await transport.stream('orders.feed', {}, {})
  assert.equal((await frames.next()).value.payload, 1)
  assert.equal((await frames.next()).value.kind, 'done')
  assert.deepEqual(attempts, [1, 2])
  assert.deepEqual(
    calls.slice(1).map(({ resume_epoch, resume_from }) => [resume_epoch, resume_from]),
    [
      ['e', 3],
      ['e', 3],
    ],
  )
})

test('reliable stream reconnects using only the last received cursor', async () => {
  const { opened, socket } = sockets()
  const transport = wsTransport('ws://test/_rpc/ws', { socket, reconnect: { baseMs: 1, maxMs: 1 } })
  const opening = transport.stream('orders.feed', {}, {})
  opened[0].open()
  const { frames } = await opening
  for (const [index, epoch] of ['e', undefined, 'next-1'].entries()) {
    const ws = opened[index]
    const seq = 42 + index
    ws.receive({ corr: ws.sent[0].corr, kind: 'item', payload: index, seq, epoch })
    const next = await frames.next()
    assert.equal(next.value.payload, index)
    ws.close(1006)
    const resumed = frames.next()
    for (let n = 0; !opened[index + 1] && n < 20; n++) await tick()
    const fresh = opened[index + 1]
    fresh.open()
    await tick()
    const { corr, resume_from, resume_epoch } = fresh.sent[0]
    assert.deepEqual([resume_from, resume_epoch], [seq, epoch])
    fresh.receive({ corr, kind: 'item', payload: 'resumed', seq: seq + 1, epoch })
    assert.equal((await resumed).value.payload, 'resumed')
  }
  const last = opened[3]
  last.receive({ corr: last.sent[0].corr, kind: 'done' })
  assert.equal((await frames.next()).value.kind, 'done')
  assert.equal((await frames.next()).done, true)
})
