import { watchAttributes } from '#runtime/behavior/watch-attributes'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

interface OptionFilterState {
  search: string
  textRevision: number
  init(): void
  destroy(): void
  matches(item: HTMLElement): boolean
}

// CheckboxList 的本地搜索：选项与分组按自己的 data-kxed-search-text 做大小写无关的子串匹配，搜索词为空时全部显示。
export function optionFilter(): Component<OptionFilterState> {
  let self: OptionFilterState & AlpineMagics
  let texts: MutationObserver | undefined
  return {
    search: '',
    textRevision: 0,
    init() {
      self = this
      texts = watchAttributes(self.$el, ['data-kxed-search-text'], () => {
        self.textRevision += 1
      })
    },
    destroy() {
      texts?.disconnect()
    },
    matches(item) {
      void self.textRevision
      return (item.dataset.kxedSearchText ?? '').toLowerCase().includes(self.search.toLowerCase())
    },
  }
}
