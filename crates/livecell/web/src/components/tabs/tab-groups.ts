import type { Component } from '#runtime/behavior/alpine'

// 筛选那一排与页签条可以隔着别的分节，不在同一个 Alpine 作用域里，换组经 window 事件通知，按页签组的名字认领。
const CHANGED = 'kxed:tab-group'

interface Change {
  tabs: string
  group: number
}

// -1 表示「全部」（group）或「没有分组」（own）；first 是各组第一个可用页签，整组禁用时为 -1。筛选那一排没有自己的面板，只给 tabs 与 group。
export interface TabGroupsOptions {
  tabs: string
  group: number
  active?: number
  own?: number
  first?: number[]
}

export interface TabsOptions {
  active: number
}

interface TabsState {
  active: number
  init(): void
  activate(index: number): void
}

// 不按组筛选的页签条，不需要 tabGroups 挂在 window 上的监听。页签可以嵌套，内外层都有 active。
export function tabs({ active }: TabsOptions): Component<TabsState> {
  let self: TabsState
  return {
    active,
    init() {
      self = this
    },
    activate(index) {
      self.active = index
    },
  }
}

interface TabGroupsState {
  active: number
  group: number
  own: number
  init(): void
  shows(own: number): boolean
  select(index: number, own: number): void
  pick(group: number): void
  destroy(): void
}

// own 是选中页签所在的组，与 active 一起变，换组时据此判断要不要改选。
export function tabGroups({ tabs, group, active = -1, own = -1, first = [] }: TabGroupsOptions): Component<TabGroupsState> {
  let lifetime: AbortController | undefined
  return {
    active,
    group,
    own,
    init() {
      const listener = (event: Event) => {
        const change = (event as CustomEvent<Change>).detail
        if (change.tabs !== tabs) return
        this.group = change.group
        if (this.shows(this.own) || !(first[change.group] >= 0)) return
        this.active = first[change.group]
        this.own = change.group
      }
      lifetime = new AbortController()
      window.addEventListener(CHANGED, listener, { signal: lifetime.signal })
    },
    shows(own) {
      return this.group < 0 || this.group === own
    },
    // 校验失败会直接点开收起的页签，这时跟着换到它所在的组，否则面板显示了而页签还藏着。
    select(index, own) {
      this.active = index
      this.own = own
      if (!this.shows(own)) this.pick(own)
    },
    pick(group) {
      window.dispatchEvent(new CustomEvent<Change>(CHANGED, { detail: { tabs, group } }))
    },
    destroy() {
      lifetime?.abort()
    },
  }
}
