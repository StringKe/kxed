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

const REMOVE_CONDITION = '.kxed-filter-builder-remove'

// 移除条件后服务端 morph 会摘掉被点的移除键，焦点落回 body；改落到同位置（最后一行被删时是新的最后一行）的移除键，没有条件了就落到「添加条件」键，键盘用户留在弹窗里。
function focusAfterRemove(builder: Element | null, index: number) {
  const removes = builder ? Array.from(builder.querySelectorAll<HTMLElement>(REMOVE_CONDITION)) : []
  const target = removes[Math.min(index, removes.length - 1)] ?? builder?.querySelector<HTMLElement>('.kxed-filter-builder-add:not([disabled])')
  target?.focus()
}

// 筛选表单内的文本与数字输入框按 Enter 时触发提交按钮，保证 Livecell 防抖草稿在提交前自动刷出。
export const filterFormPlugin: KxedPlugin = {
  name: 'kxed:filter-form',
  setup(kxed) {
    let removed: { key: string; index: number } | null = null
    const remember = (event: Event) => {
      const key = event.target instanceof Element ? event.target.closest(REMOVE_CONDITION) : null
      const builder = key?.closest('.kxed-filter-builder')
      removed = key && builder ? { key: builder.getAttribute('data-livecell-key') ?? '', index: Array.from(builder.querySelectorAll(REMOVE_CONDITION)).indexOf(key) } : null
    }
    const disposeHook =
      typeof kxed?.hook === 'function'
        ? kxed.hook('morph.updated', () => {
            const pending = removed
            const active = document.activeElement
            if (!pending) return
            // 移除请求还在路上时，被点的键仍连着也仍有焦点，等真正移除它的那次 morph。
            if (active && active !== document.body && active.isConnected) {
              if (!active.matches(REMOVE_CONDITION)) removed = null
              return
            }
            removed = null
            focusAfterRemove(document.querySelector(`[data-livecell-key="${CSS.escape(pending.key)}"]`), pending.index)
          })
        : () => {}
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
      document.addEventListener('click', remember, true)
    }
    return () => {
      disposeDirective()
      disposeHook()
      if (canListen) {
        document.removeEventListener('keydown', onKeydown)
        document.removeEventListener('click', remember, true)
      }
    }
  },
}
