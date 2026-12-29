import { mainLanding } from '#runtime/behavior/focus-keeper'
import type { KxedHooks } from '#runtime/behavior/hooks'
import { nextFrame } from '#runtime/dom/frame'
import { isFormControl } from '#runtime/dom/patch-guards'
import { announce } from '#runtime/ui/announce'

// 站内换页后把焦点移到新页面的标题并念出页面标题，与整页加载时读屏的表现一致。
// 只改查询串的导航（排序、翻页、筛选）与重挂留在原处；新页面里已有输入框拿到焦点时不抢，只播报。
export function landOnNavigation(hooks: KxedHooks) {
  let path = window.location.pathname
  let changed = false
  hooks.core('page.changed', () => (changed = true))
  hooks.core('message.received', () => {
    if (!changed) return
    changed = false
    const left = path
    path = window.location.pathname
    if (path === left) return
    const active = document.activeElement
    const typing = isFormControl(active) && active.closest('main') !== null
    // 占位骨架在回执结算后才撤掉，此前标题没有布局盒，接不住焦点。
    nextFrame(() => {
      if (!typing) mainLanding()?.focus({ preventScroll: true })
      if (document.querySelector('main')) announce(document.title)
    })
  })
}
