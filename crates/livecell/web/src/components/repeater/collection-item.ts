import { component } from '#runtime/behavior/alpine'

export interface CollectionItemOptions {
  open: boolean
}

// 首批条目已经建好的列表。之后在同一列表里新建的条目是页面上新增的，直接展开。
const settled = new WeakSet<Element>()

// Repeater 与 Builder 的可折叠条目。条目可以嵌套，也常放在弹窗里，外层同样有 open。
export function collectionItem({ open }: CollectionItemOptions) {
  let self: ReturnType<typeof collectionItem>
  return component({
    open,
    init() {
      self = this
      const list = this.$el.parentElement
      if (!list) return
      if (settled.has(list)) self.open = true
      else queueMicrotask(() => settled.add(list))
    },
    toggleItem() {
      self.open = !self.open
    },
  })
}
