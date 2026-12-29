import type { Component } from '#runtime/behavior/alpine'
import type { KxedBrowser, KxedDispose } from '#runtime/behavior/contract'
import { relayout } from '#runtime/behavior/relayout'

interface ToolbarWrapState {
  init(): void
  destroy(): void
}

// 带顶部筛选栏的工具条排不下一行时写 data-kxed-toolbar="stack"，样式表把筛选栏挪到右侧按钮之后另起一行。
// flex 只按内容先后折行，做不到「筛选掉行、右侧按钮留在第一行」，所以先写 measure 让各层不换行不收缩，看工具条是否横向溢出。
export function toolbarWrap(kxed: KxedBrowser): Component<ToolbarWrapState> {
  let dispose: KxedDispose | null = null
  return {
    init() {
      const root = this.$el
      dispose = relayout(kxed, root, () => {
        root.setAttribute('data-kxed-toolbar', 'measure')
        const overflow = root.scrollWidth > root.clientWidth + 1
        if (overflow) root.setAttribute('data-kxed-toolbar', 'stack')
        else root.removeAttribute('data-kxed-toolbar')
      })
    },
    destroy() {
      dispose?.()
      dispose = null
    },
  }
}
