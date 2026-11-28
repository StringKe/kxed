import { stepIndex } from './combobox'
import type { KxedPlugin } from './hooks'

function visibleOptions(panel: Element): HTMLButtonElement[] {
  return Array.from(panel.querySelectorAll<HTMLButtonElement>('.kxed-select-option:not(:disabled)')).filter((item) => item.getClientRects().length > 0)
}

function focusOption(option: HTMLElement | undefined) {
  if (!option) return
  option.focus()
  if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
}

function handleSelectPanel(target: HTMLElement, event: KeyboardEvent): boolean {
  const panel = target.closest('.kxed-select-panel')
  if (!panel) return false
  if (target.classList.contains('kxed-options-search') && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
    const items = visibleOptions(panel)
    if (items.length === 0) return false
    event.preventDefault()
    focusOption(items[event.key === 'ArrowDown' ? 0 : items.length - 1])
    return true
  }
  if (!target.classList.contains('kxed-select-option') || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return false
  const items = visibleOptions(panel)
  const next = stepIndex(items.indexOf(target as HTMLButtonElement), items.length, event.key)
  if (next < 0) return false
  event.preventDefault()
  focusOption(items[next])
  return true
}

function handleTreeSearch(target: HTMLElement, event: KeyboardEvent): boolean {
  if (!target.classList.contains('kxed-options-search') || event.key !== 'ArrowDown') return false
  const tree = target.closest('.kxed-tree')
  const first = tree?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]:not([aria-disabled="true"])') || tree?.querySelector<HTMLElement>('[role="treeitem"]:not([aria-disabled="true"])')
  if (!first || first.getClientRects().length === 0) return false
  event.preventDefault()
  first.focus()
  return true
}

function handleCalendar(target: HTMLElement, event: KeyboardEvent): boolean {
  const picker = target.closest('.kxed-date-picker')
  if (!picker) return false
  const calendar = picker.querySelector<HTMLElement>('.kxed-calendar')
  if (!calendar || calendar.getClientRects().length === 0) return false
  if (!target.classList.contains('kxed-calendar-day')) {
    if (event.key !== 'ArrowDown') return false
    const entry = calendar.querySelector<HTMLElement>('.kxed-calendar-day[aria-selected="true"]:not(:disabled)') || calendar.querySelector<HTMLElement>('.kxed-calendar-day:not(:disabled)')
    if (!entry) return false
    event.preventDefault()
    entry.focus()
    return true
  }
  const cells = Array.from(calendar.querySelectorAll<HTMLButtonElement>('.kxed-calendar-day'))
  const enabled = cells.filter((cell) => !cell.disabled)
  if (enabled.length === 0) return false
  if (event.key === 'Home' || event.key === 'End') {
    event.preventDefault()
    enabled[event.key === 'Home' ? 0 : enabled.length - 1].focus()
    return true
  }
  const cols = calendar.dataset.kxedCalendarView === 'day' ? 7 : 3
  const deltas: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -cols, ArrowDown: cols }
  const delta = deltas[event.key]
  if (!delta) return false
  event.preventDefault()
  const step = delta < 0 ? -1 : 1
  for (let index = cells.indexOf(target as HTMLButtonElement) + delta; index >= 0 && index < cells.length; index += step) {
    if (!cells[index].disabled) {
      cells[index].focus()
      return true
    }
  }
  return true
}

export const pickerKeysPlugin: KxedPlugin = {
  name: 'kxed:picker-keys',
  setup() {
    const onKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || !(event.target instanceof HTMLElement)) return
      if (handleSelectPanel(event.target, event) || handleTreeSearch(event.target, event)) return
      handleCalendar(event.target, event)
    }
    document.addEventListener('keydown', onKeydown)
    return () => document.removeEventListener('keydown', onKeydown)
  },
}
