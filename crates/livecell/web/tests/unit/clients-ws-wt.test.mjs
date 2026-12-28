import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { ClientRegistry, createWebTransportClient, createWsClient, WebTransportClient } from '../../src/clients/index.ts'

class MockWebSocket {
  static instances = []

  constructor(url, protocols) {
    this.url = url
    this.protocols = protocols
    this.readyState = 0
    this.listeners = new Map()
    this.sent = []
    MockWebSocket.instances.push(this)
  }

  addEventListener(type, fn) {
    const list = this.listeners.get(type) ?? []
    list.push(fn)
    this.listeners.set(type, list)
  }

  emit(type, event = {}) {
    for (const fn of this.listeners.get(type) ?? []) fn(event)
  }

  send(data) {
    this.sent.push(data)
  }

  close() {
    this.readyState = 3
  }
}

test('WsClient supports send, JSON decoding, heartbeat, rebind, backoff reconnect and registry pooling', async () => {
  MockWebSocket.instances = []
  const timers = []
  const intervals = []
  const messagesA = []
  const messagesB = []

  const registry = new ClientRegistry({ idleReleaseMs: 5000 })
  const handle1 = registry.acquire({ protocol: 'ws', url: 'wss://example.test/ws', scope: 'dash' }, () =>
    createWsClient({
      url: 'wss://example.test/ws',
      heartbeatMs: 1000,
      retry: { baseDelayMs: 100, jitter: () => 1 },
      WebSocket: MockWebSocket,
      setTimeout: (fn, delay) => {
        timers.push({ fn, delay })
        return timers.length
      },
      clearTimeout: () => {},
      setInterval: (fn, delay) => {
        intervals.push({ fn, delay })
        return intervals.length
      },
      clearInterval: () => {},
    }),
  )
  const handle2 = registry.acquire({ protocol: 'ws', url: 'wss://example.test/ws', scope: 'dash' }, () => {
    throw new Error('should reuse pooled ws client')
  })
  assert.equal(handle1.client, handle2.client)

  const ws = handle1.client
  ws.onMessage((msg) => messagesA.push(msg))
  ws.onMessage((msg) => messagesB.push(msg))
  ws.connect()
  assert.equal(ws.state(), 'connecting')
  assert.equal(ws.send({ cmd: 'early' }), false)

  const first = MockWebSocket.instances[0]
  first.readyState = 1
  first.emit('open')
  assert.equal(ws.state(), 'open')
  assert.equal(ws.send({ cmd: 'hello' }), true)
  intervals[0].fn()
  await ws.rebind({ 'x-page': 'orders' })
  assert.deepEqual(
    first.sent.map((frame) => JSON.parse(frame)),
    [{ cmd: 'hello' }, { type: 'ping' }, { type: 'rebind', headers: { 'x-page': 'orders' } }],
  )

  first.emit('message', { data: '{"kind":"tick","v":7}' })
  first.emit('message', { data: 'raw-text' })
  assert.deepEqual(messagesA, [{ kind: 'tick', v: 7 }, 'raw-text'])
  assert.deepEqual(messagesB, [{ kind: 'tick', v: 7 }, 'raw-text'])

  first.emit('close', { code: 1006 })
  assert.equal(ws.state(), 'reconnecting')
  assert.equal(timers[0].delay, 100)
  timers.shift().fn()
  const second = MockWebSocket.instances[1]
  second.readyState = 1
  second.emit('open')
  assert.deepEqual(JSON.parse(second.sent[0]), { type: 'rebind', headers: { 'x-page': 'orders' } })

  handle1.release()
  handle2.release()
  registry.closeAll()
  assert.equal(ws.state(), 'closed')
})

function createMockWebTransportClass() {
  const instances = []

  class MockWebTransport {
    static instances = instances

    constructor(url, options) {
      this.url = url
      this.options = options
      this.sentDatagrams = []
      this.closedInfo = null
      this.ready = new Promise((resolve, reject) => {
        this.resolveReady = resolve
        this.rejectReady = reject
      })
      this.closed = new Promise((resolve, reject) => {
        this.resolveClosed = resolve
        this.rejectClosed = reject
      })
      this.incomingUnidirectionalStreams = new ReadableStream({
        start: (controller) => {
          this.uniController = controller
        },
      })
      this.datagrams = {
        readable: new ReadableStream({
          start: (controller) => {
            this.datagramController = controller
          },
        }),
        writable: new WritableStream({
          write: (chunk) => {
            this.sentDatagrams.push(chunk)
          },
        }),
      }
      instances.push(this)
    }

    async createBidirectionalStream() {
      const writes = []
      const encoder = new TextEncoder()
      let readController
      const readable = new ReadableStream({
        start(controller) {
          readController = controller
        },
      })
      const writable = new WritableStream({
        write(chunk) {
          writes.push(chunk)
          readController.enqueue(encoder.encode(`echo:${new TextDecoder().decode(chunk)}`))
        },
        close() {
          readController.close()
        },
      })
      this.lastBidiWrites = writes
      return { readable, writable }
    }

    close(info) {
      this.closedInfo = info ?? null
      this.resolveClosed?.(info)
    }
  }

  return MockWebTransport
}

test('WebTransportClient covers isSupported, options, bidi stream, uni streams, datagrams, reconnect and close', async () => {
  const prevWT = globalThis.WebTransport
  delete globalThis.WebTransport
  assert.equal(WebTransportClient.isSupported(), false)

  const MockWT = createMockWebTransportClass()
  globalThis.WebTransport = MockWT
  assert.equal(WebTransportClient.isSupported(), true)

  const timers = []
  const certHash = { algorithm: 'sha-256', value: new Uint8Array([1, 2, 3]) }
  const wt = createWebTransportClient({
    url: 'https://quic.example.test/wt',
    serverCertificateHashes: [certHash],
    congestionControl: 'low-latency',
    allowPooling: true,
    requireUnreliable: true,
    retry: { baseDelayMs: 50, jitter: () => 1 },
    setTimeout: (fn, delay) => {
      timers.push({ fn, delay })
      return timers.length
    },
    clearTimeout: () => {},
  })

  const rawStreams = []
  const messages = []
  const datagrams = []
  wt.onUnidirectionalStream((stream) => rawStreams.push(stream))
  wt.onMessage((msg) => messages.push(msg))
  wt.onDatagram((bytes) => datagrams.push(bytes))

  const connectPromise = wt.connect()
  const first = MockWT.instances[0]
  assert.equal(first.url, 'https://quic.example.test/wt')
  assert.deepEqual(first.options, {
    serverCertificateHashes: [certHash],
    congestionControl: 'low-latency',
    allowPooling: true,
    requireUnreliable: true,
  })
  first.resolveReady()
  await connectPromise
  assert.equal(wt.state(), 'open')

  const bidi = await wt.openBidirectionalStream()
  await bidi.write('ping')
  const { value } = await bidi.read()
  assert.equal(new TextDecoder().decode(value), 'echo:ping')
  await bidi.close()

  const encoder = new TextEncoder()
  first.uniController.enqueue(
    new ReadableStream({
      start(controller) {
        controller.enqueue(encoder.encode('{"event":"price","v":99}\n'))
        controller.close()
      },
    }),
  )
  first.datagramController.enqueue(new Uint8Array([9, 8, 7]))
  await wt.sendDatagram(new Uint8Array([4, 5]))
  await new Promise((r) => setTimeout(r, 15))

  assert.equal(rawStreams.length, 1)
  assert.deepEqual(messages, [{ event: 'price', v: 99 }])
  assert.deepEqual(datagrams, [new Uint8Array([9, 8, 7])])
  assert.deepEqual(first.sentDatagrams, [new Uint8Array([4, 5])])

  first.rejectClosed(new Error('quic dropped'))
  await new Promise((r) => setTimeout(r, 15))
  assert.equal(wt.state(), 'reconnecting')
  assert.equal(timers[0].delay, 50)

  timers.shift().fn()
  const second = MockWT.instances[1]
  second.resolveReady()
  await new Promise((r) => setTimeout(r, 15))
  assert.equal(wt.state(), 'open')

  wt.close({ closeCode: 1000, reason: 'done' })
  assert.equal(wt.state(), 'closed')
  assert.deepEqual(second.closedInfo, { closeCode: 1000, reason: 'done' })

  const abortCtrl = new AbortController()
  const abortedWt = createWebTransportClient({ url: 'https://quic.example.test/abort' })
  const pending = abortedWt.connect(abortCtrl.signal)
  abortCtrl.abort(new DOMException('stop', 'AbortError'))
  await assert.rejects(pending, { name: 'AbortError' })

  if (prevWT === undefined) delete globalThis.WebTransport
  else globalThis.WebTransport = prevWT
})
