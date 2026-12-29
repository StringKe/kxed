import type { KxedBrowser, KxedDispose } from '#runtime/behavior/contract'
import type { Component } from '#runtime/behavior/alpine'
import { NARROW } from '#runtime/behavior/breakpoints'
import { relayout } from '#runtime/behavior/relayout'
import { scrollEdges, type ScrollEdges } from '#runtime/behavior/scroll-edges'

// 横排放不下时能留在行内的入口个数。「更多」占一个位置，放得下全部入口时不需要它。
export function visibleCount(widths: readonly number[], gap: number, moreWidth: number, available: number): number {
  const total = widths.reduce((sum, width) => sum + width, 0) + gap * Math.max(0, widths.length - 1)
  if (total <= available) return widths.length
  const budget = available - moreWidth - gap
  let used = 0
  let count = 0
  for (const width of widths) {
    const need = width + (count > 0 ? gap : 0)
    if (used + need > budget) break
    used += need
    count += 1
  }
  return count
}

interface TopnavState {
  init(): void
  destroy(): void
}

// 顶栏横排导航的溢出处理：桌面上放不下的入口从横排里隐藏，并显示它们在「更多」下拉里的副本；
// 窄屏的入口行改为在行内横向滚动，由 scrollEdges 给出渐隐边缘与箭头。换页的 morph 会把服务端的初始状态写回，随后按新 DOM 重排。
export function topnav(kxed: KxedBrowser): Component<TopnavState> {
  let root: HTMLElement
  let list: HTMLElement
  let edges: ScrollEdges | null = null
  let dispose: KxedDispose | null = null
  // 窄屏的入口行在行内滚动，不用「更多」。
  const narrow = () => window.matchMedia(NARROW).matches
  const layout = () => {
    const entries = Array.from(list.children).filter((item): item is HTMLElement => item instanceof HTMLElement && !item.classList.contains('kxed-topnav-more'))
    const more = list.querySelector<HTMLElement>(':scope > .kxed-topnav-more')
    const rows = Array.from(root.querySelectorAll<HTMLElement>('[data-kxed-overflow]'))
    for (const entry of entries) entry.hidden = false
    for (const row of rows) row.hidden = true
    if (more) more.hidden = true
    const trigger = more?.querySelector<HTMLElement>('.kxed-topnav-trigger')
    trigger?.removeAttribute('data-kxed-trail')
    edges?.sync()
    if (!more || narrow()) return
    const widths = entries.map((entry) => entry.getBoundingClientRect().width)
    const gap = Number.parseFloat(getComputedStyle(list).columnGap) || 0
    more.hidden = false
    const moreWidth = more.getBoundingClientRect().width
    const count = visibleCount(widths, gap, moreWidth, root.clientWidth)
    if (count >= entries.length) {
      more.hidden = true
      return
    }
    let trail = false
    entries.forEach((entry, index) => {
      if (index < count) return
      entry.hidden = true
      if (entry.querySelector('[data-kxed-active], [data-kxed-trail]')) trail = true
      const row = rows.find((item) => item.getAttribute('data-kxed-overflow') === String(index))
      if (row) row.hidden = false
    })
    if (trail) trigger?.setAttribute('data-kxed-trail', 'true')
  }
  return {
    init() {
      root = this.$el
      const found = root.querySelector<HTMLElement>(':scope > .kxed-topnav-list')
      if (!found) return
      list = found
      edges = scrollEdges(root, list, narrow)
      dispose = relayout(kxed, root, layout)
    },
    destroy() {
      edges?.dispose()
      dispose?.()
      dispose = null
    },
  }
}
