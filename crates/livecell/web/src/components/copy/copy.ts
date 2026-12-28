import { reportError } from '#runtime/protocol/errors'
import { noticeText } from '#runtime/ui/notice-text'
import { isFormControl } from '#runtime/dom/patch-guards'
import { showCopyResult } from '#runtime/ui/toast'
import type { KxedPlugin } from '#runtime/behavior/contract'

const COPY_ATTR = 'data-kxed-copy'
const LIVECELL_COPY_ATTR = 'data-livecell-copy'
const COPY_TARGET_ATTR = 'data-kxed-copy-target'
const COPY_DONE_ATTR = 'data-kxed-copy-done'
const COPIED_ATTR = 'data-kxed-copied'
const LIVE_ATTR = 'data-kxed-copy-live'
const RESET_MS = 1000

const feedbackTimers = new WeakMap<Element, number>()
const savedLabels = new WeakMap<Element, { read: () => string; write: (text: string) => void; text: string }>()

// 完成文案的落点：有悬停说明面板的换面板文字，只带 title 的图标键换 title，有可见文字的按钮换自己的文字。
// 纯图标键没有落点（换文字会抹掉图标），完成文案交给通知栈。
function labelSlot(element: Element): { read: () => string; write: (text: string) => void } | null {
  const panel = document.getElementById(element.getAttribute('aria-describedby') ?? '')
  if (panel?.getAttribute('role') === 'tooltip') {
    return { read: () => panel.textContent ?? '', write: (text) => (panel.textContent = text) }
  }
  if (element.hasAttribute('title') && (element.textContent ?? '').trim() === '') {
    return { read: () => element.getAttribute('title') ?? '', write: (text) => element.setAttribute('title', text) }
  }
  if ((element.textContent ?? '').trim() === '') return null
  return { read: () => element.textContent ?? '', write: (text) => (element.textContent = text) }
}

export function resolveCopyText(element: Element): string | null {
  const direct = element.getAttribute(COPY_ATTR)
  if (direct && direct.length > 0) return direct
  const livecell = element.getAttribute(LIVECELL_COPY_ATTR)
  if (livecell && livecell.length > 0) return livecell
  const selector = element.getAttribute(COPY_TARGET_ATTR)
  if (selector) {
    const target = document.querySelector(selector)
    if (isFormControl(target)) {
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

// 统一 [data-kxed-copy] 与 [data-livecell-copy] 的复制反馈：按钮短暂成功/失败态（data-kxed-copied）、可选完成文案、无障碍状态播报与通知栈。
export function applyCopyFeedback(element: Element, ok: boolean) {
  const prev = feedbackTimers.get(element)
  if (prev !== undefined) window.clearTimeout(prev)
  element.setAttribute(COPIED_ATTR, ok ? 'true' : 'false')
  const doneLabel = ok ? element.getAttribute(COPY_DONE_ATTR) : null
  const slot = doneLabel ? labelSlot(element) : null
  if (doneLabel && slot && !savedLabels.has(element)) {
    savedLabels.set(element, { ...slot, text: slot.read() })
    slot.write(doneLabel)
  }
  const copy = noticeText('copy', element)
  const done = !slot && doneLabel ? doneLabel : copy.done
  announceCopy(ok ? done : copy.failed)
  showCopyResult(element, ok, done)
  const timer = window.setTimeout(() => {
    element.removeAttribute(COPIED_ATTR)
    const original = savedLabels.get(element)
    if (original !== undefined) {
      original.write(original.text)
      savedLabels.delete(element)
    }
    feedbackTimers.delete(element)
  }, RESET_MS)
  feedbackTimers.set(element, timer)
}

function copyViaExecCommand(text: string): boolean {
  const body = document.body
  if (!body || typeof document.execCommand !== 'function') return false
  const active = document.activeElement instanceof HTMLElement ? document.activeElement : null
  const selection = document.getSelection?.() ?? null
  const savedRanges: Range[] = []
  if (selection) {
    for (let i = 0; i < selection.rangeCount; i += 1) {
      savedRanges.push(selection.getRangeAt(i))
    }
  }
  const textarea = document.createElement('textarea')
  textarea.value = text
  textarea.setAttribute('readonly', '')
  textarea.style.cssText = 'position:fixed;top:0;left:0;width:1px;height:1px;opacity:0;pointer-events:none;'
  body.append(textarea)
  try {
    textarea.focus({ preventScroll: true })
    textarea.select()
    textarea.setSelectionRange(0, text.length)
    return document.execCommand('copy') === true
  } catch {
    return false
  } finally {
    textarea.remove()
    if (selection) {
      selection.removeAllRanges()
      for (const range of savedRanges) selection.addRange(range)
    }
    if (active?.isConnected) active.focus({ preventScroll: true })
  }
}

export async function writeClipboardText(text: string): Promise<void> {
  if (typeof navigator.clipboard?.writeText === 'function') {
    return navigator.clipboard.writeText(text)
  }
  if (!copyViaExecCommand(text)) throw new Error('Clipboard is unavailable')
}

export function performCopy(element: Element, text: string) {
  void writeClipboardText(text).then(
    () => applyCopyFeedback(element, true),
    (error) => {
      applyCopyFeedback(element, false)
      reportError(error)
    },
  )
}

// 零内联脚本的委托一键复制处理器（[data-kxed-copy] 与 data-livecell-copy 指令）：复制后短暂切换成功态，并向无障碍状态区与通知栈播报结果。
export const copyPlugin: KxedPlugin = {
  name: 'kxed:copy',
  setup(kxed) {
    const dispose = kxed.directive('copy', ['click'], (element, _event, text) => performCopy(element, text))
    const onClick = (event: MouseEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return
      const trigger = event.target.closest<HTMLElement>(`[${COPY_ATTR}]`)
      if (!trigger || trigger.hasAttribute(LIVECELL_COPY_ATTR)) return
      if (trigger.hasAttribute('disabled') || trigger.getAttribute('aria-disabled') === 'true') return
      const text = resolveCopyText(trigger)
      if (text === null) return
      performCopy(trigger, text)
    }

    const lifetime = new AbortController()
    document.addEventListener('click', onClick, { signal: lifetime.signal })
    return () => {
      dispose()
      lifetime.abort()
    }
  },
}
