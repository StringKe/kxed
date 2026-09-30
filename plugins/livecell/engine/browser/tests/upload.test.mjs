import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedRequests } from '../client/requests.ts'
import { KxedHooks } from '../extensions/hooks.ts'
import { UploadTransport } from '../transports/upload.ts'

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
  request.responseText = '{"error":"too large"}'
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
  request.responseText = JSON.stringify({ error: 'the livecell page is no longer live on this process', code: 'page_gone' })
  request.listeners.load()
  await assert.rejects(gone, (error) => error.name === 'LivecellUploadGoneError')

  const raced = transport.upload('field:file', file, undefined, () => {})
  request.status = 409
  request.responseText = JSON.stringify({ error: 'livecell upload raced with a page replacement' })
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
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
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
  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['post'] }),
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

function runAlpine(state, expression, detail) {
  const names = Object.keys(state)
  const fn = new Function('state', '$event', `${names.map((name) => `let ${name} = state.${name}`).join(';')}; ${expression}; ${names.map((name) => `state.${name} = ${name}`).join(';')}`)
  fn(state, { detail })
}

test('request.upload failure is visible on the matching FileUpload field', async () => {
  const events = []
  const field = { uploading: false, failed: false, progress: 0 }
  const other = { uploading: false, failed: false, progress: 0 }
  const started = 'if ($event.detail.field === "field:avatar") { uploading=true; failed=false; progress=0 }'
  const failed = 'if ($event.detail.field === "field:avatar") { uploading=false; failed=true }'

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
      if (event.type === 'kxed:upload.started') {
        runAlpine(field, started, event.detail)
        runAlpine(other, started.replaceAll('field:avatar', 'field:other'), event.detail)
      }
      if (event.type === 'kxed:upload.failed') {
        runAlpine(field, failed, event.detail)
        runAlpine(other, failed.replaceAll('field:avatar', 'field:other'), event.detail)
      }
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

  const requests = new KxedRequests(
    {
      capabilities: async () => ({ protocol: 1, transport: ['get', 'query', 'post', 'websocket'] }),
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
