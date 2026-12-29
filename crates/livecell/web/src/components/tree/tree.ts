import { isRtl } from '#runtime/dom/direction'
import type { KxedBrowser, KxedPlugin } from '#runtime/behavior/contract'
import { announce } from '#runtime/ui/announce'
import { dropPosition, treeKeyAction, type TreeItemInfo } from './tree-keys'
import { holdCollapsedGroups, LEAVING_GROUP } from './tree-leaving'

const ITEM = '[role="treeitem"]'
const TREE = '[data-livecell-tree]'

interface Dragging {
  tree: HTMLElement
  item: HTMLElement
  id: string
}

// 树根是服务端渲染的 `data-livecell-tree="<动作前缀>"`。键盘在 treeitem 之间移动焦点，展开与折叠、选择、勾选、拖拽落点和移动菜单都经 livecell call 交给服务端，由它在应用时复核；收起的子层在 morph 后放回播放离场。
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
    const disposeDirective = kxed.directive('tree', ['keydown', 'click', 'dragstart', 'dragover', 'dragleave', 'drop', 'dragend'], (tree, event, prefix) => {
      const item = ownItem(tree, event.target)
      if (event.type === 'keydown') return keydown(kxed, tree, item, event as KeyboardEvent, prefix)
      if (event.type === 'click') return menuMove(kxed, tree, item, event.target, prefix)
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
      const target = item.dataset.kxedTreeId ?? ''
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
function ownItem(tree: HTMLElement, target: EventTarget | null) {
  if (!(target instanceof Element)) return null
  const item = target.closest<HTMLElement>(ITEM)
  return item?.closest(TREE) === tree ? item : null
}

// 正在离场的子层已经收起，键盘漫游与拖拽落点都跳过它。
function items(tree: HTMLElement) {
  return Array.from(tree.querySelectorAll<HTMLElement>(ITEM)).filter((item) => item.closest(TREE) === tree && !item.closest(LEAVING_GROUP))
}

function info(item: HTMLElement): TreeItemInfo {
  const expanded = item.getAttribute('aria-expanded')
  return {
    id: item.dataset.kxedTreeId ?? '',
    level: Number(item.getAttribute('aria-level')) || 1,
    expanded: expanded === null ? null : expanded === 'true',
  }
}

function keydown(kxed: KxedBrowser, tree: HTMLElement, item: HTMLElement | null, event: KeyboardEvent, prefix: string) {
  if (!item || event.target !== item || event.altKey || event.ctrlKey || event.metaKey) return
  const visible = items(tree)
  const action = treeKeyAction(visible.map(info), visible.indexOf(item), event.key, isRtl(item))
  if (!action) return
  event.preventDefault()
  if (action.kind === 'focus') {
    const next = visible[action.index]
    rove(visible, next)
    next.focus()
  } else if (action.kind === 'call') {
    void kxed.request.call(prefix + '.$' + action.operation, [action.id]).catch(() => {})
  } else {
    const row = rowOf(item)
    const checkbox = action.target === 'checkbox' ? row?.querySelector<HTMLElement>('.kxed-tree-checkbox[data-livecell-click]') : null
    const target = checkbox ?? row?.querySelector<HTMLElement>('.kxed-tree-label[data-livecell-click]')
    if (target) target.click()
  }
}

function rowOf(item: HTMLElement) {
  return Array.from(item.children).find((child) => child.classList.contains('kxed-tree-row'))
}

// treeitem 与它行里的移动按钮一起进出 Tab 序。
function rove(all: HTMLElement[], next: HTMLElement) {
  for (const item of all) {
    const tabIndex = item === next ? 0 : -1
    item.tabIndex = tabIndex
    const trigger = rowOf(item)?.querySelector<HTMLElement>('.kxed-tree-move')
    if (trigger) trigger.tabIndex = tabIndex
  }
}

// 节点在页面上的位置：父节点加同级序号。
function place(item: HTMLElement) {
  return `${item.parentElement?.closest<HTMLElement>(ITEM)?.dataset.kxedTreeId ?? ''}/${item.getAttribute('aria-posinset')}`
}

// 移动菜单与拖拽发同一个 `$move`。应用可以不接受提议，结果按节点位置有没有变来写；焦点留给被移动的节点，用户已经走到树外时不抢。
function menuMove(kxed: KxedBrowser, tree: HTMLElement, item: HTMLElement | null, origin: EventTarget | null, prefix: string) {
  const choice = origin instanceof Element ? origin.closest<HTMLElement>('[data-kxed-tree-target]') : null
  const target = choice?.dataset.kxedTreeTarget
  const position = choice?.dataset.kxedTreePosition
  if (!item || !target || !position) return
  const id = item.dataset.kxedTreeId ?? ''
  const before = place(item)
  const settle = () => {
    const visible = items(tree)
    const moved = visible.find((other) => other.dataset.kxedTreeId === id)
    if (!moved) return
    for (const other of visible) {
      const status = rowOf(other)?.querySelector<HTMLElement>('[data-kxed-tree-moved]')
      if (!status) continue
      status.textContent = other === moved ? ((place(moved) === before ? status.dataset.failed : status.dataset.moved) ?? '') : ''
      if (other === moved) announce(`${rowOf(moved)?.querySelector('.kxed-tree-label')?.textContent ?? ''} ${status.textContent}`)
    }
    rove(visible, moved)
    const active = tree.ownerDocument.activeElement
    if (!active || active === tree.ownerDocument.body || tree.contains(active)) moved.focus()
  }
  void kxed.request.call(prefix + '.$move', [id, target, position]).then(settle, settle)
}

function dragStart(tree: HTMLElement, item: HTMLElement | null, event: DragEvent, drag: { current: Dragging | null }) {
  if (!item || tree.dataset.kxedTreeDraggable !== 'true' || item.getAttribute('draggable') !== 'true') return
  const id = item.dataset.kxedTreeId ?? ''
  drag.current = { tree, item, id }
  item.dataset.kxedDragging = 'true'
  if (event.dataTransfer) {
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData('text/plain', id)
  }
}

function hover(item: HTMLElement, event: DragEvent) {
  const row = rowOf(item) ?? item
  const rect = row.getBoundingClientRect()
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'move'
  return dropPosition(event.clientY - rect.top, rect.height)
}

function clearDrag(tree: HTMLElement, drag: { current: Dragging | null }) {
  if (drag.current) delete drag.current.item.dataset.kxedDragging
  drag.current = null
  for (const item of items(tree)) delete item.dataset.kxedDrop
}
