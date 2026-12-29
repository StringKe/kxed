import { afterEach, expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { KxedRequests, type KxedRequestHost } from '#runtime/session/requests'
import { uploadStatus } from '../upload-status'
import { KxedHooks } from '#runtime/behavior/hooks'
import { UploadTransport, type UploadDeadlines } from '#runtime/transport/upload'
import { FakeEvent, stubXhr, type FakeXhr } from './fake-xhr'

type DispatchRequest = Parameters<KxedRequestHost['dispatch']>[0]
type StatusEvent = CustomEvent<unknown>
type Capabilities = Awaited<ReturnType<KxedRequestHost['capabilities']>>

const createUploadTransport = (deadlines: () => UploadDeadlines) => new UploadTransport(deadlines)

vi.mock('#runtime/ui/announce', () => ({ announce: () => {} }))

afterEach(() => {
  vi.useRealTimers()
})

function scriptedUploads() {
  const root = { dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }
  vi.stubGlobal('document', { querySelector: () => root })
  const { sent, at } = stubXhr()
  const reply = (request: FakeXhr | undefined, status: number, body: object, headers: Record<string, string> = {}) => {
    const target = defined(request, '上传请求')
    target.status = status
    target.responseText = JSON.stringify(body)
    target.responseHeaders = headers
    target.fire('load')
  }
  return { sent, at, reply, root }
}

async function settle() {
  for (let index = 0; index < 20; index += 1) await Promise.resolve()
}

function outcome(pending: Promise<unknown>) {
  const state: { settled: boolean; value?: unknown; error?: Error } = { settled: false }
  void pending.then(
    (value) => Object.assign(state, { settled: true, value }),
    (error: Error) => Object.assign(state, { settled: true, error }),
  )
  return state
}

const textFile = (name = 'a.txt') => fake<File>({ name, type: 'text/plain', size: 1 })
const stored = (name = 'a.txt') => ({ token: 'stored/' + name, name, content_type: 'text/plain', size: 1 })

it('带 Retry-After 的 503 在声明的延迟到达后才重发', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const pending = new UploadTransport(undefined, () => 0).upload('field:file', textFile(), undefined, () => {})
  reply(sent[0], 503, { error: 'app_error', message: 'busy' }, { 'retry-after': '1' })
  await settle()
  await vi.advanceTimersByTimeAsync(999)
  await settle()
  expect(sent.length).toBe(1)
  await vi.advanceTimersByTimeAsync(1)
  await settle()
  expect(sent.length).toBe(2)
  reply(sent[1], 200, stored())
  expect(await pending).toStrictEqual(stored())
})

it('不带 Retry-After 的 503 可能已执行过处理函数，不重发', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const pending = new UploadTransport(undefined, () => 0).upload('field:file', textFile(), undefined, () => {})
  reply(sent[0], 503, { error: 'app_error', message: 'request timed out' })
  await expect(pending).rejects.toThrow(/request timed out/)
  await vi.advanceTimersByTimeAsync(60_000)
  expect(sent.length).toBe(1)
})

it('版本冲突在页面版本推进后补发一次，再次冲突则失败', async () => {
  vi.useFakeTimers()
  const { sent, reply, root } = scriptedUploads()
  const transport = new UploadTransport(undefined, () => 0)
  const conflict = { error: 'revision_conflict', message: 'livecell revision mismatch' }
  const resent = transport.upload('field:file', textFile(), undefined, () => {})
  reply(sent[0], 409, conflict)
  await vi.advanceTimersByTimeAsync(500)
  expect(sent.length, '冲突的版本不重发').toBe(1)
  root.dataset.livecellRevision = '1'
  await vi.advanceTimersByTimeAsync(100)
  expect(sent.length).toBe(2)
  expect(sent[1]?.headers['X-Kxed-Revision']).toBe('1')
  reply(sent[1], 200, stored())
  expect(await resent).toStrictEqual(stored())

  const twice = expect(transport.upload('field:file', textFile(), undefined, () => {})).rejects.toThrow(/revision mismatch/)
  reply(sent[2], 409, conflict)
  root.dataset.livecellRevision = '2'
  await vi.advanceTimersByTimeAsync(100)
  reply(sent[3], 409, conflict)
  await twice
  expect(sent.length).toBe(4)
})

it('页面版本一直不推进的版本冲突，以及不带该错误码的冲突，都不重发', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const transport = new UploadTransport(undefined, () => 0)
  const stuck = outcome(transport.upload('field:file', textFile(), undefined, () => {}))
  reply(sent[0], 409, { error: 'revision_conflict', message: 'livecell revision mismatch' })
  await vi.advanceTimersByTimeAsync(10_000)
  await settle()
  expect(stuck.error?.message ?? '').toMatch(/revision mismatch/)

  const raced = transport.upload('field:file', textFile(), undefined, () => {})
  reply(sent[1], 409, { error: 'app_error', message: 'the livecell page was replaced during the upload' })
  await expect(raced).rejects.toThrow(/replaced/)
  await vi.advanceTimersByTimeAsync(10_000)
  expect(sent.length).toBe(2)
})

it('重试到次数上限即停止，remount 时退避中的上传按页面已失效结束', async () => {
  vi.useFakeTimers()
  const { sent, reply } = scriptedUploads()
  const transport = new UploadTransport(undefined, () => 0)
  const capped = expect(transport.upload('field:file', textFile(), undefined, () => {})).rejects.toThrow(/slow down/)
  for (let attempt = 0; attempt < 4; attempt += 1) {
    reply(sent[attempt], 429, { error: 'app_error', message: 'slow down' })
    await settle()
    await vi.advanceTimersByTimeAsync(5_000)
    await settle()
  }
  await capped
  expect(sent.length).toBe(4)

  const parked = transport.upload('field:file', textFile(), undefined, () => {})
  reply(sent[4], 503, { error: 'app_error', message: 'busy' }, { 'retry-after': '2' })
  await settle()
  transport.stop()
  await expect(parked).rejects.toSatisfy((error: Error) => error.name === 'LivecellUploadGoneError')
  await vi.advanceTimersByTimeAsync(5_000)
  expect(sent.length).toBe(5)
})

it('持续有进度的上传不受总时长限制，只在停滞超时后失败', async () => {
  vi.useFakeTimers()
  const { sent, at, reply } = scriptedUploads()
  const transport = new UploadTransport(() => ({ idleMs: 1_000, responseMs: 5_000 }))
  const slow = outcome(transport.upload('field:file', textFile(), undefined, () => {}))
  for (let tick = 0; tick < 200; tick += 1) {
    await vi.advanceTimersByTimeAsync(900)
    at(0).progress({ lengthComputable: true, loaded: tick, total: 1_000 })
  }
  await settle()
  expect(slow.settled).toBe(false)
  await vi.advanceTimersByTimeAsync(1_000)
  await settle()
  expect(slow.error?.message ?? '').toMatch(/timed out/)

  const sentBody = outcome(transport.upload('field:file', textFile(), undefined, () => {}))
  defined(at(1).uploadListeners.load, '上传完成监听器')()
  await vi.advanceTimersByTimeAsync(4_000)
  await settle()
  expect(sentBody.settled).toBe(false)
  reply(sent[1], 200, stored())
  await settle()
  expect(sentBody.value).toStrictEqual(stored())
})

it('capabilities 未返回或不可用时，request.upload 用默认的 40 s 停滞与 330 s 响应超时，之后仍可重试', async () => {
  vi.useFakeTimers()
  const { at, reply } = scriptedUploads()
  const dispatched: DispatchRequest[] = []
  const capabilities = vi
    .fn<KxedRequestHost['capabilities']>()
    .mockImplementationOnce(() => new Promise(() => {}))
    .mockRejectedValueOnce(new Error('offline'))
    .mockResolvedValue(fake<Capabilities>({ limits: { upload_idle_timeout_ms: 7000, upload_response_timeout_ms: 13000 } }))
  vi.stubGlobal('window', { Kxed: { createUploadTransport } })
  const requests = new KxedRequests(
    fake<KxedRequestHost>({
      capabilities,
      currentPage: () => 'p',
      dispatch: async (request: DispatchRequest) => dispatched.push(request),
    }),
    fake<KxedHooks>({ emit() {} }),
  )
  const upload = () => requests.upload('field:docs', [textFile()])
  const idle = outcome(upload())
  await vi.advanceTimersByTimeAsync(39_999)
  expect(idle.settled).toBe(false)
  await vi.advanceTimersByTimeAsync(1)
  expect(idle.error?.message ?? '').toMatch(/timed out/)

  const response = outcome(upload())
  defined(at(1).uploadListeners.load, '上传完成监听器')()
  await vi.advanceTimersByTimeAsync(329_999)
  expect(response.settled).toBe(false)
  await vi.advanceTimersByTimeAsync(1)
  expect(response.error?.message ?? '').toMatch(/timed out/)
  expect(dispatched.length).toBe(0)

  const limited = outcome(upload())
  await settle()
  defined(at(2).uploadListeners.load, '上传完成监听器')()
  await vi.advanceTimersByTimeAsync(13_000)
  expect(limited.error?.message ?? '').toMatch(/timed out/)

  const retried = upload()
  reply(at(3), 200, stored())
  await retried
  expect(dispatched.map((item) => item.updates)).toStrictEqual([[{ path: 'field:docs', value: { ...stored(), url: null } }]])
})

it('后面的文件失败时，之前已存好的文件照样写入字段并上报', async () => {
  vi.stubGlobal('CustomEvent', FakeEvent)
  const events: StatusEvent[] = []
  vi.stubGlobal('window', {
    dispatchEvent: (event: StatusEvent) => (events.push(event), true),
    Kxed: { createUploadTransport },
  })
  const { sent, reply } = scriptedUploads()
  const dispatched: DispatchRequest[] = []
  const requests = new KxedRequests(
    fake<KxedRequestHost>({
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => 'p',
      dispatch: async (request: DispatchRequest) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
      remount: async () => false,
    }),
    new KxedHooks(),
  )
  const pending = requests.upload('field:docs', [textFile('a.txt'), textFile('b.txt')], { multiple: true })
  reply(sent[0], 200, stored('a.txt'))
  await settle()
  reply(sent[1], 422, { error: 'app_error', message: 'rejected' })
  await expect(pending).rejects.toThrow(/rejected/)

  expect(dispatched[0]?.updates).toStrictEqual([{ path: 'field:docs', value: [stored('a.txt')] }])
  const failed = events.find((event) => event.type === 'kxed:upload.failed')
  const detail = defined(failed, '上传失败事件').detail as { files?: unknown; committed?: unknown }
  expect(detail.files).toStrictEqual([stored('a.txt')])
  expect(detail.committed).toBe(true)
})

function navigatingRequests(root: ReturnType<typeof scriptedUploads>['root'], dispatched: DispatchRequest[], remounts: string[]) {
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', { dispatchEvent: () => true, Kxed: { createUploadTransport } })
  return new KxedRequests(
    fake<KxedRequestHost>({
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => root.dataset.livecellPage,
      dispatch: async (request: DispatchRequest) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
      remount: async () => (remounts.push(root.dataset.livecellPage), true),
    }),
    new KxedHooks(),
  )
}

it('用户已跳到另一页后才存好的文件，不写入那个页面', async () => {
  const { sent, reply, root } = scriptedUploads()
  const dispatched: DispatchRequest[] = []
  const remounts: string[] = []
  const requests = navigatingRequests(root, dispatched, remounts)
  const single = requests.upload('field:docs', [textFile('a.txt')])
  root.dataset.livecellPage = 'q'
  reply(sent[0], 200, stored('a.txt'))
  await expect(single).rejects.toThrow(/page changed/)

  root.dataset.livecellPage = 'p'
  const several = requests.upload('field:docs', [textFile('a.txt'), textFile('b.txt')], { multiple: true })
  reply(sent[1], 200, stored('a.txt'))
  root.dataset.livecellPage = 'q'
  await expect(several).rejects.toThrow(/page changed/)

  expect(sent.length, '第二个文件不带新页面的凭据发送').toBe(2)
  expect(dispatched).toStrictEqual([])
})

it('跳页后旧页面已失效的上传，不在新页面上重试', async () => {
  const { sent, reply, root } = scriptedUploads()
  const dispatched: DispatchRequest[] = []
  const remounts: string[] = []
  const requests = navigatingRequests(root, dispatched, remounts)
  const pending = requests.upload('field:docs', [textFile('a.txt')])
  root.dataset.livecellPage = 'q'
  reply(sent[0], 404, { error: 'page_gone', message: 'the livecell page is no longer live on this process', status: 404 })
  await expect(pending).rejects.toSatisfy((error: Error) => error.name === 'LivecellUploadGoneError')

  expect(remounts).toStrictEqual([])
  expect(sent.length).toBe(1)
  expect(dispatched).toStrictEqual([])
})

it('版本推进的时机和错误类型共同决定上传是否重试，最多补发一次', async () => {
  vi.useFakeTimers()
  for (const delay of [0, 1, 49, 50, 51, 4999, 9999, 10000, 10001]) {
    for (const code of ['revision_conflict', 'upload_raced']) {
      for (const nested of [true, false]) {
        const { sent, reply, root } = scriptedUploads()
        const body = nested ? { error: { code, message: 'conflict' } } : { error: code, message: 'conflict' }
        const state = outcome(new UploadTransport().upload('field:file', textFile(), undefined, () => {}))
        reply(sent[0], 409, body)
        await vi.advanceTimersByTimeAsync(delay)
        expect(sent.length).toBe(1)
        root.dataset.livecellRevision = '1'
        await vi.advanceTimersByTimeAsync(50)
        const retry = delay < 10000 && code === 'revision_conflict'
        expect(sent.length, JSON.stringify({ delay, code, nested })).toBe(retry ? 2 : 1)
        if (retry) {
          expect(sent[1]?.headers['X-Kxed-Revision']).toBe('1')
          reply(sent[1], 409, body)
          root.dataset.livecellRevision = '2'
          await vi.advanceTimersByTimeAsync(50)
          expect(sent.length).toBe(2)
        }
        expect(state.error?.message).toBe('conflict')
      }
    }
  }
})

it('只有中转上传的 422 拒绝消息进入控件，其他失败不写入字段', async () => {
  vi.stubGlobal('window', { Kxed: { createUploadTransport } })
  const { sent, reply } = scriptedUploads()
  const field = uploadStatus({ field: 'field:file', failedLabel: '上传失败' })
  field.init()
  const dispatch = vi.fn<KxedRequestHost['dispatch']>()
  const requests = new KxedRequests(fake<KxedRequestHost>({ capabilities: async () => ({}), currentPage: () => 'p', dispatch }), fake<KxedHooks>({ emit: (name: string, detail: unknown) => field.receive(fake<StatusEvent>({ type: 'kxed:' + name, detail })) }))
  for (const status of [422, 413, 409, 500]) {
    for (const direct of [false, true]) {
      for (const message of ['文件格式不符', '', null, 17]) {
        for (const nested of [true, false]) {
          const pending = requests.upload('field:file', [textFile()], { direct })
          const code = 'component_invalid'
          reply(sent.at(-1), status, nested ? { error: { code, message } } : { error: code, message })
          await expect(pending).rejects.toThrow()
          expect(field.failed).toBe(true)
          const show = status === 422 && !direct && typeof message === 'string' && message
          expect(field.errorMessage, JSON.stringify({ status, direct, message, nested })).toBe(show ? message : '上传失败')
        }
      }
    }
  }
  expect(dispatch.mock.calls.length).toBe(0)
})
