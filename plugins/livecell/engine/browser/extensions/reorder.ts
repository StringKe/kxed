import type { KxedPlugin } from './hooks'

const ROW = '[data-livecell-reorder-index]'
const CONTAINER = '[data-livecell-reorder]'

interface Dragging {
  container: HTMLElement
  row: HTMLElement
  index: number
  key: string
  target: HTMLElement | null
}

// 表格行拖拽重排。容器 `data-livecell-reorder="<动作>"`，行带 draggable 与 data-livecell-reorder-index/-key；
// 落点只有 drop 那一刻才知道，因此这里在 drop 时以 [起点下标, 落点下标, 被拖行 key] 调用该动作，由服务端在应用时复核。
export const reorderPlugin: KxedPlugin = {
  name: 'kxed:reorder',
  setup(kxed) {
    let dragging: Dragging | null = null
    const clear = () => {
      if (dragging) {
        delete dragging.row.dataset.kxedDragging
        if (dragging.target) delete dragging.target.dataset.kxedDropPosition
      }
      dragging = null
    }
    return kxed.directive('reorder', ['dragstart', 'dragover', 'dragleave', 'drop', 'dragend'], (container, event, action) => {
      const row = event.target instanceof Element ? event.target.closest<HTMLElement>(ROW) : null
      if (event.type === 'dragend') return clear()
      if (!row || row.closest(CONTAINER) !== container) return
      if (event.type === 'dragstart') {
        clear()
        dragging = { container, row, index: index(row), key: row.dataset.livecellReorderKey || '', target: null }
        row.dataset.kxedDragging = 'true'
        const transfer = (event as DragEvent).dataTransfer
        if (transfer) {
          transfer.effectAllowed = 'move'
          transfer.setData('text/plain', dragging.key)
        }
        return
      }
      if (!dragging || dragging.container !== container) return
      if (event.type === 'dragleave') {
        if (dragging.target === row) unmark(dragging)
        return
      }
      event.preventDefault()
      if (event.type === 'dragover') return mark(dragging, row)
      const { index: from, key } = dragging
      clear()
      void kxed.request.call(action, [from, index(row), key]).catch(() => {})
    })
  },
}

function index(row: HTMLElement): number {
  return Number(row.dataset.livecellReorderIndex)
}

// 落点线画在被拖行最终落下的一侧：往下拖落到目标行之后，往上拖落到目标行之前，与服务端按下标移动的结果一致。
function mark(dragging: Dragging, row: HTMLElement) {
  if (dragging.target !== row) unmark(dragging)
  if (row === dragging.row) return
  dragging.target = row
  row.dataset.kxedDropPosition = dragging.index < index(row) ? 'after' : 'before'
}

function unmark(dragging: Dragging) {
  if (dragging.target) delete dragging.target.dataset.kxedDropPosition
  dragging.target = null
}
