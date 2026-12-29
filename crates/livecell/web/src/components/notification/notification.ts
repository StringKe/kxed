import { component } from '#runtime/behavior/alpine'
import { countdown } from '#runtime/ui/notice-countdown'

export interface NotificationOptions {
  ms: number
}

// 服务端渲染的通知到点点击通知里的关闭按钮，关闭走同一条 delegated click。
export function notification(options: NotificationOptions) {
  let dispose: (() => void) | undefined
  return component({
    left: options.ms,
    init() {
      const root = this.$el
      dispose = countdown(root, options.ms, () => root.querySelector<HTMLElement>('[data-kxed-notification-dismiss]')?.click(), this)
    },
    destroy() {
      dispose?.()
    },
  })
}
