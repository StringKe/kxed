import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedRequests } from '../../src/client/requests.ts'
import { uploadStatus } from '../../src/components/upload-status.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'
import { UploadTransport } from '../../src/transports/upload.ts'

test('upload sends page credentials, bytes and reports progress', async () => {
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

  assert.deepEqual(await pending, { token: 'stored/avatar', name: file.name, content_type: file.type, size: 4 })
  assert.equal(request.method, 'POST')
  assert.equal(request.url, '/_livecell/upload')
  assert.equal(request.headers['X-Kxed-Page'], 'page-a')
  assert.equal(request.headers['X-Kxed-Revision'], '3')
  assert.equal(request.headers['X-Kxed-Guard'], 'admin')
  assert.equal(request.headers['X-Kxed-Upload-Name'], encodeURIComponent(file.name))
  assert.equal(request.body, file)
  assert.deepEqual(progress, [50])
})

test('upload rejects server errors without converting them into state updates', async () => {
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
  await assert.rejects(pending, /too large/)
})

test('a 404 page_gone upload reply is the typed gone signal while a 409 race stays a plain failure', async () => {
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
  await assert.rejects(gone, (error) => error.name === 'LivecellUploadGoneError')

  const raced = transport.upload('field:file', file, undefined, () => {})
  request.status = 409
  request.responseText = JSON.stringify({ error: 'app_error', message: 'livecell upload raced with a page replacement', status: 409 })
  request.listeners.load()
  await assert.rejects(raced, (error) => error.name === 'Error' && /raced/.test(error.message))
})

test('append-mode uploads ask the server to append instead of writing a browser-built list', async () => {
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
  globalThis.window = { ...globalThis.window, Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) } }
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

  assert.equal(dispatched.length, 1)
  assert.deepEqual(dispatched[0].updates, [])
  assert.deepEqual(dispatched[0].calls, [{ method: '$field.append', params: ['docs', [descriptor]], metadata: {} }])
  await assert.rejects(requests.upload('docs', [{ name: 'c.txt', type: 'text/plain', size: 1 }], { append: true }), /field: target/)
  assert.equal(dispatched.length, 1)

  // 单文件字段写回时明写 url: null，盖掉组件 state 里旧文件的访问地址。
  const replaced = requests.upload('field:cover', [{ name: 'b.txt', type: 'text/plain', size: 1 }])
  request.status = 200
  request.responseText = JSON.stringify(descriptor)
  request.listeners.load()
  await replaced
  assert.deepEqual(dispatched[1].updates, [{ path: 'field:cover', value: { ...descriptor, url: null } }])
})

test('an upload aborted by a remount is sent again to the remounted page', async () => {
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
  globalThis.window = { ...globalThis.window, Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) } }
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

  assert.equal(remounts, 1)
  assert.equal(sent.length, 2)
  assert.equal(sent[1].headers['X-Kxed-Page'], 'page-b')
  sent[1].status = 200
  sent[1].responseText = JSON.stringify({ token: 'stored/a', name: 'a.png', content_type: 'image/png', size: 1 })
  sent[1].listeners.load()
  await pending
  assert.equal(dispatched.length, 1)
})

function status(field) {
  const component = uploadStatus({ field })
  component.init.call(component)
  return component
}

test('request.upload failure is visible on the matching FileUpload field', async () => {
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

  globalThis.window = { ...globalThis.window, Kxed: { createUploadTransport: (deadlines) => new UploadTransport(deadlines) } }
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
  assert.equal(field.uploading, true)
  assert.equal(field.failed, false)
  assert.equal(field.uploading || field.failed, true)
  request.listeners.error()
  await assert.rejects(pending, /Livecell upload failed/)
  assert.equal(
    events.some((event) => event.type === 'kxed:upload.failed' && event.detail.field === 'field:avatar'),
    true,
  )
  assert.equal(field.uploading, false)
  assert.equal(field.failed, true)
  assert.equal(field.uploading || field.failed, true)
  assert.equal(other.uploading, false)
  assert.equal(other.failed, false)
})

test('a 422 upload rejection shows the handler message while other failures keep the generic label', async () => {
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
    await assert.rejects(pending)
    return field.errorMessage
  }

  assert.equal(await reply(422, { error: 'component_invalid', message: '封面必须是正方形', status: 422 }), '封面必须是正方形')
  assert.equal(await reply(413, { error: 'payload_too_large', message: 'too large', status: 413 }), '上传失败')
  assert.equal(await reply(422, { error: 'component_invalid', message: 'direct upload size is out of range', status: 422 }, true), '上传失败')
})
