import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { ASSET_LOAD_TIMEOUT_MS, KxedAssetRegistry } from '../assets/registry.ts'

class FakeAssetElement {
  constructor(tagName) {
    this.tagName = tagName
    this.attributes = new Map()
    this.listeners = new Map()
    this.removed = false
  }

  setAttribute(name, value) {
    this.attributes.set(name, value)
  }

  getAttribute(name) {
    return this.attributes.get(name) || null
  }

  addEventListener(name, handler) {
    this.listeners.set(name, handler)
  }

  remove() {
    this.removed = true
  }
}

function browser(initial = [], outcome = 'load') {
  const appended = []
  globalThis.window = { Alpine: {}, location: { href: 'https://example.test/page' } }
  globalThis.document = {
    createElement: (name) => new FakeAssetElement(name),
    head: {
      querySelectorAll: () => initial,
      // HTML 标准只对外部文件派发 load/error：inline 脚本（含 module）执行后没有任何事件。
      appendChild(element) {
        appended.push(element)
        if (!element.src && !element.href) return
        if (outcome === 'stall') return
        const event = outcome === 'error' ? 'error' : 'load'
        queueMicrotask(() => element.listeners.get(event)?.())
      },
    },
  }
  return appended
}

test('asset registry reuses initial head keys and installs styles before application scripts', async () => {
  const initial = new FakeAssetElement('style')
  initial.setAttribute('data-kxed-asset', 'style:inline:existing')
  const appended = browser([initial])
  const registry = new KxedAssetRegistry()

  await registry.install(
    [
      { kind: 'script', key: 'script:inline:app', source: { kind: 'inline', content: 'window.app = true' }, defer: true, module: false, order: 'application' },
      { kind: 'style', key: 'style:inline:existing', source: { kind: 'inline', content: '.old{}' } },
      { kind: 'style', key: 'style:file:new', source: { kind: 'file', url: 'assets/0123456789abcdef/css/page.css' } },
    ],
    '/custom-livecell',
  )

  assert.deepEqual(
    appended.map((element) => element.tagName),
    ['link', 'script'],
  )
  assert.equal(appended[0].href, 'https://example.test/custom-livecell/assets/0123456789abcdef/css/page.css')
  assert.equal(appended[1].getAttribute('data-kxed-asset-order'), 'application')
  assert.equal(appended[1].defer, true)
  assert.equal(appended[1].async, false)
})

test('inline module scripts install without waiting for a load event the platform never fires', async () => {
  const appended = browser()
  const registry = new KxedAssetRegistry()
  const install = registry.install(
    [
      { kind: 'script', key: 'script:inline:module', source: { kind: 'inline', content: 'export {}' }, defer: false, module: true, order: 'application' },
      { kind: 'script', key: 'script:file:after', source: { kind: 'file', url: 'assets/0123456789abcdef/js/after.js' }, defer: false, module: false, order: 'application' },
    ],
    '/_livecell',
  )
  const stalled = new Promise((resolve) => setTimeout(() => resolve('stalled'), 50))
  assert.equal(await Promise.race([install.then(() => 'installed'), stalled]), 'installed')
  assert.deepEqual(
    appended.map((element) => [element.type, element.textContent || element.src]),
    [
      ['module', 'export {}'],
      [undefined, 'https://example.test/_livecell/assets/0123456789abcdef/js/after.js'],
    ],
  )
})

test('asset registry rejects failed loads and late Alpine bootstrap scripts', async () => {
  let appended = browser([], 'error')
  const failed = new KxedAssetRegistry()
  await assert.rejects(() => failed.install([{ kind: 'style', key: 'style:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.css' } }], '/_livecell'), /failed to load/)
  assert.equal(appended[0].removed, true)

  appended = browser([], 'error')
  const failedScript = new KxedAssetRegistry()
  await assert.rejects(() => failedScript.install([{ kind: 'script', key: 'script:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.js' }, defer: true, module: false, order: 'application' }], '/_livecell'), /failed to load/)
  assert.equal(appended[0].removed, true)

  appended = browser()
  const late = new KxedAssetRegistry()
  await assert.rejects(() => late.install([{ kind: 'script', key: 'script:inline:plugin', source: { kind: 'inline', content: 'window.plugin = true' }, defer: true, module: false, order: 'before_alpine' }], '/_livecell'), /after Alpine started/)
  assert.equal(appended.length, 0)
})

test('an external asset that never fires load or error fails at the deadline instead of stalling the response chain', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    const appended = browser([], 'stall')
    const registry = new KxedAssetRegistry()
    const asset = { kind: 'script', key: 'script:remote:stalled', source: { kind: 'remote', url: 'https://cdn.example.test/stalled.js' }, defer: true, module: false, order: 'application' }
    let settled = 'pending'
    const install = registry.install([asset], '/_livecell').then(
      () => (settled = 'installed'),
      (error) => (settled = error),
    )
    await vi.advanceTimersByTimeAsync(ASSET_LOAD_TIMEOUT_MS - 1)
    assert.equal(settled, 'pending')
    await vi.advanceTimersByTimeAsync(1)
    await install
    assert.match(settled.message, /failed to load: script:remote:stalled/)
    assert.equal(appended[0].removed, true)

    const retry = assert.rejects(registry.install([asset], '/_livecell'), /failed to load/)
    await vi.advanceTimersByTimeAsync(ASSET_LOAD_TIMEOUT_MS)
    await retry
    assert.equal(appended.length, 2, 'a timed-out key must stay unknown so the next response installs it again')
  } finally {
    vi.useRealTimers()
  }
})
