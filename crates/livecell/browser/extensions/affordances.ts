import { reportError } from '../client/errors'
import { performCopy } from './copy'
import type { KxedPlugin } from './hooks'

const HIDE_BROKEN = 'data-livecell-hide-broken'
const INDETERMINATE = 'data-livecell-indeterminate'
const SHORTCUT = '[data-livecell-shortcut]'

// 由服务端渲染的 data 属性声明的 DOM 行为：Alpine CSP 构建不能访问 navigator、不能给 DOM 属性赋值，script-src 'self' 也不执行内联事件属性。
export const affordancesPlugin: KxedPlugin = {
  name: 'kxed:affordances',
  setup(kxed) {
    const disposers = [
      kxed.directive('copy', ['click'], (element, _event, text) => {
        performCopy(element, text)
      }),
      kxed.hook('morph.updated', (detail) => settle((detail as { element?: Element } | undefined)?.element || document)),
      kxed.hook('page.changed', () => settle(document)),
    ]
    document.addEventListener('error', hideBroken, true)
    window.addEventListener('keydown', shortcut)
    settle(document)
    return () => {
      for (const dispose of disposers) dispose()
      document.removeEventListener('error', hideBroken, true)
      window.removeEventListener('keydown', shortcut)
    }
  },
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
  syncDocumentTitle()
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

// 每个带 data-livecell-shortcut 的元素声明一组按键绑定（JSON 字符串数组），命中任一条时阻止默认行为并点击它。
function shortcut(event: KeyboardEvent) {
  if (isEditableTarget(event.target) && !event.metaKey && !event.ctrlKey && !event.altKey) return
  const modal = activeModal()
  const elements = document.querySelectorAll<HTMLElement>(SHORTCUT)
  for (let index = 0; index < elements.length; index += 1) {
    const element = elements[index]
    if (modal && !modal.contains(element)) continue
    if (element.hasAttribute('disabled') || element.getAttribute('aria-disabled') === 'true') continue
    if (!isVisibleElement(element)) continue
    try {
      const bindings = JSON.parse(element.dataset.livecellShortcut || '[]')
      if (!Array.isArray(bindings)) throw new Error('Invalid Livecell shortcut bindings')
      if (!bindings.some((binding) => typeof binding === 'string' && matchesShortcut(binding, event))) continue
      event.preventDefault()
      element.click()
      return
    } catch (error) {
      reportError(error)
    }
  }
}

// 与 SDUI 的绑定写法一致：`mod` 是 Meta 或 Ctrl，其余修饰键按名字匹配，最后一段是字母或数字键；
// 不可解析的绑定永不命中。
export function matchesShortcut(binding: string, event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'>) {
  let key = ''
  for (const token of binding.split('+')) {
    const name = token.trim().toLowerCase()
    if (!name) continue
    if (name === 'mod') {
      if (!event.metaKey && !event.ctrlKey) return false
    } else if (name === 'ctrl' || name === 'control') {
      if (!event.ctrlKey) return false
    } else if (name === 'cmd' || name === 'command' || name === 'meta' || name === 'super') {
      if (!event.metaKey) return false
    } else if (name === 'alt' || name === 'option') {
      if (!event.altKey) return false
    } else if (name === 'shift') {
      if (!event.shiftKey) return false
    } else key = name
  }
  return /^[a-z0-9]+$/.test(key) && typeof event.key === 'string' && event.key.toLowerCase() === key
}
