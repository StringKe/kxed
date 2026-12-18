import type { KxedPlugin } from './hooks'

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
    const onKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return
      const form = event.target.closest(FORM_SELECTOR)
      if (form) handleFilterFormKeydown(form, event)
    }
    const canListen = typeof document !== 'undefined' && typeof document.addEventListener === 'function'
    if (canListen) {
      document.addEventListener('keydown', onKeydown)
    }
    return () => {
      disposeDirective()
      if (canListen) {
        document.removeEventListener('keydown', onKeydown)
      }
    }
  },
}
