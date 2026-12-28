import assert from 'node:assert/strict'
import { test } from 'vitest'
import { uploadStatus } from '../../src/components/upload-status.ts'
import { dragFailure, matchesAccept, validateUploadFiles } from '../../src/extensions/upload.ts'
import { UploadTransport } from '../../src/transports/upload.ts'

test('dragFailure judges a drag by MIME and file count, and defers when accept lists extensions', () => {
  const png = { kind: 'file', type: 'image/png' }
  const pdf = { kind: 'file', type: 'application/pdf' }
  assert.equal(dragFailure({ accept: 'image/png,image/jpeg', multiple: false }, [png]), null)
  assert.equal(dragFailure({ accept: 'image/png,image/jpeg', multiple: false }, [pdf]), 'unsupported')
  assert.equal(dragFailure({ accept: 'image/*', multiple: false }, [png, png]), 'too_many')
  assert.equal(dragFailure({ accept: 'image/*', multiple: true }, [png, pdf]), 'unsupported')
  // 拖拽时读不到文件名，扩展名规则无法预判；空 MIME 同理，都留给落下后的校验。
  assert.equal(dragFailure({ accept: '.pdf,image/png', multiple: false }, [pdf]), null)
  assert.equal(dragFailure({ accept: 'image/png', multiple: false }, [{ kind: 'file', type: '' }]), null)
  assert.equal(dragFailure({ accept: '', multiple: true }, [png, pdf, { kind: 'string', type: 'text/plain' }]), null)
})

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

test('uploadStatus lists the selected files, hands previews to uploaded tokens and localizes errors', () => {
  const originalReader = globalThis.FileReader
  const reading = []
  globalThis.FileReader = class {
    readAsDataURL(file) {
      this.result = `data:${file.name}`
      reading.push(this)
    }
  }
  const finishReading = () => reading.splice(0).forEach((reader) => reader.onload())
  try {
    const status = uploadStatus({
      field: 'field:cover',
      failedLabel: 'Upload failed',
      tooLargeLabel: 'File is too large',
      unsupportedLabel: 'Unsupported file type',
      tooManyLabel: 'Too many files selected',
      preview: true,
    })
    status.init()
    const tile = (token) => ({ closest: () => ({ dataset: { uploadToken: token } }) })
    const select = (files) => status.receive({ type: 'kxed:upload.selected', detail: { field: 'field:cover', files } })
    // 选中的每个文件一条，大小排成文字；只有图片有预览地址。
    select([
      { name: 'a.png', type: 'image/png', size: 2048 },
      { name: 'b.pdf', type: 'application/pdf', size: 3 * 1024 * 1024 },
    ])
    finishReading()
    assert.deepEqual(
      status.items.map((item) => [item.name, item.size, item.url]),
      [
        ['a.png', '2.0 KB', 'data:a.png'],
        ['b.pdf', '3.0 MB', ''],
      ],
    )
    assert.equal(status.hasItems, true)

    // 传输失败：文件行留着，移除后清掉。
    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', message: 'storage is down' } })
    assert.deepEqual([status.failed, status.errorMessage, status.items.length], [true, 'storage is down', 2])
    status.dismiss()
    assert.deepEqual([status.failed, status.hasItems], [false, false])

    // 上传成功：预览地址交给同序的 token，同一 token 再传一次时换成新地址。
    select([{ name: 'c.png', type: 'image/png', size: 10 }])
    finishReading()
    status.receive({ type: 'kxed:upload.completed', detail: { field: 'field:cover', files: [{ token: 'covers/1' }] } })
    assert.deepEqual([status.hasItems, status.freshUrl(tile('covers/1')), status.freshUrl(tile('covers/2'))], [false, 'data:c.png', null])
    // 上传比本地读取先完成时，读完再补上。
    select([{ name: 'd.png', type: 'image/png', size: 10 }])
    status.receive({ type: 'kxed:upload.completed', detail: { field: 'field:cover', files: [{ token: 'covers/1' }] } })
    finishReading()
    assert.equal(status.freshUrl(tile('covers/1')), 'data:d.png')

    // 选中即被拒：之前留下的行不再对应，一并清掉，也不给重试。
    select([{ name: 'e.png', type: 'image/png', size: 10 }])
    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', reason: 'too_large' } })
    assert.deepEqual([status.failed, status.retryable, status.hasItems], [true, false, false])
    assert.equal(status.errorMessage, 'File is too large')

    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', reason: 'unsupported' } })
    assert.equal(status.errorMessage, 'Unsupported file type')

    status.receive({ type: 'kxed:upload.failed', detail: { field: 'field:cover', reason: 'too_many' } })
    assert.equal(status.errorMessage, 'Too many files selected')
  } finally {
    globalThis.FileReader = originalReader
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
