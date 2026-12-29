import type { KxedBrowser, KxedDispose } from './contract'

// 要量宽度才能排版的组件共用：自身宽度变了、morph 碰到它、字体换好之后各重排一次。
// 宽度在排版前记下，排版自己引起的高度变化不会让观察器再触发一轮。
export function relayout(kxed: KxedBrowser, root: HTMLElement, layout: () => void): KxedDispose {
  let width = -1
  const run = () => {
    width = root.clientWidth
    layout()
  }
  const observer = new ResizeObserver(() => root.clientWidth !== width && run())
  observer.observe(root)
  const dispose = kxed.hook('morph.updated', (detail) => {
    const scope = (detail as { scope?: Element } | undefined)?.scope
    if (scope && !scope.contains(root) && !root.contains(scope)) return
    if (root.isConnected) run()
  })
  run()
  void document.fonts.ready.then(() => root.isConnected && run())
  return () => {
    observer.disconnect()
    dispose()
  }
}
