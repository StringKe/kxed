import { FIELD_PREFIX } from '#runtime/dom/field-path'
import type { Component } from '#runtime/behavior/alpine'
import type { KxedBrowser } from '#runtime/behavior/contract'

interface FoldState {
  fold(event: Event): unknown
}

// 折叠分节与折叠面板把 <details> 的开合写进 data-kxed-fold 指的字段；带 data-kxed-fold-live 时立即发给服务端。
// 必须由元素上的指令触发，不能改成 document 上的委托监听：浏览器会给初始展开的 <details> 派发一次 toggle，监听装得早会收到它，页面一打开就发请求。
export function fold(kxed: KxedBrowser): Component<FoldState> {
  return {
    fold(event) {
      const details = event.currentTarget as HTMLDetailsElement
      const path = details.dataset.kxedFold ?? ''
      // 浏览器为定位校验错误而展开时只暂存：此刻发请求，重绘会抹掉刚显示的错误。
      const live = details.hasAttribute('data-kxed-fold-live') && !details.dataset.kxedReopened
      return live ? kxed.request.update(FIELD_PREFIX + path, details.open) : kxed.fields.set(path, details.open)
    },
  }
}
