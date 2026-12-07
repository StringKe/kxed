import { attachFloating, type FloatingHandle } from './floating'
import type { KxedPlugin } from './hooks'

const SELECTOR = 'details.kxed-table-column-toggle'

// 表格列设置 <details> 展开后把面板切到 fixed 浮层并右对齐翻转，避免被工具条或表格容器裁切、或在窄屏向左侧溢出。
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

    document.addEventListener('toggle', onToggle, true)
    const disposeHook = kxed.hook('morph.updated', (detail) => syncScope((detail as { element?: Element } | undefined)?.element || document))
    syncScope(document)

    return () => {
      document.removeEventListener('toggle', onToggle, true)
      disposeHook()
      for (const handle of handles.values()) handle.stop(true)
      handles.clear()
    }
  },
}
