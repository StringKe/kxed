import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { UploadTransport } from '../../src/transports/upload.ts'

function scriptedRequests() {
  globalThis.document = {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '2' } }),
  }
  const sent = []
  globalThis.XMLHttpRequest = class {
    constructor() {
      this.headers = {}
      this.listeners = {}
      this.uploadListeners = {}
      this.upload = { addEventListener: (name, handler) => (this.uploadListeners[name] = handler) }
    }
    open(method, url) {
      this.method = method
      this.url = url
    }
    setRequestHeader(name, value) {
      this.headers[name] = value
    }
    getResponseHeader() {
      return null
    }
    addEventListener(name, handler) {
      this.listeners[name] = handler
    }
    send(body) {
      this.body = body
      sent.push(this)
    }
    abort() {
      this.listeners.abort()
    }
  }
  const reply = (request, status, body) => {
    request.status = status
    request.responseText = body === undefined ? '' : JSON.stringify(body)
    request.listeners.load()
  }
  return { sent, reply }
}

async function settle() {
  for (let index = 0; index < 20; index += 1) await Promise.resolve()
}

const file = { name: 'report.pdf', type: 'application/pdf', size: 8 }
const grant = { url: 'https://media.example.com/uploads/p/1-report.pdf?X-Amz-Signature=abc', content_type: 'application/pdf', token: 'uploads/p/1-report.pdf/8/' + 'a'.repeat(64) }
const stored = { token: 'uploads/p/1-report.pdf/' + 'b'.repeat(64), name: 'report.pdf', content_type: 'application/pdf', size: 8 }

test('a direct upload asks for a grant, puts the bytes to storage with progress and reports the grant back', async () => {
  const { sent, reply } = scriptedRequests()
  const progress = []
  const pending = new UploadTransport().upload('field:report', file, undefined, (detail) => progress.push(detail.percent), true)
  const [ask] = sent
  assert.equal(ask.method, 'POST')
  assert.equal(ask.url, '/_livecell/upload/direct')
  assert.equal(ask.body, null)
  assert.equal(ask.headers['X-Kxed-Upload-Size'], '8')
  assert.equal(ask.headers['X-Kxed-Upload-Field'], encodeURIComponent('field:report'))
  assert.equal(ask.headers['X-Kxed-Csrf'], 'x')
  reply(ask, 200, grant)
  await settle()

  const put = sent[1]
  assert.equal(put.method, 'PUT')
  assert.equal(put.url, grant.url)
  assert.equal(put.body, file)
  assert.equal(put.headers['Content-Type'], 'application/pdf')
  assert.equal(put.headers['X-Kxed-Csrf'], undefined, 'page credentials never go to storage')
  assert.notEqual(put.withCredentials, true)
  put.uploadListeners.progress({ lengthComputable: true, loaded: 4, total: 8 })
  put.uploadListeners.progress({ lengthComputable: true, loaded: 8, total: 8 })
  reply(put, 200)
  await settle()

  const complete = sent[2]
  assert.equal(complete.url, '/_livecell/upload/direct/complete')
  assert.equal(complete.body, null)
  assert.equal(complete.headers['X-Kxed-Upload-Token'], grant.token)
  reply(complete, 200, stored)
  assert.deepEqual(await pending, stored)
  assert.deepEqual(progress, [50, 100])
  assert.equal(sent.length, 3)
})

test('a storage refusal fails the upload without reporting the grant', async () => {
  const { sent, reply } = scriptedRequests()
  const pending = new UploadTransport().upload('field:report', file, undefined, () => {}, true)
  reply(sent[0], 200, grant)
  await settle()
  reply(sent[1], 403)
  await assert.rejects(pending, /HTTP 403/)
  assert.equal(sent.length, 2)
})

test('a grant that is not an http URL is rejected before any bytes are sent', async () => {
  const { sent, reply } = scriptedRequests()
  const pending = new UploadTransport().upload('field:report', file, undefined, () => {}, true)
  reply(sent[0], 200, { ...grant, url: 'javascript:alert(1)' })
  await assert.rejects(pending, /Invalid Livecell direct upload grant/)
  assert.equal(sent.length, 1)
})
