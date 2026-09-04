import type { WireAsset, WireAssetSource } from '../protocol'

const SCRIPT_ORDER = { before_alpine: 1, alpine: 2, application: 3 } as const

export class KxedAssetRegistry {
  private readonly known = new Set<string>()
  private seeded = false

  async install(value: unknown, endpoint: string) {
    const assets = validateAssets(value)
    this.seed()
    for (const asset of assets) if (asset.kind === 'style') await this.installMissing(asset, endpoint)
    for (const order of ['before_alpine', 'alpine', 'application'] as const) {
      for (const asset of assets) if (asset.kind === 'script' && asset.order === order) await this.installMissing(asset, endpoint)
    }
  }

  private async installMissing(asset: WireAsset, endpoint: string) {
    if (this.known.has(asset.key)) return
    if (asset.kind === 'script' && asset.order !== 'application' && window.Alpine) throw new Error(`Livewire cannot install ${asset.order} script after Alpine started`)
    await this.installOne(asset, endpoint)
  }

  private seed() {
    if (this.seeded) return
    this.seeded = true
    const nodes = document.head?.querySelectorAll('[data-kxed-asset]') || []
    for (let index = 0; index < nodes.length; index += 1) {
      const key = nodes[index].getAttribute('data-kxed-asset')
      if (key) this.known.add(key)
    }
  }

  private async installOne(asset: WireAsset, endpoint: string) {
    if (!document.head) throw new Error('Missing document head for Livewire assets')
    if (asset.kind === 'style') await this.installStyle(asset, endpoint)
    else await this.installScript(asset, endpoint)
    this.known.add(asset.key)
  }

  private installStyle(asset: Extract<WireAsset, { kind: 'style' }>, endpoint: string) {
    if (asset.source.kind === 'inline') {
      const element = document.createElement('style')
      mark(element, asset.key)
      element.setAttribute('data-inline', 'true')
      element.textContent = asset.source.content
      document.head.appendChild(element)
      return Promise.resolve()
    }
    const element = document.createElement('link')
    element.rel = 'stylesheet'
    element.href = sourceUrl(asset.source, endpoint)
    mark(element, asset.key)
    return appendExternal(element, asset.key)
  }

  private installScript(asset: Extract<WireAsset, { kind: 'script' }>, endpoint: string) {
    const element = document.createElement('script')
    mark(element, asset.key)
    element.setAttribute('data-kxed-asset-order', asset.order)
    element.defer = asset.defer
    element.async = false
    if (asset.module) element.type = 'module'
    if (asset.source.kind === 'inline') {
      element.setAttribute('data-inline', 'true')
      element.textContent = asset.source.content
      if (asset.module) return appendExternal(element, asset.key)
      document.head.appendChild(element)
      return Promise.resolve()
    }
    element.src = sourceUrl(asset.source, endpoint)
    return appendExternal(element, asset.key)
  }
}

function appendExternal(element: HTMLLinkElement | HTMLScriptElement, key: string) {
  return new Promise<void>((resolve, reject) => {
    element.addEventListener('load', () => resolve(), { once: true })
    element.addEventListener(
      'error',
      () => {
        element.remove()
        reject(new Error(`Livewire asset failed to load: ${key}`))
      },
      { once: true },
    )
    document.head.appendChild(element)
  })
}

function mark(element: HTMLElement, key: string) {
  element.setAttribute('data-kxed-asset', key)
}

function sourceUrl(source: Exclude<WireAssetSource, { kind: 'inline' }>, endpoint: string) {
  if (source.kind === 'remote') {
    const url = new URL(source.url, window.location.href)
    if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error('Livewire remote asset URL must use HTTP or HTTPS')
    return url.href
  }
  const base = new URL(endpoint.replace(/\/$/, '') + '/', window.location.href)
  return new URL(source.url, base).href
}

function validateAssets(value: unknown): WireAsset[] {
  if (!Array.isArray(value)) throw new Error('Invalid Livewire assets')
  return value.map((asset) => {
    if (!asset || typeof asset !== 'object') throw new Error('Invalid Livewire asset')
    const candidate = asset as Record<string, unknown>
    if ((candidate.kind !== 'style' && candidate.kind !== 'script') || typeof candidate.key !== 'string' || !candidate.key) throw new Error('Invalid Livewire asset descriptor')
    validateSource(candidate.source)
    if (candidate.kind === 'script' && (typeof candidate.defer !== 'boolean' || typeof candidate.module !== 'boolean' || !Object.prototype.hasOwnProperty.call(SCRIPT_ORDER, String(candidate.order)))) throw new Error('Invalid Livewire script descriptor')
    return candidate as unknown as WireAsset
  })
}

function validateSource(value: unknown) {
  if (!value || typeof value !== 'object') throw new Error('Invalid Livewire asset source')
  const source = value as Record<string, unknown>
  if (source.kind === 'inline' && typeof source.content === 'string') return
  if (source.kind === 'remote' && typeof source.url === 'string' && source.url) return
  if (source.kind === 'file' && typeof source.url === 'string' && /^assets\/[0-9a-f]{16}\/.+/.test(source.url)) return
  throw new Error('Invalid Livewire asset source')
}

export const assetRegistry = new KxedAssetRegistry()
