import { stepIndex } from '#runtime/dom/roving'
import { shownByAlpine } from '#runtime/behavior/alpine'
import type { KxedPlugin } from '#runtime/behavior/contract'

// combobox 的键盘导航。焦点始终留在 data-livecell-combobox 控件上，选项经 aria-activedescendant 指向；弹层开合由 Alpine 管，这里只移动当前项并在 Enter/Space 时替用户点击它。
const ACTIVE = 'data-kxed-active'

export function isNavigable(option: HTMLElement) {
  // 按钮选项等服务端回应时也带 aria-disabled，它仍是当前项，不能当禁用项跳过。
  const disabled = option.hasAttribute('disabled') || (option.getAttribute('aria-disabled') === 'true' && option.dataset.kxedBusy !== 'true')
  const group = option.closest<HTMLElement>('[role="group"]')
  return !disabled && !option.hidden && shownByAlpine(option) && (!group || shownByAlpine(group))
}

function textEntry(element: HTMLElement): element is HTMLInputElement | HTMLTextAreaElement {
  return element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement
}

// x-show 多半挂在 listbox 外面的浮层上，收起与否以控件的 aria-expanded 为准。
function popupOpen(control: HTMLElement, popup: HTMLElement) {
  return control.getAttribute('aria-expanded') !== 'false' && !popup.hidden && popup.style.display !== 'none'
}

function options(scope: Element) {
  return Array.from(scope.querySelectorAll<HTMLElement>('[role="option"]')).filter(isNavigable)
}

// 选项 id 按下标生成，恢复高亮时靠 key 认出同一项。enter：这一项的下一列渲染出来后移进去。
type Remembered = Map<string, { id: string; key: string | undefined; enter?: boolean }>

function unmark(popup: HTMLElement) {
  for (const other of Array.from(popup.querySelectorAll('[' + ACTIVE + ']'))) other.removeAttribute(ACTIVE)
}

function activate(control: HTMLElement, popup: HTMLElement, option: HTMLElement, remembered: Remembered) {
  unmark(popup)
  option.setAttribute(ACTIVE, '')
  control.setAttribute('aria-activedescendant', option.id)
  if (control.id) remembered.set(control.id, { id: option.id, key: option.dataset.livecellKey })
  if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
}

function clear(control: HTMLElement, remembered: Remembered) {
  control.removeAttribute('aria-activedescendant')
  const popup = document.getElementById(control.dataset.livecellCombobox ?? '')
  if (popup) unmark(popup)
  if (control.id) remembered.delete(control.id)
}

function keydown(control: HTMLElement, event: KeyboardEvent, remembered: Remembered) {
  const popup = document.getElementById(control.dataset.livecellCombobox ?? '')
  // hidden 属性由服务端决定（Mentions 没有查询词时），此时方向键与 Enter 保持输入框的原生行为。
  // Safari 结束组字的那次回车 isComposing 已是 false，只能靠 keyCode 229 认出。
  if (!popup || popup.hidden || event.defaultPrevented || event.isComposing || event.keyCode === 229) return
  const activeId = control.getAttribute('aria-activedescendant')
  const active = activeId ? document.getElementById(activeId) : null
  const current = active && popup.contains(active) ? active : null
  const key = event.key
  if (key === 'Escape') return clear(control, remembered)
  if (key === 'Enter' || (key === ' ' && !textEntry(control))) {
    if (!current || !popupOpen(control, popup)) return
    event.preventDefault()
    const check = key === ' ' ? current.querySelector<HTMLElement>('[data-kxed-check]') : null
    ;(check ?? current).click()
    return
  }
  // 搜索框里有字时左右键归光标。
  const caret = textEntry(control) && control.value !== ''
  if (key === 'ArrowRight' && !caret) return stepInto(control, popup, current, remembered, event)
  if (key === 'ArrowLeft' && !caret) return stepBack(control, popup, current, remembered, event)
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(key) || ((key === 'Home' || key === 'End') && textEntry(control))) return
  const scope = current?.closest('[role="listbox"]') ?? popup.querySelector('[role="listbox"]') ?? popup
  const list = options(scope)
  const next = stepIndex(current ? list.indexOf(current) : -1, list.length, key)
  if (next < 0) return
  event.preventDefault()
  activate(control, popup, list[next], remembered)
}

// 已展开项的下级在右边紧邻的一列。
function firstChild(popup: HTMLElement, option: HTMLElement) {
  if (!option.hasAttribute('data-kxed-expanded')) return undefined
  const lists = Array.from(popup.querySelectorAll('[role="listbox"]'))
  const next = lists[lists.findIndex((list) => list.contains(option)) + 1]
  return next ? options(next).at(0) : undefined
}

// Cascader 的多列：右方向键进入下一列，还没展开就先展开，渲染出来后由 restore 移进去。
function stepInto(control: HTMLElement, popup: HTMLElement, current: HTMLElement | null, remembered: Remembered, event: KeyboardEvent) {
  if (!current?.hasAttribute('data-kxed-expand')) return
  event.preventDefault()
  const child = firstChild(popup, current)
  if (child) return activate(control, popup, child, remembered)
  const entry = remembered.get(control.id)
  if (entry) entry.enter = true
  // 不用 click：change_on_select 下点击会连带选中。
  if (!current.hasAttribute('data-kxed-expanded')) current.dispatchEvent(new CustomEvent('kxed-expand', { bubbles: true }))
}

// Cascader 的多列：左方向键回到上一列里已展开的那一项。
function stepBack(control: HTMLElement, popup: HTMLElement, current: HTMLElement | null, remembered: Remembered, event: KeyboardEvent) {
  const lists = Array.from(popup.querySelectorAll('[role="listbox"]'))
  const index = current ? lists.indexOf(current.closest('[role="listbox"]') as Element) : -1
  if (index <= 0) return
  const expanded = lists[index - 1].querySelector<HTMLElement>('[data-kxed-expanded]')
  if (!expanded) return
  event.preventDefault()
  activate(control, popup, expanded, remembered)
}

// morph 会清掉服务端不渲染的 aria-activedescendant，选项还在时按 id 恢复，已不存在时清除。
function restore(remembered: Remembered) {
  for (const [controlId, { id, key, enter }] of Array.from(remembered)) {
    const control = document.getElementById(controlId)
    const option = document.getElementById(id)
    const popup = control ? document.getElementById(control.dataset.livecellCombobox ?? '') : null
    if (control && option && popup && popup.contains(option) && popupOpen(control, popup) && isNavigable(option) && option.dataset.livecellKey === key) {
      const child = enter ? firstChild(popup, option) : undefined
      activate(control, popup, child ?? option, remembered)
      const entry = remembered.get(controlId)
      // 懒加载的下级分两次到达，没出现前继续等。
      if (entry && !child) entry.enter = enter
    } else if (control) clear(control, remembered)
    else remembered.delete(controlId)
  }
}

export const comboboxPlugin: KxedPlugin = {
  name: 'kxed:combobox',
  setup(kxed) {
    const remembered: Remembered = new Map()
    const composing = new WeakSet<HTMLElement>()
    const disposeKeys = kxed.directive('combobox', ['keydown', 'input', 'compositionstart', 'compositionend'], (element, event) => {
      if (event.type === 'compositionstart') composing.add(element)
      else if (event.type === 'compositionend') composing.delete(element)
      else if (event.type === 'input') clear(element, remembered)
      else if (!composing.has(element)) keydown(element, event as KeyboardEvent, remembered)
    })
    const disposeMorph = kxed.hook('morph.updated', () => restore(remembered))
    return () => {
      disposeKeys()
      disposeMorph()
    }
  },
}
