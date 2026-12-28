import type { KxedPlugin } from '#runtime/behavior/contract'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'

// :is() 包住选择器列表，后接的 [open] 才作用于两个类，否则只有最后一个类按展开态过滤。
const SELECTOR = ':is(details.kxed-table-column-toggle, details.kxed-table-filter-panel)'

// 表格列设置与筛选 <details> 展开后把面板切到 fixed 浮层并右对齐翻转，支持外部点击与 ESC 关闭。
export const detailsFloatingPlugin: KxedPlugin = {
  name: 'kxed:details-floating',
  setup(kxed) {
    if (typeof document === 'undefined') return () => {}
    const handles = new Map<HTMLDetailsElement, FloatingHandle>()

    const syncDetails = (details: HTMLDetailsElement) => {
      const existing = handles.get(details)
      if (!details.isConnected || !details.open) {
        if (existing) {
          handles.delete(details)
          existing.stop(!details.isConnected)
        }
        return
      }
      const summary = details.querySelector<HTMLElement>(':scope > summary')
      const panel = details.querySelector<HTMLElement>(':scope > div')
      if (!summary || !panel) return
      if (existing) {
        existing.update()
        return
      }
      handles.set(details, attachFloating(summary, panel, { preferAlign: 'end' }))
    }

    const syncScope = (scope: ParentNode) => {
      for (const [details, handle] of handles) {
        if (!details.isConnected || !details.open) {
          handles.delete(details)
          handle.stop(true)
        }
      }
      const list = [...scope.querySelectorAll<HTMLDetailsElement>(SELECTOR)]
      if (typeof HTMLDetailsElement !== 'undefined' && scope instanceof HTMLDetailsElement && scope.matches(SELECTOR)) list.push(scope)
      for (const details of list) {
        if (details.open) syncDetails(details)
      }
    }

    const onToggle = (event: Event) => {
      const target = event.target
      if (typeof HTMLDetailsElement === 'undefined' || !(target instanceof HTMLDetailsElement)) return
      if (!target.matches(SELECTOR)) return
      syncDetails(target)
    }

    const onPointerDown = (event: PointerEvent) => {
      const target = event.target instanceof Node ? event.target : null
      if (target instanceof Element && target.closest('[data-kxed-portal]')) return
      for (const details of document.querySelectorAll<HTMLDetailsElement>(`${SELECTOR}[open]`)) {
        if (target && details.contains(target)) continue
        details.open = false
        syncDetails(details)
      }
    }

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      if (document.querySelector('[data-kxed-portal] [data-kxed-floating]')) return
      for (const details of document.querySelectorAll<HTMLDetailsElement>(`${SELECTOR}[open]`)) {
        details.open = false
        syncDetails(details)
        details.querySelector<HTMLElement>(':scope > summary')?.focus()
      }
    }

    document.addEventListener('toggle', onToggle, true)
    document.addEventListener('pointerdown', onPointerDown, true)
    document.addEventListener('keydown', onKeyDown)
    const disposeHook = kxed.hook('morph.updated', (detail) => syncScope((detail as { element?: Element } | undefined)?.element || document))
    syncScope(document)

    return () => {
      document.removeEventListener('toggle', onToggle, true)
      document.removeEventListener('pointerdown', onPointerDown, true)
      document.removeEventListener('keydown', onKeyDown)
      disposeHook()
      for (const handle of handles.values()) handle.stop(true)
      handles.clear()
    }
  },
}
