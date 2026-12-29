const SIMPLE_VAR_RE = /^var\(\s*(--[a-zA-Z0-9_-]+)\s*\)$/
const COMPLEX_COLOR_RE = /\b(?:var|light-dark|color-mix)\s*\(/i

export function detectDarkTheme(mode: string | undefined): boolean {
  if (mode === 'dark') return true
  if (mode === 'light') return false
  const root = document.documentElement
  const attr = root.getAttribute('data-kxed-theme')
  if (attr === 'dark') return true
  if (attr === 'light') return false
  if (root.classList.contains('dark')) return true
  return window.matchMedia('(prefers-color-scheme: dark)').matches
}

function themeCacheKey(mode: string | undefined) {
  const root = document.documentElement
  const attr = root.getAttribute('data-kxed-theme') || ''
  return `${detectDarkTheme(mode) ? 'dark' : 'light'}|${attr}|${root.classList.contains('dark') ? '1' : '0'}`
}

// ECharts 在 canvas 上画，认不得 var()、light-dark() 与 color-mix()，交给它之前换成计算值。
export function createColorResolver(host: HTMLElement, probeParent: HTMLElement) {
  const cache = new Map<string, string>()
  let currentKey = ''
  let probe: HTMLSpanElement | null = null

  function ensureProbe() {
    if (probe?.isConnected) return probe
    probe = document.createElement('span')
    probe.style.display = 'none'
    probe.setAttribute('aria-hidden', 'true')
    probeParent.appendChild(probe)
    return probe
  }

  function resolve(raw: string): string {
    if (!COMPLEX_COLOR_RE.test(raw)) return raw
    const cached = cache.get(raw)
    if (cached !== undefined) return cached
    const simple = SIMPLE_VAR_RE.exec(raw.trim())
    if (simple) {
      const direct = getComputedStyle(host).getPropertyValue(simple[1]).trim()
      if (direct && !COMPLEX_COLOR_RE.test(direct)) {
        cache.set(raw, direct)
        return direct
      }
    }
    const node = ensureProbe()
    node.style.color = ''
    node.style.color = raw
    const computed = getComputedStyle(node).color || raw
    cache.set(raw, computed)
    return computed
  }

  return {
    syncTheme(mode: string | undefined) {
      const nextKey = themeCacheKey(mode)
      if (nextKey === currentKey) return
      currentKey = nextKey
      cache.clear()
    },
    resolve,
    dispose() {
      probe?.remove()
      probe = null
      cache.clear()
    },
  }
}
