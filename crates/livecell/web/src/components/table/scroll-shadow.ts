import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

interface ScrollShadowState {
  start: boolean
  end: boolean
  actions: Record<string, string>
  init(): void
  destroy(): void
  sync(element: Element): void
}

function entryInlineSize(entry: ResizeObserverEntry): number {
  const box = Array.isArray(entry.borderBoxSize) ? entry.borderBoxSize[0] : entry.borderBoxSize
  return box?.inlineSize ?? entry.contentRect.width
}

// 横向滚动容器两端是否还有被遮住的内容；scrollLeft 取绝对值，RTL 下同样成立。
// 行动作列按内容定宽时，实测宽度经 x-bind:style 写成 --kxed-table-actions-width，morph 后由绑定重新写回。
export function scrollShadow(): Component<ScrollShadowState> {
  let self: ScrollShadowState & AlpineMagics
  let observer: ResizeObserver | null = null
  let hasScrolled = false
  let containerWidth = 0
  const childWidths = new Map<Element, number>()
  const setActionsWidth = (width: number) => {
    const value = `${width}px`
    if (self.actions['--kxed-table-actions-width'] !== value) self.actions = { '--kxed-table-actions-width': value }
  }
  const needsActionsWidth = (element: Element) => Boolean(element.querySelector('[data-kxed-actions-width]'))
  const measure = (element: Element) => {
    if (!needsActionsWidth(element)) return
    const cell = element.querySelector<HTMLElement>('th[data-kxed-table-actions]')
    if (cell) setActionsWidth(cell.getBoundingClientRect().width)
  }
  return {
    start: false,
    end: false,
    actions: {},
    init() {
      self = this
      const element = self.$el
      const refresh = () => {
        measure(element)
        self.sync(element)
      }
      // 图片、字体晚到会改变表格宽度：有 ResizeObserver 时直接读 entry 几何尺寸，避免在同帧内触发额外同步 RecalcStyle + Layout。
      // 仅当表中存在引用 --kxed-table-actions-width 的末端固定列时才写入该继承变量，避免在 .kxed-table-scroll 上写未使用的自定义属性导致整表数千节点二次 UpdateLayoutTree。
      if (typeof ResizeObserver === 'function') {
        const trackActions = needsActionsWidth(element)
        const actionsCell = trackActions ? element.querySelector('th[data-kxed-table-actions]') : null
        observer = new ResizeObserver((entries) => {
          for (const entry of entries) {
            const target = entry.target
            if (target === element) containerWidth = entry.contentRect.width
            else if (actionsCell && target === actionsCell) setActionsWidth(entryInlineSize(entry))
            else childWidths.set(target, entryInlineSize(entry))
          }
          if (hasScrolled) {
            self.sync(element)
            return
          }
          let maxChild = 0
          for (const width of childWidths.values()) if (width > maxChild) maxChild = width
          self.start = false
          self.end = containerWidth > 0 && containerWidth < maxChild - 2
        })
        observer.observe(element)
        for (const child of Array.from(element.children)) observer.observe(child)
        if (actionsCell) observer.observe(actionsCell)
        const table = element.querySelector('table')
        if (table && table.parentElement !== element) observer.observe(table)
      } else {
        refresh()
      }
    },
    destroy() {
      observer?.disconnect()
      childWidths.clear()
    },
    sync(element) {
      hasScrolled = true
      const left = Math.abs(element.scrollLeft)
      self.start = left > 1.5
      self.end = left + element.clientWidth < element.scrollWidth - 2
    },
  }
}
