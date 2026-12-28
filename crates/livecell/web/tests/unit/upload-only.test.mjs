import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { KxedRequests } from '../../src/client/requests.ts'
import { KxedHooks } from '../../src/extensions/hooks.ts'

afterEach(() => {
  vi.unstubAllGlobals()
})

const file = (name) => ({ name, type: 'image/png', size: 1 })
const stored = (name) => ({ token: 'stored/' + name, name, content_type: 'image/png', size: 1 })
const gone = () => Object.assign(new Error('page gone'), { name: 'LivecellUploadGoneError' })

// transport 是离开浏览器的那一层，用脚本化的结果代替；其余走真实的请求门面与事件。
function setup(outcomes, remount = async () => true) {
  const events = []
  const sent = []
  const dispatched = []
  vi.stubGlobal(
    'CustomEvent',
    class {
      constructor(type, options = {}) {
        this.type = type
        this.detail = options.detail
      }
    },
  )
  const transport = {
    stop() {},
    async upload(field, entry, signal, progress, direct, endpoints) {
      sent.push({ field, name: entry.name, signal, direct, endpoints })
      progress({ field, percent: 50 })
      const result = outcomes.shift()
      if (result instanceof Error) throw result
      return result
    },
  }
  vi.stubGlobal('document', { querySelector: () => null })
  vi.stubGlobal('window', { dispatchEvent: (event) => (events.push(event), true), Kxed: { createUploadTransport: () => transport } })
  const host = { capabilities: async () => ({ protocol: 1, transport: ['post'] }), currentPage: () => 'page-a', dispatch: async (request) => (dispatched.push(request), { value: null, returns: [], revision: 1 }), remount }
  const uploads = () => events.filter((event) => event.type.startsWith('kxed:upload.'))
  return { requests: new KxedRequests(host, new KxedHooks()), sent, dispatched, uploads }
}

test('uploadOnly returns the issued files and writes no field', async () => {
  const { requests, sent, dispatched, uploads } = setup([stored('a.png'), stored('b.png')])
  const { signal } = new AbortController()
  const files = await requests.uploadOnly('editor-images', [file('a.png'), file('b.png')], { signal, direct: true, presignUrl: '/presign' })
  assert.deepEqual(files, [stored('a.png'), stored('b.png')])
  assert.deepEqual(dispatched, [])
  assert.deepEqual(
    sent.map(({ field, name, direct, endpoints }) => [field, name, direct, endpoints.presignUrl]),
    [
      ['editor-images', 'a.png', true, '/presign'],
      ['editor-images', 'b.png', true, '/presign'],
    ],
  )
  assert.equal(sent[0].signal, signal)
  assert.deepEqual(
    uploads().map((event) => event.type),
    ['kxed:upload.started', 'kxed:upload.progress', 'kxed:upload.progress', 'kxed:upload.completed'],
  )
  assert.deepEqual(uploads().at(-1).detail, { field: 'editor-images', files: [stored('a.png'), stored('b.png')] })
})

test('uploadOnly stops at the first failure, reports the server message and still writes no field', async () => {
  const rejected = Object.assign(new Error('rejected'), { rejection: 'too large' })
  const { requests, sent, dispatched, uploads } = setup([stored('a.png'), rejected])
  await assert.rejects(requests.uploadOnly('editor-images', [file('a.png'), file('b.png'), file('c.png')]), rejected)
  assert.equal(sent.length, 2)
  assert.deepEqual(dispatched, [])
  const failed = uploads().at(-1)
  assert.equal(failed.type, 'kxed:upload.failed')
  assert.deepEqual(failed.detail, { field: 'editor-images', error: rejected, message: 'too large', files: [stored('a.png')], committed: false, commitError: null })
})

test('uploadOnly retries once after the page is remounted', async () => {
  let remounts = 0
  const remount = async () => {
    remounts += 1
    return true
  }
  const recovered = setup([gone(), stored('a.png')], remount)
  assert.deepEqual(await recovered.requests.uploadOnly('editor-images', [file('a.png')]), [stored('a.png')])
  assert.equal(remounts, 1)

  const lost = setup([gone(), gone(), stored('a.png')], remount)
  await assert.rejects(lost.requests.uploadOnly('editor-images', [file('a.png')]), /page gone/)
  assert.equal(lost.sent.length, 2)
  assert.equal(remounts, 2)
})

test('uploadOnly requires a target and a file', async () => {
  const { requests, sent } = setup([])
  await assert.rejects(requests.uploadOnly('', [file('a.png')]), /field is required/)
  await assert.rejects(requests.uploadOnly('editor-images', []), /at least one file/)
  assert.equal(sent.length, 0)
})
