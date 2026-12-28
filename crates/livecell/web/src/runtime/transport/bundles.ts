import { assetRegistry, ASSET_LOAD_TIMEOUT_MS, bundleHash, isComponentBundle } from './asset-registry'

export async function ensureBundle(name: string) {
  const root = document.querySelector('[data-livecell-endpoint]')
  const file = `kxed-${name}.js`
  const endpoint = root?.getAttribute('data-livecell-endpoint')
  const hash = bundleHash(name)
  if (!endpoint || !hash) throw new Error(`Missing Livecell ${name} script`)
  const url = `assets/${hash}/${file}`
  const key = `script:file:assets/${file}:${hash}`
  const script = document.head.querySelector(`script[data-kxed-asset="${key}"]`)
  if (script && !script.hasAttribute('data-kxed-ready') && document.readyState !== 'complete') {
    await new Promise<void>((resolve) => {
      const done = () => {
        clearTimeout(timeout)
        window.removeEventListener('load', done)
        script.removeEventListener('load', done)
        script.removeEventListener('error', done)
        resolve()
      }
      const timeout = setTimeout(done, ASSET_LOAD_TIMEOUT_MS)
      script.addEventListener('load', done, { once: true })
      script.addEventListener('error', done, { once: true })
      window.addEventListener('load', done, { once: true })
    })
  }
  const order = isComponentBundle(name) ? 'before_alpine' : 'application'
  await assetRegistry.install([{ kind: 'script', source: { kind: 'file', url }, key, defer: true, module: false, order }], endpoint)
}
