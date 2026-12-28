// 桌面浏览器窗口被遮挡时 requestAnimationFrame 会被挂起，34ms 兜底让后台标签页与遮挡窗口照常推进状态。
export function nextFrame(callback: () => void) {
  if (typeof requestAnimationFrame !== 'function') {
    setTimeout(callback, 0)
    return
  }
  let done = false
  const timer = setTimeout(() => {
    if (done) return
    done = true
    callback()
  }, 34)
  requestAnimationFrame(() => {
    if (done) return
    done = true
    clearTimeout(timer)
    callback()
  })
}

const ACTIVE_MODALS = ['.kxed-modal:not([x-cloak], .kxed-modal-leave)', '.kxed-drawer:has(> .kxed-drawer-backdrop):not([x-cloak], .kxed-drawer-leave)', '.kxed-panel[data-kxed-drawer="open"] > .kxed-panel-backdrop:not([x-cloak], .kxed-motion-fade-leave)', '.kxed-expired'].join(',')

// 只在窄屏盖住页面的底部抽屉。
const NARROW_SHEETS = '.kxed-query-filter:not([x-cloak], .kxed-query-leave), .kxed-bar-filter-drawer:not([x-cloak], .kxed-bar-drawer-leave, .kxed-filter-modal-leave)'

let mediaBound = false

function bindScrollLockMedia() {
  if (mediaBound || typeof window === 'undefined' || typeof window.matchMedia !== 'function') return
  mediaBound = true
  for (const query of ['(width < 36rem)', '(width < 48rem)']) {
    window.matchMedia(query).addEventListener('change', () => scheduleScrollLock())
  }
}

function hasVisible(selector: string): boolean {
  return Array.from(document.querySelectorAll<HTMLElement>(selector)).some((item) => item.getClientRects().length > 0)
}

export function syncScrollLock() {
  if (typeof document === 'undefined' || !document.documentElement?.toggleAttribute) return
  bindScrollLockMedia()
  const narrowFilter = typeof window !== 'undefined' && window.matchMedia?.('(width < 36rem)').matches === true && hasVisible(NARROW_SHEETS)
  document.documentElement.toggleAttribute('data-kxed-scroll-lock', narrowFilter || hasVisible(ACTIVE_MODALS))
}

export function scheduleScrollLock() {
  nextFrame(syncScrollLock)
}
