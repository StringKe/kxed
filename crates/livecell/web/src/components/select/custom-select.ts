import { dispatchFieldEvents } from '#runtime/dom/field-write'
import type { KxedPlugin } from '#runtime/behavior/contract'
import { removeSelectTagValue } from './select-sync'

interface PickerScope {
  open?: unknown
}

const REMOVE_TAG_SELECTOR = '[data-kxed-select-remove-tag]'

function ownedBy<T extends Element>(element: T | null, root: HTMLElement): T | null {
  return element && element.closest('[data-livecell-custom-select]') === root ? element : null
}

function closePicker(root: HTMLElement) {
  const alpine = typeof window !== 'undefined' ? (window.Alpine as { $data?: (element: Element) => PickerScope | undefined } | undefined) : undefined
  const scope = alpine?.$data?.(root)
  if (scope && typeof scope.open === 'boolean') scope.open = false
}

function handleClick(root: HTMLElement, event: Event) {
  if (!(event.target instanceof Element) || event.defaultPrevented) return
  const option = ownedBy(event.target.closest<HTMLElement>('[role="option"]'), root)
  if (!option || option.hasAttribute('disabled') || option.getAttribute('aria-disabled') === 'true') return
  const input = ownedBy(root.querySelector<HTMLInputElement>('input[type="hidden"][data-kxed-select-input]'), root)
  if (input?.disabled) return
  const value = option.dataset.kxedValue ?? ''
  // 选回当前值只收起下拉，不派发：派发会让 runtime 回传一次没有变化的字段。
  if (input && input.value === value) {
    closePicker(root)
    return
  }
  const label = option.dataset.kxedLabel ?? (option.textContent || '').trim()
  if (input) input.value = value
  const display = ownedBy(root.querySelector<HTMLElement>('[data-kxed-select-label]'), root)
  if (display) display.textContent = label
  for (const item of Array.from(root.querySelectorAll<HTMLElement>('[role="option"]'))) {
    if (ownedBy(item, root)) item.setAttribute('aria-selected', String(item === option))
  }
  closePicker(root)
  if (input) dispatchFieldEvents(input)
}

function handleTagRemoveClick(event: MouseEvent) {
  if (event.defaultPrevented || !(event.target instanceof Element)) return
  const button = event.target.closest<HTMLElement>(REMOVE_TAG_SELECTOR)
  if (!button || button.hasAttribute('disabled') || button.getAttribute('aria-disabled') === 'true') return
  const panel = button.closest<HTMLElement>('.kxed-select-panel')
  if (!panel) return
  if (button.hasAttribute('data-livecell-click')) return
  const removeVal = button.dataset.kxedSelectRemoveTag || button.getAttribute('data-kxed-value') || button.closest<HTMLElement>('[data-kxed-value]')?.dataset.kxedValue || ''
  if (!removeVal) return
  event.preventDefault()
  event.stopPropagation()
  removeSelectTagValue(panel, removeVal, button)
}

function handleTagRemoveKeydown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.key !== 'Backspace' || event.altKey || event.ctrlKey || event.metaKey) return
  if (!(event.target instanceof HTMLElement)) return
  const panel = event.target.closest<HTMLElement>('.kxed-select-panel')
  if (!panel) return
  const removeBtn = event.target.closest<HTMLElement>(REMOVE_TAG_SELECTOR)
  if (removeBtn && !removeBtn.hasAttribute('disabled') && removeBtn.getAttribute('aria-disabled') !== 'true') {
    event.preventDefault()
    removeBtn.click()
    return
  }
  if (!event.target.classList.contains('kxed-select-trigger')) return
  const buttons = Array.from(panel.querySelectorAll<HTMLElement>(REMOVE_TAG_SELECTOR)).filter((btn) => btn.closest('.kxed-select-panel') === panel && !btn.hasAttribute('disabled') && btn.getAttribute('aria-disabled') !== 'true')
  const last = buttons[buttons.length - 1]
  if (!last) return
  event.preventDefault()
  last.click()
}

export const customSelectPlugin: KxedPlugin = {
  name: 'kxed:custom-select',
  setup(kxed) {
    const disposeDirective = kxed.directive('custom-select', ['click'], (root, event) => handleClick(root, event))
    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
      document.addEventListener('click', handleTagRemoveClick, true)
      document.addEventListener('keydown', handleTagRemoveKeydown)
    }
    return () => {
      disposeDirective()
      if (typeof document !== 'undefined' && typeof document.removeEventListener === 'function') {
        document.removeEventListener('click', handleTagRemoveClick, true)
        document.removeEventListener('keydown', handleTagRemoveKeydown)
      }
    }
  },
}
