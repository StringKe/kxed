// 批量操作条的三件事：开了 close-on-escape 的条按 Escape 清除选择；服务端删掉的浮动条先播放离场再移出 DOM；记下浮动条数供页面末尾让位。
import type { KxedPlugin } from '#runtime/behavior/contract'
import { startLeaving } from '#runtime/ui/leaving'
import { hasOpenOverlay, removeOverlays } from '#components/table'

const BAR = '.kxed-action-bar'
const PRESENT = BAR + ':not([data-state="leaving"])'
// 内联条由等高的工具条原位替换，放回去只会把页面撑高，所以只有浮动条离场。
const FLOATING = PRESENT + '.kxed-action-bar-bottom'

// 页面末尾按条数让位；条分散在各张表里，CSS 数不出来。弹窗与抽屉里的条贴在各自正文底部，不占页面。
function countBars() {
  const bars = document.querySelectorAll(FLOATING + ':not(.kxed-modal-body *, .kxed-drawer-body *)')
  document.documentElement.style.setProperty('--kxed-action-bar-count', String(Math.max(1, bars.length)))
}

export const actionBarPlugin: KxedPlugin = {
  name: 'kxed:action-bar',
  setup(kxed) {
    if (typeof document === 'undefined') return () => {}
    // 捕获阶段先于各弹层自己的 Escape 处理：此刻它们还开着，这一下只归它们。
    const onKeydown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing || hasOpenOverlay()) return
      // 一次只清一处：多条浮动条堆叠时，文档里靠后的那条在最上面。
      const closes = document.querySelectorAll<HTMLElement>(PRESENT + '[data-kxed-close-on-escape] > .kxed-action-bar-close')
      closes[closes.length - 1]?.click()
    }
    const lifetime = new AbortController()
    window.addEventListener('keydown', onKeydown, { capture: true, signal: lifetime.signal })
    // morph 直接摘掉不在新 HTML 里的节点，所以先记下，摘掉了放回原父节点离场。
    let held: Array<[HTMLElement, Element]> = []
    const disposeUpdating = kxed.hook('morph.updating', (detail) => {
      const bars = (detail as { element?: Element }).element?.querySelectorAll<HTMLElement>(FLOATING) ?? []
      held = Array.from(bars, (bar) => [bar, bar.parentElement!])
    })
    const disposeUpdated = kxed.hook('morph.updated', () => {
      for (const [bar, parent] of held) {
        if (bar.isConnected || !parent.isConnected || parent.querySelector(':scope > ' + BAR)) continue
        // 离场动画带 transform，条内的浮层会被它当成包含块缩进条里，放回之前先摘掉。
        removeOverlays(bar)
        parent.append(bar)
        bar.inert = true
        if (!startLeaving(bar)) bar.remove()
      }
      held = []
      countBars()
    })
    countBars()
    return () => {
      lifetime.abort()
      disposeUpdating()
      disposeUpdated()
    }
  },
}
