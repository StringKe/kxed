import type { Component } from './alpine'

// -1 表示「全部」（group）或「没有分组」（own）。
export interface TabGroupsOptions {
  active: number
  group: number
  own: number
}

interface TabGroupsState extends TabGroupsOptions {
  shows(own: number): boolean
  select(index: number, own: number): void
  filter(group: number, first: number): void
}

// 带按组筛选的页签：own 是选中页签所在的组，与 active 一起变，切组时据此判断要不要改选。
export function tabGroups({ active, group, own }: TabGroupsOptions): Component<TabGroupsState> {
  return {
    active,
    group,
    own,
    shows(own) {
      return this.group < 0 || this.group === own
    },
    // 校验失败会直接点开收起的页签，这时跟着换到它所在的组，否则面板显示了而页签还藏着。
    select(index, own) {
      this.active = index
      this.own = own
      if (!this.shows(own)) this.group = own
    },
    filter(group, first) {
      this.group = group
      if (!this.shows(this.own) && first >= 0) this.select(first, group)
    },
  }
}
