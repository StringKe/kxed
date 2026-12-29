import { rememberScroll } from '../scroll-memory'
import { affordancesPlugin } from '#runtime/behavior/affordances'
import { KxedHooks } from '#runtime/behavior/hooks'
import { defined } from '#tests/defined'
import { fake } from '#tests/fake'

interface ResultHooks {
  renderResult(html: string): void
  navigateResult(url: string, html: string): void
}

export type ResultWindow = typeof window & ResultHooks

const hooks = new KxedHooks()
rememberScroll(hooks)
// 插件只用到 hooks 这一部分浏览器接口。
affordancesPlugin.setup(fake<Parameters<typeof affordancesPlugin.setup>[0]>(hooks))
const host = window as ResultWindow
host.renderResult = (html) => hooks.morph('page', defined(document.querySelector('#page'), '#page'), html)
host.navigateResult = (url, html) => {
  hooks.emit('page.changed')
  history.pushState(null, '', url)
  host.renderResult(html)
  hooks.emit('message.received')
}
