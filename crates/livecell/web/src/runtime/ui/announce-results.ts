// 结果类播报的文案与触发。服务端在结果上标记：data-kxed-results（条数，留空时数里面的选项）、data-kxed-page（页码）、
// data-kxed-say（念元素的文字），表头排序读 aria-sort；局部更新改了它们才念。只在浏览器里过滤的组件调 announceResultsSoon。
import type { KxedHooks } from '#runtime/behavior/hooks'
import { nextFrame } from '#runtime/dom/frame'
import { announce } from './announce'
import { noticeText } from './notice-text'

const WATCHED = '[data-kxed-results],[data-kxed-page],[data-kxed-say],th[aria-sort="ascending"],th[aria-sort="descending"]'

export function resultsText(count: number, from: Element | null = null) {
  const text = noticeText('announce', from)
  if (count === 0) return text.empty
  return (count === 1 ? text.result : text.results).replace('%s', String(count))
}

export function errorsText(count: number, from: Element | null = null) {
  const text = noticeText('announce', from)
  return (count === 1 ? text.error : text.errors).replace('%s', String(count))
}

export const movedText = (position: number, from: Element | null = null) => noticeText('announce', from).moved.replace('%s', String(position))

export function transferredText(count: number, from: Element | null = null) {
  const text = noticeText('announce', from)
  return (count === 1 ? text['transferred-one'] : text.transferred).replace('%s', String(count))
}

let pending: ReturnType<typeof setTimeout> | undefined

// 本地过滤逐字触发，停下来才念；条数到点再数，那时选项的显隐已经更新。
export function announceResultsSoon(count: () => number, from: Element) {
  clearTimeout(pending)
  pending = setTimeout(() => announce(resultsText(count(), from)), 500)
}

const plain = (value: string) => value.replace(/\s+/g, ' ').trim()

function message(element: Element) {
  const text = noticeText('announce', element)
  if (element.matches('th')) {
    // 只取链接自己的文字，排序优先级的角标不念。
    const nodes = Array.from(element.querySelector('a')?.childNodes ?? []).filter((node) => node.nodeType === Node.TEXT_NODE)
    const template = element.getAttribute('aria-sort') === 'ascending' ? text['sorted-ascending'] : text['sorted-descending']
    return template.replace('%s', plain(nodes.map((node) => node.textContent).join('')))
  }
  if (element.hasAttribute('data-kxed-say')) return plain(element.textContent ?? '')
  const page = element.getAttribute('data-kxed-page')
  const results = element.getAttribute('data-kxed-results')
  return [page === null ? '' : text.page.replace('%s', page), results === null ? '' : resultsText(results === '' ? element.querySelectorAll('[role="option"]').length : Number(results), element)].filter(Boolean).join(' ')
}

const read = () => new Map(Array.from(document.querySelectorAll(WATCHED), (element): [Element, string] => [element, message(element)]))

export function announceUpdates(hooks: KxedHooks) {
  let path = window.location.pathname
  let seen = read()
  let waiting = false
  hooks.core('morph.updated', () => {
    if (waiting) return
    waiting = true
    // 等一帧：浮层的显隐与换页后的地址都已落定。
    nextFrame(() => {
      waiting = false
      const next = read()
      // 换页只念页面标题（见 page-landing），这里只记下新页面的起点。
      if (window.location.pathname === path) {
        for (const [element, text] of next) if (seen.get(element) !== text && element.checkVisibility({ visibilityProperty: true })) announce(text)
      }
      path = window.location.pathname
      seen = next
    })
  })
}
