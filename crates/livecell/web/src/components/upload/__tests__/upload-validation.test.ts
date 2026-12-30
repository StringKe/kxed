import { expect, it, vi } from 'vite-plus/test'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'
import { uploadStatus } from '../upload-status'
import { dragFailure, matchesAccept, uploadPlugin, validateUploadFiles } from '../upload'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { UploadTransport } from '#runtime/transport/upload'
import { FakeXhr } from './fake-xhr'

const event = (type: string, detail: object) => fake<CustomEvent>({ type, detail })

vi.mock('#runtime/ui/announce', () => ({ announce: () => {} }))

it('dragFailure 按 MIME 与文件个数判断拖拽，accept 里列了扩展名时留给落下后再校验', () => {
  const png = { kind: 'file', type: 'image/png' }
  const pdf = { kind: 'file', type: 'application/pdf' }
  expect(dragFailure({ accept: 'image/png,image/jpeg', multiple: false }, [png])).toBe(null)
  expect(dragFailure({ accept: 'image/png,image/jpeg', multiple: false }, [pdf])).toBe('unsupported')
  expect(dragFailure({ accept: 'image/*', multiple: false }, [png, png])).toBe('too_many')
  expect(dragFailure({ accept: 'image/*', multiple: true }, [png, pdf])).toBe('unsupported')
  // 拖拽时读不到文件名，扩展名规则无法预判；空 MIME 同理，都留给落下后的校验。
  expect(dragFailure({ accept: '.pdf,image/png', multiple: false }, [pdf])).toBe(null)
  expect(dragFailure({ accept: 'image/png', multiple: false }, [{ kind: 'file', type: '' }])).toBe(null)
  expect(dragFailure({ accept: '', multiple: true }, [png, pdf, { kind: 'string', type: 'text/plain' }])).toBe(null)
})

it('matchesAccept 支持通配符、精确 MIME 与不区分大小写的扩展名', () => {
  expect(matchesAccept('image/jpeg,image/png,image/webp', { name: 'a.png', type: 'image/png' })).toBe(true)
  expect(matchesAccept('image/jpeg,image/png', { name: 'a.svg', type: 'image/svg+xml' })).toBe(false)
  expect(matchesAccept('image/*', { name: 'a.webp', type: 'image/webp' })).toBe(true)
  expect(matchesAccept('image/*', { name: 'a.pdf', type: 'application/pdf' })).toBe(false)
  expect(matchesAccept('.pdf,.csv', { name: 'REPORT.CSV', type: 'text/plain' })).toBe(true)
  expect(matchesAccept('.pdf,.csv', { name: 'virus.exe', type: 'application/octet-stream' })).toBe(false)
})

it('validateUploadFiles 按 maxFiles、maxBytes 与 accept 白名单拦截文件', () => {
  const png = fake<File>({ name: 'a.png', type: 'image/png', size: 1024 })
  const big = fake<File>({ name: 'big.png', type: 'image/png', size: 5000 })
  const pdf = fake<File>({ name: 'doc.pdf', type: 'application/pdf', size: 512 })

  expect(validateUploadFiles([png], { accept: 'image/png', maxBytes: 2048, maxFiles: 2 })).toBe(null)
  expect(validateUploadFiles([big], { accept: 'image/png', maxBytes: 2048 })).toStrictEqual({ reason: 'too_large', file: big })
  expect(validateUploadFiles([pdf], { accept: 'image/png,image/jpeg', maxBytes: 2048 })).toStrictEqual({ reason: 'unsupported', file: pdf })
  expect(validateUploadFiles([png, png], { maxFiles: 2, existingCount: 1, append: true })).toStrictEqual({ reason: 'too_many' })
  expect(validateUploadFiles([png, png], { maxFiles: 2, existingCount: 1, append: false })).toBe(null)
})

it('uploadStatus 列出所选文件，把预览地址交给上传成功的 token，错误按原因取本地化文案', () => {
  const reading: FakeReader[] = []
  class FakeReader {
    result?: string
    declare onload?: () => void

    readAsDataURL(file: File) {
      this.result = `data:${file.name}`
      reading.push(this)
    }
  }
  vi.stubGlobal('FileReader', FakeReader)
  const finishReading = () => reading.splice(0).forEach((reader) => defined(reader.onload, 'onload')())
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
    const tile = (token: string) => fake<HTMLElement>({ closest: () => ({ dataset: { uploadToken: token } }) })
    const select = (files: object[]) => status.receive(event('kxed:upload.selected', { field: 'field:cover', files }))
    // 选中的每个文件一条，大小排成文字；只有图片有预览地址。
    select([
      { name: 'a.png', type: 'image/png', size: 2048 },
      { name: 'b.pdf', type: 'application/pdf', size: 3 * 1024 * 1024 },
    ])
    finishReading()
    expect(status.items.map((item) => [item.name, item.size, item.url])).toStrictEqual([
      ['a.png', '2.0 KB', 'data:a.png'],
      ['b.pdf', '3.0 MB', ''],
    ])
    expect(status.hasItems).toBe(true)

    // 传输失败：文件行留着，移除后清掉。
    status.receive(event('kxed:upload.failed', { field: 'field:cover', message: 'storage is down' }))
    expect([status.failed, status.errorMessage, status.items.length]).toStrictEqual([true, 'storage is down', 2])
    status.dismiss()
    expect([status.failed, status.hasItems]).toStrictEqual([false, false])

    // 上传成功：预览地址交给同序的 token，同一 token 再传一次时换成新地址。
    select([{ name: 'c.png', type: 'image/png', size: 10 }])
    finishReading()
    status.receive(event('kxed:upload.completed', { field: 'field:cover', files: [{ token: 'covers/1' }] }))
    expect([status.hasItems, status.freshUrl(tile('covers/1')), status.freshUrl(tile('covers/2'))]).toStrictEqual([false, 'data:c.png', null])
    // 上传比本地读取先完成时，读完再补上。
    select([{ name: 'd.png', type: 'image/png', size: 10 }])
    status.receive(event('kxed:upload.completed', { field: 'field:cover', files: [{ token: 'covers/1' }] }))
    finishReading()
    expect(status.freshUrl(tile('covers/1'))).toBe('data:d.png')

    // 选中即被拒：之前留下的行不再对应，一并清掉，也不给重试。
    select([{ name: 'e.png', type: 'image/png', size: 10 }])
    status.receive(event('kxed:upload.failed', { field: 'field:cover', reason: 'too_large' }))
    expect([status.failed, status.retryable, status.hasItems]).toStrictEqual([true, false, false])
    expect(status.errorMessage).toBe('File is too large')

    status.receive(event('kxed:upload.failed', { field: 'field:cover', reason: 'unsupported' }))
    expect(status.errorMessage).toBe('Unsupported file type')

    status.receive(event('kxed:upload.failed', { field: 'field:cover', reason: 'too_many' }))
    expect(status.errorMessage).toBe('Too many files selected')
  } finally {
    vi.unstubAllGlobals()
  }
})

it('上传中再次 change 不发第二批，并清掉这次选择', () => {
  class FileInput {
    type = 'file'
    value = 'b.txt'
    files = [fake<File>({ name: 'b.txt', type: 'text/plain', size: 1 })]
    dataset = { livecellUpload: 'field:doc' }
    accept = ''
    multiple = false
    busy = true
    closest() {
      return { hasAttribute: (name: string) => this.busy && name === 'data-uploading' }
    }
  }
  vi.stubGlobal('HTMLInputElement', FileInput)
  vi.stubGlobal('document', { addEventListener: () => {} })
  try {
    const upload = vi.fn<() => Promise<void>>(async () => {})
    let change: KxedDirectiveHandler | undefined
    uploadPlugin.setup(
      fake<KxedBrowser>({
        request: { upload },
        directive: (_name: string, _events: string[], handler: KxedDirectiveHandler) => {
          change = handler
          return () => {}
        },
      }),
    )
    const input = new FileInput()
    const pick = () => defined(change, 'change')(fake<HTMLElement>(input), fake<Event>({}), '')
    pick()
    expect([upload.mock.calls.length, input.value]).toStrictEqual([0, ''])
    input.busy = false
    pick()
    expect(upload.mock.calls.length).toBe(1)
  } finally {
    vi.unstubAllGlobals()
  }
})

it('UploadTransport 指定 uploadUrl 时把 FormData 发到该地址，指定 presignUrl 时走预签名直传', async () => {
  const sent: FakeXhr[] = []
  const at = (index: number) => defined(sent[index], '上传请求')
  vi.stubGlobal('document', {
    querySelector: () => ({
      dataset: {
        livecellEndpoint: '/_livecell',
        livecellPage: 'page-1',
        livecellConnection: 'conn-1',
        livecellCsrf: 'csrf-1',
        livecellRevision: '1',
      },
    }),
  })
  class FakeFormData {
    entries: { key: string; value: unknown; filename?: string }[] = []

    append(key: string, value: unknown, filename?: string) {
      this.entries.push({ key, value, filename })
    }
  }
  vi.stubGlobal('FormData', FakeFormData)
  vi.stubGlobal(
    'XMLHttpRequest',
    // 发出后自己按地址回应。
    class extends FakeXhr {
      override send(body?: unknown) {
        super.send(body)
        sent.push(this)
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
    },
  )
  try {
    const transport = new UploadTransport()
    const file = fake<File>({ name: 'm.png', type: 'image/png', size: 12 })
    const multipart = await transport.upload('field:doc', file, undefined, () => {}, false, { uploadUrl: '/api/multipart' })
    expect(multipart.token).toBe('uploads/m.png')
    expect(at(0).url).toBe('/api/multipart')
    expect(at(0).headers['Content-Type']).toBe(undefined)
    const form = at(0).body as FakeFormData
    expect(form.entries[0]?.key).toBe('field')
    expect(form.entries[1]?.key).toBe('file')

    const presigned = await transport.upload('field:cover', file, undefined, () => {}, true, { presignUrl: '/api/presign' })
    expect(presigned.token).toBe('uploads/p.png')
    expect(at(1).url).toBe('/api/presign')
    expect(at(2).method).toBe('PUT')
    expect(at(2).url).toBe('https://storage.test/put/1')
  } finally {
    vi.unstubAllGlobals()
  }
})

it('UploadTransport 应用给的 /upload 开头地址原样发出，只有内置端点拼 Livecell 端点', async () => {
  const sent: FakeXhr[] = []
  vi.stubGlobal('document', {
    querySelector: () => ({ dataset: { livecellEndpoint: '/_livecell', livecellPage: 'page-1', livecellConnection: 'conn-1', livecellCsrf: 'csrf-1' } }),
  })
  vi.stubGlobal(
    'FormData',
    class {
      append() {}
    },
  )
  vi.stubGlobal(
    'XMLHttpRequest',
    class extends FakeXhr {
      override send(body?: unknown) {
        super.send(body)
        sent.push(this)
        queueMicrotask(() => {
          this.status = 200
          // 同一份回应兼作直传授权与上传结果。
          this.responseText = JSON.stringify({ url: 'https://storage.test/put/1', token: 't', name: 'm.png', content_type: 'image/png', size: 12, complete_url: this.url === '/uploads/presign' ? '/uploads/complete' : undefined })
          this.listeners.load?.()
        })
      }
    },
  )
  try {
    const transport = new UploadTransport()
    const file = fake<File>({ name: 'm.png', type: 'image/png', size: 12 })
    await transport.upload('field:doc', file, undefined, () => {}, false, { uploadUrl: '/uploads/media' })
    await transport.upload('field:cover', file, undefined, () => {}, true, { presignUrl: '/uploads/presign' })
    await transport.upload('field:doc', file, undefined, () => {})
    expect(sent.map((request) => request.url)).toStrictEqual(['/uploads/media', '/uploads/presign', 'https://storage.test/put/1', '/uploads/complete', '/_livecell/upload'])
  } finally {
    vi.unstubAllGlobals()
  }
})
