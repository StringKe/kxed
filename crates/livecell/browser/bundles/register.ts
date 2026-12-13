import type { KxedGlobalApi } from '../globals'

export function withKxed(fn: (api: KxedGlobalApi) => void) {
  if (typeof window === 'undefined') return
  if (window.Kxed?.use) {
    fn(window.Kxed)
    return
  }
  const queue = window.__kxedPending || (window.__kxedPending = [])
  queue.push(fn)
}
