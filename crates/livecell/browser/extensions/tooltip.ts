import { cssMilliseconds } from '../components/timers'
import { ARROW_SELECTOR, attachFloating, type FloatingHandle, type FloatingOptions } from './floating'
import type { KxedPlugin } from './hooks'

const TOOLTIP_SELECTOR = '[data-kxed-tooltip-text], [data-kxed-tooltip]'
const PANEL_SELECTOR = ':scope > .kxed-tooltip-panel'
const OPEN_ATTR = 'data-open'
const SINGLETON_ID = 'kxed-tooltip-singleton'
// 带箭头的面板照 Mantine Tooltip：与触发器居中对齐，间距是默认 offset 5px 加箭头边长（--kxed-tooltip-arrow-size，8px）的一半。
const ARROW_FLOATING: FloatingOptions = { preferAlign: 'center', gap: 9 }

interface TooltipEntry {
  open: boolean
  timer?: ReturnType<typeof setTimeout>
  floating: FloatingHandle | null
  delays?: { open: number; close: number }
}

function isInlineTooltip(el: HTMLElement): boolean {
  return el.hasAttribute('data-kxed-tooltip-text')
}

function parseDelayAttr(anchor: HTMLElement, attr: string): number | undefined {
  const raw = anchor.getAttribute(attr)
  if (raw === null || raw === '') return undefined
  const value = Number.parseInt(raw, 10)
  return Number.isFinite(value) && value >= 0 ? value : undefined
}

function resolveTrigger(anchor: HTMLElement, panel: HTMLElement): HTMLElement {
  if (isInlineTooltip(anchor)) return anchor
  for (const child of Array.from(anchor.children)) {
    if (!(child instanceof HTMLElement) || child === panel || child.hasAttribute('hidden')) continue
    if (child.tagName === 'INPUT' && (child as HTMLInputElement).type === 'hidden') continue
    if (typeof child.getClientRects === 'function' && child.getClientRects().length === 0) continue
    return child
  }
  return anchor
}

function resolveInlinePanel(anchor: HTMLElement): HTMLElement | null {
  return anchor.querySelector<HTMLElement>(PANEL_SELECTOR)
}

function isPanelShown(panel: HTMLElement): boolean {
  return !panel.hidden && panel.getClientRects().length > 0
}

function attachDescribedBy(el: HTMLElement, saved: WeakMap<HTMLElement, string | null>) {
  if (!saved.has(el)) saved.set(el, el.getAttribute('aria-describedby'))
  const existing = (el.getAttribute('aria-describedby') || '').split(/\s+/).filter(Boolean)
  if (!existing.includes(SINGLETON_ID)) {
    existing.push(SINGLETON_ID)
    el.setAttribute('aria-describedby', existing.join(' '))
  }
}

function restoreDescribedBy(el: HTMLElement, saved: WeakMap<HTMLElement, string | null>) {
  if (!saved.has(el)) return
  const previous = saved.get(el)
  saved.delete(el)
  if (previous) el.setAttribute('aria-describedby', previous)
  else el.removeAttribute('aria-describedby')
}

// 委托式 Tooltip 驱动：整页仅挂 5 条文档级事件监听；
// 纯文本 Tooltip（data-kxed-tooltip-text）零冗余 DOM 节点，按需懒复用全局唯一浮层节点；
// 含服务端局部 morph 目标、自定义 class 或内部控件预写 aria-describedby 的 Tooltip 保留内联面板路径。
export const tooltipPlugin: KxedPlugin = {
  name: 'kxed:tooltip',
  setup(kxed) {
    if (typeof document === 'undefined') return () => {}
    const entries = new WeakMap<HTMLElement, TooltipEntry>()
    const savedDescribedBy = new WeakMap<HTMLElement, string | null>()
    const active = new Set<HTMLElement>()
    let singletonPanel: HTMLElement | null = null
    let singletonOwner: HTMLElement | null = null

    const ensureSingleton = (): HTMLElement | null => {
      if (!document.body) return null
      if (!singletonPanel || !singletonPanel.isConnected) {
        const existing = document.getElementById(SINGLETON_ID)
        if (existing instanceof HTMLElement) {
          singletonPanel = existing
        } else {
          const panel = document.createElement('span')
          panel.id = SINGLETON_ID
          panel.className = 'kxed-tooltip-panel'
          panel.setAttribute('role', 'tooltip')
          panel.hidden = true
          document.body.appendChild(panel)
          singletonPanel = panel
        }
      }
      return singletonPanel
    }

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
      if (isInlineTooltip(anchor)) {
        restoreDescribedBy(anchor, savedDescribedBy)
        if (singletonOwner === anchor) {
          singletonOwner = null
          if (singletonPanel) singletonPanel.hidden = true
        }
      } else {
        const panel = resolveInlinePanel(anchor)
        if (panel) panel.hidden = true
      }
    }

    const setOpen = (anchor: HTMLElement, next: boolean) => {
      const entry = getEntry(anchor)
      if (entry.open === next) return
      const inline = isInlineTooltip(anchor)
      if (next && anchor.isConnected) {
        if (inline) {
          const text = anchor.getAttribute('data-kxed-tooltip-text') || ''
          if (!text) return
          if (singletonOwner && singletonOwner !== anchor) cleanupAnchor(singletonOwner)
          const panel = ensureSingleton()
          if (!panel) return
          entry.open = true
          active.add(anchor)
          singletonOwner = anchor
          anchor.setAttribute(OPEN_ATTR, 'true')
          attachDescribedBy(anchor, savedDescribedBy)
          panel.textContent = text
          panel.dataset.placement = anchor.getAttribute('data-kxed-tooltip-placement') || 'top'
          panel.hidden = false
          entry.floating?.stop(true)
          entry.floating = attachFloating(anchor, panel)
          queueMicrotask(() => {
            if (entry.open && singletonOwner === anchor && anchor.isConnected) entry.floating?.update()
          })
          return
        }
        const panel = resolveInlinePanel(anchor)
        if (!panel) return
        entry.open = true
        active.add(anchor)
        anchor.setAttribute(OPEN_ATTR, 'true')
        panel.hidden = false
        entry.floating?.stop(true)
        entry.floating = attachFloating(resolveTrigger(anchor, panel), panel, panel.querySelector(ARROW_SELECTOR) ? ARROW_FLOATING : {})
        queueMicrotask(() => {
          if (entry.open && anchor.isConnected) entry.floating?.update()
        })
        return
      }
      entry.open = false
      active.delete(anchor)
      anchor.removeAttribute(OPEN_ATTR)
      entry.floating?.stop(true)
      entry.floating = null
      if (inline) {
        restoreDescribedBy(anchor, savedDescribedBy)
        if (singletonOwner === anchor) {
          singletonOwner = null
          if (singletonPanel) singletonPanel.hidden = true
        }
      } else {
        const panel = resolveInlinePanel(anchor)
        if (panel) panel.hidden = true
      }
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
        const panel = isInlineTooltip(anchor) ? (singletonOwner === anchor ? singletonPanel : null) : resolveInlinePanel(anchor)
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
      singletonPanel?.remove()
      singletonPanel = null
      singletonOwner = null
    }
  },
}
