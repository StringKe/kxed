import { nextFrame } from '#runtime/dom/frame'
import { announceResultsSoon } from '#runtime/ui/announce-results'
import { FIELD_TOGGLE, nextFieldValue } from '#runtime/dom/optimistic-value'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { rememberRange } from './picker-restore'
import { readSelectPlaceholder, selectFieldPath, selectHiddenInput, syncSelectPanelUi } from './select-sync'
import { finishLeaveIfStalled, component, emitInput, type AlpineMagics } from '#runtime/behavior/alpine'

export interface PickerOptions {
  search?: string
}

const POPUPS = '.kxed-picker-popup,.kxed-select-dropdown,.kxed-tree-select-panel,.kxed-calendar'
const TRIGGERS = '.kxed-select-trigger,.kxed-tree-select-trigger,.kxed-date-input,.kxed-color-swatch-trigger,[role="combobox"]'
const ANCHOR_SELECTORS = ['.kxed-input-wrap', '.kxed-select-trigger', '.kxed-tree-select-trigger', '.kxed-color-swatch-trigger', '[role="combobox"]', '.kxed-input:not([type="hidden"])']

function isHiddenAnchor(el: HTMLElement) {
  if (el.tagName === 'INPUT' && (el as HTMLInputElement).type === 'hidden') return true
  if (el.hasAttribute('hidden')) return true
  if (typeof el.getClientRects === 'function' && el.getClientRects().length === 0) return true
  return false
}

function findAnchor(root: HTMLElement) {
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

// 清除键与标签移除键在触发器里：它们的 click 要冒泡到 document 让 runtime 派发事件，所以不 stop，由触发器自己跳过。
function onOwnAction(event: Event) {
  return event.target instanceof Element && (event.currentTarget as Element).contains(event.target.closest('[data-livecell-click]'))
}

const OPTIONS = '[role="option"]'

// 本地过滤按 data-livecell-label 比对；搜索词为空时全部命中。
function labelMatches(option: HTMLElement, search: string) {
  return search === '' || (option.dataset.livecellLabel ?? '').toLowerCase().includes(search.toLowerCase())
}

function whenPopupShown(popup: HTMLElement | null, done: (element: HTMLElement) => void, frames = 4) {
  if (!popup) return
  if (popup.getClientRects().length > 0 || frames === 0) done(popup)
  else nextFrame(() => whenPopupShown(popup, done, frames - 1))
}

function valueSignature(value: unknown) {
  if (value === undefined) return 'u:'
  if (value === null) return 'n:'
  if (Array.isArray(value)) return `a:${JSON.stringify(value)}`
  return `v:${String(value as string | number | boolean)}`
}

// Tab 移出控件不触发 click.outside：可搜索 Select 与收起才提交的筛选靠失焦收起。
const CLOSES_ON_LEAVE = '[data-kxed-commit-on-close],.kxed-select-panel .kxed-options-search[data-livecell-combobox]'

const CHOSEN = 'input[role="option"]:checked,button[role="option"][aria-selected="true"]'

// 非草稿的多选筛选：打开期间勾选只改本地，收起时整组一次提交。逐项提交会换页，下拉随之关闭，连勾的选项丢失。
function commitOnClose(root: HTMLElement, scope: { open: boolean }, kxed: KxedBrowser, signal: AbortSignal) {
  const path = () => root.querySelector?.('[data-kxed-commit-on-close]')?.getAttribute('data-kxed-commit-on-close')
  // 远程搜索的已选项不一定在当前这一页，触发器上的标签补齐列表里没有的。
  const chosen = () => {
    const listed = Array.from(root.querySelectorAll<HTMLInputElement>(CHOSEN), (option) => option.dataset.kxedValue ?? option.value)
    const tagged = Array.from(root.querySelectorAll<HTMLElement>('[data-kxed-select-tag-value]'), (tag) => tag.dataset.kxedSelectTagValue ?? '')
    return [...new Set([...listed, ...tagged])]
  }
  const signature = (values: readonly string[]) => JSON.stringify([...values].sort())
  let opened: string | null = null
  // 可搜索多选打开期间的选择以它为准：远程搜索的更新会把页面改回服务端还不知道这些勾选的样子。
  let pending: string[] | null = null
  let updates: MutationObserver | null = null
  const labels = new Map<string, string>()
  const show = (values: string[]) => {
    if (signature(chosen()) !== signature(values)) syncSelectPanelUi(root, values, undefined, labels)
    updates?.takeRecords()
  }
  const settle = () => {
    updates?.disconnect()
    updates = null
    pending = null
  }
  signal.addEventListener('abort', settle, { once: true })
  // 可搜索多选的选项、标签移除键都是 `$field.toggle` 按钮：捕获阶段拦下，runtime 见 defaultPrevented 就不发命令。
  const onToggle = (event: Event) => {
    if (!scope.open || !path() || !(event.target instanceof Element)) return
    const toggle = event.target.closest<HTMLElement>('[data-livecell-click="$field.toggle"]')
    if (!toggle) return
    const next = nextFieldValue(FIELD_TOGGLE, pending ?? chosen(), JSON.parse(toggle.dataset.livecellParams || '[]'))
    if (!next) return
    event.preventDefault()
    const { kxedValue, livecellLabel } = toggle.dataset
    if (kxedValue !== undefined && livecellLabel) labels.set(kxedValue, livecellLabel)
    pending = (next.value as unknown[]).map(String)
    show(pending)
  }
  root.addEventListener?.('click', onToggle, { capture: true, signal })
  return {
    toggled(open: boolean) {
      const target = path()
      if (!target) return
      if (open) {
        opened = signature(chosen())
        if (root.classList.contains('kxed-select-panel')) {
          pending = chosen()
          updates = new MutationObserver(() => pending && show(pending))
          updates.observe(root, { subtree: true, childList: true, attributeFilter: ['aria-selected'] })
        }
        return
      }
      const value = pending ?? chosen()
      settle()
      if (opened !== null && signature(value) !== opened) void kxed.request.batch({ updates: [{ path: target, value }], calls: [] }).catch(() => {})
      opened = null
    },
  }
}

let lists = 0

export function picker(options: PickerOptions = {}, kxed?: KxedBrowser) {
  const listId = `kxed-listbox-${++lists}`
  let self: ReturnType<typeof picker> & AlpineMagics
  let floating: FloatingHandle | null = null
  let stopEffect: (() => void) | null = null
  let lifetime: AbortController | undefined
  let commit: ReturnType<typeof commitOnClose> | null = null
  let restore: (() => void) | null = null
  const anyMatches = (scope: HTMLElement) => {
    void self.optionsRevision
    const search = self.search
    return search === '' || Array.from(scope.querySelectorAll<HTMLElement>(OPTIONS)).some((option) => labelMatches(option, search))
  }
  return component({
    open: false,
    search: options.search ?? '',
    optionsRevision: 0,
    init() {
      self = this
      const root = self.$el
      lifetime = new AbortController()
      const { signal } = lifetime
      if (root.classList.contains('kxed-select-panel')) {
        // 服务端只把初始搜索词写在搜索框的 value 上，x-model 绑定前先接过来。
        self.search ||= root.querySelector?.('.kxed-options-search')?.getAttribute('value') ?? ''
        const placeholder = readSelectPlaceholder(root)
        const onHiddenChange = (event: Event) => {
          const target = event.target
          if (!(target instanceof HTMLInputElement) || target.type !== 'hidden') return
          if (selectHiddenInput(root) !== target) return
          syncSelectPanelUi(root, target.value, placeholder)
        }
        if (typeof root.addEventListener === 'function') {
          root.addEventListener('input', onHiddenChange, { signal })
          root.addEventListener('change', onHiddenChange, { signal })
        }
        // 本地过滤停下来后念出剩几项；远程搜索的结果由服务端更新念。
        self.$watch('search', () => {
          if (!self.open || root.querySelector('input:not([type="hidden"])[data-livecell-model]')) return
          announceResultsSoon(() => Array.from(root.querySelectorAll<HTMLElement>(OPTIONS)).filter((option) => labelMatches(option, self.search)).length, root)
        })
        // 本地过滤读选项节点上的标签，Alpine 跟踪不到节点：服务端补丁增删或改名选项后靠版本号重算。
        const changes = new MutationObserver(() => {
          self.optionsRevision += 1
        })
        changes.observe(root, { subtree: true, childList: true, attributeFilter: ['data-livecell-label'] })
        signal.addEventListener('abort', () => changes.disconnect(), { once: true })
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
      commit = kxed ? commitOnClose(root, self, kxed, signal) : null
      let leaving = false
      const onBlur = (event: FocusEvent) => {
        // 按下选项文字时浏览器把焦点交给最近的可聚焦祖先（如 `<main tabindex="-1">`），那不是离开控件。
        const next = event.relatedTarget
        if (!self.open || !root.querySelector(CLOSES_ON_LEAVE) || !(next instanceof Node) || root.contains(next) || next.contains(root)) return
        leaving = true
        self.open = false
      }
      root.addEventListener?.('blur', onBlur, { capture: true, signal })
      self.$watch('open', (value) => {
        commit?.toggled(Boolean(value))
        const popup = root.querySelector<HTMLElement>(POPUPS)
        if (value) {
          restore = root.hasAttribute('data-livecell-date-range') ? rememberRange(root) : null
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
              const option = panel.querySelector<HTMLElement>('[role="option"][aria-selected="true"]:not(:disabled),input[role="option"]:checked:not(:disabled)') ?? panel.querySelector<HTMLElement>('[role="option"]:not(:disabled)')
              if (option) {
                option.focus({ preventScroll: true })
                if (typeof option.scrollIntoView === 'function') option.scrollIntoView({ block: 'nearest' })
                return
              }
            }
            if (panel.classList.contains('kxed-tree-select-panel')) {
              return (panel.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]') ?? panel.querySelector<HTMLElement>('[role="treeitem"]:not([aria-disabled="true"])'))?.focus({ preventScroll: true })
            }
            if (panel.classList.contains('kxed-calendar')) {
              panel.querySelector<HTMLElement>('.kxed-calendar-day[tabindex="0"]:not(:disabled)')?.focus({ preventScroll: true })
            }
            if (panel.classList.contains('kxed-time-panel')) {
              const cell = panel.querySelector<HTMLElement>('.kxed-time-cell[tabindex="0"]:not(:disabled)') ?? panel.querySelector<HTMLElement>('.kxed-time-preset:not(:disabled)')
              cell?.focus({ preventScroll: true })
              if (typeof cell?.scrollIntoView === 'function') cell.scrollIntoView({ block: 'nearest' })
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
        // 因失焦收起时 activeElement 是 body，新焦点还没落定；这时聚焦触发器会把用户困在控件里。
        const left = leaving
        leaving = false
        if (!left && (!active || active === document.body || popup?.contains(active))) {
          ;(root.querySelector<HTMLElement>('.kxed-select-search-input') ?? root.querySelector<HTMLElement>(TRIGGERS))?.focus()
        }
        // 点选即写入，收起都保留当前值；只有区间单选了起点不成有效值，收起时还原。放在归还焦点之后：重画月历会移除当前聚焦的日格。
        if (root.dataset.kxedRangePhase === 'picking') restore?.()
        restore = null
        finishLeaveIfStalled(popup)
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
      stopEffect?.()
      stopEffect = null
      lifetime?.abort()
      commit = null
    },
    escape(event: KeyboardEvent) {
      if (!self.open) {
        // 收起后触发输入框里只会剩远程搜索词：再按一次清掉它，没有词时才留给外层弹窗。
        const input = event.target
        if (!(input instanceof HTMLInputElement) || !input.classList.contains('kxed-select-search-input') || input.value === '') return
        event.stopPropagation()
        input.value = ''
        emitInput(input)
        // 输入事件会展开浮层。
        self.open = false
        return
      }
      event.stopPropagation()
      if (event.target instanceof HTMLInputElement && event.target.type === 'search') event.preventDefault()
      self.open = false
    },
    listId() {
      return listId
    },
    show() {
      self.open = true
    },
    close() {
      self.open = false
    },
    toggle() {
      self.open = !self.open
    },
    toggleFromTrigger(event: Event) {
      self.open = onOwnAction(event) ? false : !self.open
    },
    showFromTrigger(event: Event) {
      self.open = !onOwnAction(event)
    },
    // 只有标了 data-kxed-close 的选项点完才收起：Cascader 展开下一级时浮层保持打开。
    closeOnPick(event: Event) {
      if (event.target instanceof Element && event.target.closest('[data-kxed-close]')) self.open = false
    },
    matches(option: HTMLElement) {
      void self.optionsRevision
      return labelMatches(option, self.search)
    },
    matchesGroup(group: HTMLElement) {
      return anyMatches(group)
    },
    noMatch() {
      return !anyMatches(self.$el)
    },
  })
}
