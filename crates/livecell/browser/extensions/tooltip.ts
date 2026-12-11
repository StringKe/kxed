import { cssMilliseconds } from '../components/timers'
import { attachFloating, type FloatingHandle } from './floating'
import type { KxedPlugin } from './hooks'

const TOOLTIP_SELECTOR = '[data-kxed-tooltip]'
const PANEL_SELECTOR = ':scope > .kxed-tooltip-panel'
const OPEN_ATTR = 'data-open'

interface TooltipEntry {
  open: boolean
  timer?: ReturnType<typeof setTimeout>
  floating: FloatingHandle | null
  delays?: { open: number; close: number }
}

function parseDelayAttr(anchor: HTMLElement, attr: string): number | undefined {
  const raw = anchor.getAttribute(attr)
  if (raw === null || raw === '') return undefined
  const value = Number.parseInt(raw, 10)
  return Number.isFinite(value) && value >= 0 ? value : undefined
}

function resolveTrigger(anchor: HTMLElement, panel: HTMLElement): HTMLElement {
  for (const child of Array.from(anchor.children)) {
    if (!(child instanceof HTMLElement) || child === panel || child.hasAttribute('hidden')) continue
    if (child.tagName === 'INPUT' && (child as HTMLInputElement).type === 'hidden') continue
    if (typeof child.getClientRects === 'function' && child.getClientRects().length === 0) continue
    return child
  }
  return anchor
}

function resolvePanel(anchor: HTMLElement): HTMLElement | null {
  return anchor.querySelector<HTMLElement>(PANEL_SELECTOR)
}

function isPanelShown(panel: HTMLElement): boolean {
  return !panel.hidden && panel.getClientRects().length > 0
}

// 委托式 Tooltip 驱动：整页仅挂 5 条文档级事件监听，表格百行数百个单元格说明零 Alpine initTree 开销。
export const tooltipPlugin: KxedPlugin = {
  name: 'kxed:tooltip',
  setup(kxed) {
    if (typeof document === 'undefined') return () => {}
    const entries = new WeakMap<HTMLElement, TooltipEntry>()
    const active = new Set<HTMLElement>()

    const getEntry = (anchor: HTMLElement): TooltipEntry => {
      let entry = entries.get(anchor)
      if (!entry) {
        entry = { open: false, floating: null }
        entries.set(anchor, entry)
      }
      return entry
    }

    const resolveDelays = (anchor: HTMLElement, entry: TooltipEntry) => {
      if (entry.delays) return entry.delays
      const attrOpen = parseDelayAttr(anchor, 'data-kxed-open-delay')
      const attrClose = parseDelayAttr(anchor, 'data-kxed-close-delay')
      const style = attrOpen === undefined || attrClose === undefined ? getComputedStyle(anchor) : null
      entry.delays = {
        open: attrOpen ?? cssMilliseconds(style!, '--kxed-delay-hover-open'),
        close: attrClose ?? cssMilliseconds(style!, '--kxed-delay-hover-close'),
      }
      return entry.delays
    }

    const setOpen = (anchor: HTMLElement, next: boolean) => {
      const entry = getEntry(anchor)
      if (entry.open === next) return
      const panel = resolvePanel(anchor)
      entry.open = next
      if (next && panel && anchor.isConnected) {
        active.add(anchor)
        anchor.setAttribute(OPEN_ATTR, 'true')
        panel.hidden = false
        entry.floating?.stop(true)
        entry.floating = attachFloating(resolveTrigger(anchor, panel), panel)
        queueMicrotask(() => {
          if (entry.open && anchor.isConnected) entry.floating?.update()
        })
        return
      }
      active.delete(anchor)
      anchor.removeAttribute(OPEN_ATTR)
      entry.floating?.stop(true)
      entry.floating = null
      if (panel) panel.hidden = true
    }

    const schedule = (anchor: HTMLElement, next: boolean, delay: number) => {
      const entry = getEntry(anchor)
      if (entry.timer !== undefined) {
        clearTimeout(entry.timer)
        entry.timer = undefined
      }
      if (delay <= 0) {
        setOpen(anchor, next)
        return
      }
      if (next) active.add(anchor)
      entry.timer = setTimeout(() => {
        entry.timer = undefined
        setOpen(anchor, next)
      }, delay)
    }

    const cleanupAnchor = (anchor: HTMLElement) => {
      const entry = entries.get(anchor)
      if (entry?.timer !== undefined) {
        clearTimeout(entry.timer)
        entry.timer = undefined
      }
      if (entry?.floating) {
        entry.floating.stop(true)
        entry.floating = null
      }
      if (entry) entry.open = false
      active.delete(anchor)
      anchor.removeAttribute(OPEN_ATTR)
      const panel = resolvePanel(anchor)
      if (panel) panel.hidden = true
    }

    const onPointerOver = (event: MouseEvent) => {
      if (!(event.target instanceof Element)) return
      const anchor = event.target.closest<HTMLElement>(TOOLTIP_SELECTOR)
      if (!anchor) return
      if (event.relatedTarget instanceof Node && anchor.contains(event.relatedTarget)) return
      const entry = getEntry(anchor)
      schedule(anchor, true, resolveDelays(anchor, entry).open)
    }

    const onPointerOut = (event: MouseEvent) => {
      if (!(event.target instanceof Element)) return
      const anchor = event.target.closest<HTMLElement>(TOOLTIP_SELECTOR)
      if (!anchor) return
      if (event.relatedTarget instanceof Node && anchor.contains(event.relatedTarget)) return
      const entry = entries.get(anchor)
      if (!entry) return
      schedule(anchor, false, resolveDelays(anchor, entry).close)
    }

    const onFocusIn = (event: FocusEvent) => {
      if (!(event.target instanceof Element)) return
      const anchor = event.target.closest<HTMLElement>(TOOLTIP_SELECTOR)
      if (!anchor) return
      schedule(anchor, true, 0)
    }

    const onFocusOut = (event: FocusEvent) => {
      if (!(event.target instanceof Element)) return
      const anchor = event.target.closest<HTMLElement>(TOOLTIP_SELECTOR)
      if (!anchor) return
      if (event.relatedTarget instanceof Node && anchor.contains(event.relatedTarget)) return
      if (!entries.has(anchor)) return
      schedule(anchor, false, 0)
    }

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || active.size === 0) return
      let stopped = false
      for (const anchor of Array.from(active)) {
        const entry = entries.get(anchor)
        if (!entry?.open) continue
        const panel = resolvePanel(anchor)
        if (!stopped && panel && isPanelShown(panel)) {
          event.stopPropagation()
          stopped = true
        }
        schedule(anchor, false, 0)
      }
    }

    const pruneDisconnected = () => {
      for (const anchor of Array.from(active)) {
        if (!anchor.isConnected) cleanupAnchor(anchor)
      }
    }

    document.addEventListener('mouseover', onPointerOver)
    document.addEventListener('mouseout', onPointerOut)
    document.addEventListener('focusin', onFocusIn)
    document.addEventListener('focusout', onFocusOut)
    document.addEventListener('keydown', onKeyDown, true)
    const disposeMorph = kxed.hook('morph.updated', pruneDisconnected)
    const disposePage = kxed.hook('page.changed', () => {
      for (const anchor of Array.from(active)) cleanupAnchor(anchor)
    })

    return () => {
      document.removeEventListener('mouseover', onPointerOver)
      document.removeEventListener('mouseout', onPointerOut)
      document.removeEventListener('focusin', onFocusIn)
      document.removeEventListener('focusout', onFocusOut)
      document.removeEventListener('keydown', onKeyDown, true)
      disposeMorph()
      disposePage()
      for (const anchor of Array.from(active)) cleanupAnchor(anchor)
    }
  },
}
