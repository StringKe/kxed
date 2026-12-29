import { vi } from 'vite-plus/test'
import { KxedUiState } from '../ui-state'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'

// 只够离线提示用的 document、window 与手动推进的动画帧、定时器。
export function installOfflineHarness(docEl: object, offline: object, createElement?: () => object) {
  const windowListeners = new Map<string, (event?: object) => void>()
  const frames: FrameRequestCallback[] = []
  const timers = new Map<number, { callback: () => void; ms: number }>()
  vi.stubGlobal('document', {
    documentElement: docEl,
    ...(createElement ? { createElement } : {}),
    addEventListener() {},
    querySelectorAll: (selector: string) => (selector === '[data-livecell-offline]' ? [offline] : []),
    querySelector: () => null,
  })
  vi.stubGlobal('window', {
    location: { href: 'http://localhost/' },
    addEventListener: (name: string, handler: (event?: object) => void) => windowListeners.set(name, handler),
    setTimeout: (callback: () => void, ms: number) => (timers.set(timers.size + 1, { callback, ms }), timers.size),
    clearTimeout: (id: number) => timers.delete(id),
  })
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => (frames.push(callback), frames.length))
  vi.stubGlobal('cancelAnimationFrame', () => {})
  new KxedUiState(new KxedHooks()).start()
  const flush = () => {
    for (let frame = frames.shift(); frame; frame = frames.shift()) frame(0)
  }
  const elapse = () => {
    for (const { callback } of timers.values()) callback()
    timers.clear()
    flush()
  }
  const fire = (name: string, event?: object) => defined(windowListeners.get(name), `${name} 监听`)(event)
  return { fire, flush, elapse }
}
