import { autoUpdate, computePosition, flip, offset, shift, size, type Middleware, type Placement } from '@floating-ui/dom'
import { nextFrame } from '../components/alpine'

// 定位计算交给 @floating-ui/dom：翻转、贴边、限高与 fixed 包含块换算都由它做；这里只负责 kxed 的方向词、首帧预置、清理与 data-kxed-* 属性。
export type FloatingPlacement = 'top' | 'bottom' | 'start' | 'end'
export type FloatingAlign = 'start' | 'center' | 'end'

export interface FloatingOptions {
  gap?: number
  margin?: number
  preferPlacement?: FloatingPlacement
  preferAlign?: FloatingAlign
  matchTriggerWidth?: boolean
}

export interface FloatingHandle {
  update(): void
  stop(immediate?: boolean): void
}

const DEFAULT_GAP = 4
const DEFAULT_MARGIN = 8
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

// floating-ui 的上下方向对齐后缀本身随书写方向翻转，左右两侧是物理方向，要按 RTL 换算。
function toPlacement(placement: FloatingPlacement, align: FloatingAlign, rtl: boolean): Placement {
  const side = placement === 'top' || placement === 'bottom' ? placement : (placement === 'end') !== rtl ? 'right' : 'left'
  return (align === 'center' ? side : `${side}-${align}`) as Placement
}

function fromPlacement(placement: Placement, rtl: boolean): { placement: FloatingPlacement; align: FloatingAlign } {
  const [side, alignment] = placement.split('-') as [string, FloatingAlign | undefined]
  const logical: FloatingPlacement = side === 'top' || side === 'bottom' ? side : (side === 'right') !== rtl ? 'end' : 'start'
  return { placement: logical, align: alignment ?? 'center' }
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

// 记下触发器中心相对面板左边的距离，箭头据此对准触发器；放在 shift 之后，x 已是贴边平移后的最终值。
const arrowProbe: Middleware = {
  name: 'kxedArrow',
  fn: ({ x, rects }) => ({ data: { center: rects.reference.x + rects.reference.width / 2 - x } }),
}

/** 定位一次；`isCurrent` 在 floating-ui 算完后再判一次，面板已关闭或有更新的一轮时丢弃结果，不把清理过的面板写回 fixed。 */
export async function positionFloating(trigger: HTMLElement | null | undefined, panel: HTMLElement | null | undefined, options: FloatingOptions = {}, isCurrent: () => boolean = () => true): Promise<boolean> {
  if (!trigger || !panel || !panel.style || typeof window === 'undefined') return false
  if (typeof trigger.getClientRects === 'function' && trigger.getClientRects().length === 0) return false
  if (typeof panel.getClientRects === 'function' && panel.getClientRects().length === 0) return false
  cancelPendingCleanup(panel)

  const triggerRect = trigger.getBoundingClientRect()
  const viewportWidth = document.documentElement?.clientWidth || window.innerWidth || 0
  if (viewportWidth <= 0) return false

  panel.setAttribute('data-kxed-floating', 'true')
  panel.style.position = 'fixed'
  panel.style.inset = 'auto'
  panel.style.margin = '0'
  panel.style.maxHeight = ''
  panel.style.overflowY = ''
  const margin = options.margin ?? DEFAULT_MARGIN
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
  if (panel.offsetWidth <= 0 && panel.offsetHeight <= 0) return false
  // 限高前的面板高度：size 限高后会再跑一轮，那时面板已被压矮，只有这里量的值能判断要不要出滚动条。
  const naturalHeight = panel.offsetHeight
  // 面板已显示就同步撤掉首帧隐藏：调用方在 update() 之后紧接着聚焦面板里的控件，visibility: hidden 的元素拿不到焦点；
  // computePosition 在 DOM 上只走同步测量，结果在本轮微任务里写回，绘制前面板已到位，不会在左上角闪一下。
  if (panel.hasAttribute('data-kxed-staging')) {
    panel.removeAttribute('data-kxed-staging')
    panel.style.visibility = ''
  }

  const preferred = parsePreferred(panel, options)
  const rtl = isRtl(panel)
  const padding = { top: margin + topbarInset(trigger), right: margin, bottom: margin, left: margin }
  const result = await computePosition(trigger, panel, {
    strategy: 'fixed',
    placement: toPlacement(preferred.placement, preferred.align, rtl),
    middleware: [
      offset(options.gap ?? DEFAULT_GAP),
      flip({ padding, crossAxis: 'alignment' }),
      shift({ padding }),
      size({
        padding,
        apply({ availableHeight, elements }) {
          if (!isCurrent()) return
          const maxHeight = Math.max(0, Math.floor(availableHeight))
          elements.floating.style.maxHeight = maxHeight > 0 ? `${maxHeight}px` : ''
          elements.floating.style.overflowY = maxHeight > 0 && naturalHeight > maxHeight + 1 ? 'auto' : ''
        },
      }),
      arrowProbe,
    ],
  })
  if (!isCurrent() || !panel.isConnected) return false

  const layout = fromPlacement(result.placement, rtl)
  panel.setAttribute('data-kxed-placement', layout.placement)
  if (layout.align === 'end') panel.setAttribute('data-kxed-align', 'end')
  else panel.removeAttribute('data-kxed-align')
  panel.style.left = `${Math.round(result.x)}px`
  panel.style.top = `${Math.round(result.y)}px`
  panel.style.right = 'auto'
  panel.style.bottom = 'auto'
  panel.style.transformOrigin = originFor(layout.placement, rtl)
  if (panel.hasAttribute(ARROW_ATTR)) {
    // 面板贴视口边被平移时，箭头仍对准触发器中心，只在离面板边太近时停在 ARROW_EDGE。
    const center = (result.middlewareData.kxedArrow as { center: number }).center
    const arrowX = Math.min(Math.max(ARROW_EDGE, center), Math.max(ARROW_EDGE, panel.offsetWidth - ARROW_EDGE))
    panel.style.setProperty(ARROW_X_VAR, `${Math.round(arrowX)}px`)
  }
  return true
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
  let round = 0

  const update = () => {
    if (!active || !trigger || !panel) return
    const current = ++round
    void positionFloating(trigger, panel, options, () => active && current === round)
  }

  if (panel) {
    cancelPendingCleanup(panel)
    // 面板还在 display:none 时先切到 fixed 并停在视口左上，避免 x-show 放开首帧以 position:absolute 向下顶出文档滚动高度。
    stageFloating(panel)
  }
  // autoUpdate 先同步定位一次，再在祖先滚动、视口缩放与两端尺寸变化时重算；面板从 display:none 显示出来也是一次尺寸变化。
  const cleanup = trigger && panel && typeof window !== 'undefined' ? autoUpdate(trigger, panel, update) : null

  return {
    update,
    stop(immediate = false) {
      if (!active) return
      active = false
      round += 1
      cleanup?.()
      if (!panel) return
      if (immediate) clearFloating(panel)
      else clearWhenHidden(panel)
    },
  }
}
