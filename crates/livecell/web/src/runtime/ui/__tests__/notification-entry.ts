// 真实 Chrome 用例的通知区入口：用例直接按服务端的 morph 目标替换通知。
import { KxedHooks } from '#runtime/behavior/hooks'

declare global {
  interface Window {
    morphNotifications(html: string): void
  }
}

const hooks = new KxedHooks()
window.morphNotifications = (html) => hooks.morph('livecell-notifications', window.element('#lc-livecell-notifications'), html)
