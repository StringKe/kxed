import { watchAttributes } from '#runtime/behavior/watch-attributes'
import { component, type AlpineMagics } from '#runtime/behavior/alpine'

// CheckboxList 的本地搜索：选项与分组按自己的 data-kxed-search-text 做大小写无关的子串匹配，搜索词为空时全部显示。
export function optionFilter() {
  let self: ReturnType<typeof optionFilter> & AlpineMagics
  let texts: MutationObserver | undefined
  return component({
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
    matches(item: HTMLElement) {
      void self.textRevision
      return (item.dataset.kxedSearchText ?? '').toLowerCase().includes(self.search.toLowerCase())
    },
  })
}
