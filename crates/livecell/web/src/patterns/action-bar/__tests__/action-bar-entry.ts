// 真实 Chrome 用例的批量操作条入口：只装这一个插件，用例直接调 hooks.morph。
import { actionBarPlugin } from '../action-bar'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { KxedHooks } from '#runtime/behavior/hooks'
import { fake } from '#tests/fake'

declare global {
  interface Window {
    kxedMorph: (element: Element, html: string) => void
  }
}

const hooks = new KxedHooks()
// 插件只用 hook 这一个能力。
actionBarPlugin.setup(fake<KxedBrowser>({ hook: hooks.hook.bind(hooks) }))
window.kxedMorph = (element, html) => hooks.morph('page', element, html)
