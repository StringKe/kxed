import type { KxedPlugin } from './hooks'

interface PickerScope {
  open?: unknown
}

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
  const label = option.dataset.kxedLabel ?? (option.textContent || '').trim()
  if (input) input.value = value
  const display = ownedBy(root.querySelector<HTMLElement>('[data-kxed-select-label]'), root)
  if (display) display.textContent = label
  for (const item of Array.from(root.querySelectorAll<HTMLElement>('[role="option"]'))) {
    if (ownedBy(item, root)) item.setAttribute('aria-selected', String(item === option))
  }
  closePicker(root)
  if (input) {
    input.dispatchEvent(new Event('input', { bubbles: true }))
    input.dispatchEvent(new Event('change', { bubbles: true }))
  }
}

export const customSelectPlugin: KxedPlugin = {
  name: 'kxed:custom-select',
  setup(kxed) {
    return kxed.directive('custom-select', ['click'], (root, event) => handleClick(root, event))
  },
}
