import type { KxedBrowser, KxedDispose } from '#runtime/behavior/contract'
import type { Component } from '#runtime/behavior/alpine'

interface ToolbarWrapState {
  init(): void
  destroy(): void
}

// 带顶部筛选栏的工具条排不下一行时写 data-kxed-toolbar="stack"，样式表把筛选栏挪到右侧按钮之后另起一行。
// flex 只按内容先后折行，做不到「筛选掉行、右侧按钮留在第一行」，所以先写 measure 让各层不换行不收缩，看工具条是否横向溢出。
export function toolbarWrap(kxed: KxedBrowser): Component<ToolbarWrapState> {
  let root: HTMLElement
  let observer: ResizeObserver | null = null
  let dispose: KxedDispose | null = null
  let width = -1
  const layout = () => {
    width = root.clientWidth
    root.setAttribute('data-kxed-toolbar', 'measure')
    const overflow = root.scrollWidth > root.clientWidth + 1
    if (overflow) root.setAttribute('data-kxed-toolbar', 'stack')
    else root.removeAttribute('data-kxed-toolbar')
  }
  return {
    init() {
      root = this.$el
      observer = typeof ResizeObserver === 'function' ? new ResizeObserver(() => root.clientWidth !== width && layout()) : null
      observer?.observe(root)
      dispose = kxed.hook('morph.updated', (detail) => {
        const scope = (detail as { scope?: Element } | undefined)?.scope
        if (scope && !scope.contains(root) && !root.contains(scope)) return
        if (root.isConnected) layout()
      })
      layout()
      void document.fonts?.ready.then(() => root.isConnected && layout())
    },
    destroy() {
      observer?.disconnect()
      dispose?.()
      dispose = null
    },
  }
}
