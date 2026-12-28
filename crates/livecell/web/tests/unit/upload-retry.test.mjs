import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { KxedRequests } from '../../src/client/requests.ts'
import { uploadStatus } from '../../src/components/upload-status.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { UploadTransport } from '../../src/transports/upload.ts'

afterEach(() => {
  vi.useRealTimers()
})

function scriptedUploads() {
  const root = { dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }
  globalThis.document = { querySelector: () => root }
  const sent = []
  globalThis.XMLHttpRequest = class {
    constructor() {
      this.listeners = {}
      this.uploadListeners = {}
      this.responseHeaders = {}
      this.headers = {}
      this.upload = { addEventListener: (name, handler) => (this.uploadListeners[name] = handler) }
    }
    open() {}
    setRequestHeader(name, value) {
      this.headers[name] = value
    }
    getResponseHeader(name) {
      return this.responseHeaders[name.toLowerCase()] ?? null
    }
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send() {
      sent.push(this)
    }
    abort() {
      this.listeners.abort()
    }
  }
  const reply = (request, status, body, headers = {}) => {
    request.status = status
    request.responseText = JSON.stringify(body)
    request.responseHeaders = headers
    request.listeners.load()
  }
  return { sent, reply, root }
}

async function settle() {
  for (let index = 0; index < 20; index += 1) await Promise.resolve()
}

function outcome(pending) {
  const state = { settled: false, value: undefined, error: undefined }
  pending.then(
    (value) => Object.assign(state, { settled: true, value }),
    (error) => Object.assign(state, { settled: true, error }),
  )
  return state
}

const textFile = (name = 'a.txt') => ({ name, type: 'text/plain', size: 1 })
const stored = (name = 'a.txt') => ({ token: 'stored/' + name, name, content_type: 'text/plain', size: 1 })

test('a 503 with Retry-After is sent again no earlier than the advertised delay', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const pending = new UploadTransport(undefined, () => 0).upload('field:file', textFile(), undefined, () => {})
  reply(sent[0], 503, { error: 'app_error', message: 'busy' }, { 'retry-after': '1' })
  await settle()
  await vi.advanceTimersByTimeAsync(999)
  await settle()
  assert.equal(sent.length, 1)
  await vi.advanceTimersByTimeAsync(1)
  await settle()
  assert.equal(sent.length, 2)
  reply(sent[1], 200, stored())
  assert.deepEqual(await pending, stored())
})

test('a 503 without Retry-After may have run the handler and is not sent again', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const pending = new UploadTransport(undefined, () => 0).upload('field:file', textFile(), undefined, () => {})
  reply(sent[0], 503, { error: 'app_error', message: 'request timed out' })
  await assert.rejects(pending, /request timed out/)
  await vi.advanceTimersByTimeAsync(60_000)
  assert.equal(sent.length, 1)
})

test('a revision conflict is sent once more after the page revision moves, and a second conflict fails', async () => {
  vi.useFakeTimers()
  const { sent, reply, root } = scriptedUploads()
  const transport = new UploadTransport(undefined, () => 0)
  const conflict = { error: 'revision_conflict', message: 'livecell revision mismatch' }
  const resent = transport.upload('field:file', textFile(), undefined, () => {})
  reply(sent[0], 409, conflict)
  await vi.advanceTimersByTimeAsync(500)
  assert.equal(sent.length, 1, 'the conflicting revision is not sent again')
  root.dataset.livecellRevision = '1'
  await vi.advanceTimersByTimeAsync(100)
  assert.equal(sent.length, 2)
  assert.equal(sent[1].headers['X-Kxed-Revision'], '1')
  reply(sent[1], 200, stored())
  assert.deepEqual(await resent, stored())

  const twice = assert.rejects(
    transport.upload('field:file', textFile(), undefined, () => {}),
    /revision mismatch/,
  )
  reply(sent[2], 409, conflict)
  root.dataset.livecellRevision = '2'
  await vi.advanceTimersByTimeAsync(100)
  reply(sent[3], 409, conflict)
  await twice
  assert.equal(sent.length, 4)
})

test('a revision conflict that never moves the page revision, or a conflict without that code, is not sent again', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const transport = new UploadTransport(undefined, () => 0)
  const stuck = outcome(transport.upload('field:file', textFile(), undefined, () => {}))
  reply(sent[0], 409, { error: 'revision_conflict', message: 'livecell revision mismatch' })
  await vi.advanceTimersByTimeAsync(10_000)
  await settle()
  assert.match(stuck.error?.message ?? '', /revision mismatch/)

  const raced = transport.upload('field:file', textFile(), undefined, () => {})
  reply(sent[1], 409, { error: 'app_error', message: 'the livecell page was replaced during the upload' })
  await assert.rejects(raced, /replaced/)
  await vi.advanceTimersByTimeAsync(10_000)
  assert.equal(sent.length, 2)
})

test('retries stop at the attempt cap and a remount ends a pending backoff as gone', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const transport = new UploadTransport(undefined, () => 0)
  const capped = assert.rejects(
    transport.upload('field:file', textFile(), undefined, () => {}),
    /slow down/,
  )
  for (let attempt = 0; attempt < 4; attempt += 1) {
    reply(sent[attempt], 429, { error: 'app_error', message: 'slow down' })
    await settle()
    await vi.advanceTimersByTimeAsync(5_000)
    await settle()
  }
  await capped
  assert.equal(sent.length, 4)

  const parked = transport.upload('field:file', textFile(), undefined, () => {})
  reply(sent[4], 503, { error: 'app_error', message: 'busy' }, { 'retry-after': '2' })
  await settle()
  transport.stop()
  await assert.rejects(parked, (error) => error.name === 'LivecellUploadGoneError')
  await vi.advanceTimersByTimeAsync(5_000)
  assert.equal(sent.length, 5)
})

test('an upload that keeps making progress outlives any fixed total and fails only after going idle', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const transport = new UploadTransport(() => ({ idleMs: 1_000, responseMs: 5_000 }))
  const slow = outcome(transport.upload('field:file', textFile(), undefined, () => {}))
  for (let tick = 0; tick < 200; tick += 1) {
    await vi.advanceTimersByTimeAsync(900)
    sent[0].uploadListeners.progress({ lengthComputable: true, loaded: tick, total: 1_000 })
  }
  await settle()
  assert.equal(slow.settled, false)
  await vi.advanceTimersByTimeAsync(1_000)
  await settle()
  assert.match(slow.error?.message ?? '', /timed out/)

  const sentBody = outcome(transport.upload('field:file', textFile(), undefined, () => {}))
  sent[1].uploadListeners.load()
  await vi.advanceTimersByTimeAsync(4_000)
  await settle()
  assert.equal(sentBody.settled, false)
  reply(sent[1], 200, stored())
  await settle()
  assert.deepEqual(sentBody.value, stored())
})

test('request.upload uses 40 s idle and 330 s response defaults while capabilities are pending or unavailable, and can retry', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const dispatched = []
  const capabilities = vi
    .fn()
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValue({ limits: { upload_idle_timeout_ms: 7000, upload_response_timeout_ms: 13000 } })
  globalThis.window = { Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) } }
  const requests = new KxedRequests(
    {
      capabilities,
      currentPage: () => 'p',
      dispatch: async (request) => dispatched.push(request),
    },
    { emit() {} },
  )
  const upload = () => requests.upload('field:docs', [textFile()])
  const idle = outcome(upload())
  await vi.advanceTimersByTimeAsync(39_999)
  assert.equal(idle.settled, false)
  await vi.advanceTimersByTimeAsync(1)
  assert.match(idle.error?.message ?? '', /timed out/)

  const response = outcome(upload())
  sent[1].uploadListeners.load()
  await vi.advanceTimersByTimeAsync(329_999)
  assert.equal(response.settled, false)
  await vi.advanceTimersByTimeAsync(1)
  assert.match(response.error?.message ?? '', /timed out/)
  assert.equal(dispatched.length, 0)

  const limited = outcome(upload())
  await settle()
  sent[2].uploadListeners.load()
  await vi.advanceTimersByTimeAsync(13_000)
  assert.match(limited.error?.message ?? '', /timed out/)

  const retried = upload()
  reply(sent[3], 200, stored())
  await retried
  assert.deepEqual(
    dispatched.map((item) => item.updates),
    [[{ path: 'field:docs', value: { ...stored(), url: null } }]],
  )
})

test('files that were stored before a later file failed are written to the field and reported', async () => {
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  const events = []
  globalThis.window = {
    dispatchEvent: (event) => (events.push(event), true),
    Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) },
  }
  const { sent, reply } = scriptedUploads()
  const dispatched = []
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => 'p',
      dispatch: async (request) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
      remount: async () => false,
    },
    new KxedHooks(),
  )
  const pending = requests.upload('field:docs', [textFile('a.txt'), textFile('b.txt')], { multiple: true })
  reply(sent[0], 200, stored('a.txt'))
  await settle()
  reply(sent[1], 422, { error: 'app_error', message: 'rejected' })
  await assert.rejects(pending, /rejected/)

  assert.deepEqual(dispatched[0].updates, [{ path: 'field:docs', value: [stored('a.txt')] }])
  const failed = events.find((event) => event.type === 'kxed:upload.failed')
  assert.deepEqual(failed.detail.files, [stored('a.txt')])
  assert.equal(failed.detail.committed, true)
})

function navigatingRequests(root, dispatched, remounts) {
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = { dispatchEvent: () => true, Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) } }
  return new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => root.dataset.livecellPage,
      dispatch: async (request) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
      remount: async () => (remounts.push(root.dataset.livecellPage), true),
    },
    new KxedHooks(),
  )
}

test('a file stored after the user navigated to another page is not written into that page', async () => {
  const { sent, reply, root } = scriptedUploads()
  const dispatched = []
  const remounts = []
  const requests = navigatingRequests(root, dispatched, remounts)
  const single = requests.upload('field:docs', [textFile('a.txt')])
  root.dataset.livecellPage = 'q'
  reply(sent[0], 200, stored('a.txt'))
  await assert.rejects(single, /page changed/)

  root.dataset.livecellPage = 'p'
  const several = requests.upload('field:docs', [textFile('a.txt'), textFile('b.txt')], { multiple: true })
  reply(sent[1], 200, stored('a.txt'))
  root.dataset.livecellPage = 'q'
  await assert.rejects(several, /page changed/)

  assert.equal(sent.length, 2, 'the second file is not sent with the new page credentials')
  assert.deepEqual(dispatched, [])
})

test('an upload whose old page is gone after a navigation is not retried on the new page', async () => {
  const { sent, reply, root } = scriptedUploads()
  const dispatched = []
  const remounts = []
  const requests = navigatingRequests(root, dispatched, remounts)
  const pending = requests.upload('field:docs', [textFile('a.txt')])
  root.dataset.livecellPage = 'q'
  reply(sent[0], 404, { error: 'page_gone', message: 'the livecell page is no longer live on this process', status: 404 })
  await assert.rejects(pending, (error) => error.name === 'LivecellUploadGoneError')

  assert.deepEqual(remounts, [])
  assert.equal(sent.length, 1)
  assert.deepEqual(dispatched, [])
})

test('版本推进的时机和错误类型共同决定上传是否重试，最多补发一次', async () => {
  vi.useFakeTimers()
  for (const delay of [0, 1, 49, 50, 51, 4999, 9999, 10000, 10001]) {
    for (const code of ['revision_conflict', 'upload_raced']) {
      for (const nested of [true, false]) {
        const { sent, reply, root } = scriptedUploads()
        const body = nested ? { error: { code, message: 'conflict' } } : { error: code, message: 'conflict' }
        const state = outcome(new UploadTransport().upload('field:file', textFile(), undefined, () => {}))
        reply(sent[0], 409, body)
        await vi.advanceTimersByTimeAsync(delay)
        assert.equal(sent.length, 1)
        root.dataset.livecellRevision = '1'
        await vi.advanceTimersByTimeAsync(50)
        const retry = delay < 10000 && code === 'revision_conflict'
        assert.equal(sent.length, retry ? 2 : 1, JSON.stringify({ delay, code, nested }))
        if (retry) {
          assert.equal(sent[1].headers['X-Kxed-Revision'], '1')
          reply(sent[1], 409, body)
          root.dataset.livecellRevision = '2'
          await vi.advanceTimersByTimeAsync(50)
          assert.equal(sent.length, 2)
        }
        assert.equal(state.error?.message, 'conflict')
      }
    }
  }
})

test('只有中转上传的 422 拒绝消息进入控件，其他失败不写入字段', async () => {
  globalThis.window = { Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) } }
  const { sent, reply } = scriptedUploads()
  const field = uploadStatus({ field: 'field:file', failedLabel: '上传失败' })
  field.init()
  const dispatch = vi.fn()
  const requests = new KxedRequests({ capabilities: async () => ({}), currentPage: () => 'p', dispatch }, { emit: (name, detail) => field.receive({ type: 'kxed:' + name, detail }) })
  for (const status of [422, 413, 409, 500]) {
    for (const direct of [false, true]) {
      for (const message of ['文件格式不符', '', null, 17]) {
        for (const nested of [true, false]) {
          const pending = requests.upload('field:file', [textFile()], { direct })
          const code = 'component_invalid'
          reply(sent.at(-1), status, nested ? { error: { code, message } } : { error: code, message })
          await assert.rejects(pending)
          assert.equal(field.failed, true)
          const show = status === 422 && !direct && typeof message === 'string' && message
          assert.equal(field.errorMessage, show ? message : '上传失败', JSON.stringify({ status, direct, message, nested }))
        }
      }
    }
  }
  assert.equal(dispatch.mock.calls.length, 0)
})
