import type { KxedGlobalApi } from '#runtime/behavior/globals'

export function withKxed(fn: (api: KxedGlobalApi) => void) {
  if (typeof window === 'undefined') return
  const script = document.currentScript
  const register = (api: KxedGlobalApi) => {
    fn(api)
    script?.setAttribute('data-kxed-ready', '1')
  }
  if (window.Kxed?.use) register(window.Kxed)
  else (window.__kxedPending ||= []).push(register)
}
