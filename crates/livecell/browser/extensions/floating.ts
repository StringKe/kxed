import { nextFrame } from '../components/alpine'

export type FloatingPlacement = 'top' | 'bottom'
export type FloatingAlign = 'start' | 'end'

export interface FloatingOptions {
  gap?: number
  margin?: number
  preferPlacement?: FloatingPlacement
  preferAlign?: FloatingAlign
  matchTriggerWidth?: boolean
}

export interface FloatingRect {
  top: number
  bottom: number
  left: number
  right: number
  width: number
  height: number
}

export interface FloatingLayoutInput {
  trigger: FloatingRect
  panelWidth: number
  panelHeight: number
  viewportWidth: number
  viewportHeight: number
  rtl: boolean
  gap?: number
  margin?: number
  preferPlacement?: FloatingPlacement
  preferAlign?: FloatingAlign
}

export interface FloatingLayoutResult {
  placement: FloatingPlacement
  align: FloatingAlign
  top: number | null
  bottom: number | null
  left: number
  maxHeight: number
  clampScroll: boolean
}

export interface FloatingHandle {
  update(): void
  stop(immediate?: boolean): void
}

const DEFAULT_GAP = 4
const DEFAULT_MARGIN = 8
const SHOW_FRAMES = 4
const HIDE_TIMEOUT_MS = 350

const pendingCleanups = new WeakMap<HTMLElement, () => void>()

export function computeFloatingPosition(input: FloatingLayoutInput): FloatingLayoutResult {
  const gap = input.gap ?? DEFAULT_GAP
  const margin = input.margin ?? DEFAULT_MARGIN
  const preferPlacement = input.preferPlacement ?? 'bottom'
  const preferAlign = input.preferAlign ?? 'start'
  const { trigger, panelWidth, panelHeight, viewportWidth, viewportHeight, rtl } = input

  const spaceBelow = Math.max(0, viewportHeight - trigger.bottom - gap - margin)
  const spaceAbove = Math.max(0, trigger.top - gap - margin)

  let placement: FloatingPlacement
  if (preferPlacement === 'top') {
    placement = spaceAbove >= panelHeight || spaceAbove >= spaceBelow ? 'top' : 'bottom'
  } else {
    placement = spaceBelow < panelHeight && spaceAbove > spaceBelow ? 'top' : 'bottom'
  }

  const availableHeight = Math.floor(placement === 'top' ? spaceAbove : spaceBelow)
  const maxHeight = Math.max(0, availableHeight)
  const clampScroll = maxHeight > 0 && panelHeight > maxHeight + 1

  const startLeft = rtl ? trigger.right - panelWidth : trigger.left
  const endLeft = rtl ? trigger.left : trigger.right - panelWidth

  let align: FloatingAlign = preferAlign
  if (preferAlign === 'end') {
    const overflowsStart = rtl ? endLeft + panelWidth > viewportWidth - margin : endLeft < margin
    const altFitsBetter = rtl ? startLeft >= margin : startLeft + panelWidth <= viewportWidth - margin
    if (overflowsStart && altFitsBetter) align = 'start'
  } else if (rtl) {
    if (startLeft < margin && viewportWidth - trigger.left > trigger.right) align = 'end'
  } else if (startLeft + panelWidth > viewportWidth - margin && trigger.right > viewportWidth - trigger.left) {
    align = 'end'
  }

  const rawLeft = align === 'end' ? endLeft : startLeft
  const maxLeft = Math.max(margin, viewportWidth - panelWidth - margin)
  const left = Math.round(Math.min(Math.max(margin, rawLeft), maxLeft))

  if (placement === 'top') {
    return {
      placement,
      align,
      top: null,
      bottom: Math.round(viewportHeight - trigger.top + gap),
      left,
      maxHeight,
      clampScroll,
    }
  }
  return {
    placement,
    align,
    top: Math.round(trigger.bottom + gap),
    bottom: null,
    left,
    maxHeight,
    clampScroll,
  }
}

function parsePreferred(panel: HTMLElement, options: FloatingOptions): { placement: FloatingPlacement; align: FloatingAlign } {
  const attr = panel.getAttribute('data-placement') || ''
  const placement: FloatingPlacement = options.preferPlacement ?? (attr.startsWith('top') ? 'top' : 'bottom')
  const align: FloatingAlign = options.preferAlign ?? (attr.endsWith('end') ? 'end' : 'start')
  return { placement, align }
}

function shouldMatchTriggerWidth(panel: HTMLElement, options: FloatingOptions): boolean {
  if (typeof options.matchTriggerWidth === 'boolean') return options.matchTriggerWidth
  if (!panel.classList) return false
  if (panel.classList.contains('kxed-select-dropdown') || panel.classList.contains('kxed-tree-select-panel')) return true
  return panel.classList.contains('kxed-picker-popup') && !panel.classList.contains('kxed-color-popover') && !panel.classList.contains('kxed-time-panel')
}

function isRtl(panel: HTMLElement): boolean {
  if (typeof getComputedStyle === 'function') return getComputedStyle(panel).direction === 'rtl'
  return typeof panel.closest === 'function' && panel.closest('[dir="rtl"]') !== null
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
  panel.style.minWidth = ''
  panel.style.maxHeight = ''
  panel.style.overflowY = ''
  panel.style.transformOrigin = ''
}

export function positionFloating(trigger: HTMLElement | null | undefined, panel: HTMLElement | null | undefined, options: FloatingOptions = {}): FloatingLayoutResult | null {
  if (!trigger || !panel || !panel.style || typeof window === 'undefined') return null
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
  if (shouldMatchTriggerWidth(panel, options) && triggerRect.width > 0) {
    panel.style.minWidth = `${Math.round(triggerRect.width)}px`
  }

  const panelRect = panel.getBoundingClientRect()
  const panelWidth = panel.offsetWidth || panelRect.width
  const panelHeight = panel.offsetHeight || panelRect.height
  if (panelWidth <= 0 && panelHeight <= 0) return null

  const preferred = parsePreferred(panel, options)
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
    rtl: isRtl(panel),
    gap: options.gap,
    margin: options.margin,
    preferPlacement: preferred.placement,
    preferAlign: preferred.align,
  })

  panel.setAttribute('data-kxed-placement', layout.placement)
  if (layout.align === 'end') panel.setAttribute('data-kxed-align', 'end')
  else panel.removeAttribute('data-kxed-align')

  panel.style.left = `${layout.left}px`
  panel.style.right = 'auto'
  if (layout.top !== null) {
    panel.style.top = `${layout.top}px`
    panel.style.bottom = 'auto'
    panel.style.transformOrigin = 'top'
  } else if (layout.bottom !== null) {
    panel.style.top = 'auto'
    panel.style.bottom = `${layout.bottom}px`
    panel.style.transformOrigin = 'bottom'
  }
  panel.style.maxHeight = layout.maxHeight > 0 ? `${layout.maxHeight}px` : ''
  panel.style.overflowY = layout.clampScroll ? 'auto' : ''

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

  const update = () => {
    if (!active || !trigger || !panel) return
    positionFloating(trigger, panel, options)
  }

  const onViewport = () => {
    if (active) update()
  }

  const bind = () => {
    if (bound || typeof window === 'undefined' || typeof window.addEventListener !== 'function') return
    bound = true
    window.addEventListener('scroll', onViewport, { passive: true, capture: true })
    window.addEventListener('resize', onViewport, { passive: true })
  }

  const unbind = () => {
    if (!bound || typeof window === 'undefined' || typeof window.removeEventListener !== 'function') return
    bound = false
    window.removeEventListener('scroll', onViewport, true)
    window.removeEventListener('resize', onViewport)
  }

  const syncWhenShown = (frames: number) => {
    if (!active || !panel) return
    if (typeof panel.getClientRects !== 'function' || panel.getClientRects().length > 0 || frames <= 0) {
      update()
      return
    }
    nextFrame(() => syncWhenShown(frames - 1))
  }

  if (panel) cancelPendingCleanup(panel)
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
