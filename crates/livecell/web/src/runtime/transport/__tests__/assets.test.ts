import { expect, it, vi } from 'vite-plus/test'
import { ASSET_LOAD_TIMEOUT_MS, declareComponentBundles, KxedAssetRegistry } from '../asset-registry'
import { COMPONENT_BUNDLES } from '../../../entries/component-bundles'
import type { WireAsset } from '#runtime/protocol/index'
import { defined } from '#tests/defined'

type ScriptAsset = Extract<WireAsset, { kind: 'script' }>

declareComponentBundles(COMPONENT_BUNDLES)

class FakeAssetElement {
  tagName: string
  attributes = new Map<string, string>()
  listeners = new Map<string, () => void>()
  removed = false
  href?: string
  src?: string
  defer?: boolean
  async?: boolean

  constructor(tagName: string) {
    this.tagName = tagName
  }

  setAttribute(name: string, value: string) {
    this.attributes.set(name, value)
  }

  getAttribute(name: string) {
    return this.attributes.get(name) ?? null
  }

  addEventListener(name: string, handler: () => void) {
    this.listeners.set(name, handler)
  }

  remove() {
    this.removed = true
  }

  load() {
    defined(this.listeners.get('load'), 'load 监听')()
  }
}

function browser(initial: FakeAssetElement[] = [], outcome: 'load' | 'error' | 'stall' = 'load') {
  const appended: FakeAssetElement[] = []
  vi.stubGlobal('window', { Alpine: {}, location: { href: 'https://example.test/page' } })
  vi.stubGlobal('document', {
    createElement: (name: string) => new FakeAssetElement(name),
    head: {
      querySelectorAll: () => initial,
      appendChild(element: FakeAssetElement) {
        appended.push(element)
        if (outcome === 'stall') return
        const event = outcome === 'error' ? 'error' : 'load'
        queueMicrotask(() => element.listeners.get(event)?.())
      },
    },
  })
  return appended
}

it('head 里已有的资源不重复安装，样式先于 application 脚本插入', async () => {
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

  expect(appended.map((element) => element.tagName)).toStrictEqual(['link', 'script'])
  expect(appended[0].href).toBe('https://example.test/custom-livecell/assets/0123456789abcdef/css/page.css')
  expect(appended[1].getAttribute('data-kxed-asset-order')).toBe('application')
  expect(appended[1].defer).toBe(true)
  expect(appended[1].async).toBe(false)
})

it('内联资源一律报错且不插入：页面 CSP 只放行同源脚本', async () => {
  const appended = browser()
  const registry = new KxedAssetRegistry()
  for (const asset of [
    { kind: 'script', key: 'script:inline:module', source: { kind: 'inline', content: 'export {}' }, defer: false, module: true, order: 'application' },
    { kind: 'style', key: 'style:inline:page', source: { kind: 'inline', content: '.page{}' } },
  ]) {
    await expect(() => registry.install([asset], '/_livecell')).rejects.toThrow(/Invalid Livecell asset source/)
  }
  expect(appended.length).toBe(0)
})

it('资源加载失败时报错并移除元素，Alpine 启动后不再安装 before_alpine 脚本', async () => {
  let appended = browser([], 'error')
  const failed = new KxedAssetRegistry()
  await expect(() => failed.install([{ kind: 'style', key: 'style:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.css' } }], '/_livecell')).rejects.toThrow(/failed to load/)
  expect(appended[0].removed).toBe(true)

  appended = browser([], 'error')
  const failedScript = new KxedAssetRegistry()
  await expect(() => failedScript.install([{ kind: 'script', key: 'script:remote:broken', source: { kind: 'remote', url: 'https://cdn.example.test/broken.js' }, defer: true, module: false, order: 'application' }], '/_livecell')).rejects.toThrow(/failed to load/)
  expect(appended[0].removed).toBe(true)

  appended = browser()
  const late = new KxedAssetRegistry()
  await expect(() => late.install([{ kind: 'script', key: 'script:file:plugin', source: { kind: 'file', url: 'assets/0123456789abcdef/js/plugin.js' }, defer: true, module: false, order: 'before_alpine' }], '/_livecell')).rejects.toThrow(/after Alpine started/)
  expect(appended.length).toBe(0)
})

it('外部资源一直不触发 load 与 error 时到期限报错，不卡住后续响应', async () => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  try {
    const appended = browser([], 'stall')
    const registry = new KxedAssetRegistry()
    const asset = { kind: 'script', key: 'script:remote:stalled', source: { kind: 'remote', url: 'https://cdn.example.test/stalled.js' }, defer: true, module: false, order: 'application' }
    let settled: string | Error = 'pending'
    const install = registry.install([asset], '/_livecell').then(
      () => (settled = 'installed'),
      (error: Error) => (settled = error),
    )
    await vi.advanceTimersByTimeAsync(ASSET_LOAD_TIMEOUT_MS - 1)
    expect(settled).toBe('pending')
    await vi.advanceTimersByTimeAsync(1)
    expect(((await install) as Error).message).toMatch(/failed to load: script:remote:stalled/)
    expect(appended[0].removed).toBe(true)

    const retry = expect(registry.install([asset], '/_livecell')).rejects.toThrow(/failed to load/)
    await vi.advanceTimersByTimeAsync(ASSET_LOAD_TIMEOUT_MS)
    await retry
    expect(appended.length, '超时的资源不能记为已安装，下一次响应要重新安装').toBe(2)
  } finally {
    vi.useRealTimers()
  }
})

it('同一次序组的脚本以 async=false 同时插入，全部加载完才继续下一组', async () => {
  const appended: FakeAssetElement[] = []
  vi.stubGlobal('window', { location: { href: 'https://example.test/page' } })
  vi.stubGlobal('document', {
    createElement: (name: string) => new FakeAssetElement(name),
    head: {
      querySelectorAll: () => [],
      appendChild(element: FakeAssetElement) {
        appended.push(element)
      },
    },
  })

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
  expect(appended.map((el) => [el.getAttribute('data-kxed-asset'), el.async])).toStrictEqual([
    ['script:file:pre1', false],
    ['script:file:pre2', false],
  ])
  expect(settled).toBe(false)

  // Finishing only pre1 must not start the next order group yet.
  appended[0].load()
  await Promise.resolve()
  expect(appended.length).toBe(2)

  // Finishing pre2 releases the application order group, which inserts app1 and app2 in parallel (deduping app1).
  appended[1].load()
  await vi.waitFor(() => expect(appended.length).toBe(4))
  expect(appended.map((el) => [el.getAttribute('data-kxed-asset'), el.async])).toStrictEqual([
    ['script:file:pre1', false],
    ['script:file:pre2', false],
    ['script:file:app1', false],
    ['script:file:app2', false],
  ])
  expect(settled).toBe(false)

  // Load out-of-order (app2 then app1); install resolves once all in batch finish.
  appended[3].load()
  await Promise.resolve()
  expect(settled).toBe(false)
  appended[2].load()
  await installing
  expect(settled).toBe(true)
})

for (const name of ['sdui-components', 'form-widgets']) {
  it(`Alpine 启动后只有编译清单里的 ${name} 能补装，并发调用共用一次重试`, async () => {
    const hash = '0123456789abcdef'
    const key = `script:file:assets/kxed-${name}.js:${hash}`
    const source = { kind: 'file', url: `assets/${hash}/kxed-${name}.js` }
    const asset = { kind: 'script', key, source, defer: true, module: false, order: 'before_alpine' }
    const node = new FakeAssetElement('script')
    node.setAttribute('data-kxed-asset', key)
    const appended = browser([node])
    Object.assign(document, { querySelector: () => ({ getAttribute: () => `${name}:${hash}` }) })
    const registry = new KxedAssetRegistry()
    const install = (extra = {}) => registry.install([{ ...asset, ...extra }], '/custom')
    for (const extra of [{ key: 'script:file:plugin' }, { source: { ...source, url: source.url.replace(hash, '0000000000000000') } }, { source: { ...source, kind: 'remote' } }, { module: true }, { defer: false }, { order: 'alpine' }, { order: 'application' }]) {
      await expect(install(extra)).rejects.toThrow(/after Alpine started/)
    }
    expect(appended.length).toBe(0)
    await expect(install()).rejects.toThrow(/failed to load/)
    expect(appended[0].removed).toBeTruthy()
    const calls = [install(), install()]
    expect(appended.length).toBe(2)
    expect(appended[1].src).toBe('https://example.test/custom/' + source.url)
    expect(appended[1].getAttribute('data-kxed-asset-order')).toBe('before_alpine')
    appended[1].setAttribute('data-kxed-ready', '1')
    await Promise.all(calls)
    await install()
    expect(appended.length).toBe(2)
    node.setAttribute('data-kxed-ready', '1')
    await new KxedAssetRegistry().install([asset], '/custom')
    expect(appended.length).toBe(2)
  })
}

it('Alpine 启动后新构建的组件包只补装一次，application 文件以 before_alpine 次序安装时报错', async () => {
  const appended = browser()
  Object.assign(document, { querySelector: () => ({ getAttribute: () => 'upload:0123456789abcdef sdui-components:0123456789abcdef form-widgets:0123456789abcdef' }) })
  const registry = new KxedAssetRegistry()
  const app = (name: string, order: ScriptAsset['order']): ScriptAsset => ({
    kind: 'script',
    key: `script:file:assets/kxed-${name}.js:1111111111111111`,
    source: { kind: 'file', url: `assets/1111111111111111/kxed-${name}.js` },
    defer: true,
    module: false,
    order,
  })
  // 滚动升级后服务端下发新哈希的组件包要能补装；装过一个版本后，同名的另一个版本不再装。
  for (const name of ['sdui-components', 'form-widgets']) {
    await expect(registry.install([app(name, 'application')], '/custom')).rejects.toThrow(/after Alpine started/)
    await registry.install([app(name, 'before_alpine')], '/custom')
    const next = app(name, 'before_alpine')
    await registry.install([{ ...next, key: next.key.replace('1111111111111111', '2222222222222222') }], '/custom')
  }
  expect(appended.length).toBe(2)
  await expect(registry.install([{ ...app('upload', 'before_alpine'), key: 'script:file:assets/kxed-upload.js:0123456789abcdef', source: { kind: 'file', url: 'assets/0123456789abcdef/kxed-upload.js' } }], '/custom')).rejects.toThrow(/after Alpine started/)
  for (let i = 0; i < 2; i++) await registry.install([app('upload', 'application')], '/custom')
  expect(appended.length).toBe(3)
  await expect(registry.install([{ ...app('upload', 'application'), key: 'script:file:assets/kxed-upload.js:0123456789abcdef', source: { kind: 'file', url: 'assets/0123456789abcdef/kxed-upload.js' } }], '/custom')).rejects.toThrow(/failed to load/)
})
