import { component } from '#runtime/behavior/alpine'

export interface CollectionItemOptions {
  open: boolean
}

// Repeater 与 Builder 的可折叠条目。条目可以嵌套，也常放在弹窗里，外层同样有 open。
export function collectionItem({ open }: CollectionItemOptions) {
  let self: ReturnType<typeof collectionItem>
  return component({
    open,
    init() {
      self = this
    },
    toggleItem() {
      self.open = !self.open
    },
  })
}
