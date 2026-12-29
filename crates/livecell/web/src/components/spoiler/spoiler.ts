import { watchAttributes } from '#runtime/behavior/watch-attributes'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

export interface SpoilerOptions {
  open?: boolean
}

interface SpoilerState {
  open: boolean
  overflow: boolean
  labelRevision: number
  init(): void
  destroy(): void
  toggleSpoiler(): void
  spoilerLabel(button: HTMLElement): string
}

// 折叠时内容没有溢出就不显示展开按钮；测量推迟到 $nextTick，此刻 body 的 x-ref 已登记。
// 正文可以是任意内容，方法名带上组件名，不遮住外层组件的 toggle。
export function spoiler(options: SpoilerOptions = {}): Component<SpoilerState> {
  let self: SpoilerState & AlpineMagics
  let labels: MutationObserver | undefined
  return {
    open: options.open === true,
    overflow: true,
    labelRevision: 0,
    init() {
      self = this
      labels = watchAttributes(self.$el, ['data-kxed-show-label', 'data-kxed-hide-label'], () => {
        self.labelRevision += 1
      })
      self.$nextTick(() => {
        const body = self.$refs.body
        self.overflow = self.open || (!!body && body.scrollHeight > body.clientHeight + 1)
      })
    },
    destroy() {
      labels?.disconnect()
    },
    toggleSpoiler() {
      self.open = !self.open
    },
    spoilerLabel(button) {
      void self.labelRevision
      return (self.open ? button.dataset.kxedHideLabel : button.dataset.kxedShowLabel) ?? ''
    },
  }
}
