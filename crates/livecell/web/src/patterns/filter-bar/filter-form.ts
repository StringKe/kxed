import type { KxedBrowser, KxedPlugin } from '#runtime/behavior/contract'

// 只在窄屏盖住页面的底部抽屉。
export const NARROW_FILTER_SHEET = '.kxed-query-filter:not([x-cloak], .kxed-query-leave), .kxed-bar-filter-drawer:not([x-cloak], .kxed-bar-drawer-leave, .kxed-filter-modal-leave)'

const FORM_SELECTOR = '[data-kxed-filter-form]'
const SUBMIT_SELECTOR = '[data-kxed-filter-submit]'
const IGNORED_INPUT_TYPES = new Set(['hidden', 'checkbox', 'radio', 'button', 'submit', 'reset', 'image', 'file'])
const OPEN_PICKER_ANCESTOR = '[aria-expanded="true"], .kxed-select-open, [role="listbox"], .kxed-select-dropdown, .kxed-tree-select-panel, .kxed-picker-popup, .kxed-calendar'
const PICKER_HOST = '.kxed-picker-root, .kxed-select-panel, .kxed-tree-select, .kxed-date-picker'

function isHiddenElement(element: HTMLElement): boolean {
  if (element.hidden || element.closest('[hidden],[inert]')) return true
  const probe = element as HTMLElement & { checkVisibility?: () => boolean }
  if (typeof probe.checkVisibility === 'function' && !probe.checkVisibility()) return true
  if (typeof window !== 'undefined' && typeof window.getComputedStyle === 'function') {
    const style = window.getComputedStyle(element)
    if (style.display === 'none' || style.visibility === 'hidden') return true
  } else if (element.style?.display === 'none' || element.style?.visibility === 'hidden') {
    return true
  }
  return false
}

function isExpandedPicker(target: HTMLElement): boolean {
  if (target.closest(OPEN_PICKER_ANCESTOR)) return true
  const host = target.closest(PICKER_HOST)
  return Boolean(host && (host.classList?.contains('kxed-select-open') || host.querySelector('[aria-expanded="true"]') !== null))
}

function findSubmitButton(form: Element): HTMLElement | null {
  const candidates = Array.from(form.querySelectorAll<HTMLElement>(SUBMIT_SELECTOR)).filter((button) => !button.hasAttribute('disabled') && button.getAttribute('aria-disabled') !== 'true')
  return candidates.find((button) => !isHiddenElement(button)) ?? candidates[0] ?? null
}

function isSubmittableInput(target: EventTarget | null): target is HTMLInputElement {
  if (!(target instanceof HTMLInputElement)) return false
  const type = (target.type || 'text').toLowerCase()
  return !IGNORED_INPUT_TYPES.has(type)
}

export function handleFilterFormKeydown(form: Element, event: KeyboardEvent): boolean {
  if (event.defaultPrevented || event.key !== 'Enter') return false
  if (event.isComposing || event.keyCode === 229 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false
  if (!isSubmittableInput(event.target) || !form.contains(event.target)) return false
  if (isExpandedPicker(event.target)) return false
  const submit = findSubmitButton(form)
  if (!submit) return false
  event.preventDefault()
  submit.click()
  return true
}

// 即时生效的数值区间在回车或焦点离开整组时两端一次提交：逐端提交时第一端的回执会换页，另一端正在输入的值丢失。
export function commitNumberRange(group: Element, event: Event, kxed: KxedBrowser) {
  if (event.type === 'keydown') {
    const { key, isComposing } = event as KeyboardEvent
    if (key !== 'Enter' || isComposing) return
  } else {
    const next = (event as FocusEvent).relatedTarget
    if (next instanceof Node && group.contains(next)) return
  }
  const inputs = Array.from(group.querySelectorAll<HTMLInputElement>('input[data-livecell-bind]'))
  if (!inputs.some((input) => input.value !== input.defaultValue)) return
  const updates = inputs.map((input) => ({ path: input.dataset.livecellBind!, value: input.value }))
  // 记为已提交：回车后再失焦、换页移除焦点输入时都会再触发 focusout。
  for (const input of inputs) input.defaultValue = input.value
  void kxed.request.batch({ updates, calls: [] }).catch(() => {})
}

// 筛选表单内的文本与数字输入框按 Enter 时触发提交按钮，保证 Livecell 防抖草稿在提交前自动刷出。
export const filterFormPlugin: KxedPlugin = {
  name: 'kxed:filter-form',
  setup(kxed) {
    const disposeDirective =
      typeof kxed?.directive === 'function'
        ? kxed.directive('filter-form', ['keydown'], (element, event) => {
            handleFilterFormKeydown(element, event as KeyboardEvent)
          })
        : () => {}
    const disposeRange = typeof kxed?.directive === 'function' ? kxed.directive('number-range', ['focusout', 'keydown'], (group, event) => commitNumberRange(group, event, kxed)) : () => {}
    const onKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return
      const form = event.target.closest(FORM_SELECTOR)
      if (form) handleFilterFormKeydown(form, event)
    }
    const canListen = typeof document !== 'undefined' && typeof document.addEventListener === 'function'
    const lifetime = new AbortController()
    if (canListen) {
      document.addEventListener('keydown', onKeydown, { signal: lifetime.signal })
    }
    return () => {
      disposeDirective()
      disposeRange()
      lifetime.abort()
    }
  },
}
