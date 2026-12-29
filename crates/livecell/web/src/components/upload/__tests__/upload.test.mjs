import { expect, it } from 'vite-plus/test'
import { KxedRequests } from '#runtime/session/requests'
import { uploadStatus } from '../upload-status'
import { KxedHooks } from '#runtime/behavior/hooks'
import { UploadTransport } from '#runtime/transport/upload'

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
  globalThis.document = { querySelector: () => root }
  let request
  globalThis.XMLHttpRequest = class {
    constructor() {
      request = this
      this.headers = {}
      this.listeners = {}
      this.upload = {
        addEventListener: (name, handler) => {
          this.progress = handler
        },
      }
    }
    open(method, url) {
      this.method = method
      this.url = url
    }
    setRequestHeader(name, value) {
      this.headers[name] = value
    }
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send(body) {
      this.body = body
    }
  }
  const file = { name: '头像 one.png', type: 'image/png', size: 4 }
  const progress = []
  const pending = new UploadTransport().upload('field:avatar', file, undefined, (detail) => progress.push(detail.percent))
  request.progress({ lengthComputable: true, loaded: 2, total: 4 })
  request.status = 200
  request.responseText = JSON.stringify({ token: 'stored/avatar', name: file.name, content_type: file.type, size: 4 })
  request.listeners.load()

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
  globalThis.document = {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }),
  }
  let request
  globalThis.XMLHttpRequest = class {
    constructor() {
      request = this
      this.listeners = {}
      this.upload = { addEventListener() {} }
    }
    open() {}
    setRequestHeader() {}
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send() {}
  }
  const pending = new UploadTransport().upload('field:file', { name: 'a.txt', type: 'text/plain', size: 1 }, undefined, () => {})
  request.status = 413
  request.responseText = '{"error":"payload_too_large","message":"too large","status":413}'
  request.listeners.load()
  await expect(pending).rejects.toThrow(/too large/)
})

it('上传返回 404 page_gone 时给出页面已失效的专用错误，409 竞争仍是普通失败', async () => {
  globalThis.document = {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }),
  }
  let request
  globalThis.XMLHttpRequest = class {
    constructor() {
      request = this
      this.listeners = {}
      this.upload = { addEventListener() {} }
    }
    open() {}
    setRequestHeader() {}
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send() {}
  }
  const transport = new UploadTransport()
  const file = { name: 'a.txt', type: 'text/plain', size: 1 }
  const gone = transport.upload('field:file', file, undefined, () => {})
  request.status = 404
  request.responseText = JSON.stringify({ error: 'page_gone', message: 'the livecell page is no longer live on this process', status: 404 })
  request.listeners.load()
  await expect(gone).rejects.toSatisfy((error) => error.name === 'LivecellUploadGoneError')

  const raced = transport.upload('field:file', file, undefined, () => {})
  request.status = 409
  request.responseText = JSON.stringify({ error: 'app_error', message: 'livecell upload raced with a page replacement', status: 409 })
  request.listeners.load()
  await expect(raced).rejects.toSatisfy((error) => error.name === 'Error' && /raced/.test(error.message))
})

it('追加模式上传时请服务端追加，不写回浏览器拼出的列表', async () => {
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = { dispatchEvent: () => true }
  globalThis.document = {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' } }),
  }
  let request
  globalThis.XMLHttpRequest = class {
    constructor() {
      request = this
      this.listeners = {}
      this.upload = { addEventListener() {} }
    }
    open() {}
    setRequestHeader() {}
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send() {}
  }
  const dispatched = []
  globalThis.window.Kxed = { createUploadTransport: (deadlines) => new UploadTransport(deadlines) }
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => 'p',
      dispatch: async (request) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
    },
    new KxedHooks(),
  )
  const descriptor = { token: 'stored/b', name: 'b.txt', content_type: 'text/plain', size: 1 }
  const pending = requests.upload('field:docs', [{ name: 'b.txt', type: 'text/plain', size: 1 }], { multiple: true, append: true })
  request.status = 200
  request.responseText = JSON.stringify(descriptor)
  request.listeners.load()
  await pending

  expect(dispatched.length).toBe(1)
  expect(dispatched[0].updates).toStrictEqual([])
  expect(dispatched[0].calls).toStrictEqual([{ method: '$field.append', params: ['docs', [descriptor]], metadata: {} }])
  await expect(requests.upload('docs', [{ name: 'c.txt', type: 'text/plain', size: 1 }], { append: true })).rejects.toThrow(/field: target/)
  expect(dispatched.length).toBe(1)

  // 单文件字段写回时明写 url: null，盖掉组件 state 里旧文件的访问地址。
  const replaced = requests.upload('field:cover', [{ name: 'b.txt', type: 'text/plain', size: 1 }])
  request.status = 200
  request.responseText = JSON.stringify(descriptor)
  request.listeners.load()
  await replaced
  expect(dispatched[1].updates).toStrictEqual([{ path: 'field:cover', value: { ...descriptor, url: null } }])
})

it('上传因 remount 中止时，向重新挂载后的页面再发一次', async () => {
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = { dispatchEvent: () => true }
  const dataset = { livecellEndpoint: '/_livecell', livecellPage: 'page-a', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '0' }
  globalThis.document = { querySelector: () => ({ dataset }) }
  const sent = []
  globalThis.XMLHttpRequest = class {
    constructor() {
      this.headers = {}
      this.listeners = {}
      this.upload = { addEventListener() {} }
    }
    open() {}
    setRequestHeader(name, value) {
      this.headers[name] = value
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
  let remounts = 0
  const dispatched = []
  globalThis.window.Kxed = { createUploadTransport: (deadlines) => new UploadTransport(deadlines) }
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
      currentPage: () => dataset.livecellPage,
      dispatch: async (request) => (dispatched.push(request), { value: null, returns: [null], revision: 1 }),
      remount: async () => {
        remounts += 1
        dataset.livecellPage = 'page-b'
        return true
      },
    },
    new KxedHooks(),
  )
  const pending = requests.upload('field:avatar', [{ name: 'a.png', type: 'image/png', size: 1 }])
  requests.abortUploads()
  await new Promise((resolve) => setTimeout(resolve, 0))

  expect(remounts).toBe(1)
  expect(sent.length).toBe(2)
  expect(sent[1].headers['X-Kxed-Page']).toBe('page-b')
  sent[1].status = 200
  sent[1].responseText = JSON.stringify({ token: 'stored/a', name: 'a.png', content_type: 'image/png', size: 1 })
  sent[1].listeners.load()
  await pending
  expect(dispatched.length).toBe(1)
})

function status(field) {
  const component = uploadStatus({ field })
  component.init.call(component)
  return component
}

it('request.upload 失败时，只在对应的 FileUpload 字段上显示', async () => {
  const events = []
  const field = status('field:avatar')
  const other = status('field:other')

  class BrowserEvent {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }

  globalThis.CustomEvent = BrowserEvent
  globalThis.window = {
    dispatchEvent(event) {
      events.push(event)
      field.receive(event)
      other.receive(event)
      return true
    },
  }
  globalThis.document = {
    querySelector: () => ({
      dataset: {
        livecellEndpoint: '/_livecell',
        livecellPage: 'page-a',
        livecellConnection: 'connection-a',
        livecellCsrf: 'csrf-a',
        livecellRevision: '0',
      },
    }),
  }
  let request
  globalThis.XMLHttpRequest = class {
    constructor() {
      request = this
      this.listeners = {}
      this.upload = { addEventListener() {} }
    }
    open() {}
    setRequestHeader() {}
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send() {}
  }

  globalThis.window.Kxed = { createUploadTransport: (deadlines) => new UploadTransport(deadlines) }
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
      currentPage: () => 'page-a',
      dispatch: async () => {
        throw new Error('upload failure must not dispatch a state update')
      },
    },
    new KxedHooks(),
  )
  const pending = requests.upload('field:avatar', [{ name: 'avatar.png', type: 'image/png', size: 4 }])
  expect(field.uploading).toBe(true)
  expect(field.failed).toBe(false)
  expect(field.uploading || field.failed).toBe(true)
  request.listeners.error()
  await expect(pending).rejects.toThrow(/Livecell upload failed/)
  expect(events.some((event) => event.type === 'kxed:upload.failed' && event.detail.field === 'field:avatar')).toBe(true)
  expect(field.uploading).toBe(false)
  expect(field.failed).toBe(true)
  expect(field.uploading || field.failed).toBe(true)
  expect(other.uploading).toBe(false)
  expect(other.failed).toBe(false)
})

it('上传被 422 拒绝时显示处理函数给的消息，其他失败仍用通用文案', async () => {
  const field = uploadStatus({ field: 'field:cover', failedLabel: '上传失败' })
  field.init.call(field)
  globalThis.CustomEvent = class {
    constructor(type, options = {}) {
      this.type = type
      this.detail = options.detail
    }
  }
  globalThis.window = {
    Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) },
    dispatchEvent(event) {
      field.receive(event)
      return true
    },
  }
  globalThis.document = {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'page-a', livecellConnection: 'connection-a', livecellCsrf: 'csrf-a', livecellRevision: '0' } }),
  }
  let request
  globalThis.XMLHttpRequest = class {
    constructor() {
      request = this
      this.listeners = {}
      this.upload = { addEventListener() {} }
    }
    open() {}
    setRequestHeader() {}
    getResponseHeader() {
      return null
    }
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send() {}
  }
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
      currentPage: () => 'page-a',
      dispatch: async () => {
        throw new Error('upload failure must not dispatch a state update')
      },
    },
    new KxedHooks(),
  )
  const reply = async (status, body, direct = false) => {
    const pending = requests.upload('field:cover', [{ name: 'cover.png', type: 'image/png', size: 4 }], { direct })
    request.status = status
    request.responseText = JSON.stringify(body)
    request.listeners.load()
    await expect(pending).rejects.toThrow()
    return field.errorMessage
  }

  expect(await reply(422, { error: 'component_invalid', message: '封面必须是正方形', status: 422 })).toBe('封面必须是正方形')
  expect(await reply(413, { error: 'payload_too_large', message: 'too large', status: 413 })).toBe('上传失败')
  expect(await reply(422, { error: 'component_invalid', message: 'direct upload size is out of range', status: 422 }, true)).toBe('上传失败')
})
