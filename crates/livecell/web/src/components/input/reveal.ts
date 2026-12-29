import { watchAttributes } from '#runtime/behavior/watch-attributes'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'

interface RevealState {
  reveal: boolean
  labelRevision: number
  init(): void
  destroy(): void
  toggleReveal(): void
  revealLabel(button: HTMLElement): string
}

// 密码与密钥输入的明文开关，作用域在字段外壳上：输入框的 type 与显示键都读 reveal。
export function reveal(): Component<RevealState> {
  let self: RevealState & AlpineMagics
  let labels: MutationObserver | undefined
  return {
    reveal: false,
    labelRevision: 0,
    init() {
      self = this
      labels = watchAttributes(self.$el, ['data-kxed-show-label', 'data-kxed-hide-label'], () => {
        self.labelRevision += 1
      })
    },
    destroy() {
      labels?.disconnect()
    },
    toggleReveal() {
      self.reveal = !self.reveal
    },
    revealLabel(button) {
      void self.labelRevision
      return (self.reveal ? button.dataset.kxedHideLabel : button.dataset.kxedShowLabel) ?? ''
    },
  }
}
