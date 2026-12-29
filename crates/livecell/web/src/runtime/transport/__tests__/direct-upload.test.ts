import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { UploadTransport } from '../upload'

function scriptedRequests() {
  vi.stubGlobal('document', {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'p', livecellConnection: 'c', livecellCsrf: 'x', livecellRevision: '2' } }),
  })
  const sent: FakeRequest[] = []
  class FakeRequest {
    headers: Record<string, string> = {}
    listeners: Record<string, () => void> = {}
    uploadListeners: Record<string, (event: object) => void> = {}
    upload = { addEventListener: (name: string, handler: (event: object) => void) => (this.uploadListeners[name] = handler) }
    method?: string
    url?: string
    body?: unknown
    status?: number
    responseText?: string
    withCredentials?: boolean

    open(method: string, url: string) {
      this.method = method
      this.url = url
    }
    setRequestHeader(name: string, value: string) {
      this.headers[name] = value
    }
    getResponseHeader() {
      return null
    }
    addEventListener(name: string, handler: () => void) {
      this.listeners[name] = handler
    }
    send(body: unknown) {
      this.body = body
      sent.push(this)
    }
    abort() {
      this.fire('abort')
    }
    fire(name: string) {
      defined(this.listeners[name], `${name} 监听器`)()
    }
    progress(event: object) {
      defined(this.uploadListeners.progress, 'progress 监听器')(event)
    }
  }
  vi.stubGlobal('XMLHttpRequest', FakeRequest)
  const reply = (request: FakeRequest, status: number, body?: unknown) => {
    request.status = status
    request.responseText = body === undefined ? '' : JSON.stringify(body)
    request.fire('load')
  }
  const request = (index: number) => defined(sent[index], `第 ${index + 1} 个请求`)
  return { sent, reply, request }
}

async function settle() {
  for (let index = 0; index < 20; index += 1) await Promise.resolve()
}

const file = fake<File>({ name: 'report.pdf', type: 'application/pdf', size: 8 })
const grant = { url: 'https://media.example.com/uploads/p/1-report.pdf?X-Amz-Signature=abc', content_type: 'application/pdf', token: 'uploads/p/1-report.pdf/8/' + 'a'.repeat(64) }
const stored = { token: 'uploads/p/1-report.pdf/' + 'b'.repeat(64), name: 'report.pdf', content_type: 'application/pdf', size: 8 }

it('直传时先申请授权，再带进度把字节传到存储，最后回报授权', async () => {
  const { sent, reply, request } = scriptedRequests()
  const progress: number[] = []
  const pending = new UploadTransport().upload('field:report', file, undefined, (detail) => progress.push(detail.percent), true)
  const ask = request(0)
  expect(ask.method).toBe('POST')
  expect(ask.url).toBe('/_livecell/upload/direct')
  expect(ask.body).toBe(null)
  expect(ask.headers['X-Kxed-Upload-Size']).toBe('8')
  expect(ask.headers['X-Kxed-Upload-Field']).toBe(encodeURIComponent('field:report'))
  expect(ask.headers['X-Kxed-Csrf']).toBe('x')
  reply(ask, 200, grant)
  await settle()

  const put = request(1)
  expect(put.method).toBe('PUT')
  expect(put.url).toBe(grant.url)
  expect(put.body).toBe(file)
  expect(put.headers['Content-Type']).toBe('application/pdf')
  expect(put.headers['X-Kxed-Csrf'], '页面凭据绝不发给存储').toBe(undefined)
  expect(put.withCredentials).not.toBe(true)
  put.progress({ lengthComputable: true, loaded: 4, total: 8 })
  put.progress({ lengthComputable: true, loaded: 8, total: 8 })
  reply(put, 200)
  await settle()

  const complete = request(2)
  expect(complete.url).toBe('/_livecell/upload/direct/complete')
  expect(complete.body).toBe(null)
  expect(complete.headers['X-Kxed-Upload-Token']).toBe(grant.token)
  reply(complete, 200, stored)
  expect(await pending).toStrictEqual(stored)
  expect(progress).toStrictEqual([50, 100])
  expect(sent.length).toBe(3)
})

it('存储拒绝时上传失败，且不回报授权', async () => {
  const { sent, reply, request } = scriptedRequests()
  const pending = new UploadTransport().upload('field:report', file, undefined, () => {}, true)
  reply(request(0), 200, grant)
  await settle()
  reply(request(1), 403)
  await expect(pending).rejects.toThrow(/HTTP 403/)
  expect(sent.length).toBe(2)
})

it('授权地址不是 http URL 时，发送任何字节之前就拒绝', async () => {
  const { sent, reply, request } = scriptedRequests()
  const pending = new UploadTransport().upload('field:report', file, undefined, () => {}, true)
  reply(request(0), 200, { ...grant, url: 'javascript:alert(1)' })
  await expect(pending).rejects.toThrow(/Invalid Livecell direct upload grant/)
  expect(sent.length).toBe(1)
})
