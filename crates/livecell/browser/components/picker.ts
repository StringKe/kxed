import { attachFloating, type FloatingHandle } from '../extensions/floating'
import { finishLeaveIfStalled, nextFrame, type AlpineMagics, type Component } from './alpine'

export interface PickerOptions {
  search?: string
}

interface PickerState {
  open: boolean
  search: string
  init(): void
  destroy(): void
  escape(event: KeyboardEvent): void
}

const POPUPS = '.kxed-picker-popup,.kxed-select-dropdown,.kxed-tree-select-panel,.kxed-calendar'
const TRIGGERS = '.kxed-select-trigger,.kxed-tree-select-trigger,.kxed-date-trigger,.kxed-color-swatch-trigger,[role="combobox"]'
const ANCHOR_SELECTORS = ['.kxed-input-wrap', '.kxed-select-trigger', '.kxed-tree-select-trigger', '.kxed-date-trigger', '.kxed-color-swatch-trigger', '[role="combobox"]', '.kxed-input:not([type="hidden"])']

function isHiddenAnchor(el: HTMLElement): boolean {
  if (el.tagName === 'INPUT' && (el as HTMLInputElement).type === 'hidden') return true
  if (el.hasAttribute('hidden')) return true
  if (typeof el.getClientRects === 'function' && el.getClientRects().length === 0) return true
  return false
}

function findAnchor(root: HTMLElement): HTMLElement {
  const children = (Array.from(root.children) as HTMLElement[]).filter((child) => !isHiddenAnchor(child))
  for (const selector of ANCHOR_SELECTORS) {
    const direct = children.find((child) => typeof child.matches === 'function' && child.matches(selector))
    if (direct) return direct
  }
  for (const selector of ANCHOR_SELECTORS) {
    const nested = Array.from(root.querySelectorAll<HTMLElement>(selector)).find((el) => !isHiddenAnchor(el))
    if (nested) return nested
  }
  return root
}

function whenPopupShown(popup: HTMLElement | null, done: (element: HTMLElement) => void, frames = 4) {
  if (!popup) return
  if (popup.getClientRects().length > 0 || frames === 0) done(popup)
  else nextFrame(() => whenPopupShown(popup, done, frames - 1))
}

export function picker(options: PickerOptions = {}): Component<PickerState> {
  let self: PickerState & AlpineMagics
  let floating: FloatingHandle | null = null
  return {
    open: false,
    search: options.search ?? '',
    init() {
      self = this
      const root = this.$el
      self.$watch('open', (value) => {
        const popup = root.querySelector<HTMLElement>(POPUPS)
        if (value) {
          floating?.stop(true)
          floating = attachFloating(findAnchor(root), popup)
          const textInput = root.querySelector<HTMLElement>('.kxed-input-wrap > input.kxed-input')
          const fromTextInput = !!textInput && document.activeElement === textInput
          const enterPopup = (panel: HTMLElement) => {
            if (!self.open || panel.getClientRects().length === 0) return
            floating?.update()
            const searchInput = panel.querySelector<HTMLInputElement>('.kxed-options-search')
            if (searchInput) return searchInput.focus({ preventScroll: true })
            if (panel.classList.contains('kxed-select-dropdown')) {
              const option = panel.querySelector<HTMLElement>('[role="option"][aria-selected="true"]:not(:disabled)') || panel.querySelector<HTMLElement>('[role="option"]:not(:disabled)')
              if (option) {
                option.focus({ preventScroll: true })
                if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
                return
              }
            }
            if (panel.classList.contains('kxed-tree-select-panel')) {
              return (panel.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]') || panel.querySelector<HTMLElement>('[role="treeitem"]:not([aria-disabled="true"])'))?.focus({ preventScroll: true })
            }
            if (!fromTextInput && panel.classList.contains('kxed-calendar')) {
              const day = panel.querySelector<HTMLElement>('.kxed-calendar-day[aria-selected="true"]:not(:disabled)') || panel.querySelector<HTMLElement>('.kxed-calendar-day:not(:disabled)')
              day?.focus({ preventScroll: true })
            }
          }
          queueMicrotask(() => {
            whenPopupShown(popup, enterPopup)
            finishLeaveIfStalled(popup, () => popup && enterPopup(popup))
          })
          return
        }
        floating?.stop()
        floating = null
        for (const control of Array.from(root.querySelectorAll('[aria-activedescendant]'))) control.removeAttribute('aria-activedescendant')
        for (const item of Array.from(root.querySelectorAll('[data-kxed-active]'))) item.removeAttribute('data-kxed-active')
        const active = document.activeElement
        if (!active || active === document.body || popup?.contains(active)) {
          root.querySelector<HTMLElement>(TRIGGERS)?.focus()
        }
        finishLeaveIfStalled(popup)
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
    },
    escape(event) {
      if (!self.open) return
      event.stopPropagation()
      if (event.target instanceof HTMLInputElement && event.target.type === 'search') event.preventDefault()
      self.open = false
    },
  }
}
