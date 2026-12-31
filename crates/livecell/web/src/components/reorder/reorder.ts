import type { KxedPlugin } from '#runtime/behavior/contract'
import { announce } from '#runtime/ui/announce'
import { movedText } from '#runtime/ui/announce-results'

const ROW = '[data-livecell-reorder-index]'
const CONTAINER = '[data-livecell-reorder]'
const HANDLE = '[data-livecell-reorder-params]'

interface Dragging {
  container: HTMLElement
  action: string
  row: HTMLElement
  handle: HTMLElement | null
  index: number
  key: string
  target: HTMLElement | null
}

// 拖拽重排。容器 `data-livecell-reorder="<动作>"`，行带 data-livecell-reorder-index，起拖有两种：
// 数据表格整行 draggable，drop 时以 [起点下标, 落点下标, 被拖行 key] 调用动作，由服务端在应用时复核；
// 表单行里有输入框，只能从手柄起拖，手柄的 data-livecell-reorder-params 是动作参数，下标 2 在 drop 时写成移动偏移量。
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
    // 上移下移键：新位置由服务端写在按钮上。
    const disposeSteps = kxed.directive('moved', ['click'], (button, _, position) => announce(movedText(Number(position), button)))
    const disposeDrag = kxed.directive('reorder', ['dragstart', 'dragover', 'dragleave', 'drop', 'dragend'], (container, event, action) => {
      if (event.type === 'dragend') return clear()
      if (!(event.target instanceof Element)) return
      if (event.type === 'dragstart') {
        const row = rowIn(container, event.target)
        const handle = event.target.closest<HTMLElement>(HANDLE)
        // 行内的链接、图片与选中文字也会冒出 dragstart，那不是在拖行。
        if (!row || (!handle && row.getAttribute('draggable') !== 'true')) return
        clear()
        dragging = { container, action, row, handle, index: index(row), key: row.dataset.livecellReorderKey ?? '', target: null }
        // 区块条目的拖影要带投影：浏览器在本事件结束时截图，原位变淡放到截图之后。
        if (row.classList?.contains('kxed-section')) {
          const picked = dragging
          row.dataset.kxedLifted = 'true'
          setTimeout(() => {
            delete row.dataset.kxedLifted
            if (dragging === picked) row.dataset.kxedDragging = 'true'
          })
        } else row.dataset.kxedDragging = 'true'
        const transfer = (event as DragEvent).dataTransfer
        if (transfer) {
          transfer.effectAllowed = 'move'
          if (handle) {
            // 拖影用整行，并保持指针在行内的原位置：手柄在行尾，按 (0, 0) 放会整行甩到指针右侧。
            const { clientX, clientY } = event as DragEvent
            transfer.setDragImage?.(row, clientX - row.getBoundingClientRect().left, clientY - row.getBoundingClientRect().top)
            // 不用 text/plain：松手在输入框上时浏览器会把它当文字插进去。
            transfer.setData('application/x-kxed-row', '')
          } else transfer.setData('text/plain', dragging.key)
        }
        return
      }
      if (!dragging) return
      // 嵌套列表里传入的容器是内层的，落点按起拖的容器向外层找。
      const row = rowIn(dragging.container, event.target)
      if (!row) return
      if (event.type === 'dragleave') {
        if (dragging.target === row) unmark(dragging)
        return
      }
      event.preventDefault()
      if (event.type === 'dragover') return mark(dragging, row)
      const drag = dragging
      const to = index(row)
      clear()
      const moved = () => announce(movedText(to + 1, drag.container))
      if (!drag.handle) void kxed.request.call(drag.action, [drag.index, to, drag.key]).then(moved, () => {})
      else if (to !== drag.index) {
        move(drag.handle, drag.action, to - drag.index)
        // 放到下一个任务里念：同一次拖放的 DOM 处理先做完。
        setTimeout(moved)
      }
    })
    return () => {
      disposeSteps()
      disposeDrag()
    }
  },
}

// 走点击路径而不是 request.call：尚未送出的输入值要和重排同批，字段按下标寻址，落后一步就写到别的行上。
function move(handle: HTMLElement, action: string, offset: number) {
  const params = JSON.parse(handle.dataset.livecellReorderParams || '[]') as unknown[]
  params[2] = offset
  handle.dataset.livecellClick = action
  handle.dataset.livecellParams = JSON.stringify(params)
  handle.click()
  delete handle.dataset.livecellClick
  delete handle.dataset.livecellParams
}

function rowIn(container: HTMLElement, target: Element) {
  let row = target.closest<HTMLElement>(ROW)
  while (row && row.closest(CONTAINER) !== container) row = row.parentElement?.closest<HTMLElement>(ROW) ?? null
  return row
}

function index(row: HTMLElement) {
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
