import { dispatchFieldEvents, setFieldValue } from '#runtime/dom/field-write'
import type { KxedPlugin } from '#runtime/behavior/contract'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'

// Mentions 的查询词与插入。只有浏览器知道光标位置：输入时把光标前以前缀开头的词写进隐藏的 {name}:mention 控件交给服务端搜索，选中候选时在光标处替换这个词，再派发 input 让字段照常回传。
export interface MentionToken {
  start: number
  query: string
}

export function mentionToken(text: string, caret: number, prefixes: string): MentionToken | null {
  let start = caret
  while (start > 0 && !/\s/.test(text[start - 1])) start -= 1
  const query = text.slice(start, caret)
  if (!query || !prefixes.includes(query[0])) return null
  return { start, query }
}

export function insertMention(text: string, token: MentionToken, caret: number, value: string) {
  const inserted = token.query[0] + value + ' '
  return { text: text.slice(0, token.start) + inserted + text.slice(caret), caret: token.start + inserted.length }
}

function setQuery(hidden: HTMLInputElement | null, value: string) {
  if (hidden) setFieldValue(hidden, value, false)
}

function observeMentionPopup(root: Element): () => void {
  const textarea = root.querySelector<HTMLElement>('textarea')
  const popup = root.querySelector<HTMLElement>('.kxed-picker-popup')
  if (!textarea || !popup) return () => {}
  let handle: FloatingHandle | null = null
  const sync = () => {
    if (!popup.hidden) {
      if (!handle) handle = attachFloating(textarea, popup, { matchTriggerWidth: true })
      else handle.update()
    } else if (handle) {
      handle.stop()
      handle = null
    }
  }
  sync()
  const observer = typeof MutationObserver === 'function' ? new MutationObserver(sync) : null
  observer?.observe(popup, { attributes: true, attributeFilter: ['hidden'] })
  return () => {
    observer?.disconnect()
    handle?.stop(true)
    handle = null
  }
}

export const mentionsPlugin: KxedPlugin = {
  name: 'kxed:mentions',
  setup(kxed) {
    const spies: Array<() => void> = []
    const syncPopups = () => {
      for (const dispose of spies.splice(0)) dispose()
      if (typeof document === 'undefined') return
      for (const root of Array.from(document.querySelectorAll('[data-livecell-mentions]'))) {
        spies.push(observeMentionPopup(root))
      }
    }
    const disposeDirective = kxed.directive('mentions', ['input', 'keydown', 'mousedown', 'click'], (root, event) => {
      const textarea = root.querySelector('textarea')
      const hidden = root.querySelector<HTMLInputElement>('input[data-kxed-mention-query]')
      const prefixes = root.dataset.livecellMentions || ''
      if (!textarea || !(event.target instanceof Element)) return
      if (event.target === textarea && event.type === 'input') {
        const token = mentionToken(textarea.value, textarea.selectionStart ?? textarea.value.length, prefixes)
        return setQuery(hidden, token ? token.query : '')
      }
      if (event.target === textarea && event.type === 'keydown' && (event as KeyboardEvent).key === 'Escape') {
        const popup = root.querySelector<HTMLElement>('.kxed-picker-popup')
        if (!popup || popup.hidden) return
        event.preventDefault()
        event.stopPropagation()
        return setQuery(hidden, '')
      }
      const option = event.target.closest<HTMLElement>('[data-kxed-mention-value]')
      if (!option) return
      // mousedown 不让 textarea 失焦，光标位置与输入法状态因此保持。
      if (event.type === 'mousedown') return event.preventDefault()
      if (event.type !== 'click') return
      const caret = textarea.selectionStart ?? textarea.value.length
      const token = mentionToken(textarea.value, caret, prefixes)
      if (!token) return
      const next = insertMention(textarea.value, token, caret, option.dataset.kxedMentionValue || '')
      textarea.value = next.text
      textarea.focus()
      textarea.setSelectionRange(next.caret, next.caret)
      dispatchFieldEvents(textarea, false)
    })
    const disposeMorph = kxed.hook('morph.updated', syncPopups)
    if (typeof document !== 'undefined') {
      if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', syncPopups, { once: true })
      else syncPopups()
    }
    return () => {
      disposeDirective()
      disposeMorph()
      if (typeof document !== 'undefined') document.removeEventListener('DOMContentLoaded', syncPopups)
      for (const dispose of spies.splice(0)) dispose()
    }
  },
}
