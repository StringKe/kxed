import { leavingProgress, resumeLeaving, startLeaving } from '#runtime/ui/leaving'

// 树收起后服务端不再渲染子层，morph 会直接摘掉它。morph 前记下每个展开节点的子层与正在离场的子层，morph 后节点仍在且已收起时把子层放回原处离场，写 inert 不接焦点与点击；离场中又来一次 morph 时续上动画进度。离场与续播与通知共用 leaving 的实现。
const OPEN_GROUP = '[role="treeitem"][aria-expanded="true"] > .kxed-tree-group'

export const LEAVING_GROUP = '.kxed-tree-group[data-state="leaving"]'

export function holdCollapsedGroups(root: Element): () => void {
  const groups = root.querySelectorAll<HTMLElement>(OPEN_GROUP + ', ' + LEAVING_GROUP)
  const held = Array.from(groups, (group) => ({ group, item: group.parentElement, elapsed: leavingProgress(group) }))
  if (held.length === 0) return () => {}
  return () => {
    for (const { group, item, elapsed } of held) {
      if (group.isConnected || !item?.isConnected || item.getAttribute('aria-expanded') !== 'false') continue
      item.append(group)
      group.inert = true
      if (startLeaving(group)) resumeLeaving(group, elapsed)
      else group.remove()
    }
  }
}
