import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { KxedAssetRegistry } from '../assets/registry.ts'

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

function browser(initial = [], fail = false) {
  const appended = []
  globalThis.window = { Alpine: {}, location: { href: 'https://example.test/page' } }
  globalThis.document = {
    createElement: (name) => new FakeAssetElement(name),
    head: {
      querySelectorAll: () => initial,
      appendChild(element) {
        appended.push(element)
        const event = fail ? 'error' : 'load'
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

test('asset registry rejects failed loads and late Alpine bootstrap scripts', async () => {
  let appended = browser([], true)
  const failed = new KxedAssetRegistry()
  await assert.rejects(() => failed.install([{ kind: 'style', key: 'style:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.css' } }], '/_livecell'), /failed to load/)
  assert.equal(appended[0].removed, true)

  appended = browser([], true)
  const failedScript = new KxedAssetRegistry()
  await assert.rejects(() => failedScript.install([{ kind: 'script', key: 'script:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.js' }, defer: true, module: false, order: 'application' }], '/_livecell'), /failed to load/)
  assert.equal(appended[0].removed, true)

  appended = browser()
  const late = new KxedAssetRegistry()
  await assert.rejects(() => late.install([{ kind: 'script', key: 'script:inline:plugin', source: { kind: 'inline', content: 'window.plugin = true' }, defer: true, module: false, order: 'before_alpine' }], '/_livecell'), /after Alpine started/)
  assert.equal(appended.length, 0)
})
