import { roveFocus, stepIndex } from '#runtime/dom/roving'
import type { KxedPlugin } from '#runtime/behavior/contract'

type CalendarFocusEdge = 'first' | 'last' | { index: number }

interface PendingCalendarFocus {
  calendar: HTMLElement
  calendarId: string
  edge: CalendarFocusEdge
}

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
  const first = tree?.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]:not([aria-disabled="true"])') || tree?.querySelector<HTMLElement>('[role="treeitem"]:not([aria-disabled="true"])')
  if (!first || first.getClientRects().length === 0) return false
  event.preventDefault()
  first.focus()
  return true
}

function calendarNavButton(calendar: HTMLElement, direction: -1 | 1): HTMLButtonElement | null {
  const explicit = calendar.querySelector<HTMLButtonElement>(`button[data-kxed-range-nav="${direction}"]`)
  if (explicit) return explicit.disabled ? null : explicit
  const navs = Array.from(calendar.querySelectorAll<HTMLButtonElement>('.kxed-calendar-nav'))
  if (navs.length < 2) return null
  const button = direction < 0 ? navs[0] : navs[navs.length - 1]
  return button && !button.disabled ? button : null
}

// 键盘只在本月的格子里走，越过月首月末翻月；焦点已经在相邻月的格子上时把它算进来。
function monthCells(calendar: HTMLElement, current?: HTMLElement): HTMLButtonElement[] {
  return Array.from(calendar.querySelectorAll<HTMLButtonElement>('.kxed-calendar-day')).filter((cell) => !cell.dataset.kxedOutside || cell === current)
}

function focusCalendarEdge(calendar: HTMLElement, edge: CalendarFocusEdge): boolean {
  const cells = monthCells(calendar)
  const enabled = cells.filter((cell) => !cell.disabled)
  if (enabled.length === 0) return false
  const target = edge === 'first' ? enabled[0] : edge === 'last' ? enabled[enabled.length - 1] : enabled[Math.max(0, Math.min(enabled.length - 1, edge.index))]
  if (!target) return false
  roveFocus(cells, target)
  return true
}

function handleTimeColumn(target: HTMLElement, event: KeyboardEvent): boolean {
  if (!target.classList.contains('kxed-time-cell') || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return false
  const list = target.closest('.kxed-time-col-list')
  if (!list) return false
  const cells = Array.from(list.querySelectorAll<HTMLButtonElement>('.kxed-time-cell'))
  const enabled = cells.filter((cell) => !cell.disabled)
  const next = stepIndex(enabled.indexOf(target as HTMLButtonElement), enabled.length, event.key)
  if (next < 0) return false
  event.preventDefault()
  roveFocus(cells, enabled[next])
  if (typeof enabled[next].scrollIntoView === 'function') enabled[next].scrollIntoView({ block: 'nearest' })
  return true
}

function handleCalendar(target: HTMLElement, event: KeyboardEvent, deferFocus: (pending: PendingCalendarFocus | null) => void): boolean {
  const picker = target.closest('.kxed-date-picker')
  if (!picker) return false
  const calendar = picker.querySelector<HTMLElement>('.kxed-calendar')
  if (!calendar || calendar.getClientRects().length === 0) return false
  if (!target.classList.contains('kxed-calendar-day')) {
    if (event.key !== 'ArrowDown') return false
    const entry = calendar.querySelector<HTMLElement>('.kxed-calendar-day[tabindex="0"]:not(:disabled)')
    if (!entry) return false
    event.preventDefault()
    entry.focus()
    return true
  }
  const cells = monthCells(calendar, target)
  const enabled = cells.filter((cell) => !cell.disabled)
  if (enabled.length === 0) return false
  if (event.key === 'Home' || event.key === 'End') {
    event.preventDefault()
    roveFocus(cells, enabled[event.key === 'Home' ? 0 : enabled.length - 1])
    return true
  }

  const stepMonth = (direction: -1 | 1, edge: CalendarFocusEdge) => {
    const nav = calendarNavButton(calendar, direction)
    if (!nav) return
    const beforeFirst = cells[0]
    const beforeTitle = calendar.querySelector('.kxed-calendar-title')?.textContent ?? ''
    nav.click()
    const afterFirst = calendar.querySelector<HTMLButtonElement>('.kxed-calendar-day')
    const afterTitle = calendar.querySelector('.kxed-calendar-title')?.textContent ?? ''
    if (afterFirst !== beforeFirst || afterTitle !== beforeTitle) {
      deferFocus(null)
      focusCalendarEdge(calendar, edge)
    } else {
      deferFocus({ calendar, calendarId: calendar.id, edge })
    }
  }

  if (event.key === 'PageUp' || event.key === 'PageDown') {
    event.preventDefault()
    const currentIndex = enabled.indexOf(target as HTMLButtonElement)
    stepMonth(event.key === 'PageUp' ? -1 : 1, { index: currentIndex >= 0 ? currentIndex : 0 })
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
      roveFocus(cells, cells[index])
      return true
    }
  }
  stepMonth(delta < 0 ? -1 : 1, delta < 0 ? 'last' : 'first')
  return true
}

export const pickerKeysPlugin: KxedPlugin = {
  name: 'kxed:picker-keys',
  setup(kxed) {
    let pendingFocus: PendingCalendarFocus | null = null
    const deferFocus = (next: PendingCalendarFocus | null) => {
      pendingFocus = next
    }
    const onKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || !(event.target instanceof HTMLElement)) return
      if (handleSelectPanel(event.target, event) || handleTreeSearch(event.target, event) || handleTimeColumn(event.target, event)) return
      handleCalendar(event.target, event, deferFocus)
    }
    const disposers =
      typeof kxed?.hook === 'function'
        ? [
            kxed.hook('morph.updated', () => {
              if (!pendingFocus) return
              const { calendar, calendarId, edge } = pendingFocus
              pendingFocus = null
              const target = calendar.isConnected ? calendar : calendarId ? document.getElementById(calendarId) : null
              if (target && target.getClientRects().length > 0) focusCalendarEdge(target, edge)
            }),
            kxed.hook('page.changed', () => {
              pendingFocus = null
            }),
          ]
        : []
    document.addEventListener('keydown', onKeydown)
    return () => {
      pendingFocus = null
      document.removeEventListener('keydown', onKeydown)
      for (const dispose of disposers) dispose()
    }
  },
}
