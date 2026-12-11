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
      appendChild(element) {
        appended.push(element)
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
  initial.setAttribute('data-kxed-asset', 'style:file:existing')
  const appended = browser([initial])
  const registry = new KxedAssetRegistry()

  await registry.install(
    [
      { kind: 'script', key: 'script:file:app', source: { kind: 'file', url: 'assets/0123456789abcdef/js/app.js' }, defer: true, module: false, order: 'application' },
      { kind: 'style', key: 'style:file:existing', source: { kind: 'file', url: 'assets/0123456789abcdef/css/old.css' } },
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

test('inline asset sources fail closed because the page CSP only allows same-origin scripts', async () => {
  const appended = browser()
  const registry = new KxedAssetRegistry()
  for (const asset of [
    { kind: 'script', key: 'script:inline:module', source: { kind: 'inline', content: 'export {}' }, defer: false, module: true, order: 'application' },
    { kind: 'style', key: 'style:inline:page', source: { kind: 'inline', content: '.page{}' } },
  ]) {
    await assert.rejects(() => registry.install([asset], '/_livecell'), /Invalid Livecell asset source/)
  }
  assert.equal(appended.length, 0)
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
  await assert.rejects(() => late.install([{ kind: 'script', key: 'script:file:plugin', source: { kind: 'file', url: 'assets/0123456789abcdef/js/plugin.js' }, defer: true, module: false, order: 'before_alpine' }], '/_livecell'), /after Alpine started/)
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

test('scripts in the same order group are inserted in parallel with async=false and awaited together', async () => {
  const appended = []
  globalThis.window = { location: { href: 'https://example.test/page' } }
  globalThis.document = {
    createElement: (name) => new FakeAssetElement(name),
    head: {
      querySelectorAll: () => [],
      appendChild(element) {
        appended.push(element)
      },
    },
  }

  const registry = new KxedAssetRegistry()
  let settled = false
  const installing = registry
    .install(
      [
        { kind: 'script', key: 'script:file:pre1', source: { kind: 'file', url: 'assets/0123456789abcdef/js/pre1.js' }, defer: false, module: false, order: 'before_alpine' },
        { kind: 'script', key: 'script:file:pre2', source: { kind: 'file', url: 'assets/0123456789abcdef/js/pre2.js' }, defer: false, module: false, order: 'before_alpine' },
        { kind: 'script', key: 'script:file:app1', source: { kind: 'file', url: 'assets/0123456789abcdef/js/app1.js' }, defer: true, module: false, order: 'application' },
        { kind: 'script', key: 'script:file:app2', source: { kind: 'file', url: 'assets/0123456789abcdef/js/app2.js' }, defer: true, module: false, order: 'application' },
        { kind: 'script', key: 'script:file:app1', source: { kind: 'file', url: 'assets/0123456789abcdef/js/app1.js' }, defer: true, module: false, order: 'application' },
      ],
      '/_livecell',
    )
    .then(() => {
      settled = true
    })

  // First order group (before_alpine) inserts both scripts immediately in parallel before either loads.
  assert.deepEqual(
    appended.map((el) => [el.getAttribute('data-kxed-asset'), el.async]),
    [
      ['script:file:pre1', false],
      ['script:file:pre2', false],
    ],
  )
  assert.equal(settled, false)

  // Finishing only pre1 must not start the next order group yet.
  appended[0].listeners.get('load')()
  await Promise.resolve()
  assert.equal(appended.length, 2)

  // Finishing pre2 releases the application order group, which inserts app1 and app2 in parallel (deduping app1).
  appended[1].listeners.get('load')()
  await vi.waitFor(() => assert.equal(appended.length, 4))
  assert.deepEqual(
    appended.map((el) => [el.getAttribute('data-kxed-asset'), el.async]),
    [
      ['script:file:pre1', false],
      ['script:file:pre2', false],
      ['script:file:app1', false],
      ['script:file:app2', false],
    ],
  )
  assert.equal(settled, false)

  // Load out-of-order (app2 then app1); install resolves once all in batch finish.
  appended[3].listeners.get('load')()
  await Promise.resolve()
  assert.equal(settled, false)
  appended[2].listeners.get('load')()
  await installing
  assert.equal(settled, true)
})
