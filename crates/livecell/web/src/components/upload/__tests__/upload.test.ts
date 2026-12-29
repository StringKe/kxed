import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { KxedRequests, type KxedRequestHost } from '#runtime/session/requests'
import { uploadStatus } from '../upload-status'
import { KxedHooks } from '#runtime/behavior/hooks'
import { UploadTransport, type UploadDeadlines } from '#runtime/transport/upload'
import { FakeEvent, stubXhr } from './fake-xhr'

type DispatchRequest = Parameters<KxedRequestHost['dispatch']>[0]

const createUploadTransport = (deadlines: () => UploadDeadlines) => new UploadTransport(deadlines)

vi.mock('#runtime/ui/announce', () => ({ announce: () => {} }))

it('上传带上页面凭据与文件字节，并报告进度', async () => {
  const root = {
    dataset: {
      livecellEndpoint: '/_livecell',
      livecellPage: 'page-a',
      livecellConnection: 'connection-a',
      livecellCsrf: 'csrf-a',
      livecellRevision: '3',
      livecellGuard: 'admin',
    },
  }
  vi.stubGlobal('document', { querySelector: () => root })
  const xhr = stubXhr()
  const file = fake<File>({ name: '头像 one.png', type: 'image/png', size: 4 })
  const progress: number[] = []
  const pending = new UploadTransport().upload('field:avatar', file, undefined, (detail) => progress.push(detail.percent))
  const request = xhr.at()
  request.progress({ lengthComputable: true, loaded: 2, total: 4 })
  request.status = 200
  request.responseText = JSON.stringify({ token: 'stored/avatar', name: file.name, content_type: file.type, size: 4 })
  request.fire('load')

  expect(await pending).toStrictEqual({ token: 'stored/avatar', name: file.name, content_type: file.type, size: 4 })
  expect(request.method).toBe('POST')
  expect(request.url).toBe('/_livecell/upload')
  expect(request.headers['X-Kxed-Page']).toBe('page-a')
  expect(request.headers['X-Kxed-Revision']).toBe('3')
  expect(request.headers['X-Kxed-Guard']).toBe('admin')
  expect(request.headers['X-Kxed-Upload-Name']).toBe(encodeURIComponent(file.name))
  expect(request.body).toBe(file)
  expect(progress).toStrictEqual([50])
})

it('服务端返回错误时上传直接失败，不转成状态更新', async () => {
  vi.stubGlobal('document', {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }),
  })
  const xhr = stubXhr()
  const pending = new UploadTransport().upload('field:file', fake<File>({ name: 'a.txt', type: 'text/plain', size: 1 }), undefined, () => {})
  const request = xhr.at()
  request.status = 413
  request.responseText = '{"error":"payload_too_large","message":"too large","status":413}'
  request.fire('load')
  await expect(pending).rejects.toThrow(/too large/)
})

it('上传返回 404 page_gone 时给出页面已失效的专用错误，409 竞争仍是普通失败', async () => {
  vi.stubGlobal('document', {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }),
  })
  const xhr = stubXhr()
  const transport = new UploadTransport()
  const file = fake<File>({ name: 'a.txt', type: 'text/plain', size: 1 })
  const gone = transport.upload('field:file', file, undefined, () => {})
  let request = xhr.at()
  request.status = 404
  request.responseText = JSON.stringify({ error: 'page_gone', message: 'the livecell page is no longer live on this process', status: 404 })
  request.fire('load')
  await expect(gone).rejects.toSatisfy((error: Error) => error.name === 'LivecellUploadGoneError')

  const raced = transport.upload('field:file', file, undefined, () => {})
  request = xhr.at()
  request.status = 409
  request.responseText = JSON.stringify({ error: 'app_error', message: 'livecell upload raced with a page replacement', status: 409 })
  request.fire('load')
  await expect(raced).rejects.toSatisfy((error: Error) => error.name === 'Error' && /raced/.test(error.message))
})

it('追加模式上传时请服务端追加，不写回浏览器拼出的列表', async () => {
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', { dispatchEvent: () => true, Kxed: { createUploadTransport } })
  vi.stubGlobal('document', {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }),
  })
  const xhr = stubXhr()
  const dispatched: DispatchRequest[] = []
  const requests = new KxedRequests(
    fake<KxedRequestHost>({
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => 'p',
      dispatch: async (request: DispatchRequest) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
    }),
    new KxedHooks(),
  )
  const descriptor = { token: 'stored/b', name: 'b.txt', content_type: 'text/plain', size: 1 }
  const textFile = (name: string) => fake<File>({ name, type: 'text/plain', size: 1 })
  const pending = requests.upload('field:docs', [textFile('b.txt')], { multiple: true, append: true })
  let request = xhr.at()
  request.status = 200
  request.responseText = JSON.stringify(descriptor)
  request.fire('load')
  await pending

  expect(dispatched.length).toBe(1)
  expect(dispatched[0]?.updates).toStrictEqual([])
  expect(dispatched[0]?.calls).toStrictEqual([{ method: '$field.append', params: ['docs', [descriptor]], metadata: {} }])
  await expect(requests.upload('docs', [textFile('c.txt')], { append: true })).rejects.toThrow(/field: target/)
  expect(dispatched.length).toBe(1)

  // 单文件字段写回时明写 url: null，盖掉组件 state 里旧文件的访问地址。
  const replaced = requests.upload('field:cover', [textFile('b.txt')])
  request = xhr.at()
  request.status = 200
  request.responseText = JSON.stringify(descriptor)
  request.fire('load')
  await replaced
  expect(dispatched[1]?.updates).toStrictEqual([{ path: 'field:cover', value: { ...descriptor, url: null } }])
})

it('上传因 remount 中止时，向重新挂载后的页面再发一次', async () => {
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', { dispatchEvent: () => true, Kxed: { createUploadTransport } })
  const dataset = { livecellEndpoint: '/_livecell', livecellPage: 'page-a', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' }
  vi.stubGlobal('document', { querySelector: () => ({ dataset }) })
  const xhr = stubXhr()
  let remounts = 0
  const dispatched: DispatchRequest[] = []
  const requests = new KxedRequests(
    fake<KxedRequestHost>({
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => dataset.livecellPage,
      dispatch: async (request: DispatchRequest) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
      remount: async () => {
        remounts += 1
        dataset.livecellPage = 'page-b'
        return true
      },
    }),
    new KxedHooks(),
  )
  const pending = requests.upload('field:avatar', [fake<File>({ name: 'a.png', type: 'image/png', size: 1 })])
  requests.abortUploads()
  await new Promise((resolve) => setTimeout(resolve, 0))

  expect(remounts).toBe(1)
  expect(xhr.sent.length).toBe(2)
  const retried = xhr.at(1)
  expect(retried.headers['X-Kxed-Page']).toBe('page-b')
  retried.status = 200
  retried.responseText = JSON.stringify({ token: 'stored/a', name: 'a.png', content_type: 'image/png', size: 1 })
  retried.fire('load')
  await pending
  expect(dispatched.length).toBe(1)
})

function status(field: string) {
  const component = uploadStatus({ field })
  component.init.call(component)
  return component
}

type StatusEvent = CustomEvent<unknown>

it('request.upload 失败时，只在对应的 FileUpload 字段上显示', async () => {
  const events: StatusEvent[] = []
  const field = status('field:avatar')
  const other = status('field:other')

  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', {
    dispatchEvent(event: StatusEvent) {
      events.push(event)
      field.receive(event)
      other.receive(event)
      return true
    },
    Kxed: { createUploadTransport },
  })
  vi.stubGlobal('document', {
    querySelector: () => ({
      dataset: {
        livecellEndpoint: '/_livecell',
        livecellPage: 'page-a',
        livecellConnection: 'connection-a',
        livecellCsrf: 'csrf-a',
        livecellRevision: '0',
      },
    }),
  })
  const xhr = stubXhr()

  const requests = new KxedRequests(
    fake<KxedRequestHost>({
      capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
      currentPage: () => 'page-a',
      dispatch: async () => {
        throw new Error('upload failure must not dispatch a state update')
      },
    }),
    new KxedHooks(),
  )
  const pending = requests.upload('field:avatar', [fake<File>({ name: 'avatar.png', type: 'image/png', size: 4 })])
  expect(field.uploading).toBe(true)
  expect(field.failed).toBe(false)
  expect(field.uploading || field.failed).toBe(true)
  xhr.at().fire('error')
  await expect(pending).rejects.toThrow(/Livecell upload failed/)
  expect(events.some((event) => event.type === 'kxed:upload.failed' && (event.detail as { field?: unknown }).field === 'field:avatar')).toBe(true)
  expect(field.uploading).toBe(false)
  expect(field.failed).toBe(true)
  expect(field.uploading || field.failed).toBe(true)
  expect(other.uploading).toBe(false)
  expect(other.failed).toBe(false)
})

it('上传被 422 拒绝时显示处理函数给的消息，其他失败仍用通用文案', async () => {
  const field = uploadStatus({ field: 'field:cover', failedLabel: '上传失败' })
  field.init.call(field)
  vi.stubGlobal('CustomEvent', FakeEvent)
  vi.stubGlobal('window', {
    Kxed: { createUploadTransport },
    dispatchEvent(event: StatusEvent) {
      field.receive(event)
      return true
    },
  })
  vi.stubGlobal('document', {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'page-a', livecellConnection: 'connection-a', livecellCsrf: 'csrf-a', livecellRevision: '0' } }),
  })
  const xhr = stubXhr()
  const requests = new KxedRequests(
    fake<KxedRequestHost>({
      capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
      currentPage: () => 'page-a',
      dispatch: async () => {
        throw new Error('upload failure must not dispatch a state update')
      },
    }),
    new KxedHooks(),
  )
  const reply = async (status: number, body: object, direct = false) => {
    const pending = requests.upload('field:cover', [fake<File>({ name: 'cover.png', type: 'image/png', size: 4 })], { direct })
    const request = xhr.at()
    request.status = status
    request.responseText = JSON.stringify(body)
    request.fire('load')
    await expect(pending).rejects.toThrow()
    return field.errorMessage
  }

  expect(await reply(422, { error: 'component_invalid', message: '封面必须是正方形', status: 422 })).toBe('封面必须是正方形')
  expect(await reply(413, { error: 'payload_too_large', message: 'too large', status: 413 })).toBe('上传失败')
  expect(await reply(422, { error: 'component_invalid', message: 'direct upload size is out of range', status: 422 }, true)).toBe('上传失败')
})
