import type { KxedBrowser, KxedPlugin } from './hooks'
import { dropPosition, treeKeyAction, type TreeItemInfo } from './tree-keys'
import { holdCollapsedGroups, LEAVING_GROUP } from './tree-leaving'

const ITEM = '[role="treeitem"]'
const TREE = '[data-livecell-tree]'

interface Dragging {
  tree: HTMLElement
  item: HTMLElement
  id: string
}

// 树根是服务端渲染的 `data-livecell-tree="<动作前缀>"`。键盘在 treeitem 之间移动焦点，展开与折叠、选择、勾选和拖拽落点都经 livecell call 交给服务端，由它在应用时复核；收起的子层在 morph 后放回播放离场。
export const treePlugin: KxedPlugin = {
  name: 'kxed:tree',
  setup(kxed) {
    const drag: { current: Dragging | null } = { current: null }
    let restore: (() => void) | null = null
    const disposeUpdating = kxed.hook('morph.updating', (detail) => {
      const element = (detail as { element?: Element } | undefined)?.element
      restore = element ? holdCollapsedGroups(element) : null
    })
    const disposeUpdated = kxed.hook('morph.updated', () => {
      const pending = restore
      restore = null
      pending?.()
    })
    const disposeDirective = kxed.directive('tree', ['keydown', 'dragstart', 'dragover', 'dragleave', 'drop', 'dragend'], (tree, event, prefix) => {
      const item = ownItem(tree, event.target)
      if (event.type === 'keydown') return keydown(kxed, tree, item, event as KeyboardEvent, prefix)
      if (event.type === 'dragstart') return dragStart(tree, item, event as DragEvent, drag)
      if (event.type === 'dragend') return clearDrag(tree, drag)
      const dragging = drag.current
      if (!dragging || dragging.tree !== tree) return
      if (event.type === 'dragleave') {
        if (item) delete item.dataset.kxedDrop
        return
      }
      if (!item || item === dragging.item || dragging.item.contains(item)) return
      const position = (event.type === 'drop' && item.dataset.kxedDrop) || hover(item, event as DragEvent)
      event.preventDefault()
      for (const other of items(tree)) if (other !== item) delete other.dataset.kxedDrop
      item.dataset.kxedDrop = position
      if (event.type !== 'drop') return
      const target = item.dataset.kxedTreeId || ''
      const id = dragging.id
      clearDrag(tree, drag)
      void kxed.request.call(prefix + '.$move', [id, target, position]).catch(() => {})
    })
    return () => {
      disposeUpdating()
      disposeUpdated()
      disposeDirective()
    }
  },
}

// 嵌套在别的树里的 treeitem 属于内层树，外层根不处理它。
function ownItem(tree: HTMLElement, target: EventTarget | null): HTMLElement | null {
  if (!(target instanceof Element)) return null
  const item = target.closest<HTMLElement>(ITEM)
  return item && item.closest(TREE) === tree ? item : null
}

// 正在离场的子层已经收起，键盘漫游与拖拽落点都跳过它。
function items(tree: HTMLElement): HTMLElement[] {
  return Array.from(tree.querySelectorAll<HTMLElement>(ITEM)).filter((item) => item.closest(TREE) === tree && !item.closest(LEAVING_GROUP))
}

function info(item: HTMLElement): TreeItemInfo {
  const expanded = item.getAttribute('aria-expanded')
  return {
    id: item.dataset.kxedTreeId || '',
    level: Number(item.getAttribute('aria-level')) || 1,
    expanded: expanded === null ? null : expanded === 'true',
  }
}

function keydown(kxed: KxedBrowser, tree: HTMLElement, item: HTMLElement | null, event: KeyboardEvent, prefix: string) {
  if (!item || event.target !== item || event.altKey || event.ctrlKey || event.metaKey) return
  const visible = items(tree)
  const action = treeKeyAction(visible.map(info), visible.indexOf(item), event.key, typeof getComputedStyle === 'function' && getComputedStyle(item).direction === 'rtl')
  if (!action) return
  event.preventDefault()
  if (action.kind === 'focus') {
    const next = visible[action.index]
    for (const other of visible) other.tabIndex = other === next ? 0 : -1
    next.focus()
  } else if (action.kind === 'call') {
    void kxed.request.call(prefix + '.$' + action.operation, [action.id]).catch(() => {})
  } else {
    const row = Array.from(item.children).find((child) => child.classList.contains('kxed-tree-row'))
    const checkbox = action.target === 'checkbox' ? row?.querySelector<HTMLElement>('.kxed-tree-checkbox[data-livecell-click]') : null
    const target = checkbox || row?.querySelector<HTMLElement>('.kxed-tree-label[data-livecell-click]')
    if (target) target.click()
  }
}

function dragStart(tree: HTMLElement, item: HTMLElement | null, event: DragEvent, drag: { current: Dragging | null }) {
  if (!item || tree.dataset.kxedTreeDraggable !== 'true' || item.getAttribute('draggable') !== 'true') return
  const id = item.dataset.kxedTreeId || ''
  drag.current = { tree, item, id }
  item.dataset.kxedDragging = 'true'
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData('text/plain', id)
  }
}

function hover(item: HTMLElement, event: DragEvent) {
  const row = Array.from(item.children).find((child) => child.classList.contains('kxed-tree-row')) || item
  const rect = row.getBoundingClientRect()
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'move'
  return dropPosition(event.clientY - rect.top, rect.height)
}

function clearDrag(tree: HTMLElement, drag: { current: Dragging | null }) {
  if (drag.current) delete drag.current.item.dataset.kxedDragging
  drag.current = null
  for (const item of items(tree)) delete item.dataset.kxedDrop
}
