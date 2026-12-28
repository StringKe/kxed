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
      const listening = new AbortController()
      const { signal } = listening
      const done = () => {
        clearTimeout(timeout)
        listening.abort()
        resolve()
      }
      const timeout = setTimeout(done, ASSET_LOAD_TIMEOUT_MS)
      script.addEventListener('load', done, { signal })
      script.addEventListener('error', done, { signal })
      window.addEventListener('load', done, { signal })
    })
  }
  const order = isComponentBundle(name) ? 'before_alpine' : 'application'
  await assetRegistry.install([{ kind: 'script', source: { kind: 'file', url }, key, defer: true, module: false, order }], endpoint)
}
