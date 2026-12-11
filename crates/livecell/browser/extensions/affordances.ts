import { reportError } from '../client/errors'
import { performCopy } from './copy'
import type { KxedPlugin } from './hooks'

const HIDE_BROKEN = 'data-livecell-hide-broken'
const INDETERMINATE = 'data-livecell-indeterminate'
const SHORTCUT = '[data-livecell-shortcut]'
const SUBMIT_GUARD = 'form[data-kxed-submit-guard], form.kxed-account-form'
const SUBMIT_BUTTON = 'button[type="submit"], button:not([type]), input[type="submit"]'
const PAT_GROUP_TOGGLE = '[data-kxed-pat-group-toggle]'
const PAT_GROUP_SCOPE = '.kxed-fly-pat-ability-group, .kxed-fly-pat-abilities'
const PAT_ABILITY_BOX = 'input[type="checkbox"][name="abilities"]'
const DISMISS_TARGET_ATTR = 'data-kxed-dismiss-target'
const DISMISS_TARGET = `[${DISMISS_TARGET_ATTR}]`
const TABLE_SCROLL = '.kxed-table-scroll'
const SYMBOL_KEYS = new Set(['/', '?', '.', ',', '-', '='])

let tableScrollObserver: ResizeObserver | null = null
let observedTableScrolls = new WeakSet<Element>()

// 由服务端渲染的 data 属性声明的 DOM 行为：Alpine CSP 构建不能访问 navigator、不能给 DOM 属性赋值，script-src 'self' 也不执行内联事件属性。
export const affordancesPlugin: KxedPlugin = {
  name: 'kxed:affordances',
  setup(kxed) {
    const disposers = [
      kxed.directive('copy', ['click'], (element, _event, text) => {
        performCopy(element, text)
      }),
      kxed.hook('morph.updated', (detail) => settle((detail as { element?: Element } | undefined)?.element || document)),
    ]
    if (typeof ResizeObserver === 'function') {
      observedTableScrolls = new WeakSet<Element>()
      tableScrollObserver = new ResizeObserver((entries) => {
        for (const entry of entries) {
          const target = entry.target
          if (!(target instanceof HTMLElement)) continue
          const container = target.matches(TABLE_SCROLL) ? target : target.closest<HTMLElement>(TABLE_SCROLL)
          if (container) syncTableScrollEnd(container)
        }
      })
    }
    document.addEventListener('error', hideBroken, true)
    document.addEventListener('scroll', handleTableScroll, true)
    document.addEventListener('submit', guardNativeSubmit)
    document.addEventListener('click', handlePatGroupToggle)
    document.addEventListener('click', handleDismissTarget)
    document.addEventListener('change', syncPatGroupToggleFromEvent)
    window.addEventListener('pageshow', resetNativeSubmitGuards)
    window.addEventListener('keydown', shortcut)
    settle(document)
    return () => {
      for (const dispose of disposers) dispose()
      tableScrollObserver?.disconnect()
      tableScrollObserver = null
      observedTableScrolls = new WeakSet<Element>()
      document.removeEventListener('error', hideBroken, true)
      document.removeEventListener('scroll', handleTableScroll, true)
      document.removeEventListener('submit', guardNativeSubmit)
      document.removeEventListener('click', handlePatGroupToggle)
      document.removeEventListener('click', handleDismissTarget)
      document.removeEventListener('change', syncPatGroupToggleFromEvent)
      window.removeEventListener('pageshow', resetNativeSubmitGuards)
      window.removeEventListener('keydown', shortcut)
    }
  },
}

function findSubmitButton(form: HTMLFormElement, event: Event): HTMLElement | null {
  const submitter = (event as SubmitEvent).submitter
  if (submitter instanceof HTMLElement && submitter.matches(SUBMIT_BUTTON)) return submitter
  return form.querySelector<HTMLElement>(SUBMIT_BUTTON)
}

// 原生账户表单（登录/改密/注册等耗时操作）首击置忙碌态并拦截连点，不禁用原生 submitter 以免丢失其 name/value 载荷。
function guardNativeSubmit(event: Event) {
  if (event.defaultPrevented || !(event.target instanceof Element)) return
  const form = event.target instanceof HTMLFormElement ? event.target : event.target.closest<HTMLFormElement>(SUBMIT_GUARD)
  if (!form || !form.matches(SUBMIT_GUARD)) return
  if (form.hasAttribute('data-livecell-submit') || form.hasAttribute('data-livecell-on-submit')) return
  if (form.dataset.kxedSubmitting === 'true') {
    event.preventDefault()
    return
  }
  form.dataset.kxedSubmitting = 'true'
  const button = findSubmitButton(form, event)
  if (button) {
    button.setAttribute('aria-busy', 'true')
    if (!button.hasAttribute('aria-disabled')) {
      button.setAttribute('aria-disabled', 'true')
      button.dataset.kxedSubmitGuardDisabled = 'true'
    }
    button.dataset.kxedSubmitGuardBusy = 'true'
  }
}

function resetNativeSubmitGuards(event: PageTransitionEvent) {
  if (!event.persisted || typeof document === 'undefined') return
  for (const form of Array.from(document.querySelectorAll<HTMLFormElement>('form[data-kxed-submitting="true"]'))) {
    delete form.dataset.kxedSubmitting
    for (const button of Array.from(form.querySelectorAll<HTMLElement>('[data-kxed-submit-guard-busy="true"]'))) {
      button.removeAttribute('aria-busy')
      delete button.dataset.kxedSubmitGuardBusy
      if (button.dataset.kxedSubmitGuardDisabled === 'true') {
        button.removeAttribute('aria-disabled')
        delete button.dataset.kxedSubmitGuardDisabled
      }
    }
  }
}

// error 不冒泡，只能在 document 的捕获阶段收。写 style.display 是 CSSOM 操作，不受 style-src 约束。
function hideBroken(event: Event) {
  const target = event.target
  if (target instanceof HTMLElement && target.hasAttribute(HIDE_BROKEN)) target.style.display = 'none'
}

// 首屏与 morph 之后补两件属性做不到的事：runtime 加载前已经失败的图片不会再派发 error，indeterminate 只是 DOM 属性没有对应的 HTML 属性，morph 同步不到它。
function settle(scope: ParentNode) {
  scope.querySelectorAll<HTMLImageElement>(`img[${HIDE_BROKEN}]`).forEach((image) => {
    if (image.complete && image.naturalWidth === 0 && image.getAttribute('src')) image.style.display = 'none'
  })
  scope.querySelectorAll<HTMLInputElement>('input[type=checkbox]').forEach((box) => {
    const mixed = box.hasAttribute(INDETERMINATE)
    if (box.indeterminate !== mixed) box.indeterminate = mixed
  })
  scope.querySelectorAll<HTMLElement>(PAT_GROUP_TOGGLE).forEach(syncPatGroupToggleLabel)
  scope.querySelectorAll<HTMLElement>('[disabled][data-kxed-disabled-reason], [aria-disabled="true"][data-kxed-disabled-reason]').forEach((el) => {
    const reason = el.dataset.kxedDisabledReason?.trim()
    if (reason && !el.getAttribute('title')) el.setAttribute('title', reason)
  })
  syncTableScrolls(scope)
  syncDocumentTitle()
}

export function syncTableScrollEnd(element: HTMLElement) {
  const canScrollRight = element.scrollWidth > element.clientWidth + 1 && Math.abs(element.scrollLeft) + element.clientWidth < element.scrollWidth - 1
  if (canScrollRight) {
    if (element.dataset.kxedScrollEnd !== 'true') element.dataset.kxedScrollEnd = 'true'
  } else if (element.dataset.kxedScrollEnd !== undefined) {
    delete element.dataset.kxedScrollEnd
  }
}

function handleTableScroll(event: Event) {
  const target = event.target
  if (target instanceof HTMLElement && target.matches(TABLE_SCROLL)) syncTableScrollEnd(target)
}

function syncTableScrolls(scope: ParentNode) {
  const containers = Array.from(scope.querySelectorAll<HTMLElement>(TABLE_SCROLL))
  if (scope instanceof HTMLElement && scope.matches(TABLE_SCROLL)) containers.push(scope)
  if (containers.length === 0) return
  for (const container of containers) {
    if (tableScrollObserver && !observedTableScrolls.has(container)) {
      observedTableScrolls.add(container)
      tableScrollObserver.observe(container)
      const table = container.querySelector('table')
      if (table && !observedTableScrolls.has(table)) {
        observedTableScrolls.add(table)
        tableScrollObserver.observe(table)
      }
    } else if (!tableScrollObserver) {
      syncTableScrollEnd(container)
    }
  }
}

function patGroupCheckboxes(container: Element): HTMLInputElement[] {
  return Array.from(container.querySelectorAll<HTMLInputElement>(PAT_ABILITY_BOX)).filter((box) => !box.disabled)
}

function syncPatGroupToggleLabel(button: HTMLElement) {
  const container = button.closest(PAT_GROUP_SCOPE)
  if (!container) return
  const boxes = patGroupCheckboxes(container)
  const allChecked = boxes.length > 0 && boxes.every((box) => box.checked)
  const nextLabel = allChecked ? button.dataset.labelDeselectAll : button.dataset.labelSelectAll
  if (nextLabel && button.textContent !== nextLabel) button.textContent = nextLabel
  button.setAttribute('aria-pressed', allChecked ? 'true' : 'false')
}

export function handleDismissTarget(event: Event) {
  if (event.defaultPrevented || !(event.target instanceof Element)) return
  const trigger = event.target.closest<HTMLElement>(DISMISS_TARGET)
  if (!trigger || trigger.hasAttribute('disabled') || trigger.getAttribute('aria-disabled') === 'true') return
  const selector = trigger.getAttribute(DISMISS_TARGET_ATTR)?.trim() || ''
  let target: Element | null = null
  if (selector) {
    try {
      target = trigger.closest(selector) ?? document.querySelector(selector)
    } catch {
      target = null
    }
  } else {
    target = trigger.parentElement
  }
  if (!target) return
  event.preventDefault()
  target.remove()
}

export function handlePatGroupToggle(event: Event) {
  const target = event.target instanceof Element ? event.target.closest<HTMLElement>(PAT_GROUP_TOGGLE) : null
  if (!target || target.hasAttribute('disabled')) return
  const container = target.closest(PAT_GROUP_SCOPE)
  if (!container) return
  const boxes = patGroupCheckboxes(container)
  if (boxes.length === 0) return
  const nextChecked = !boxes.every((box) => box.checked)
  for (const box of boxes) {
    if (box.checked !== nextChecked) {
      box.checked = nextChecked
      box.dispatchEvent(new Event('change', { bubbles: true }))
    }
  }
  syncPatGroupToggleLabel(target)
}

function syncPatGroupToggleFromEvent(event: Event) {
  const target = event.target
  if (!(target instanceof HTMLInputElement) || !target.matches(PAT_ABILITY_BOX)) return
  const container = target.closest(PAT_GROUP_SCOPE)
  if (!container) return
  const toggle = container.querySelector<HTMLElement>(PAT_GROUP_TOGGLE)
  if (toggle) syncPatGroupToggleLabel(toggle)
}

// SPA 换页或局部 morph 更新页面根节点上的 data-kxed-title 时同步浏览器标签页标题，优先取面板壳携带的品牌组合标题。
function syncDocumentTitle() {
  if (typeof document === 'undefined') return
  const host = document.querySelector<HTMLElement>('.kxed-panel[data-kxed-title]') ?? document.querySelector<HTMLElement>('[data-kxed-title]')
  const title = host?.getAttribute('data-kxed-title')?.trim()
  if (title && document.title !== title) document.title = title
}

const EDITABLE = 'input,textarea,select,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"],trix-editor'
const MODAL = '[role="dialog"][aria-modal="true"]'

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false
  if (target instanceof HTMLElement && target.isContentEditable) return true
  return target.closest(EDITABLE) !== null
}

function isVisibleElement(element: Element): boolean {
  if (element.closest('[hidden],[inert]')) return false
  const probe = element as Element & { checkVisibility?: () => boolean }
  if (typeof probe.checkVisibility === 'function' && !probe.checkVisibility()) return false
  if (typeof window !== 'undefined' && typeof window.getComputedStyle === 'function') {
    const style = window.getComputedStyle(element)
    if (style.display === 'none' || style.visibility === 'hidden') return false
  }
  return true
}

function activeModal(): Element | null {
  const modals = Array.from(document.querySelectorAll(MODAL)).filter(isVisibleElement)
  return modals.length > 0 ? modals[modals.length - 1] : null
}

const shortcutBindingsCache = new WeakMap<HTMLElement, string[]>()
const shortcutRawCache = new WeakMap<HTMLElement, string>()

function parseShortcutBindings(element: HTMLElement): string[] {
  const raw = element.dataset.livecellShortcut || '[]'
  if (shortcutRawCache.get(element) === raw) {
    const cached = shortcutBindingsCache.get(element)
    if (cached) return cached
  }
  const parsed: unknown = JSON.parse(raw)
  if (!Array.isArray(parsed)) throw new Error('Invalid Livecell shortcut bindings')
  const bindings = parsed.filter((binding): binding is string => typeof binding === 'string')
  shortcutRawCache.set(element, raw)
  shortcutBindingsCache.set(element, bindings)
  return bindings
}

// 每个带 data-livecell-shortcut 的元素声明一组按键绑定（JSON 字符串数组），命中任一条时阻止默认行为并点击它。
function shortcut(event: KeyboardEvent) {
  if (isEditableTarget(event.target) && !event.metaKey && !event.ctrlKey && !event.altKey) return
  const elements = document.querySelectorAll<HTMLElement>(SHORTCUT)
  if (elements.length === 0) return
  let modal: Element | null | undefined
  for (let index = 0; index < elements.length; index += 1) {
    const element = elements[index]
    let bindings: string[]
    try {
      bindings = parseShortcutBindings(element)
    } catch (error) {
      reportError(error)
      continue
    }
    if (!bindings.some((binding) => matchesShortcut(binding, event))) continue
    if (element.hasAttribute('disabled') || element.getAttribute('aria-disabled') === 'true') continue
    if (modal === undefined) modal = activeModal()
    if (modal && !modal.contains(element)) continue
    if (!isVisibleElement(element)) continue
    event.preventDefault()
    element.click()
    return
  }
}

// 与 SDUI 的绑定写法一致：`mod` 是 Meta 或 Ctrl，其余修饰键严格匹配（未声明的修饰键必须为 false），最后一段是字母、数字或安全符号键；
// 不可解析的绑定永不命中。
export function matchesShortcut(binding: string, event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>) {
  let key = ''
  let wantMod = false
  let wantCtrl = false
  let wantMeta = false
  let wantAlt = false
  let wantShift = false
  for (const token of binding.split('+')) {
    const name = token.trim().toLowerCase()
    if (!name) continue
    if (name === 'mod') wantMod = true
    else if (name === 'ctrl' || name === 'control') wantCtrl = true
    else if (name === 'cmd' || name === 'command' || name === 'meta' || name === 'super') wantMeta = true
    else if (name === 'alt' || name === 'option') wantAlt = true
    else if (name === 'shift') wantShift = true
    else {
      if (key) return false
      key = name
    }
  }
  const validKey = /^[a-z0-9]+$/.test(key) || SYMBOL_KEYS.has(key)
  if (!validKey || typeof event.key !== 'string' || event.key.toLowerCase() !== key) return false
  const meta = Boolean(event.metaKey)
  const ctrl = Boolean(event.ctrlKey)
  const alt = Boolean(event.altKey)
  const shift = Boolean(event.shiftKey)
  if (wantMod) {
    if (!meta && !ctrl) return false
    if (wantCtrl && !ctrl) return false
    if (wantMeta && !meta) return false
  } else {
    if (ctrl !== wantCtrl || meta !== wantMeta) return false
  }
  if (alt !== wantAlt) return false
  if (wantShift) {
    if (!shift) return false
  } else if (shift && key !== '?') {
    return false
  }
  return true
}
