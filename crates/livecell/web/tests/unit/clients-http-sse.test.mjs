import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { createHttpClient, createSseClient, HttpClientError, SseHttpError, SseParser } from '../../src/clients/index.ts'

function streamFromChunks(chunks) {
  const encoder = new TextEncoder()
  return new ReadableStream({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(typeof chunk === 'string' ? encoder.encode(chunk) : chunk)
      controller.close()
    },
  })
}

test('SseParser handles BOM, cross-chunk splits, CRLF, comments, retry and multiline data', () => {
  const events = []
  const retries = []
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

  assert.deepEqual(retries, [1500])
  assert.equal(parser.getLastEventId(), 'evt-1')
  assert.deepEqual(events, [
    { event: 'token', data: 'line1\n你好', id: 'evt-1', retry: 1500 },
    { event: 'message', data: 'second', id: 'evt-1' },
  ])
})

test('HttpClient supports request, post, query, CSRF/custom headers and timeout', async () => {
  const calls = []
  const fakeFetch = async (url, init) => {
    calls.push({ url, init })
    if (url.endsWith('/slow')) {
      return new Promise((_resolve, reject) => {
        init.signal.addEventListener('abort', () => reject(init.signal.reason ?? new DOMException('aborted', 'AbortError')))
      })
    }
    if (url.endsWith('/err')) {
      return {
        ok: false,
        status: 429,
        headers: new Headers({ 'retry-after': '3', 'x-request-id': 'req-429' }),
        json: async () => ({ error: 'rate_limited' }),
      }
    }
    return {
      ok: true,
      status: 200,
      headers: new Headers({ 'content-type': 'application/json' }),
      json: async () => ({ ok: true, method: init.method }),
    }
  }

  const client = createHttpClient({
    url: '/api',
    csrfToken: () => 'csrf-abc',
    headers: async () => ({ 'x-tenant': 'acme' }),
    fetch: fakeFetch,
  })

  assert.deepEqual(await client.post('save', { a: 1 }), { ok: true, method: 'POST' })
  assert.deepEqual(await client.query('search', { q: 'x' }), { ok: true, method: 'QUERY' })
  assert.deepEqual(await client.send({ cmd: 'ping' }), { ok: true, method: 'POST' })
  assert.equal(calls[0].url, '/api/save')
  assert.equal(calls[0].init.headers['x-csrf-token'], 'csrf-abc')
  assert.equal(calls[0].init.headers['x-tenant'], 'acme')
  assert.equal(calls[1].init.method, 'QUERY')

  await assert.rejects(client.post('/err', {}), (err) => err instanceof HttpClientError && err.status === 429 && err.retryAfterMs === 3000 && err.requestId === 'req-429' && err.code === 'rate_limited')
  await assert.rejects(client.request('/slow', { timeoutMs: 15 }), (err) => err.name === 'TimeoutError' || err.name === 'AbortError')
  client.close()
  assert.equal(client.state(), 'closed')
})

test('HttpClient.stream consumes POST -> SSE for AI streaming and supports abort', async () => {
  const events = []
  const chunks = []
  let closeInfo = null

  const client = createHttpClient({
    csrfToken: 'tok-1',
    fetch: async (_url, init) => {
      assert.equal(init.method, 'POST')
      assert.equal(init.headers.accept, 'text/event-stream')
      assert.equal(init.headers['x-csrf-token'], 'tok-1')
      return {
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'text/event-stream' }),
        body: streamFromChunks(['event: delta\ndata: {"t":"Hel"}\n\n', ': heartbeat\n', 'event: delta\ndata: {"t":"lo"}\n\n']),
      }
    },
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
  assert.equal(events.length, 2)
  assert.equal(events[0].event, 'delta')
  assert.equal(events[1].data, '{"t":"lo"}')
  assert.ok(chunks.length >= 2)
  assert.deepEqual(closeInfo, { aborted: false })

  let abortClose = null
  let cancelled = false
  const abortableClient = createHttpClient({
    fetch: async (_url, init) => {
      const encoder = new TextEncoder()
      return {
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
      }
    },
  })

  const received = []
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
  assert.deepEqual(received, ['first'])
  assert.equal(cancelled, true)
  assert.deepEqual(abortClose, { aborted: true })
})

test('SseClient sends auth headers, resumes with Last-Event-ID, handles 429/401 and rebind', async () => {
  const requests = []
  const timers = []
  const allEvents = []
  const notifEvents = []
  const errors = []
  let callIndex = 0

  const fakeFetch = async (url, init) => {
    callIndex += 1
    requests.push({ url, headers: { ...init.headers } })
    if (callIndex === 1) {
      return {
        ok: true,
        status: 200,
        headers: new Headers({ 'content-type': 'text/event-stream' }),
        body: streamFromChunks(['id: 101\nevent: notify\ndata: hello\n\n']),
      }
    }
    if (callIndex === 2) {
      return {
        ok: false,
        status: 429,
        headers: new Headers({ 'retry-after': '2' }),
      }
    }
    if (callIndex === 3) {
      return {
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
      }
    }
    return { ok: false, status: 401, headers: new Headers() }
  }

  const sse = createSseClient({
    url: '/events',
    headers: { authorization: 'Bearer initial' },
    retry: { baseDelayMs: 100, jitter: () => 1 },
    fetch: fakeFetch,
    setTimeout: (fn, delay) => {
      timers.push({ fn, delay })
      return timers.length
    },
    clearTimeout: () => {},
  })

  sse.onMessage((ev) => allEvents.push(ev))
  sse.onEvent('notify', (ev) => notifEvents.push(ev))
  sse.onError((err) => errors.push(err))

  sse.connect()
  await new Promise((r) => setTimeout(r, 15))
  assert.equal(requests[0].headers.authorization, 'Bearer initial')
  assert.equal(allEvents.length, 1)
  assert.equal(notifEvents.length, 1)
  assert.equal(sse.getLastEventId(), '101')
  assert.equal(sse.state(), 'reconnecting')

  timers.shift().fn()
  await new Promise((r) => setTimeout(r, 15))
  assert.equal(requests[1].headers['last-event-id'], '101')
  assert.equal(errors[0] instanceof SseHttpError && errors[0].status === 429, true)
  assert.ok(timers[0].delay >= 2000)

  timers.shift().fn()
  await new Promise((r) => setTimeout(r, 15))
  assert.equal(sse.state(), 'open')
  assert.equal(sse.getLastEventId(), '102')
  assert.equal(allEvents[1].data, 'resumed')

  sse.rebind({ authorization: 'Bearer refreshed', 'x-page': 'p2' })
  await new Promise((r) => setTimeout(r, 15))
  assert.equal(requests[3].headers.authorization, 'Bearer refreshed')
  assert.equal(requests[3].headers['x-page'], 'p2')
  assert.equal(requests[3].headers['last-event-id'], '102')
  assert.equal(sse.state(), 'closed')
  assert.equal(errors.at(-1) instanceof SseHttpError && errors.at(-1).status === 401, true)
})

test('SseClient reconnects when a stream goes silent for longer than the idle timeout', async () => {
  const timers = []
  let calls = 0
  const sse = createSseClient({
    url: '/_livecell/stream',
    retry: { baseDelayMs: 500, jitter: () => 1 },
    idleTimeoutMs: 45_000,
    setTimeout: (fn, delay) => {
      timers.push({ fn, delay, cleared: false })
      return timers.length
    },
    clearTimeout: (id) => {
      if (timers[id - 1]) timers[id - 1].cleared = true
    },
    // 休眠唤醒或代理静默丢连接后 read() 永不返回，只有中止信号能结束它。
    fetch: async (_url, init) => {
      calls += 1
      return {
        ok: true,
        status: 200,
        headers: new Headers(),
        body: new ReadableStream({
          start(controller) {
            init.signal.addEventListener('abort', () => controller.error(init.signal.reason))
          },
        }),
      }
    },
  })

  sse.connect()
  await new Promise((r) => setTimeout(r, 10))
  assert.equal(calls, 1)
  const idle = timers.find((timer) => timer.delay === 45_000 && !timer.cleared)
  assert.ok(idle, 'an idle watchdog is armed while the stream is silent')
  idle.fn()
  await new Promise((r) => setTimeout(r, 10))
  assert.equal(sse.state(), 'reconnecting')
  const reconnect = timers.find((timer) => timer.delay !== 45_000 && !timer.cleared)
  assert.ok(reconnect, 'a reconnect is scheduled after the idle abort')
  reconnect.fn()
  await new Promise((r) => setTimeout(r, 10))
  assert.equal(calls, 2)
  sse.close()
})

test('SseClient backs off exponentially up to 30s when 200 streams end immediately and resets only after a stable healthy frame or heartbeat', async () => {
  const timers = []
  let clock = 10_000
  let callIndex = 0
  const sse = createSseClient({
    url: '/_livecell/stream',
    retry: { baseDelayMs: 500, maxDelayMs: 30_000, jitter: () => 1 },
    minStableMs: 1_000,
    now: () => clock,
    setTimeout: (fn, delay) => {
      const id = timers.length + 1
      timers.push({ id, fn, delay })
      return id
    },
    clearTimeout: () => {},
    fetch: async () => {
      callIndex += 1
      // 前 8 次均为 200 OK 后 20ms 内立即结束（空流或短流）
      if (callIndex <= 8) {
        clock += 20
        return { ok: true, status: 200, headers: new Headers(), body: streamFromChunks(callIndex === 1 ? [] : ['data: short\n\n']) }
      }
      // 第 9 次持续超过 minStableMs 且收到服务端心跳注释
      return {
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
      }
    },
  })

  sse.connect()
  const delays = []
  for (let i = 0; i < 8; i += 1) {
    await new Promise((r) => setTimeout(r, 10))
    const next = timers.shift()
    assert.ok(next, `attempt ${i} should schedule reconnect`)
    delays.push(next.delay)
    next.fn()
  }
  assert.deepEqual(delays, [500, 1000, 2000, 4000, 8000, 16000, 30000, 30000])

  await new Promise((r) => setTimeout(r, 25))
  const afterStable = timers.shift()
  assert.equal(afterStable.delay, 500)
  sse.close()
})

test('HttpClient sends the CSRF header to the same origin only', async () => {
  const seen = []
  const client = createHttpClient({
    csrfToken: 'tok',
    fetch: async (url, init) => {
      seen.push([url, init.headers['x-csrf-token']])
      return { ok: true, status: 200, headers: new Headers({ 'content-type': 'application/json' }), json: async () => ({}) }
    },
  })
  const previous = globalThis.location
  globalThis.location = new URL('https://app.test/page')
  try {
    await client.post('/local', {})
    await client.post('https://app.test/abs', {})
    await client.post('https://third.test/x', {})
  } finally {
    globalThis.location = previous
  }
  assert.deepEqual(seen, [
    ['/local', 'tok'],
    ['https://app.test/abs', 'tok'],
    ['https://third.test/x', undefined],
  ])
})
