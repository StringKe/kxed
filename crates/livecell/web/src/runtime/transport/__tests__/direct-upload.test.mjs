import { expect, it } from 'vite-plus/test'
import { UploadTransport } from '../upload'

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

it('直传时先申请授权，再带进度把字节传到存储，最后回报授权', async () => {
  const { sent, reply } = scriptedRequests()
  const progress = []
  const pending = new UploadTransport().upload('field:report', file, undefined, (detail) => progress.push(detail.percent), true)
  const [ask] = sent
  expect(ask.method).toBe('POST')
  expect(ask.url).toBe('/_livecell/upload/direct')
  expect(ask.body).toBe(null)
  expect(ask.headers['X-Kxed-Upload-Size']).toBe('8')
  expect(ask.headers['X-Kxed-Upload-Field']).toBe(encodeURIComponent('field:report'))
  expect(ask.headers['X-Kxed-Csrf']).toBe('x')
  reply(ask, 200, grant)
  await settle()

  const put = sent[1]
  expect(put.method).toBe('PUT')
  expect(put.url).toBe(grant.url)
  expect(put.body).toBe(file)
  expect(put.headers['Content-Type']).toBe('application/pdf')
  expect(put.headers['X-Kxed-Csrf'], '页面凭据绝不发给存储').toBe(undefined)
  expect(put.withCredentials).not.toBe(true)
  put.uploadListeners.progress({ lengthComputable: true, loaded: 4, total: 8 })
  put.uploadListeners.progress({ lengthComputable: true, loaded: 8, total: 8 })
  reply(put, 200)
  await settle()

  const complete = sent[2]
  expect(complete.url).toBe('/_livecell/upload/direct/complete')
  expect(complete.body).toBe(null)
  expect(complete.headers['X-Kxed-Upload-Token']).toBe(grant.token)
  reply(complete, 200, stored)
  expect(await pending).toStrictEqual(stored)
  expect(progress).toStrictEqual([50, 100])
  expect(sent.length).toBe(3)
})

it('存储拒绝时上传失败，且不回报授权', async () => {
  const { sent, reply } = scriptedRequests()
  const pending = new UploadTransport().upload('field:report', file, undefined, () => {}, true)
  reply(sent[0], 200, grant)
  await settle()
  reply(sent[1], 403)
  await expect(pending).rejects.toThrow(/HTTP 403/)
  expect(sent.length).toBe(2)
})

it('授权地址不是 http URL 时，发送任何字节之前就拒绝', async () => {
  const { sent, reply } = scriptedRequests()
  const pending = new UploadTransport().upload('field:report', file, undefined, () => {}, true)
  reply(sent[0], 200, { ...grant, url: 'javascript:alert(1)' })
  await expect(pending).rejects.toThrow(/Invalid Livecell direct upload grant/)
  expect(sent.length).toBe(1)
})
