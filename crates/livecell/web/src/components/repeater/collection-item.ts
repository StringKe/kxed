import type { Component } from '#runtime/behavior/alpine'

export interface CollectionItemOptions {
  open: boolean
}

interface CollectionItemState {
  open: boolean
  init(): void
  toggleItem(): void
}

// Repeater 与 Builder 的可折叠条目。条目可以嵌套，也常放在弹窗里，外层同样有 open。
export function collectionItem({ open }: CollectionItemOptions): Component<CollectionItemState> {
  let self: CollectionItemState
  return {
    open,
    init() {
      self = this
    },
    toggleItem() {
      self.open = !self.open
    },
  }
}
