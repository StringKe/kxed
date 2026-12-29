import { component } from '#runtime/behavior/alpine'

// 可关闭的页内提示。提示常放在弹窗里，方法名不与弹窗的 close、dismiss 相同，两边互不遮挡。
export function alert() {
  let self: ReturnType<typeof alert>
  return component({
    shown: true,
    init() {
      self = this
    },
    closeAlert() {
      self.shown = false
    },
  })
}
