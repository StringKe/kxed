import type { KxedPlugin } from './hooks'

// combobox 的键盘导航。焦点始终留在 data-livecell-combobox 控件上，选项经 aria-activedescendant 指向；弹层开合由 Alpine 管，这里只移动当前项并在 Enter/Space 时替用户点击它。
const ACTIVE = 'data-kxed-active'

export function stepIndex(current: number, length: number, key: string): number {
  if (length === 0) return -1
  if (key === 'ArrowDown') return current < 0 ? 0 : (current + 1) % length
  if (key === 'ArrowUp') return current <= 0 ? length - 1 : current - 1
  if (key === 'Home') return 0
  if (key === 'End') return length - 1
  return current
}

export function isNavigable(option: HTMLElement): boolean {
  return option.getAttribute('aria-disabled') !== 'true' && !option.hidden && option.style.display !== 'none'
}

function textEntry(element: HTMLElement) {
  return element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement
}

function popupOpen(popup: HTMLElement) {
  return !popup.hidden && popup.style.display !== 'none'
}

function options(scope: Element): HTMLElement[] {
  return Array.from(scope.querySelectorAll<HTMLElement>('[role="option"]')).filter(isNavigable)
}

function activate(control: HTMLElement, popup: HTMLElement, option: HTMLElement, remembered: Map<string, string>) {
  for (const other of Array.from(popup.querySelectorAll('[' + ACTIVE + ']'))) other.removeAttribute(ACTIVE)
  option.setAttribute(ACTIVE, '')
  control.setAttribute('aria-activedescendant', option.id)
  if (control.id) remembered.set(control.id, option.id)
  if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
}

function clear(control: HTMLElement, remembered: Map<string, string>) {
  control.removeAttribute('aria-activedescendant')
  if (control.id) remembered.delete(control.id)
}

function keydown(control: HTMLElement, event: KeyboardEvent, remembered: Map<string, string>) {
  const popup = document.getElementById(control.dataset.livecellCombobox || '')
  // hidden 属性由服务端决定（Mentions 没有查询词时），此时方向键与 Enter 保持输入框的原生行为。
  if (!popup || popup.hidden || event.defaultPrevented) return
  const activeId = control.getAttribute('aria-activedescendant')
  const active = activeId ? document.getElementById(activeId) : null
  const current = active && popup.contains(active) ? active : null
  const key = event.key
  if (key === 'Escape') return clear(control, remembered)
  if (key === 'Enter' || (key === ' ' && !textEntry(control))) {
    if (!current || !popupOpen(popup)) return
    event.preventDefault()
    const check = key === ' ' ? current.querySelector<HTMLElement>('[data-kxed-check]') : null
    ;(check || current).click()
    return
  }
  if (key === 'ArrowRight' && !textEntry(control)) {
    if (current && current.hasAttribute('data-kxed-expand')) {
      event.preventDefault()
      current.click()
    }
    return
  }
  if (key === 'ArrowLeft' && !textEntry(control)) return stepBack(control, popup, current, remembered, event)
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(key) || ((key === 'Home' || key === 'End') && textEntry(control))) return
  const scope = current?.closest('[role="listbox"]') || popup.querySelector('[role="listbox"]') || popup
  const list = options(scope)
  const next = stepIndex(current ? list.indexOf(current) : -1, list.length, key)
  if (next < 0) return
  event.preventDefault()
  activate(control, popup, list[next], remembered)
}

// Cascader 的多列：左方向键回到上一列里已展开的那一项。
function stepBack(control: HTMLElement, popup: HTMLElement, current: HTMLElement | null, remembered: Map<string, string>, event: KeyboardEvent) {
  const lists = Array.from(popup.querySelectorAll('[role="listbox"]'))
  const index = current ? lists.indexOf(current.closest('[role="listbox"]') as Element) : -1
  if (index <= 0) return
  const expanded = lists[index - 1].querySelector<HTMLElement>('[data-kxed-expanded]')
  if (!expanded) return
  event.preventDefault()
  activate(control, popup, expanded, remembered)
}

// morph 会清掉服务端不渲染的 aria-activedescendant，选项还在时按 id 恢复，已不存在时清除。
function restore(remembered: Map<string, string>) {
  for (const [controlId, optionId] of Array.from(remembered)) {
    const control = document.getElementById(controlId)
    const option = document.getElementById(optionId)
    const popup = control ? document.getElementById(control.dataset.livecellCombobox || '') : null
    if (control && option && popup && popup.contains(option) && popupOpen(popup) && isNavigable(option)) activate(control, popup, option, remembered)
    else if (control) clear(control, remembered)
    else remembered.delete(controlId)
  }
}

export const comboboxPlugin: KxedPlugin = {
  name: 'kxed:combobox',
  setup(kxed) {
    const remembered = new Map<string, string>()
    const disposeKeys = kxed.directive('combobox', ['keydown'], (element, event) => keydown(element, event as KeyboardEvent, remembered))
    const disposeMorph = kxed.hook('morph.updated', () => restore(remembered))
    return () => {
      disposeKeys()
      disposeMorph()
    }
  },
}
