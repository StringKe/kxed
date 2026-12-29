import type { Component } from '#runtime/behavior/alpine'

interface AlertState {
  shown: boolean
  init(): void
  closeAlert(): void
}

// 可关闭的页内提示。提示常放在弹窗里，方法名不与弹窗的 close、dismiss 相同，两边互不遮挡。
export function alert(): Component<AlertState> {
  let self: AlertState
  return {
    shown: true,
    init() {
      self = this
    },
    closeAlert() {
      self.shown = false
    },
  }
}
