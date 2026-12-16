export type FloatingPlacement = 'top' | 'bottom' | 'start' | 'end'
export type FloatingAlign = 'start' | 'center' | 'end'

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
  /** 视口顶部被 sticky 顶栏占住的高度，朝上展开不越过它。 */
  topInset?: number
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

export interface FixedContainingBox {
  left: number
  top: number
  bottom: number
}

const DEFAULT_GAP = 4
const DEFAULT_MARGIN = 8
const CONTAIN_FIXED_RE = /\b(layout|paint|strict|content)\b/
const WILL_CHANGE_FIXED_RE = /\b(transform|perspective|filter|backdrop-filter)\b/

function computeSidePosition(input: FloatingLayoutInput, preferPlacement: 'start' | 'end', preferAlign: FloatingAlign, gap: number, margin: number): FloatingLayoutResult {
  const { trigger, panelWidth, panelHeight, viewportWidth, viewportHeight, rtl } = input
  const spaceRight = Math.max(0, viewportWidth - trigger.right - gap - margin)
  const spaceLeft = Math.max(0, trigger.left - gap - margin)
  const spaceEnd = rtl ? spaceLeft : spaceRight
  const spaceStart = rtl ? spaceRight : spaceLeft

  let placement: 'start' | 'end'
  if (preferPlacement === 'start') {
    placement = spaceStart >= panelWidth || spaceStart >= spaceEnd ? 'start' : 'end'
  } else {
    placement = spaceEnd < panelWidth && spaceStart > spaceEnd ? 'start' : 'end'
  }

  const placeRight = (!rtl && placement === 'end') || (rtl && placement === 'start')
  const rawLeft = placeRight ? trigger.right + gap : trigger.left - gap - panelWidth
  const maxLeft = Math.max(margin, viewportWidth - panelWidth - margin)
  const left = Math.round(Math.min(Math.max(margin, rawLeft), maxLeft))

  const maxHeight = Math.max(0, Math.floor(viewportHeight - margin * 2))
  const clampScroll = maxHeight > 0 && panelHeight > maxHeight + 1
  const effectiveHeight = clampScroll ? maxHeight : panelHeight

  let rawTop: number
  if (preferAlign === 'end') {
    rawTop = trigger.bottom - effectiveHeight
  } else if (preferAlign === 'center') {
    rawTop = trigger.top + (trigger.height - effectiveHeight) / 2
  } else {
    rawTop = trigger.top
  }
  const maxTop = Math.max(margin, viewportHeight - effectiveHeight - margin)
  const top = Math.round(Math.min(Math.max(margin, rawTop), maxTop))

  return {
    placement,
    align: preferAlign,
    top,
    bottom: null,
    left,
    maxHeight,
    clampScroll,
  }
}

export function computeFloatingPosition(input: FloatingLayoutInput): FloatingLayoutResult {
  const gap = input.gap ?? DEFAULT_GAP
  const margin = input.margin ?? DEFAULT_MARGIN
  const preferPlacement = input.preferPlacement ?? 'bottom'
  const preferAlign = input.preferAlign ?? (preferPlacement === 'start' || preferPlacement === 'end' ? 'center' : 'start')
  if (preferPlacement === 'start' || preferPlacement === 'end') {
    return computeSidePosition(input, preferPlacement, preferAlign, gap, margin)
  }
  const { trigger, panelWidth, panelHeight, viewportWidth, viewportHeight, rtl } = input

  const spaceBelow = Math.max(0, viewportHeight - trigger.bottom - gap - margin)
  const spaceAbove = Math.max(0, trigger.top - gap - margin - (input.topInset ?? 0))

  let placement: 'top' | 'bottom'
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
  const centerLeft = trigger.left + (trigger.width - panelWidth) / 2

  let align: FloatingAlign = preferAlign
  if (preferAlign === 'end') {
    const overflowsStart = rtl ? endLeft + panelWidth > viewportWidth - margin : endLeft < margin
    const altFitsBetter = rtl ? startLeft >= margin : startLeft + panelWidth <= viewportWidth - margin
    if (overflowsStart && altFitsBetter) align = 'start'
  } else if (preferAlign === 'start') {
    if (rtl) {
      if (startLeft < margin && viewportWidth - trigger.left > trigger.right) align = 'end'
    } else if (startLeft + panelWidth > viewportWidth - margin && trigger.right > viewportWidth - trigger.left) {
      align = 'end'
    }
  }

  const rawLeft = align === 'center' ? centerLeft : align === 'end' ? endLeft : startLeft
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

export function findFixedContainingBlock(panel: HTMLElement): FixedContainingBox | null {
  if (typeof getComputedStyle !== 'function') return null
  let current = panel.parentElement
  while (current && current !== document.documentElement) {
    const style = getComputedStyle(current)
    const backdrop = (style as CSSStyleDeclaration & { backdropFilter?: string }).backdropFilter
    const createsBlock =
      (style.transform && style.transform !== 'none') || (style.perspective && style.perspective !== 'none') || (style.filter && style.filter !== 'none') || (backdrop && backdrop !== 'none') || (style.contain && CONTAIN_FIXED_RE.test(style.contain)) || (style.willChange && WILL_CHANGE_FIXED_RE.test(style.willChange))
    if (createsBlock) {
      const rect = current.getBoundingClientRect()
      const borderLeft = Number.parseFloat(style.borderLeftWidth) || 0
      const borderTop = Number.parseFloat(style.borderTopWidth) || 0
      const borderBottom = Number.parseFloat(style.borderBottomWidth) || 0
      return {
        left: rect.left + borderLeft,
        top: rect.top + borderTop,
        bottom: rect.bottom - borderBottom,
      }
    }
    current = current.parentElement
  }
  return null
}
