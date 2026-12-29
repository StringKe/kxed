import { afterEach, expect, it, vi } from 'vite-plus/test'
import { KxedRequests, type KxedRequestHost } from '../requests'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

interface UploadEvent {
  type: string
  detail: unknown
}

interface Sent {
  field: string
  name: string
  signal: AbortSignal
  direct: boolean
  endpoints: { presignUrl?: string }
}

afterEach(() => {
  vi.unstubAllGlobals()
})

const file = (name: string) => fake<File>({ name, type: 'image/png', size: 1 })
const stored = (name: string) => ({ token: 'stored/' + name, name, content_type: 'image/png', size: 1 })
const gone = () => Object.assign(new Error('page gone'), { name: 'LivecellUploadGoneError' })

// transport 是离开浏览器的那一层，用脚本化的结果代替；其余走真实的请求门面与事件。
function setup(outcomes: (ReturnType<typeof stored> | Error)[], remount = async () => true) {
  const events: UploadEvent[] = []
  const sent: Sent[] = []
  const dispatched: unknown[] = []
  vi.stubGlobal(
    'CustomEvent',
    class {
      type: string
      detail: unknown
      constructor(type: string, options: { detail?: unknown } = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  const transport = {
    stop() {},
    async upload(field: string, entry: File, signal: AbortSignal, progress: (state: object) => void, direct: boolean, endpoints: Sent['endpoints']) {
      sent.push({ field, name: entry.name, signal, direct, endpoints })
      progress({ field, percent: 50 })
      const result = outcomes.shift()
      if (result instanceof Error) throw result
      return result
    },
  }
  vi.stubGlobal('document', { querySelector: () => null })
  vi.stubGlobal('window', { dispatchEvent: (event: UploadEvent) => (events.push(event), true), Kxed: { createUploadTransport: () => transport } })
  const host = fake<KxedRequestHost>({
    capabilities: async () => ({ protocol: 1, transport: ['post'] }),
    currentPage: () => 'page-a',
    dispatch: async (request: unknown) => (dispatched.push(request), { value: null, returns: [], revision: 1 }),
    remount,
  })
  const uploads = () => events.filter((event) => event.type.startsWith('kxed:upload.'))
  return { requests: new KxedRequests(host, new KxedHooks()), sent, dispatched, uploads }
}

it('uploadOnly 返回签发的文件，不写任何字段', async () => {
  const { requests, sent, dispatched, uploads } = setup([stored('a.png'), stored('b.png')])
  const { signal } = new AbortController()
  const files = await requests.uploadOnly('editor-images', [file('a.png'), file('b.png')], { signal, direct: true, presignUrl: '/presign' })
  expect(files).toStrictEqual([stored('a.png'), stored('b.png')])
  expect(dispatched).toStrictEqual([])
  expect(sent.map(({ field, name, direct, endpoints }) => [field, name, direct, endpoints.presignUrl])).toStrictEqual([
    ['editor-images', 'a.png', true, '/presign'],
    ['editor-images', 'b.png', true, '/presign'],
  ])
  expect(sent[0]?.signal).toBe(signal)
  expect(uploads().map((event) => event.type)).toStrictEqual(['kxed:upload.started', 'kxed:upload.progress', 'kxed:upload.progress', 'kxed:upload.completed'])
  expect(uploads().at(-1)?.detail).toStrictEqual({ field: 'editor-images', files: [stored('a.png'), stored('b.png')] })
})

it('uploadOnly 在第一次失败处停止，上报服务端消息且仍不写字段', async () => {
  const rejected = Object.assign(new Error('rejected'), { rejection: 'too large' })
  const { requests, sent, dispatched, uploads } = setup([stored('a.png'), rejected])
  await expect(requests.uploadOnly('editor-images', [file('a.png'), file('b.png'), file('c.png')])).rejects.toStrictEqual(rejected)
  expect(sent.length).toBe(2)
  expect(dispatched).toStrictEqual([])
  const failed = defined(uploads().at(-1), '最后一个上传事件')
  expect(failed.type).toBe('kxed:upload.failed')
  expect(failed.detail).toStrictEqual({ field: 'editor-images', error: rejected, message: 'too large', files: [stored('a.png')], committed: false, commitError: null })
})

it('页面重挂载后 uploadOnly 重试一次', async () => {
  let remounts = 0
  const remount = async () => {
    remounts += 1
    return true
  }
  const recovered = setup([gone(), stored('a.png')], remount)
  expect(await recovered.requests.uploadOnly('editor-images', [file('a.png')])).toStrictEqual([stored('a.png')])
  expect(remounts).toBe(1)

  const lost = setup([gone(), gone(), stored('a.png')], remount)
  await expect(lost.requests.uploadOnly('editor-images', [file('a.png')])).rejects.toThrow(/page gone/)
  expect(lost.sent.length).toBe(2)
  expect(remounts).toBe(2)
})

it('uploadOnly 要求指定目标字段并至少一个文件', async () => {
  const { requests, sent } = setup([])
  await expect(requests.uploadOnly('', [file('a.png')])).rejects.toThrow(/field is required/)
  await expect(requests.uploadOnly('editor-images', [])).rejects.toThrow(/at least one file/)
  expect(sent.length).toBe(0)
})
