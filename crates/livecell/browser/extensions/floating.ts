import { nextFrame } from '../components/alpine'
import { computeFloatingPosition, findFixedContainingBlock, type FloatingAlign, type FloatingLayoutResult, type FloatingOptions, type FloatingPlacement } from './floating-layout'

export { computeFloatingPosition, type FloatingAlign, type FloatingLayoutInput, type FloatingLayoutResult, type FloatingOptions, type FloatingPlacement, type FloatingRect } from './floating-layout'

export interface FloatingHandle {
  update(): void
  stop(immediate?: boolean): void
}

const SHOW_FRAMES = 8
const HIDE_TIMEOUT_MS = 350
/** 面板带箭头的标记；箭头样式在 overlay.css，这里只算它的水平位置。 */
export const ARROW_ATTR = 'data-kxed-arrow'
const ARROW_X_VAR = '--kxed-arrow-x'
// 箭头中心离面板左右边至少 9px：Mantine arrowOffset 默认 5px 加箭头边长 8px 的一半，尖角不会落进面板圆角。
const ARROW_EDGE = 9

const pendingCleanups = new WeakMap<HTMLElement, () => void>()

function stageFloating(panel: HTMLElement) {
  if (!panel.style) return
  panel.setAttribute('data-kxed-floating', 'true')
  panel.setAttribute('data-kxed-staging', 'true')
  panel.style.position = 'fixed'
  panel.style.inset = 'auto'
  panel.style.top = '0px'
  panel.style.left = '0px'
  panel.style.right = 'auto'
  panel.style.bottom = 'auto'
  panel.style.margin = '0'
  panel.style.visibility = 'hidden'
}

function parsePreferred(panel: HTMLElement, options: FloatingOptions): { placement: FloatingPlacement; align: FloatingAlign } {
  const attr = panel.getAttribute('data-placement') || ''
  let placement: FloatingPlacement
  if (options.preferPlacement) {
    placement = options.preferPlacement
  } else if (attr === 'start' || attr === 'inline-start') {
    placement = 'start'
  } else if (attr === 'end' || attr === 'inline-end') {
    placement = 'end'
  } else if (attr.startsWith('top')) {
    placement = 'top'
  } else {
    placement = 'bottom'
  }
  let align: FloatingAlign
  if (options.preferAlign) {
    align = options.preferAlign
  } else if (placement === 'start' || placement === 'end') {
    align = 'center'
  } else if (attr.endsWith('end')) {
    align = 'end'
  } else {
    align = 'start'
  }
  return { placement, align }
}

function originFor(placement: FloatingPlacement, rtl: boolean): string {
  if (placement === 'top') return 'bottom'
  if (placement === 'start') return rtl ? 'center left' : 'center right'
  if (placement === 'end') return rtl ? 'center right' : 'center left'
  return 'top'
}

function shouldMatchTriggerWidth(panel: HTMLElement, options: FloatingOptions): boolean {
  if (typeof options.matchTriggerWidth === 'boolean') return options.matchTriggerWidth
  if (!panel.classList) return false
  if (panel.classList.contains('kxed-select-dropdown') || panel.classList.contains('kxed-tree-select-panel')) return true
  return panel.classList.contains('kxed-picker-popup') && !panel.classList.contains('kxed-color-popover') && !panel.classList.contains('kxed-time-panel')
}

function shouldLockTriggerWidth(panel: HTMLElement, options: FloatingOptions): boolean {
  if (!shouldMatchTriggerWidth(panel, options)) return false
  if (typeof panel.closest === 'function' && panel.closest('.kxed-select-compact')) return false
  if (typeof panel.querySelector === 'function' && panel.querySelector('.kxed-cascader-columns')) return false
  return !panel.style.width || panel.getAttribute('data-kxed-width-locked') === 'true'
}

function isRtl(panel: HTMLElement): boolean {
  if (typeof getComputedStyle === 'function') return getComputedStyle(panel).direction === 'rtl'
  return typeof panel.closest === 'function' && panel.closest('[dir="rtl"]') !== null
}

// 触发键在顶栏内时顶栏本身就是锚点所在，不扣。
function topbarInset(trigger: HTMLElement): number {
  const bar = typeof document.querySelector === 'function' ? document.querySelector<HTMLElement>('.kxed-panel-topbar') : null
  if (!bar || bar.contains(trigger)) return 0
  return Math.max(0, bar.getBoundingClientRect().bottom)
}

function cancelPendingCleanup(panel: HTMLElement) {
  const cancel = pendingCleanups.get(panel)
  if (cancel) {
    pendingCleanups.delete(panel)
    cancel()
  }
}

export function clearFloating(panel: HTMLElement | null | undefined) {
  if (!panel) return
  cancelPendingCleanup(panel)
  panel.removeAttribute('data-kxed-floating')
  panel.removeAttribute('data-kxed-staging')
  panel.removeAttribute('data-kxed-placement')
  panel.removeAttribute('data-kxed-align')
  if (!panel.style) return
  panel.style.position = ''
  panel.style.inset = ''
  panel.style.top = ''
  panel.style.right = ''
  panel.style.bottom = ''
  panel.style.left = ''
  panel.style.margin = ''
  panel.style.visibility = ''
  panel.style.minWidth = ''
  if (panel.hasAttribute('data-kxed-width-locked')) {
    panel.removeAttribute('data-kxed-width-locked')
    panel.style.width = ''
  }
  panel.style.maxHeight = ''
  panel.style.overflowY = ''
  panel.style.transformOrigin = ''
  panel.style.removeProperty(ARROW_X_VAR)
}

export function positionFloating(trigger: HTMLElement | null | undefined, panel: HTMLElement | null | undefined, options: FloatingOptions = {}): FloatingLayoutResult | null {
  if (!trigger || !panel || !panel.style || typeof window === 'undefined') return null
  if (typeof trigger.getClientRects === 'function' && trigger.getClientRects().length === 0) return null
  if (typeof panel.getClientRects === 'function' && panel.getClientRects().length === 0) return null
  cancelPendingCleanup(panel)

  const triggerRect = trigger.getBoundingClientRect()
  const viewportWidth = document.documentElement?.clientWidth || window.innerWidth || 0
  const viewportHeight = window.innerHeight || document.documentElement?.clientHeight || 0
  if (viewportWidth <= 0 || viewportHeight <= 0) return null

  panel.setAttribute('data-kxed-floating', 'true')
  panel.style.position = 'fixed'
  panel.style.inset = 'auto'
  panel.style.margin = '0'
  panel.style.maxHeight = ''
  panel.style.overflowY = ''
  const margin = options.margin ?? 8
  if (shouldMatchTriggerWidth(panel, options) && triggerRect.width > 0) {
    const maxWidth = Math.max(0, viewportWidth - margin * 2)
    const targetWidth = Math.round(maxWidth > 0 ? Math.min(triggerRect.width, maxWidth) : triggerRect.width)
    panel.style.minWidth = `${targetWidth}px`
    if (shouldLockTriggerWidth(panel, options)) {
      panel.setAttribute('data-kxed-width-locked', 'true')
      panel.style.width = `${targetWidth}px`
    } else if (panel.hasAttribute('data-kxed-width-locked')) {
      panel.removeAttribute('data-kxed-width-locked')
      panel.style.width = ''
    }
  }

  const panelRect = panel.getBoundingClientRect()
  const panelWidth = panel.offsetWidth || panelRect.width
  const panelHeight = panel.offsetHeight || panelRect.height
  if (panelWidth <= 0 && panelHeight <= 0) return null

  const preferred = parsePreferred(panel, options)
  const rtl = isRtl(panel)
  const layout = computeFloatingPosition({
    trigger: {
      top: triggerRect.top,
      bottom: triggerRect.bottom,
      left: triggerRect.left,
      right: triggerRect.right,
      width: triggerRect.width,
      height: triggerRect.height,
    },
    panelWidth,
    panelHeight,
    viewportWidth,
    viewportHeight,
    rtl,
    topInset: topbarInset(trigger),
    gap: options.gap,
    margin: options.margin,
    preferPlacement: preferred.placement,
    preferAlign: preferred.align,
  })

  panel.setAttribute('data-kxed-placement', layout.placement)
  if (layout.align === 'end') panel.setAttribute('data-kxed-align', 'end')
  else panel.removeAttribute('data-kxed-align')

  const containing = findFixedContainingBlock(panel)
  const left = containing ? Math.round(layout.left - containing.left) : layout.left
  panel.style.left = `${left}px`
  panel.style.right = 'auto'
  if (layout.top !== null) {
    const top = containing ? Math.round(layout.top - containing.top) : layout.top
    panel.style.top = `${top}px`
    panel.style.bottom = 'auto'
  } else if (layout.bottom !== null) {
    const bottom = containing ? Math.round(containing.bottom - (viewportHeight - layout.bottom)) : layout.bottom
    panel.style.top = 'auto'
    panel.style.bottom = `${bottom}px`
  }
  panel.style.transformOrigin = originFor(layout.placement, rtl)
  if (panel.hasAttribute(ARROW_ATTR)) {
    // 面板贴视口边被平移时，箭头仍对准触发器中心，只在离面板边太近时停在 ARROW_EDGE。
    const center = triggerRect.left + triggerRect.width / 2 - layout.left
    const arrowX = Math.min(Math.max(ARROW_EDGE, center), Math.max(ARROW_EDGE, panelWidth - ARROW_EDGE))
    panel.style.setProperty(ARROW_X_VAR, `${Math.round(arrowX)}px`)
  }
  panel.style.maxHeight = layout.maxHeight > 0 ? `${layout.maxHeight}px` : ''
  panel.style.overflowY = layout.clampScroll ? 'auto' : ''
  if (panel.hasAttribute('data-kxed-staging')) {
    panel.removeAttribute('data-kxed-staging')
    panel.style.visibility = ''
  }

  return layout
}

function clearWhenHidden(panel: HTMLElement) {
  cancelPendingCleanup(panel)
  if (!panel.isConnected || typeof panel.getClientRects !== 'function' || panel.getClientRects().length === 0) {
    clearFloating(panel)
    return
  }
  let cancelled = false
  let timer: ReturnType<typeof setTimeout> | null = null
  const finish = () => {
    if (cancelled) return
    cancelled = true
    if (timer !== null) clearTimeout(timer)
    panel.removeEventListener('animationend', check)
    panel.removeEventListener('transitionend', check)
    if (pendingCleanups.get(panel) === cancel) pendingCleanups.delete(panel)
    clearFloating(panel)
  }
  const check = () => {
    if (cancelled) return
    if (!panel.isConnected || panel.getClientRects().length === 0) finish()
    else nextFrame(check)
  }
  const cancel = () => {
    if (cancelled) return
    cancelled = true
    if (timer !== null) clearTimeout(timer)
    panel.removeEventListener('animationend', check)
    panel.removeEventListener('transitionend', check)
  }
  pendingCleanups.set(panel, cancel)
  panel.addEventListener('animationend', check)
  panel.addEventListener('transitionend', check)
  timer = setTimeout(finish, HIDE_TIMEOUT_MS)
  nextFrame(check)
}

export function attachFloating(trigger: HTMLElement | null | undefined, panel: HTMLElement | null | undefined, options: FloatingOptions = {}): FloatingHandle {
  let active = true
  let bound = false
  let updating = false
  let resizeObserver: ResizeObserver | null = null
  let mutationObserver: MutationObserver | null = null

  const update = () => {
    if (!active || updating || !trigger || !panel) return
    updating = true
    try {
      const result = positionFloating(trigger, panel, options)
      if (result && mutationObserver) {
        mutationObserver.disconnect()
        mutationObserver = null
      }
    } finally {
      mutationObserver?.takeRecords()
      updating = false
    }
  }

  const onViewport = () => {
    if (active) update()
  }

  const bind = () => {
    if (bound || typeof window === 'undefined' || typeof window.addEventListener !== 'function') return
    bound = true
    window.addEventListener('scroll', onViewport, { passive: true, capture: true })
    window.addEventListener('resize', onViewport, { passive: true })
    if (panel && trigger && typeof ResizeObserver === 'function') {
      resizeObserver = new ResizeObserver(() => update())
      resizeObserver.observe(panel)
      resizeObserver.observe(trigger)
    }
    if (panel && typeof MutationObserver === 'function') {
      mutationObserver = new MutationObserver(() => {
        if (!active || updating) return
        if (typeof panel.getClientRects !== 'function' || panel.getClientRects().length > 0) update()
      })
      mutationObserver.observe(panel, { attributes: true, attributeFilter: ['style', 'class', 'hidden'] })
    }
  }

  const unbind = () => {
    if (!bound) return
    bound = false
    if (typeof window !== 'undefined' && typeof window.removeEventListener === 'function') {
      window.removeEventListener('scroll', onViewport, true)
      window.removeEventListener('resize', onViewport)
    }
    resizeObserver?.disconnect()
    resizeObserver = null
    mutationObserver?.disconnect()
    mutationObserver = null
  }

  const syncWhenShown = (frames: number) => {
    if (!active || !panel) return
    if (typeof panel.getClientRects !== 'function' || panel.getClientRects().length > 0 || frames <= 0) {
      update()
      return
    }
    nextFrame(() => syncWhenShown(frames - 1))
  }

  if (panel) {
    cancelPendingCleanup(panel)
    // 面板还在 display:none 时先切到 fixed 并停在视口左上，避免 x-show 放开首帧以 position:absolute 向下顶出文档滚动高度。
    stageFloating(panel)
  }
  bind()
  syncWhenShown(SHOW_FRAMES)

  return {
    update,
    stop(immediate = false) {
      if (!active) return
      active = false
      unbind()
      if (!panel) return
      if (immediate) clearFloating(panel)
      else clearWhenHidden(panel)
    },
  }
}
