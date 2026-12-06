import assert from 'node:assert/strict'
import { test } from 'vitest'
import { uploadStatus } from '../components/fields.ts'
import { matchesAccept, validateUploadFiles } from '../extensions/upload.ts'
import { UploadTransport } from '../transports/upload.ts'

test('matchesAccept supports wildcard, exact MIME and case-insensitive extensions', () => {
  assert.equal(matchesAccept('image/jpeg,image/png,image/webp', { name: 'a.png', type: 'image/png' }), true)
  assert.equal(matchesAccept('image/jpeg,image/png', { name: 'a.svg', type: 'image/svg+xml' }), false)
  assert.equal(matchesAccept('image/*', { name: 'a.webp', type: 'image/webp' }), true)
  assert.equal(matchesAccept('image/*', { name: 'a.pdf', type: 'application/pdf' }), false)
  assert.equal(matchesAccept('.pdf,.csv', { name: 'REPORT.CSV', type: 'text/plain' }), true)
  assert.equal(matchesAccept('.pdf,.csv', { name: 'virus.exe', type: 'application/octet-stream' }), false)
})

test('validateUploadFiles enforces maxFiles, maxBytes and accept whitelist', () => {
  const png = { name: 'a.png', type: 'image/png', size: 1024 }
  const big = { name: 'big.png', type: 'image/png', size: 5000 }
  const pdf = { name: 'doc.pdf', type: 'application/pdf', size: 512 }

  assert.equal(validateUploadFiles([png], { accept: 'image/png', maxBytes: 2048, maxFiles: 2 }), null)
  assert.deepEqual(validateUploadFiles([big], { accept: 'image/png', maxBytes: 2048 }), { reason: 'too_large', file: big })
  assert.deepEqual(validateUploadFiles([pdf], { accept: 'image/png,image/jpeg', maxBytes: 2048 }), { reason: 'unsupported', file: pdf })
  assert.deepEqual(validateUploadFiles([png, png], { maxFiles: 2, existingCount: 1, append: true }), { reason: 'too_many' })
  assert.equal(validateUploadFiles([png, png], { maxFiles: 2, existingCount: 1, append: false }), null)
})

test('uploadStatus manages local image previews, one-click removal and localized error messages', () => {
  const originalCreate = URL.createObjectURL
  const originalRevoke = URL.revokeObjectURL
  const revoked = []
  let nextId = 0
  URL.createObjectURL = (file) => `blob:test/${++nextId}/${file.name}`
  URL.revokeObjectURL = (url) => revoked.push(url)
  try {
    const status = uploadStatus({
      field: 'field:cover',
      failedLabel: 'Upload failed',
      tooLargeLabel: 'File is too large',
      unsupportedLabel: 'Unsupported file type',
      tooManyLabel: 'Too many files selected',
    })
    status.init()
    status.receive({ type: 'kxed:upload.preview', detail: { field: 'field:cover', files: [{ name: 'a.png' }, { name: 'b.jpg' }] } })
    assert.equal(status.hasPreviews, true)
    assert.equal(status.previews.length, 2)
    assert.equal(status.previews[0].url, 'blob:test/1/a.png')

    const firstId = status.previews[0].id
    status.removePreview(firstId)
    assert.equal(status.previews.length, 1)
    assert.deepEqual(revoked, ['blob:test/1/a.png'])

    status.receive({ type: 'kxed:upload.completed', detail: { field: 'field:cover' } })
    assert.equal(status.hasPreviews, false)
    assert.deepEqual(revoked, ['blob:test/1/a.png', 'blob:test/2/b.jpg'])

    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', reason: 'too_large' } })
    assert.equal(status.failed, true)
    assert.equal(status.errorMessage, 'File is too large')

    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', reason: 'unsupported' } })
    assert.equal(status.errorMessage, 'Unsupported file type')

    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', reason: 'too_many' } })
    assert.equal(status.errorMessage, 'Too many files selected')
  } finally {
    URL.createObjectURL = originalCreate
    URL.revokeObjectURL = originalRevoke
  }
})

test('UploadTransport posts FormData to custom uploadUrl and supports custom presignUrl', async () => {
  const sent = []
  const originalDocument = globalThis.document
  const originalXHR = globalThis.XMLHttpRequest
  const originalFormData = globalThis.FormData
  globalThis.document = {
    querySelector: () => ({
      dataset: {
        livecellEndpoint: '/_livecell',
        livecellPage: 'page-1',
        livecellConnection: 'conn-1',
        livecellCsrf: 'csrf-1',
        livecellRevision: '1',
      },
    }),
  }
  globalThis.FormData = class FakeFormData {
    constructor() {
      this.entries = []
    }
    append(key, value, filename) {
      this.entries.push({ key, value, filename })
    }
  }
  globalThis.XMLHttpRequest = class FakeXHR {
    constructor() {
      this.headers = {}
      this.listeners = {}
      this.upload = { addEventListener() {} }
      sent.push(this)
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
      queueMicrotask(() => {
        this.status = 200
        if (this.url === '/api/multipart') {
          this.responseText = JSON.stringify({ token: 'uploads/m.png', name: 'm.png', content_type: 'image/png', size: 12 })
        } else if (this.url === '/api/presign') {
          this.responseText = JSON.stringify({ url: 'https://storage.test/put/1', content_type: 'image/png', token: 'uploads/p.png', complete_url: '' })
        } else {
          this.responseText = ''
        }
        this.listeners.load?.()
      })
    }
  }
  try {
    const transport = new UploadTransport()
    const file = { name: 'm.png', type: 'image/png', size: 12 }
    const multipart = await transport.upload('field:doc', file, undefined, () => {}, false, { uploadUrl: '/api/multipart' })
    assert.equal(multipart.token, 'uploads/m.png')
    assert.equal(sent[0].url, '/api/multipart')
    assert.equal(sent[0].headers['Content-Type'], undefined)
    assert.equal(sent[0].body.entries[0].key, 'field')
    assert.equal(sent[0].body.entries[1].key, 'file')

    const presigned = await transport.upload('field:cover', file, undefined, () => {}, true, { presignUrl: '/api/presign' })
    assert.equal(presigned.token, 'uploads/p.png')
    assert.equal(sent[1].url, '/api/presign')
    assert.equal(sent[2].method, 'PUT')
    assert.equal(sent[2].url, 'https://storage.test/put/1')
  } finally {
    globalThis.document = originalDocument
    globalThis.XMLHttpRequest = originalXHR
    globalThis.FormData = originalFormData
  }
})
