import { reportError } from '../client/errors'
import { noticeText } from '../dom/notice-text'
import { showCopyResult } from '../dom/toast'
import type { KxedPlugin } from './hooks'

const COPY_ATTR = 'data-kxed-copy'
const LIVECELL_COPY_ATTR = 'data-livecell-copy'
const COPY_TARGET_ATTR = 'data-kxed-copy-target'
const COPY_DONE_ATTR = 'data-kxed-copy-done'
const COPIED_ATTR = 'data-kxed-copied'
const LIVE_ATTR = 'data-kxed-copy-live'
const RESET_MS = 1800

const feedbackTimers = new WeakMap<Element, number>()
const savedLabels = new WeakMap<Element, string>()

export function resolveCopyText(element: Element): string | null {
  const direct = element.getAttribute(COPY_ATTR)
  if (direct && direct.length > 0) return direct
  const livecell = element.getAttribute(LIVECELL_COPY_ATTR)
  if (livecell && livecell.length > 0) return livecell
  const selector = element.getAttribute(COPY_TARGET_ATTR)
  if (selector) {
    const target = document.querySelector(selector)
    if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) {
      return target.value
    }
    const targetText = target?.textContent?.trim()
    if (targetText) return targetText
  }
  const fallback = element.textContent?.trim()
  return fallback && fallback.length > 0 ? fallback : null
}

function announceCopy(message: string) {
  const body = document.body
  if (!body) return
  let region = body.querySelector<HTMLElement>(`[${LIVE_ATTR}]`)
  if (!region) {
    region = document.createElement('div')
    region.className = 'kxed-sr-only'
    region.setAttribute(LIVE_ATTR, '')
    region.setAttribute('role', 'status')
    region.setAttribute('aria-live', 'polite')
    region.setAttribute('aria-atomic', 'true')
    body.append(region)
  }
  // 清空后再写入，确保连续复制相同文案时读屏仍重新播报。
  region.textContent = ''
  region.textContent = message
}

// 统一 [data-kxed-copy] 与 [data-livecell-copy] 的复制反馈：按钮短暂成功/失败态、可选完成文案、无障碍状态播报与通知栈。
export function applyCopyFeedback(element: Element, ok: boolean) {
  const prev = feedbackTimers.get(element)
  if (prev !== undefined) window.clearTimeout(prev)
  element.setAttribute(COPIED_ATTR, ok ? 'true' : 'false')
  const doneLabel = ok ? element.getAttribute(COPY_DONE_ATTR) : null
  if (doneLabel && !savedLabels.has(element)) {
    savedLabels.set(element, element.textContent ?? '')
    element.textContent = doneLabel
  }
  const copy = noticeText('copy', element)
  announceCopy(ok ? copy.done : copy.failed)
  showCopyResult(element, ok)
  const timer = window.setTimeout(() => {
    element.removeAttribute(COPIED_ATTR)
    const original = savedLabels.get(element)
    if (original !== undefined) {
      element.textContent = original
      savedLabels.delete(element)
    }
    feedbackTimers.delete(element)
  }, RESET_MS)
  feedbackTimers.set(element, timer)
}

export function performCopy(element: Element, text: string) {
  const written = navigator.clipboard?.writeText(text) ?? Promise.reject(new Error('Clipboard is unavailable'))
  void written.then(
    () => applyCopyFeedback(element, true),
    (error) => {
      applyCopyFeedback(element, false)
      reportError(error)
    },
  )
}

// 零内联脚本的委托一键复制处理器（[data-kxed-copy]）：复制后短暂切换成功态，并向无障碍状态区与通知栈播报结果。
export const copyPlugin: KxedPlugin = {
  name: 'kxed:copy',
  setup() {
    const onClick = (event: MouseEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return
      const trigger = event.target.closest<HTMLElement>(`[${COPY_ATTR}]`)
      if (!trigger || trigger.hasAttribute(LIVECELL_COPY_ATTR)) return
      if (trigger.hasAttribute('disabled') || trigger.getAttribute('aria-disabled') === 'true') return
      const text = resolveCopyText(trigger)
      if (text === null) return
      performCopy(trigger, text)
    }

    document.addEventListener('click', onClick)
    return () => {
      document.removeEventListener('click', onClick)
    }
  },
}
