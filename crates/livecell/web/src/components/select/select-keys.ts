import { stepIndex } from '#runtime/dom/roving'
import type { KxedPlugin } from '#runtime/behavior/contract'

function visibleOptions(panel: Element): HTMLElement[] {
  return Array.from(panel.querySelectorAll<HTMLElement>('.kxed-select-option:not(:disabled),input[type="checkbox"][role="option"]:not(:disabled)')).filter((item) => item.getClientRects().length > 0)
}

function focusOption(option: HTMLElement | undefined) {
  if (!option) return
  option.focus()
  if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
}

function handleSelectPanel(target: HTMLElement, event: KeyboardEvent): boolean {
  const checkbox = target.matches('input[type="checkbox"][role="option"]')
  const panel = target.closest(checkbox ? '.kxed-select-dropdown[role="listbox"]' : '.kxed-select-panel')
  if (!panel) return false
  if (target.classList.contains('kxed-options-search')) {
    if (event.key === 'Enter') {
      if (event.isComposing) return false
      event.preventDefault()
      const items = visibleOptions(panel)
      if (items.length > 0) items[0].click()
      return true
    }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      const items = visibleOptions(panel)
      if (items.length === 0) return false
      event.preventDefault()
      focusOption(items[event.key === 'ArrowDown' ? 0 : items.length - 1])
      return true
    }
    return false
  }
  if (!(checkbox || target.classList.contains('kxed-select-option')) || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return false
  const items = visibleOptions(panel)
  const next = stepIndex(items.indexOf(target), items.length, event.key)
  if (next < 0) return false
  event.preventDefault()
  focusOption(items[next])
  return true
}

function handleTreeSearch(target: HTMLElement, event: KeyboardEvent): boolean {
  if (!target.classList.contains('kxed-options-search') || event.key !== 'ArrowDown') return false
  const tree = target.closest('.kxed-tree')
  const first = tree?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]:not([aria-disabled="true"])') ?? tree?.querySelector<HTMLElement>('[role="treeitem"]:not([aria-disabled="true"])')
  if (!first || first.getClientRects().length === 0) return false
  event.preventDefault()
  first.focus()
  return true
}

export const selectKeysPlugin: KxedPlugin = {
  name: 'kxed:select-keys',
  setup() {
    const onKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || !(event.target instanceof HTMLElement)) return
      if (!handleSelectPanel(event.target, event)) handleTreeSearch(event.target, event)
    }
    const lifetime = new AbortController()
    document.addEventListener('keydown', onKeydown, { signal: lifetime.signal })
    return () => lifetime.abort()
  },
}
