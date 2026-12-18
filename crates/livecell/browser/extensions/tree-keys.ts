// 树的键盘与拖拽判定，按 WAI-ARIA tree pattern。只读 treeitem 的 aria 属性算出意图，不持有任何树状态：展开与折叠交回服务端，焦点移动留在浏览器。

export interface TreeItemInfo {
  id: string
  level: number
  // null 表示叶子，没有展开态。
  expanded: boolean | null
}

export type TreeKeyAction = { kind: 'focus'; index: number } | { kind: 'call'; operation: 'expand' | 'collapse'; id: string } | { kind: 'activate'; target: 'label' | 'checkbox' }

export type DropPosition = 'before' | 'after' | 'inside'

export function treeKeyAction(items: readonly TreeItemInfo[], index: number, key: string, rtl = false): TreeKeyAction | null {
  const current = items[index]
  if (!current) return null
  // RTL 下「向前」是左键：展开/进入子级与折叠/回到父级的按键互换。
  const forward = rtl ? 'ArrowLeft' : 'ArrowRight'
  const back = rtl ? 'ArrowRight' : 'ArrowLeft'
  switch (key) {
    case 'ArrowDown':
      return index + 1 < items.length ? { kind: 'focus', index: index + 1 } : null
    case 'ArrowUp':
      return index > 0 ? { kind: 'focus', index: index - 1 } : null
    case 'Home':
      return { kind: 'focus', index: 0 }
    case 'End':
      return { kind: 'focus', index: items.length - 1 }
    case 'Enter':
      return { kind: 'activate', target: 'label' }
    case ' ':
      return { kind: 'activate', target: 'checkbox' }
    case forward:
      if (current.expanded === false) return { kind: 'call', operation: 'expand', id: current.id }
      if (current.expanded === true && items[index + 1]?.level === current.level + 1) return { kind: 'focus', index: index + 1 }
      return null
    case back:
      if (current.expanded === true) return { kind: 'call', operation: 'collapse', id: current.id }
      for (let parent = index - 1; parent >= 0; parent -= 1) {
        if (items[parent].level === current.level - 1) return { kind: 'focus', index: parent }
      }
      return null
    default:
      return null
  }
}

// 行高上下各四分之一是插到前后，中间一半是放进节点里。
export function dropPosition(offset: number, height: number): DropPosition {
  if (!(height > 0)) return 'inside'
  const ratio = offset / height
  if (ratio < 0.25) return 'before'
  if (ratio > 0.75) return 'after'
  return 'inside'
}
