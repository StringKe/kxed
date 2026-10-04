import type { KxedPlugin } from './hooks'

const ROW = '[data-livecell-reorder-index]'
const CONTAINER = '[data-livecell-reorder]'

interface Dragging {
  container: HTMLElement
  index: number
  key: string
}

// 表格行拖拽重排。容器 `data-livecell-reorder="<动作>"`，行带 draggable 与 data-livecell-reorder-index/-key；
// 落点只有 drop 那一刻才知道，因此这里在 drop 时以 [起点下标, 落点下标, 被拖行 key] 调用该动作，由服务端在应用时复核。
export const reorderPlugin: KxedPlugin = {
  name: 'kxed:reorder',
  setup(kxed) {
    let dragging: Dragging | null = null
    return kxed.directive('reorder', ['dragstart', 'dragover', 'drop', 'dragend'], (container, event, action) => {
      const row = event.target instanceof Element ? event.target.closest<HTMLElement>(ROW) : null
      if (event.type === 'dragend') {
        dragging = null
        return
      }
      if (!row || row.closest(CONTAINER) !== container) return
      if (event.type === 'dragstart') {
        dragging = { container, index: Number(row.dataset.livecellReorderIndex), key: row.dataset.livecellReorderKey || '' }
        const transfer = (event as DragEvent).dataTransfer
        if (transfer) {
          transfer.effectAllowed = 'move'
          transfer.setData('text/plain', dragging.key)
        }
        return
      }
      if (!dragging || dragging.container !== container) return
      event.preventDefault()
      if (event.type !== 'drop') return
      const { index, key } = dragging
      dragging = null
      void kxed.request.call(action, [index, Number(row.dataset.livecellReorderIndex), key]).catch(() => {})
    })
  },
}
