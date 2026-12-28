import { nextFrame } from '#runtime/dom/frame'
import { FIELD_TOGGLE, nextFieldValue } from '#runtime/dom/optimistic-value'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { readSelectPlaceholder, selectFieldPath, selectHiddenInput, syncSelectPanelUi } from './select-sync'
import { finishLeaveIfStalled, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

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
const TRIGGERS = '.kxed-select-trigger,.kxed-tree-select-trigger,.kxed-date-input,.kxed-color-swatch-trigger,[role="combobox"]'
const ANCHOR_SELECTORS = ['.kxed-input-wrap', '.kxed-select-trigger', '.kxed-tree-select-trigger', '.kxed-color-swatch-trigger', '[role="combobox"]', '.kxed-input:not([type="hidden"])']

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

function valueSignature(value: unknown): string {
  if (value === undefined) return 'u:'
  if (value === null) return 'n:'
  if (Array.isArray(value)) return `a:${JSON.stringify(value)}`
  return `v:${String(value)}`
}

const CHOSEN = 'input[role="option"]:checked,button[role="option"][aria-selected="true"]'

// 非草稿的多选筛选：打开期间勾选只改本地，收起时整组一次提交。逐项提交会换页，下拉随之关闭，连勾的选项丢失。
function commitOnClose(root: HTMLElement, scope: { open: boolean }, kxed: KxedBrowser) {
  const path = () => root.querySelector?.('[data-kxed-commit-on-close]')?.getAttribute('data-kxed-commit-on-close')
  const chosen = () => Array.from(root.querySelectorAll<HTMLInputElement>(CHOSEN), (option) => option.dataset.kxedValue ?? option.value)
  let opened: string | null = null
  // 可搜索多选的选项、标签移除键都是 `$field.toggle` 按钮：捕获阶段拦下，runtime 见 defaultPrevented 就不发命令。
  const onToggle = (event: Event) => {
    if (!scope.open || !path() || !(event.target instanceof Element)) return
    const toggle = event.target.closest<HTMLElement>('[data-livecell-click="$field.toggle"]')
    if (!toggle) return
    const next = nextFieldValue(FIELD_TOGGLE, chosen(), JSON.parse(toggle.dataset.livecellParams || '[]'))
    if (!next) return
    event.preventDefault()
    syncSelectPanelUi(root, next.value)
  }
  // Tab 走出控件不会触发 click.outside，不收起就一直不提交。
  // 按下选项文字时浏览器把焦点交给最近的可聚焦祖先（如 `<main tabindex="-1">`），那不是离开控件。
  const onLeave = (event: FocusEvent) => {
    const next = event.relatedTarget
    if (scope.open && path() && next instanceof Node && !root.contains(next) && !next.contains(root)) scope.open = false
  }
  root.addEventListener?.('click', onToggle, true)
  root.addEventListener?.('focusout', onLeave)
  return {
    toggled(open: boolean) {
      const target = path()
      if (!target) return
      if (open) {
        opened = JSON.stringify(chosen())
        return
      }
      const value = chosen()
      if (opened !== null && JSON.stringify(value) !== opened) void kxed.request.batch({ updates: [{ path: target, value }], calls: [] }).catch(() => {})
      opened = null
    },
    stop: () => {
      root.removeEventListener?.('click', onToggle, true)
      root.removeEventListener?.('focusout', onLeave)
    },
  }
}

export function picker(options: PickerOptions = {}, kxed?: KxedBrowser): Component<PickerState> {
  let self: PickerState & AlpineMagics
  let floating: FloatingHandle | null = null
  let stopEffect: (() => void) | null = null
  let stopInputSync: (() => void) | null = null
  let commit: ReturnType<typeof commitOnClose> | null = null
  return {
    open: false,
    search: options.search ?? '',
    init() {
      self = this
      const root = self.$el
      if (root.classList.contains('kxed-select-panel')) {
        const placeholder = readSelectPlaceholder(root)
        const onHiddenChange = (event: Event) => {
          const target = event.target
          if (!(target instanceof HTMLInputElement) || target.type !== 'hidden') return
          if (selectHiddenInput(root) !== target) return
          syncSelectPanelUi(root, target.value, placeholder)
        }
        if (typeof root.addEventListener === 'function') {
          root.addEventListener('input', onHiddenChange)
          root.addEventListener('change', onHiddenChange)
          stopInputSync = () => {
            root.removeEventListener('input', onHiddenChange)
            root.removeEventListener('change', onHiddenChange)
          }
        }
        const alpine = typeof window !== 'undefined' ? window.Alpine : undefined
        if (kxed && typeof alpine?.effect === 'function') {
          let lastSeen: string | null = null
          const handle = alpine.effect(() => {
            const input = selectHiddenInput(root)
            const path = selectFieldPath(input)
            if (!path) return
            const nextValue = kxed.fields.get(path)
            const sig = valueSignature(nextValue)
            if (lastSeen === null) {
              lastSeen = sig
              return
            }
            if (sig === lastSeen) return
            lastSeen = sig
            syncSelectPanelUi(root, nextValue, placeholder)
          })
          stopEffect = () => {
            if (handle !== undefined && typeof alpine.release === 'function') alpine.release(handle)
          }
        }
      }
      commit = kxed ? commitOnClose(root, self, kxed) : null
      self.$watch('open', (value) => {
        commit?.toggled(Boolean(value))
        const popup = root.querySelector<HTMLElement>(POPUPS)
        if (value) {
          floating?.stop(true)
          floating = attachFloating(findAnchor(root), popup)
          const enterPopup = (panel: HTMLElement) => {
            if (!self.open || panel.getClientRects().length === 0) return
            floating?.update()
            // 可搜索单选在触发输入框里打字，焦点留在那里。
            if (root.querySelector('.kxed-select-search-input')) return
            const searchInput = panel.querySelector<HTMLInputElement>('.kxed-options-search')
            if (searchInput) return searchInput.focus({ preventScroll: true })
            if (panel.classList.contains('kxed-select-dropdown')) {
              const option = panel.querySelector<HTMLElement>('[role="option"][aria-selected="true"]:not(:disabled),input[role="option"]:checked:not(:disabled)') || panel.querySelector<HTMLElement>('[role="option"]:not(:disabled)')
              if (option) {
                option.focus({ preventScroll: true })
                if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
                return
              }
            }
            if (panel.classList.contains('kxed-tree-select-panel')) {
              return (panel.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]') || panel.querySelector<HTMLElement>('[role="treeitem"]:not([aria-disabled="true"])'))?.focus({ preventScroll: true })
            }
            if (panel.classList.contains('kxed-calendar')) {
              panel.querySelector<HTMLElement>('.kxed-calendar-day[tabindex="0"]:not(:disabled)')?.focus({ preventScroll: true })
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
        // 本地过滤的搜索词随下拉收起清掉，重开不沿用旧词；远程搜索的词归服务端状态，不动。
        const searchBox = root.querySelector<HTMLInputElement>('.kxed-options-search')
        if (searchBox && !searchBox.hasAttribute('data-livecell-model')) self.search = ''
        for (const control of Array.from(root.querySelectorAll('[aria-activedescendant]'))) control.removeAttribute('aria-activedescendant')
        for (const item of Array.from(root.querySelectorAll('[data-kxed-active]'))) item.removeAttribute('data-kxed-active')
        const active = document.activeElement
        if (!active || active === document.body || popup?.contains(active)) {
          ;(root.querySelector<HTMLElement>('.kxed-select-search-input') ?? root.querySelector<HTMLElement>(TRIGGERS))?.focus()
        }
        finishLeaveIfStalled(popup)
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
      stopEffect?.()
      stopEffect = null
      stopInputSync?.()
      stopInputSync = null
      commit?.stop()
      commit = null
    },
    escape(event) {
      if (!self.open) return
      event.stopPropagation()
      if (event.target instanceof HTMLInputElement && event.target.type === 'search') event.preventDefault()
      self.open = false
    },
  }
}
