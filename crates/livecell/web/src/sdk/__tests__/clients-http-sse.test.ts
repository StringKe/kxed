import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { createHttpClient, createSseClient, HttpClientError, SseHttpError, SseParser, type HeaderMap, type SseEvent } from '../index'

type SentInit = Omit<RequestInit, 'headers' | 'signal'> & { headers: HeaderMap; signal: AbortSignal }

// 客户端只用字符串地址、普通对象请求头和中止信号调 fetch。
const stubFetch =
  (handler: (url: string, init: SentInit) => Promise<Response>): typeof fetch =>
  (input, init) =>
    handler(input as string, init as SentInit)

function streamFromChunks(chunks: (string | Uint8Array)[]) {
  const encoder = new TextEncoder()
  return new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(typeof chunk === 'string' ? encoder.encode(chunk) : chunk)
      controller.close()
    },
  })
}

it('SseParser 正确处理 BOM、跨块切分、CRLF、注释、retry 与多行 data', () => {
  const events: SseEvent[] = []
  const retries: number[] = []
  const parser = new SseParser({
    onEvent: (event) => events.push(event),
    onRetry: (ms) => retries.push(ms),
  })

  const utf8Hi = new TextEncoder().encode('你好')
  parser.feed('\uFEFF: ping heartbeat\r')
  parser.feed('\nevent: token\r\nid: evt-1\r\nretry: 1500\r\ndata: line1\ndata: ')
  parser.feed(utf8Hi.slice(0, 2))
  parser.feed(utf8Hi.slice(2))
  parser.feed('\n\n: keepalive\n\ndata: second\r\n\r\n')
  parser.flush()

  expect(retries).toStrictEqual([1500])
  expect(parser.getLastEventId()).toBe('evt-1')
  expect(events).toStrictEqual([
    { event: 'token', data: 'line1\n你好', id: 'evt-1', retry: 1500 },
    { event: 'message', data: 'second', id: 'evt-1' },
  ])
})

it('HttpClient 的 request、post、query 带上 CSRF 与自定义请求头，错误响应与超时会拒绝', async () => {
  const calls: { url: string; init: SentInit }[] = []
  const fakeFetch = stubFetch(async (url, init) => {
    calls.push({ url, init })
    if (url.endsWith('/slow')) {
      return new Promise<Response>((_resolve, reject) => {
        init.signal.addEventListener('abort', () => reject(init.signal.reason ?? new DOMException('aborted', 'AbortError')))
      })
    }
    if (url.endsWith('/err')) {
      return fake<Response>({
        ok: false,
        status: 429,
        headers: new Headers({ 'retry-after': '3', 'x-request-id': 'req-429' }),
        json: async () => ({ error: 'rate_limited' }),
      })
    }
    return fake<Response>({
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => ({ ok: true, method: init.method }),
    })
  })

  const client = createHttpClient({
    url: '/api',
    csrfToken: () => 'csrf-abc',
    headers: async () => ({ 'x-tenant': 'acme' }),
    fetch: fakeFetch,
  })

  expect(await client.post('save', { a: 1 })).toStrictEqual({ ok: true, method: 'POST' })
  expect(await client.query('search', { q: 'x' })).toStrictEqual({ ok: true, method: 'QUERY' })
  expect(await client.send({ cmd: 'ping' })).toStrictEqual({ ok: true, method: 'POST' })
  expect(calls[0].url).toBe('/api/save')
  expect(calls[0].init.headers['x-csrf-token']).toBe('csrf-abc')
  expect(calls[0].init.headers['x-tenant']).toBe('acme')
  expect(calls[1].init.method).toBe('QUERY')

  await expect(client.post('/err', {})).rejects.toSatisfy((err) => err instanceof HttpClientError && err.status === 429 && err.retryAfterMs === 3000 && err.requestId === 'req-429' && err.code === 'rate_limited')
  await expect(client.request('/slow', { timeoutMs: 15 })).rejects.toSatisfy((err: Error) => err.name === 'TimeoutError' || err.name === 'AbortError')
  client.close()
  expect(client.state()).toBe('closed')
})

it('HttpClient.stream 以 POST 读取 SSE 流式响应，并支持中途中止', async () => {
  const events: SseEvent[] = []
  const chunks: string[] = []
  let closeInfo: { aborted: boolean } | null = null

  const client = createHttpClient({
    csrfToken: 'tok-1',
    fetch: stubFetch(async (_url, init) => {
      expect(init.method).toBe('POST')
      expect(init.headers.accept).toBe('text/event-stream')
      expect(init.headers['x-csrf-token']).toBe('tok-1')
      return fake<Response>({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'text/event-stream' }),
        body: streamFromChunks(['event: delta\ndata: {"t":"Hel"}\n\n', ': heartbeat\n', 'event: delta\ndata: {"t":"lo"}\n\n']),
      })
    }),
  })

  const handle = client.stream(
    '/ai/chat',
    { prompt: 'hi' },
    {
      onChunk: (chunk) => chunks.push(chunk),
      onEvent: (event) => events.push(event),
      onClose: (info) => {
        closeInfo = info
      },
    },
  )
  await handle.done
  expect(events.length).toBe(2)
  expect(events[0].event).toBe('delta')
  expect(events[1].data).toBe('{"t":"lo"}')
  expect(chunks.length >= 2).toBeTruthy()
  expect(closeInfo).toStrictEqual({ aborted: false })

  let abortClose: { aborted: boolean } | null = null
  let cancelled = false
  const abortableClient = createHttpClient({
    fetch: stubFetch(async (_url, init) => {
      const encoder = new TextEncoder()
      return fake<Response>({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'text/event-stream' }),
        body: new ReadableStream({
          start(controller) {
            controller.enqueue(encoder.encode('data: first\n\n'))
            init.signal.addEventListener('abort', () => {
              cancelled = true
              try {
                controller.error(new DOMException('aborted', 'AbortError'))
              } catch {
                // 忽略已关闭流
              }
            })
          },
          cancel() {
            cancelled = true
          },
        }),
      })
    }),
  })

  const received: string[] = []
  const stream = abortableClient.stream(
    '/ai/chat',
    { prompt: 'long' },
    {
      onEvent: (ev) => {
        received.push(ev.data)
        stream.abort()
      },
      onClose: (info) => {
        abortClose = info
      },
    },
  )
  await stream.done
  expect(received).toStrictEqual(['first'])
  expect(cancelled).toBe(true)
  expect(abortClose).toStrictEqual({ aborted: true })
})

it('SseClient 带鉴权头、用 Last-Event-ID 续传，429 按 Retry-After 退避、401 关闭，rebind 换新请求头', async () => {
  const requests: { url: string; headers: HeaderMap }[] = []
  const timers: { fn: () => void; delay: number }[] = []
  const allEvents: SseEvent[] = []
  const notifEvents: SseEvent[] = []
  const errors: unknown[] = []
  let callIndex = 0

  const fakeFetch = stubFetch(async (url, init) => {
    callIndex += 1
    requests.push({ url, headers: { ...init.headers } })
    if (callIndex === 1) {
      return fake<Response>({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'text/event-stream' }),
        body: streamFromChunks(['id: 101\nevent: notify\ndata: hello\n\n']),
      })
    }
    if (callIndex === 2) {
      return fake<Response>({
        ok: false,
        status: 429,
        headers: new Headers({ 'retry-after': '2' }),
      })
    }
    if (callIndex === 3) {
      return fake<Response>({
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'text/event-stream' }),
        body: new ReadableStream({
          start(controller) {
            controller.enqueue(new TextEncoder().encode('id: 102\ndata: resumed\n\n'))
            init.signal.addEventListener('abort', () => {
              try {
                controller.close()
              } catch {
                // 忽略已关闭
              }
            })
          },
        }),
      })
    }
    return fake<Response>({ ok: false, status: 401, headers: new Headers() })
  })

  const sse = createSseClient({
    url: '/events',
    headers: { authorization: 'Bearer initial' },
    retry: { baseDelayMs: 100, jitter: () => 1 },
    fetch: fakeFetch,
    setTimeout: ((fn: () => void, delay: number) => {
      timers.push({ fn, delay })
      return timers.length
    }) as typeof setTimeout,
    clearTimeout: () => {},
  })

  sse.onMessage((ev) => allEvents.push(ev))
  sse.onEvent('notify', (ev) => notifEvents.push(ev))
  sse.onError((err) => errors.push(err))

  sse.connect()
  await new Promise((r) => setTimeout(r, 15))
  expect(requests[0].headers.authorization).toBe('Bearer initial')
  expect(allEvents.length).toBe(1)
  expect(notifEvents.length).toBe(1)
  expect(sse.getLastEventId()).toBe('101')
  expect(sse.state()).toBe('reconnecting')

  defined(timers.shift(), '重连定时器').fn()
  await new Promise((r) => setTimeout(r, 15))
  expect(requests[1].headers['last-event-id']).toBe('101')
  expect(errors[0] instanceof SseHttpError && errors[0].status === 429).toBe(true)
  expect(timers[0].delay >= 2000).toBeTruthy()

  defined(timers.shift(), '重连定时器').fn()
  await new Promise((r) => setTimeout(r, 15))
  expect(sse.state()).toBe('open')
  expect(sse.getLastEventId()).toBe('102')
  expect(allEvents[1].data).toBe('resumed')

  sse.rebind({ authorization: 'Bearer refreshed', 'x-page': 'p2' })
  await new Promise((r) => setTimeout(r, 15))
  expect(requests[3].headers.authorization).toBe('Bearer refreshed')
  expect(requests[3].headers['x-page']).toBe('p2')
  expect(requests[3].headers['last-event-id']).toBe('102')
  expect(sse.state()).toBe('closed')
  const last = errors.at(-1)
  expect(last instanceof SseHttpError && last.status === 401).toBe(true)
})

it('SseClient 的流静默超过空闲超时后重连', async () => {
  const timers: { fn: () => void; delay: number; cleared: boolean }[] = []
  let calls = 0
  const sse = createSseClient({
    url: '/_livecell/stream',
    retry: { baseDelayMs: 500, jitter: () => 1 },
    idleTimeoutMs: 45_000,
    setTimeout: ((fn: () => void, delay: number) => {
      timers.push({ fn, delay, cleared: false })
      return timers.length
    }) as typeof setTimeout,
    clearTimeout: (id: unknown) => {
      const timer = timers[(id as number) - 1]
      if (timer) timer.cleared = true
    },
    // 休眠唤醒或代理静默丢连接后 read() 永不返回，只有中止信号能结束它。
    fetch: stubFetch(async (_url, init) => {
      calls += 1
      return fake<Response>({
        ok: true,
        status: 200,
        headers: new Headers(),
        body: new ReadableStream({
          start(controller) {
            init.signal.addEventListener('abort', () => controller.error(init.signal.reason))
          },
        }),
      })
    }),
  })

  sse.connect()
  await new Promise((r) => setTimeout(r, 10))
  expect(calls).toBe(1)
  const idle = timers.find((timer) => timer.delay === 45_000 && !timer.cleared)
  expect(idle, '流静默期间应挂着空闲看门狗').toBeTruthy()
  defined(idle, '空闲看门狗').fn()
  await new Promise((r) => setTimeout(r, 10))
  expect(sse.state()).toBe('reconnecting')
  const reconnect = timers.find((timer) => timer.delay !== 45_000 && !timer.cleared)
  expect(reconnect, '空闲中止后应排定一次重连').toBeTruthy()
  defined(reconnect, '重连定时器').fn()
  await new Promise((r) => setTimeout(r, 10))
  expect(calls).toBe(2)
  sse.close()
})

it('SseClient 的 200 流立即结束时指数退避到 30s 封顶，稳定超过 minStableMs 并收到帧或心跳后才重置退避', async () => {
  const timers: { id: number; fn: () => void; delay: number }[] = []
  let clock = 10_000
  let callIndex = 0
  const sse = createSseClient({
    url: '/_livecell/stream',
    retry: { baseDelayMs: 500, maxDelayMs: 30_000, jitter: () => 1 },
    minStableMs: 1_000,
    now: () => clock,
    setTimeout: ((fn: () => void, delay: number) => {
      const id = timers.length + 1
      timers.push({ id, fn, delay })
      return id
    }) as typeof setTimeout,
    clearTimeout: () => {},
    fetch: stubFetch(async () => {
      callIndex += 1
      // 前 8 次均为 200 OK 后 20ms 内立即结束（空流或短流）
      if (callIndex <= 8) {
        clock += 20
        return fake<Response>({ ok: true, status: 200, headers: new Headers(), body: streamFromChunks(callIndex === 1 ? [] : ['data: short\n\n']) })
      }
      // 第 9 次持续超过 minStableMs 且收到服务端心跳注释
      return fake<Response>({
        ok: true,
        status: 200,
        headers: new Headers(),
        body: new ReadableStream({
          start(controller) {
            const encoder = new TextEncoder()
            setTimeout(() => {
              clock += 1_500
              controller.enqueue(encoder.encode(': keep-alive\n\n'))
              controller.close()
            }, 5)
          },
        }),
      })
    }),
  })

  sse.connect()
  const delays: number[] = []
  for (let i = 0; i < 8; i += 1) {
    await new Promise((r) => setTimeout(r, 10))
    const next = timers.shift()
    expect(next, `第 ${i} 次尝试应排定重连`).toBeTruthy()
    const { delay, fn } = defined(next, '重连定时器')
    delays.push(delay)
    fn()
  }
  expect(delays).toStrictEqual([500, 1000, 2000, 4000, 8000, 16000, 30000, 30000])

  await new Promise((r) => setTimeout(r, 25))
  const afterStable = timers.shift()
  expect(defined(afterStable, '重连定时器').delay).toBe(500)
  sse.close()
})

it('HttpClient 只向同源请求发送 CSRF 请求头', async () => {
  const seen: [string, string | undefined][] = []
  const client = createHttpClient({
    csrfToken: 'tok',
    fetch: stubFetch(async (url, init) => {
      seen.push([url, init.headers['x-csrf-token']])
      return fake<Response>({ ok: true, status: 200, headers: new Headers({ 'content-type': 'application/json' }), json: async () => ({}) })
    }),
  })
  const previous = globalThis.location
  vi.stubGlobal('location', new URL('https://app.test/page'))
  try {
    await client.post('/local', {})
    await client.post('https://app.test/abs', {})
    await client.post('https://third.test/x', {})
  } finally {
    vi.stubGlobal('location', previous)
  }
  expect(seen).toStrictEqual([
    ['/local', 'tok'],
    ['https://app.test/abs', 'tok'],
    ['https://third.test/x', undefined],
  ])
})
