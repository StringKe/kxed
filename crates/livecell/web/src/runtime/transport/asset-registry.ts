import type { WireAsset, WireAssetSource } from '#runtime/protocol/index'

const SCRIPT_ORDER = { before_alpine: 1, alpine: 2, application: 3 } as const
export const ASSET_LOAD_TIMEOUT_MS = 10_000

/** 一个组件脚本包的声明，由打包入口经 `bootstrap()` 传入；runtime 据此补装脚本，自己不认识具体组件。 */
export interface ComponentBundleDeclaration {
  name: string
  /** 匹配 `x-data` 里由这个包注册的组件。 */
  components: RegExp
  /** 不带 `x-data`、靠包里的插件接管的控件。 */
  widgets?: string
  /** 提交前要由 `syncCarriers` 写回隐藏字段的控件。 */
  carriers?: string
  /** 取包执行后挂上的写回函数；还取不到说明包没有就绪。 */
  syncCarriers?: () => ((scope: Element) => void) | undefined
}

export let componentBundles: readonly ComponentBundleDeclaration[] = []

export function declareComponentBundles(bundles: readonly ComponentBundleDeclaration[]) {
  componentBundles = bundles
}

export function bundleHash(name: string) {
  const manifest = document.querySelector?.('[data-livecell-bundles]')?.getAttribute('data-livecell-bundles')
  const hash = manifest
    ?.split(' ')
    .find((entry) => entry.startsWith(name + ':'))
    ?.slice(name.length + 1)
  return hash && /^[a-f0-9]{16}$/.test(hash) ? hash : undefined
}

function componentBundleMatch(key: string) {
  const match = /^script:file:assets\/kxed-([a-z-]+)\.js:([0-9a-f]{16})$/.exec(key)
  return match && isComponentBundle(match[1]) ? match : null
}

function extension(key: string) {
  const match = /^script:file:assets\/kxed-([a-z-]+)\.js:([0-9a-f]{16})$/.exec(key)
  return match && match[2] === bundleHash(match[1]) ? match : null
}

export class KxedAssetRegistry {
  private readonly known = new Set<string>()
  private readonly pending = new Map<string, Promise<void>>()
  private seeded = false

  async install(value: unknown, endpoint: string) {
    const assets = validateAssets(value)
    this.seed()
    const seenStyles = new Set<string>()
    const pendingStyles: Promise<void>[] = []
    for (const asset of assets) {
      if (asset.kind !== 'style' || this.known.has(asset.key) || seenStyles.has(asset.key)) continue
      seenStyles.add(asset.key)
      pendingStyles.push(this.installOne(asset, endpoint))
    }
    if (pendingStyles.length > 0) await Promise.all(pendingStyles)
    for (const order of ['before_alpine', 'alpine', 'application'] as const) {
      const seenScripts = new Set<string>()
      const batch: Extract<WireAsset, { kind: 'script' }>[] = []
      for (const asset of assets) {
        if (asset.kind !== 'script' || asset.order !== order || this.known.has(asset.key) || seenScripts.has(asset.key)) continue
        if (this.hasLoadedComponentBundle(asset.key)) {
          this.known.add(asset.key)
          continue
        }
        seenScripts.add(asset.key)
        if (window.Alpine && !canInstallAfterAlpine(asset)) throw new Error(`Livecell cannot install ${asset.order} script after Alpine started`)
        batch.push(asset)
      }
      if (batch.length > 0) await Promise.all(batch.map((asset) => this.installOne(asset, endpoint)))
    }
  }

  private seed() {
    if (this.seeded) return
    this.seeded = true
    const nodes = document.head?.querySelectorAll('[data-kxed-asset]') || []
    for (let index = 0; index < nodes.length; index += 1) {
      const key = nodes[index].getAttribute('data-kxed-asset')
      if (key && (!extension(key) || nodes[index].getAttribute('data-kxed-ready'))) this.known.add(key)
      const bundled = nodes[index].getAttribute('data-kxed-bundle')
      if (bundled) {
        for (const item of bundled.split(/\s+/)) if (item) this.known.add(item)
      }
    }
  }

  private hasLoadedComponentBundle(key: string) {
    const match = componentBundleMatch(key)
    if (!match) return false
    const prefix = `script:file:assets/kxed-${match[1]}.js:`
    for (const item of this.known) if (item.startsWith(prefix)) return true
    return Boolean(document.head?.querySelector?.(`script[data-kxed-asset^="${prefix}"][data-kxed-ready]`))
  }

  private installOne(asset: WireAsset, endpoint: string) {
    const current = this.pending.get(asset.key)
    if (current) return current
    const load = this.load(asset, endpoint)
    this.pending.set(asset.key, load)
    const clear = () => this.pending.delete(asset.key)
    load.then(clear, clear)
    return load
  }

  private async load(asset: WireAsset, endpoint: string) {
    if (!document.head) throw new Error('Missing document head for Livecell assets')
    if (asset.kind === 'style') await this.installStyle(asset, endpoint)
    else await this.installScript(asset, endpoint)
    this.known.add(asset.key)
  }

  private installStyle(asset: Extract<WireAsset, { kind: 'style' }>, endpoint: string) {
    const element = document.createElement('link')
    element.rel = 'stylesheet'
    element.href = sourceUrl(asset.source, endpoint)
    mark(element, asset.key)
    return appendExternal(element, asset.key)
  }

  private installScript(asset: Extract<WireAsset, { kind: 'script' }>, endpoint: string) {
    if (extension(asset.key) && document.head.querySelector?.(`script[data-kxed-asset="${asset.key}"][data-kxed-ready]`)) return
    const element = document.createElement('script')
    mark(element, asset.key)
    element.setAttribute('data-kxed-asset-order', asset.order)
    element.defer = asset.defer
    element.async = false
    if (asset.module) element.type = 'module'
    element.src = sourceUrl(asset.source, endpoint)
    return appendExternal(element, asset.key)
  }
}

// CDN 停滞时 load 与 error 都可能永不出现，截止时间让串行响应链按失败继续。
function appendExternal(element: HTMLLinkElement | HTMLScriptElement, key: string) {
  return new Promise<void>((resolve, reject) => {
    let settled = false
    const settle = (loaded: boolean) => {
      if (settled) return
      settled = true
      clearTimeout(deadline)
      if (loaded) return resolve()
      element.remove()
      reject(new Error(`Livecell asset failed to load: ${key}`))
    }
    const deadline = setTimeout(() => settle(false), ASSET_LOAD_TIMEOUT_MS)
    element.addEventListener('load', () => settle(!extension(key) || !!element.getAttribute('data-kxed-ready')), { once: true })
    element.addEventListener('error', () => settle(false), { once: true })
    document.head.appendChild(element)
  })
}

export function isComponentBundle(name: string) {
  return componentBundles.some((bundle) => bundle.name === name)
}

function canInstallAfterAlpine(asset: Extract<WireAsset, { kind: 'script' }>) {
  const match = componentBundleMatch(asset.key)
  if (!match) return asset.order === 'application'
  return asset.order === 'before_alpine' && asset.source.kind === 'file' && asset.source.url === `assets/${match[2]}/kxed-${match[1]}.js` && asset.defer && !asset.module
}

function mark(element: HTMLElement, key: string) {
  element.setAttribute('data-kxed-asset', key)
}

function sourceUrl(source: WireAssetSource, endpoint: string) {
  if (source.kind === 'remote') {
    const url = new URL(source.url, window.location.href)
    if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error('Livecell remote asset URL must use HTTP or HTTPS')
    return url.href
  }
  const base = new URL(endpoint.replace(/\/$/, '') + '/', window.location.href)
  return new URL(source.url, base).href
}

function validateAssets(value: unknown): WireAsset[] {
  if (!Array.isArray(value)) throw new Error('Invalid Livecell assets')
  return value.map((asset) => {
    if (!asset || typeof asset !== 'object') throw new Error('Invalid Livecell asset')
    const candidate = asset as Record<string, unknown>
    if ((candidate.kind !== 'style' && candidate.kind !== 'script') || typeof candidate.key !== 'string' || !candidate.key) throw new Error('Invalid Livecell asset descriptor')
    validateSource(candidate.source)
    if (candidate.kind === 'script' && (typeof candidate.defer !== 'boolean' || typeof candidate.module !== 'boolean' || !Object.prototype.hasOwnProperty.call(SCRIPT_ORDER, String(candidate.order)))) throw new Error('Invalid Livecell script descriptor')
    return candidate as unknown as WireAsset
  })
}

function validateSource(value: unknown) {
  if (!value || typeof value !== 'object') throw new Error('Invalid Livecell asset source')
  const source = value as Record<string, unknown>
  if (source.kind === 'remote' && typeof source.url === 'string' && source.url) return
  if (source.kind === 'file' && typeof source.url === 'string' && /^assets\/[0-9a-f]{16}\/.+/.test(source.url)) return
  throw new Error('Invalid Livecell asset source')
}

export const assetRegistry = new KxedAssetRegistry()
