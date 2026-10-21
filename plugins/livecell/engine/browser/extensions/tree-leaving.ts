// 树收起后服务端不再渲染子层，morph 会直接摘掉它。morph 前记下每个展开节点的子层，morph 后节点仍在且已收起时
// 把子层放回原处离场：写 data-state="leaving" 与 inert，高度收到 0，离场动画的 animationend 后再移除。
const OPEN_GROUP = '[role="treeitem"][aria-expanded="true"] > .kxed-tree-group'

export const LEAVING_GROUP = '.kxed-tree-group[data-state="leaving"]'

export function holdCollapsedGroups(root: Element): () => void {
  const held = Array.from(root.querySelectorAll<HTMLElement>(OPEN_GROUP), (group) => ({ group, item: group.parentElement }))
  if (held.length === 0) return () => {}
  return () => {
    for (const { group, item } of held) {
      if (group.isConnected || !item?.isConnected || item.getAttribute('aria-expanded') !== 'false') continue
      leave(item, group)
    }
  }
}

// 时长为 0（减少动态效果时 token 归零）不放回。离场中再次展开时 morph 复用这个节点并清掉 data-state、inert 与 style，
// animationend 因此不移除它；子元素冒泡上来的 animationend 不算。
function leave(item: Element, group: HTMLElement) {
  item.append(group)
  group.dataset.state = 'leaving'
  group.inert = true
  if (!(parseFloat(getComputedStyle(group).animationDuration) > 0)) {
    group.remove()
    return
  }
  group.style.height = group.offsetHeight + 'px'
  group.addEventListener('animationend', function finish(event) {
    if (event.target !== group) return
    group.removeEventListener('animationend', finish)
    if (group.dataset.state === 'leaving') group.remove()
  })
  void group.offsetHeight
  group.style.height = '0px'
}
