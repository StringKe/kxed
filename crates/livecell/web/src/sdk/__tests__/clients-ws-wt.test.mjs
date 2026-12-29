import { expect, it } from 'vite-plus/test'
import { ClientRegistry, createWebTransportClient, createWsClient, WebTransportClient } from '../index'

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

it('WsClient 支持发送、JSON 解码、心跳、rebind、退避重连与 registry 复用', async () => {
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
  expect(handle1.client).toBe(handle2.client)

  const ws = handle1.client
  ws.onMessage((msg) => messagesA.push(msg))
  ws.onMessage((msg) => messagesB.push(msg))
  ws.connect()
  expect(ws.state()).toBe('connecting')
  expect(ws.send({ cmd: 'early' })).toBe(false)

  const first = MockWebSocket.instances[0]
  first.readyState = 1
  first.emit('open')
  expect(ws.state()).toBe('open')
  expect(ws.send({ cmd: 'hello' })).toBe(true)
  intervals[0].fn()
  await ws.rebind({ 'x-page': 'orders' })
  expect(first.sent.map((frame) => JSON.parse(frame))).toStrictEqual([{ cmd: 'hello' }, { type: 'ping' }, { type: 'rebind', headers: { 'x-page': 'orders' } }])

  first.emit('message', { data: '{"kind":"tick","v":7}' })
  first.emit('message', { data: 'raw-text' })
  expect(messagesA).toStrictEqual([{ kind: 'tick', v: 7 }, 'raw-text'])
  expect(messagesB).toStrictEqual([{ kind: 'tick', v: 7 }, 'raw-text'])

  first.emit('close', { code: 1006 })
  expect(ws.state()).toBe('reconnecting')
  expect(timers[0].delay).toBe(100)
  timers.shift().fn()
  const second = MockWebSocket.instances[1]
  second.readyState = 1
  second.emit('open')
  expect(JSON.parse(second.sent[0])).toStrictEqual({ type: 'rebind', headers: { 'x-page': 'orders' } })

  handle1.release()
  handle2.release()
  registry.closeAll()
  expect(ws.state()).toBe('closed')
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

it('WebTransportClient 的 isSupported、构造选项、双向流、单向流、数据报、重连、关闭与中止连接按约定工作', async () => {
  const prevWT = globalThis.WebTransport
  delete globalThis.WebTransport
  expect(WebTransportClient.isSupported()).toBe(false)

  const MockWT = createMockWebTransportClass()
  globalThis.WebTransport = MockWT
  expect(WebTransportClient.isSupported()).toBe(true)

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
  expect(first.url).toBe('https://quic.example.test/wt')
  expect(first.options).toStrictEqual({
    serverCertificateHashes: [certHash],
    congestionControl: 'low-latency',
    allowPooling: true,
    requireUnreliable: true,
  })
  first.resolveReady()
  await connectPromise
  expect(wt.state()).toBe('open')

  const bidi = await wt.openBidirectionalStream()
  await bidi.write('ping')
  const { value } = await bidi.read()
  expect(new TextDecoder().decode(value)).toBe('echo:ping')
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

  expect(rawStreams.length).toBe(1)
  expect(messages).toStrictEqual([{ event: 'price', v: 99 }])
  expect(datagrams).toStrictEqual([new Uint8Array([9, 8, 7])])
  expect(first.sentDatagrams).toStrictEqual([new Uint8Array([4, 5])])

  first.rejectClosed(new Error('quic dropped'))
  await new Promise((r) => setTimeout(r, 15))
  expect(wt.state()).toBe('reconnecting')
  expect(timers[0].delay).toBe(50)

  timers.shift().fn()
  const second = MockWT.instances[1]
  second.resolveReady()
  await new Promise((r) => setTimeout(r, 15))
  expect(wt.state()).toBe('open')

  wt.close({ closeCode: 1000, reason: 'done' })
  expect(wt.state()).toBe('closed')
  expect(second.closedInfo).toStrictEqual({ closeCode: 1000, reason: 'done' })

  const abortCtrl = new AbortController()
  const abortedWt = createWebTransportClient({ url: 'https://quic.example.test/abort' })
  const pending = abortedWt.connect(abortCtrl.signal)
  abortCtrl.abort(new DOMException('stop', 'AbortError'))
  await expect(pending).rejects.toMatchObject({ name: 'AbortError' })

  if (prevWT === undefined) delete globalThis.WebTransport
  else globalThis.WebTransport = prevWT
})
